//! Window Appearance save tests: the one commit, the event it emits and its
//! refusals.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{Entity, TestAppContext};
use tterm_core::config::AppConfig;
use tterm_core::config::panes::PaneLayoutTemplate;
use tterm_core::config::window_appearance_file::WindowAppearanceEdit;

use super::ConfigState;
use super::window_appearance::{WindowAppearanceChanged, WindowAppearanceWriter};

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

/// The ten fields the Window Appearance page edits, as the state holds them.
#[derive(Debug, PartialEq)]
struct Saved {
    ui_scale_percent: u16,
    ui_style: String,
    ui_island_gap: u8,
    window_blur: bool,
    window_blur_cells: bool,
    window_blur_material: String,
    window_blur_radius: u8,
    window_opacity_percent: u8,
    show_headers: bool,
    dim_inactive_percent: u8,
    template_ids: Vec<String>,
}

fn saved(cx: &TestAppContext, state: &Entity<ConfigState>) -> Saved {
    cx.read(|app| {
        let config = state.read(app).config();
        Saved {
            ui_scale_percent: config.ui_scale_percent,
            ui_style: config.ui_style.clone(),
            ui_island_gap: config.ui_island_gap,
            window_blur: config.window_blur,
            window_blur_cells: config.window_blur_cells,
            window_blur_material: config.window_blur_material.clone(),
            window_blur_radius: config.window_blur_radius,
            window_opacity_percent: config.window_opacity_percent,
            show_headers: config.panes.show_headers,
            dim_inactive_percent: config.panes.dim_inactive_percent,
            template_ids: config
                .panes
                .templates
                .iter()
                .map(|template| template.id.clone())
                .collect(),
        }
    })
}

/// The values `AppConfig::default` stores, which every test starts from.
fn defaults() -> Saved {
    Saved {
        ui_scale_percent: 100,
        ui_style: "islands".to_string(),
        ui_island_gap: 6,
        window_blur: false,
        window_blur_cells: true,
        window_blur_material: "acrylic".to_string(),
        window_blur_radius: 20,
        window_opacity_percent: 70,
        show_headers: true,
        dim_inactive_percent: 0,
        template_ids: Vec::new(),
    }
}

fn save_pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
    cx.read(|app| state.read(app).is_save_pending())
}

/// The split layout the tests save, which no built-in uses.
fn template() -> PaneLayoutTemplate {
    PaneLayoutTemplate {
        id: "ops".to_string(),
        name: "Ops".to_string(),
        root: serde_json::json!({
            "type": "split",
            "orientation": "horizontal",
            "children": [{"type": "pane"}, {"type": "pane"}],
            "sizes": [0.5, 0.5],
        }),
    }
}

/// An edit that sets every field of the page to a value other than the stored
/// one.
fn every_field() -> WindowAppearanceEdit {
    WindowAppearanceEdit {
        ui_scale_percent: Some(120),
        ui_style: Some("classic".to_string()),
        ui_island_gap: Some(10),
        window_blur: Some(true),
        window_blur_cells: Some(false),
        window_blur_material: Some("mica".to_string()),
        window_blur_radius: Some(30),
        window_opacity_percent: Some(60),
        pane_show_headers: Some(false),
        pane_dim_inactive_percent: Some(25),
        pane_templates: Some(vec![template()]),
    }
}

/// An edit whose values normalize back to what the state already holds.
fn stored_values() -> WindowAppearanceEdit {
    WindowAppearanceEdit {
        ui_scale_percent: Some(104),
        ui_style: Some(" Islands ".to_string()),
        ui_island_gap: Some(6),
        window_blur: Some(false),
        window_blur_cells: Some(true),
        window_blur_material: Some(" ACRYLIC ".to_string()),
        window_blur_radius: Some(20),
        window_opacity_percent: Some(70),
        pane_show_headers: Some(true),
        pane_dim_inactive_percent: Some(0),
        pane_templates: Some(Vec::new()),
    }
}

fn recording_writer(writes: Arc<Mutex<Vec<WindowAppearanceEdit>>>) -> WindowAppearanceWriter {
    Arc::new(move |edit| {
        writes
            .lock()
            .expect("window appearance writes")
            .push(edit.clone());
        Ok(())
    })
}

fn save(
    cx: &mut TestAppContext,
    state: &Entity<ConfigState>,
    edit: WindowAppearanceEdit,
) -> gpui_kit::Task<Result<(), String>> {
    cx.update(|cx| state.update(cx, |state, cx| state.save_window_appearance(edit, cx)))
}

