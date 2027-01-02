//! Local history follows the server identity, independently of the live
//! chart and the lifetime of a particular SSH channel.
mod background;
mod controls;
mod plot;

use super::{MonitorTab, ServerMonitorView};
use gpui_kit::component::input::InputState;
use gpui_kit::{App, AppContext as _, Context, Entity, Window};
use std::{
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_core::monitor::archive::worker::Recorder;
use tterm_core::monitor::archive::{Change, Page, Sample, identity};
use tterm_core::monitor::compute::{NetworkRate, calculate_network_rate};
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_core::services::AppServices;
use tterm_core::workspace::tab::TabConnection;

use tterm_core::monitor::archive::recording::{Mode, Preferences};

/// Updated by the recorder after a successful preferences transaction.
pub(crate) struct Recording(pub Arc<Preferences>);
impl gpui_kit::Global for Recording {}

pub(crate) fn recorder(cx: &App) -> Option<Recorder> {
    cx.try_global::<Service>().map(|svc| svc.recorder.clone())
}

fn observe_recorder(recorder: &Recorder, cx: &mut App) {
    let mut changes = recorder.subscribe();
    cx.spawn(async move |cx| {
        while changes.changed().await.is_ok() {
            let latest = changes.borrow_and_update().clone();
            if let Some(prefs) = latest {
                cx.update(|cx| cx.set_global(Recording(prefs)));
            }
        }
    })
    .detach();
}

struct Service {
    pool: background::Pool,
    recorder: Recorder,
    downloads: PathBuf,
    runtime: tokio::runtime::Handle,
}
impl gpui_kit::Global for Service {}

struct Changed {
    source: gpui_kit::EntityId,
    key: Arc<str>,
}
impl gpui_kit::Global for Changed {}

/// A server change also affects hidden samplers. Only visible history panels
/// need fresh rows when the defaults or a server preference changes.
pub(super) fn observe_changes(cx: &mut Context<ServerMonitorView>) {
    cx.observe_global::<Recording>(|view, cx| {
        view.sync_recording(cx);
        if view
            .archive
            .screen
            .page
            .as_ref()
            .zip(view.archive.key.as_ref())
            .is_some_and(|(page, key)| page.policy != cx.global::<Recording>().0.policy(key))
            && view.active
            && view.visible
            && view.panel_expanded
            && view.active_tab == MonitorTab::Archive
            && view.archive.screen.confirm.is_none()
            && view.archive.screen.request.is_none()
        {
            view.load_archive(Change::Read, cx);
        }
    })
    .detach();
    cx.observe_global::<Changed>(|view, cx| {
        let changed = cx.global::<Changed>();
        if cx.entity_id() != changed.source
            && view.archive.key.as_ref() == Some(&changed.key)
            && view.active
            && view.visible
            && view.panel_expanded
            && view.active_tab == MonitorTab::Archive
        {
            view.archive.screen.page = None;
            view.load_archive(Change::Read, cx);
        }
    })
    .detach();
}

/// Install once per application so adjacent tabs use the same ordered queue.
pub(crate) fn install(services: &AppServices, cx: &mut App) {
    let Ok(db) = tterm_core::db::get() else {
        return;
    };
    let runtime = services.shared.runtime.clone();
    let recorder = Recorder::start(&runtime, db);
    let downloads = services
        .shared
        .paths
        .download_dir
        .clone()
        .unwrap_or_default();
    observe_recorder(&recorder, cx);
    cx.set_global(Service {
        pool: Default::default(),
        recorder: recorder.clone(),
        downloads,
        runtime,
    });
    cx.on_app_quit(move |_| {
        let recorder = recorder.clone();
        async move {
            if let Err(e) = recorder.flush().await {
                eprintln!("tTerm monitor history: {e}");
            }
        }
    })
    .detach();
}

#[derive(Clone, Copy, PartialEq)]
enum Range {
    Hours(i64),
    Custom(i64, i64),
}

impl Range {
    fn bounds(self) -> (i64, i64) {
        match self {
            Self::Hours(h) => {
                let end = chrono::Utc::now().timestamp() + 1;
                (end - h * 3600, end)
            }
            Self::Custom(a, b) => (a, b),
        }
    }
}

#[derive(Default)]
struct Display {
    page: Option<Arc<Page>>,
    request: Option<Rc<()>>,
    read_task: Option<gpui_kit::Task<()>>,
    updated: Option<Instant>,
    hovered: Option<usize>,
    confirm: Option<Change>,
    inputs: Option<[Entity<InputState>; 2]>,
    error: Option<String>,
    exported: bool,
    geometry: plot::Cache,
}

pub(super) struct Archive {
    key: Option<Arc<str>>,
    range: Range,
    metric: usize,
    screen: Display,
    dropped: bool,
    pub(super) sampling: background::Sampling,
}

impl Archive {
    pub(super) fn new(connection: &TabConnection) -> Self {
        Self {
            key: identity(connection),
            range: Range::Hours(24),
            metric: 0,
            screen: Display::default(),
            dropped: false,
            sampling: Default::default(),
        }
    }

    pub(super) fn close(&mut self) {
        self.screen = Display::default();
    }
}

impl super::state::MonitorState {
    /// Only a manually selected interface needs a second rate calculation.
    pub(super) fn primary_rate(
        &self,
        next: &ServerMetricsSnapshot,
        at: Instant,
    ) -> Option<NetworkRate> {
        self.interface.as_ref()?;
        let now = next.network.as_ref()?;
        let old = self.snapshot.as_ref()?;
        let before = old
            .network
            .iter()
            .chain(&old.diagnostics.interfaces)
            .find(|n| n.interface == now.interface)?;
        calculate_network_rate(
            before,
            now,
            at.saturating_duration_since(self.last_sample_at?)
                .as_secs_f64(),
        )
    }
}

impl ServerMonitorView {
    pub(super) fn archive_visibility(&mut self, cx: &mut Context<Self>) {
        if self.active && self.panel_expanded && self.active_tab == MonitorTab::Archive {
            self.load_archive(Change::Read, cx);
        } else {
            self.archive.close();
        }
    }

    /// This runs only after accepting a sample from the current SSH generation.
    pub(super) fn archive_reading(&mut self, primary: Option<NetworkRate>, cx: &mut Context<Self>) {
        let (Some(svc), Some(key), Some(r)) = (
            cx.try_global::<Service>(),
            self.archive.key.as_ref(),
            self.state.timeline.back(),
        ) else {
            return;
        };
        if cx
            .try_global::<Recording>()
            .is_none_or(|settings| settings.0.policy(key).effective_mode() == Mode::Live)
        {
            return;
        }
        let network = if self.state.interface.is_none() {
            r.network
        } else if r.gap {
            None
        } else {
            primary
        };
        let sample = Sample {
            stamp: r.time.timestamp(),
            cpu: r.cpu,
            memory: r.memory,
            rx: network.map(|n| n.received_bytes_per_second),
            tx: network.map(|n| n.transmitted_bytes_per_second),
            read: r.disk.map(|io| io.read),
            write: r.disk.map(|io| io.write),
            latency: r.latency.map(|v| v as f64),
            root: self
                .state
                .snapshot
                .as_ref()
                .and_then(|s| s.disk.as_ref())
                .map(|d| d.used_percent),
        };
        self.archive.dropped |= !svc.recorder.record(key, sample);
        let screen = &self.archive.screen;
        if self.active_tab == MonitorTab::Archive
            && self.panel_expanded
            && screen.request.is_none()
            && screen.confirm.is_none()
            && screen.inputs.is_none()
            && matches!(self.archive.range, Range::Hours(_))
            && screen
                .updated
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
        {
            self.load_archive(Change::Read, cx);
        }
    }

    pub(super) fn load_archive(&mut self, change: Change, cx: &mut Context<Self>) {
        let (Some(service), Some(key)) = (cx.try_global::<Service>(), self.archive.key.clone())
        else {
            self.archive.screen.error = Some(self.text(cx, k::UNAVAILABLE));
            return;
        };
        let recorder = service.recorder.clone();
        let (start, end) = self.archive.range.bounds();
        let token = Rc::new(());
        let screen = &mut self.archive.screen;
        screen.read_task.take();
        let reading = matches!(change, Change::Read);
        if !reading {
            // Never offer stale rows for export while a clear is in progress.
            screen.page = None;
            screen.geometry = Default::default();
        }
        screen.request = Some(token.clone());
        screen.confirm = None;
        screen.error = None;
        screen.exported = false;
        screen.updated = Some(Instant::now());
        cx.notify();
        let source = cx.entity_id();
        let task = cx.spawn(async move |this, cx| {
            let result = recorder.query(key.clone(), start, end, change).await;
            if matches!(change, Change::Clear) && result.is_ok() {
                cx.update(|cx| cx.set_global(Changed { source, key }));
            }
            let _ = this.update(cx, |this, cx| {
                let screen = &mut this.archive.screen;
                if !screen
                    .request
                    .as_ref()
                    .is_some_and(|id| Rc::ptr_eq(id, &token))
                {
                    return;
                }
                screen.request = None;
                screen.hovered = None;
                screen.geometry = Default::default();
                match result {
                    Ok(page) => {
                        if matches!(change, Change::Clear) {
                            this.archive.dropped = false;
                        }
                        screen.error = page.warning.clone();
                        screen.page = Some(Arc::new(page));
                    }
                    Err(message) => screen.error = Some(message),
                }
                cx.notify();
            });
        });
        if reading {
            self.archive.screen.read_task = Some(task);
        } else {
            // The user action must outlive the view that issued it.
            task.detach();
        }
    }

    fn edit_range(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (a, b) = self.archive.range.bounds();
        // A half-open custom window should include the minute visible at the right edge.
        let (a, b) = if matches!(self.archive.range, Range::Hours(_)) {
            let round = (-b).rem_euclid(60);
            (a + round, b + round)
        } else {
            (a, b)
        };
        let fields = [a, b].map(|stamp| {
            let value = plot::time(stamp, "%Y-%m-%d %H:%M");
            cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(value, window, cx);
                input
            })
        });
        self.archive.screen.inputs = Some(fields);
        self.archive.screen.confirm = None;
        cx.notify();
    }

    fn custom_range(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = &self.archive.screen.inputs else {
            return;
        };
        let parse = |field: &Entity<InputState>| {
            chrono::NaiveDateTime::parse_from_str(field.read(cx).value().trim(), "%Y-%m-%d %H:%M")
                .ok()?
                .and_local_timezone(chrono::Local)
                .single()
                .map(|v| v.timestamp())
        };
        if let (Some(start), Some(end)) = (parse(&fields[0]), parse(&fields[1]))
            && start < end
            && end - start <= 30 * 86400
            && end <= chrono::Utc::now().timestamp() + 60
        {
            self.set_archive_range(Range::Custom(start, end), cx);
        } else {
            self.archive.screen.error = Some(self.text(cx, k::BAD_RANGE));
            cx.notify();
        }
    }

    fn set_archive_range(&mut self, range: Range, cx: &mut Context<Self>) {
        self.archive.range = range;
        self.archive.close();
        self.load_archive(Change::Read, cx);
    }

    fn export_archive(&mut self, cx: &mut Context<Self>) {
        let (Some(service), Some(page)) =
            (cx.try_global::<Service>(), self.archive.screen.page.clone())
        else {
            return;
        };
        let runtime = service.runtime.clone();
        let name = format!("monitor-{}.csv", plot::time(page.start, "%Y%m%d-%H%M"));
        let dir = service.downloads.clone();
        let receiver = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let snapshot = page.clone();
            let result = async {
                let Some(path) = receiver
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?
                else {
                    return Ok(false);
                };
                runtime
                    .spawn(tterm_core::core::blocking::run_blocking(move || {
                        snapshot.export(&path)
                    }))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok::<_, String>(true)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                let screen = &mut this.archive.screen;
                if screen.page.as_ref().is_some_and(|p| Arc::ptr_eq(p, &page)) {
                    match result {
                        Ok(done) => screen.exported = done,
                        Err(msg) => screen.error = Some(msg),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
pub(crate) fn install_test_recorder(runtime: &tokio::runtime::Handle, mode: Mode, cx: &mut App) {
    let db = Box::leak(Box::new(
        tterm_core::db::Database::open_in_memory().unwrap(),
    ));
    let recorder = Recorder::start(runtime, db);
    runtime
        .block_on(
            recorder.set_defaults(tterm_core::monitor::archive::recording::Defaults {
                mode,
                ..Default::default()
            }),
        )
        .unwrap();
    cx.set_global(Recording(recorder.subscribe().borrow().clone().unwrap()));
    observe_recorder(&recorder, cx);
    cx.set_global(Service {
        pool: Default::default(),
        recorder,
        runtime: runtime.clone(),
        downloads: Default::default(),
    });
}