type WriterLatch = Arc<(Mutex<bool>, Condvar)>;

/// Releases a blocked writer when it drops, so a failed assertion cannot
/// hang the Tokio runtime while it waits for blocking tasks to finish.
struct ReleaseOnDrop(WriterLatch);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        release(&self.0);
    }
}

fn release(latch: &WriterLatch) {
    let (lock, condvar) = &**latch;
    *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
    condvar.notify_all();
}

fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> WindowAppearanceWriter {
    Arc::new(move |_| {
        let _ = entered.send(());
        let (lock, condvar) = &*latch;
        let mut released = lock
            .lock()
            .map_err(|_| "the writer latch was poisoned".to_string())?;
        while !*released {
            released = condvar
                .wait(released)
                .map_err(|_| "the writer latch was poisoned".to_string())?;
        }
        Ok(())
    })
}

async fn wait_until(cx: &TestAppContext, mut condition: impl FnMut(&TestAppContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition(cx) {
        assert!(Instant::now() < deadline, "timed out waiting for the save");
        cx.executor().timer(Duration::from_millis(10)).await;
    }
}

#[gpui_kit::test]
async fn saving_every_field_publishes_the_snapshot_and_notifies(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_window_appearance_writer(
                AppConfig::default(),
                runtime.handle(),
                writer,
            )
        })
    });
    let notifications = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&notifications);
    let _observer = cx.update(|app| {
        app.observe(&state, move |_, _| {
            observed.fetch_add(1, Ordering::SeqCst);
        })
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let emitted = Arc::clone(&events);
    let _subscription = cx.update(|app| {
        app.subscribe(&state, move |_, event: &WindowAppearanceChanged, _| {
            emitted
                .lock()
                .expect("window appearance events")
                .push(*event);
        })
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, every_field()).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        saved(cx, &state),
        Saved {
            ui_scale_percent: 120,
            ui_style: "classic".to_string(),
            ui_island_gap: 10,
            window_blur: true,
            window_blur_cells: false,
            window_blur_material: "mica".to_string(),
            window_blur_radius: 30,
            window_opacity_percent: 60,
            show_headers: false,
            dim_inactive_percent: 25,
            template_ids: vec!["ops".to_string()],
        }
    );
    assert_eq!(
        writes.lock().expect("window appearance writes").len(),
        1,
        "the writer receives the edit once"
    );
    assert_eq!(
        *events.lock().expect("window appearance events"),
        vec![WindowAppearanceChanged],
        "the accepted edit is announced once"
    );
    assert!(
        notifications.load(Ordering::SeqCst) >= 1,
        "an accepted edit notifies the window that draws it"
    );
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn an_injected_writer_receives_the_edit(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_writer(AppConfig::default(), runtime.handle(), Arc::new(|_| Ok(())))
        })
    });
    cx.update(|cx| {
        state.update(cx, |state, _| {
            state.set_window_appearance_writer(recording_writer(Arc::clone(&writes)));
        });
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, every_field()).await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        writes.lock().expect("window appearance writes").len(),
        1,
        "the injected writer records the edit"
    );
    assert_eq!(
        saved(cx, &state),
        Saved {
            ui_scale_percent: 120,
            ui_style: "classic".to_string(),
            ui_island_gap: 10,
            window_blur: true,
            window_blur_cells: false,
            window_blur_material: "mica".to_string(),
            window_blur_radius: 30,
            window_opacity_percent: 60,
            show_headers: false,
            dim_inactive_percent: 25,
            template_ids: vec!["ops".to_string()],
        }
    );
}

#[gpui_kit::test]
async fn saving_the_stored_values_skips_the_write(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_window_appearance_writer(
                AppConfig::default(),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, stored_values()).await;

    assert_eq!(result, Ok(()));
    assert!(
        writes.lock().expect("window appearance writes").is_empty(),
        "an unchanged edit must not write"
    );
    assert_eq!(saved(cx, &state), defaults());
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn an_unknown_style_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&writes);
    let writer: WindowAppearanceWriter = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_window_appearance_writer(
                AppConfig::default(),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let result = save(
        cx,
        &state,
        WindowAppearanceEdit {
            ui_style: Some("floating".to_string()),
            ..WindowAppearanceEdit::default()
        },
    )
    .await;

    let error = result.expect_err("an unknown interface style is refused");
    assert!(error.contains("floating"), "{error}");
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    assert_eq!(saved(cx, &state), defaults());
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn an_unknown_blur_material_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&writes);
    let writer: WindowAppearanceWriter = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_window_appearance_writer(
                AppConfig::default(),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let result = save(
        cx,
        &state,
        WindowAppearanceEdit {
            window_blur: Some(true),
            window_blur_material: Some("glass".to_string()),
            ..WindowAppearanceEdit::default()
        },
    )
    .await;

    let error = result.expect_err("an unknown blur material is refused");
    assert!(error.contains("glass"), "{error}");
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    assert_eq!(saved(cx, &state), defaults());
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn a_failed_write_keeps_the_snapshot_and_remains_usable(cx: &mut TestAppContext) {
    let runtime = runtime();
    let attempts = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&attempts);
    let writer: WindowAppearanceWriter = Arc::new(move |_| {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("disk is full".to_string())
        } else {
            Ok(())
        }
    });
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_window_appearance_writer(
                AppConfig::default(),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let result = save(cx, &state, every_field()).await;

    assert_eq!(result, Err("disk is full".to_string()));
    assert_eq!(saved(cx, &state), defaults());
    assert!(!save_pending(cx, &state));

    let result = save(cx, &state, every_field()).await;

    assert_eq!(result, Ok(()));
    assert_eq!(saved(cx, &state).window_blur_material, "mica");
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
}

#[gpui_kit::test]
async fn refuses_an_overlapping_save_without_changing_the_choices(cx: &mut TestAppContext) {
    let runtime = runtime();
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let writer = blocking_writer(entered_tx, Arc::clone(&latch));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_window_appearance_writer(
                AppConfig::default(),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let first = save(cx, &state, every_field());
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the writer entered its blocking section");

    let second = save(
        cx,
        &state,
        WindowAppearanceEdit {
            window_blur: Some(true),
            ..WindowAppearanceEdit::default()
        },
    )
    .await;

    assert!(second.is_err(), "a second edit waits for the first save");
    assert_eq!(saved(cx, &state), defaults());

    release(&latch);
    assert_eq!(first.await, Ok(()));
    wait_until(cx, |cx| !save_pending(cx, &state)).await;
    assert_eq!(saved(cx, &state).window_blur_material, "mica");

    drop(release_on_drop);
}

#[gpui_kit::test]
async fn saving_only_the_island_gap_writes_and_announces(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_window_appearance_writer(
                AppConfig::default(),
                runtime.handle(),
                recording_writer(Arc::clone(&writes)),
            )
        })
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let emitted = Arc::clone(&events);
    let _subscription = cx.update(|app| {
        app.subscribe(&state, move |_, event: &WindowAppearanceChanged, _| {
            emitted
                .lock()
                .expect("window appearance events")
                .push(*event);
        })
    });
    cx.executor().allow_parking();

    let result = save(
        cx,
        &state,
        WindowAppearanceEdit {
            ui_island_gap: Some(12),
            ..WindowAppearanceEdit::default()
        },
    )
    .await;

    assert_eq!(result, Ok(()));
    assert_eq!(saved(cx, &state).ui_island_gap, 12);
    let writes = writes.lock().expect("window appearance writes");
    assert_eq!(writes.len(), 1, "the island gap alone starts a write");
    assert_eq!(writes[0].ui_island_gap, Some(12));
    assert_eq!(
        *events.lock().expect("window appearance events"),
        vec![WindowAppearanceChanged]
    );
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn saving_only_the_blur_cells_writes_and_announces(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_window_appearance_writer(
                AppConfig::default(),
                runtime.handle(),
                recording_writer(Arc::clone(&writes)),
            )
        })
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let emitted = Arc::clone(&events);
    let _subscription = cx.update(|app| {
        app.subscribe(&state, move |_, event: &WindowAppearanceChanged, _| {
            emitted
                .lock()
                .expect("window appearance events")
                .push(*event);
        })
    });
    cx.executor().allow_parking();

    let result = save(
        cx,
        &state,
        WindowAppearanceEdit {
            window_blur_cells: Some(false),
            ..WindowAppearanceEdit::default()
        },
    )
    .await;

    assert_eq!(result, Ok(()));
    assert!(!saved(cx, &state).window_blur_cells);
    let writes = writes.lock().expect("window appearance writes");
    assert_eq!(
        writes.len(),
        1,
        "the blur cells switch alone starts a write"
    );
    assert_eq!(writes[0].window_blur_cells, Some(false));
    assert_eq!(
        *events.lock().expect("window appearance events"),
        vec![WindowAppearanceChanged]
    );
    assert!(!save_pending(cx, &state));
}
