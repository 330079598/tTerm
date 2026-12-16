//! Broadcast tests: the pure store and queue first, then the trigger, panel and
//! source banner over a real GPUI window.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, MouseButton, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px,
};
use tterm_core::core::batch_write::{PtyWriteResult, PtyWriteStatus, PtyWriteTarget};
use tterm_core::i18n::language::Language;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::palette::DARK;

use super::controls::{
    BROADCAST_COMMAND_INPUT_ID, BROADCAST_COMMAND_RESIZE_ID, BROADCAST_CONTROLS_ID,
    BROADCAST_LIVE_MESSAGE_ID, BROADCAST_PAUSE_ID, BROADCAST_RESUME_ID, BROADCAST_SEND_ID,
    BROADCAST_START_LIVE_ID, BROADCAST_STOP_ID, BROADCAST_STOP_LIVE_ID,
};
use super::layout::{panel_layout, primary_options_max_height};
use super::panel::{
    BROADCAST_BACKDROP_ID, BROADCAST_CLEAR_ID, BROADCAST_CLOSE_ID, BROADCAST_EMPTY_ID,
    BROADCAST_HEADER_COUNT_ID, BROADCAST_HEADER_TITLE_ID, BROADCAST_MODE_COMMAND_ID,
    BROADCAST_MODE_LIVE_ID, BROADCAST_PANEL_ID, BROADCAST_PRIMARY_INPUT_ID,
    BROADCAST_PRIMARY_OPTION_PREFIX, BROADCAST_PRIMARY_OPTIONS_ID, BROADCAST_PRIMARY_SELECT_ID,
    BROADCAST_RECONNECT_ID, BROADCAST_SELECT_ALL_ID, BROADCAST_SELECT_VISIBLE_ID,
    BROADCAST_TARGET_LIST_ID, BROADCAST_TARGET_PREFIX,
};
use super::store::{
    BroadcastBatchWriter, BroadcastConnectionState, BroadcastMode, BroadcastSource, BroadcastStore,
    BroadcastTabInfo, BroadcastWriteQueue, BroadcastWriteRequest, LiveBroadcastState,
    command_payload, is_multiline,
};
use super::trigger::{BROADCAST_TRIGGER_BADGE_ID, BROADCAST_TRIGGER_ID};
use super::{
    BROADCAST_DIALOG_CANCEL_ID, BROADCAST_DIALOG_CONFIRM_ID, BROADCAST_DIALOG_ID, BroadcastHooks,
    BroadcastManagerView,
};
use crate::locale::Locale;

const SOURCE_TAB: &str = "source";

fn tab_info(
    tab_id: &str,
    session_nonce: u32,
    is_visible: bool,
    connection_state: BroadcastConnectionState,
) -> BroadcastTabInfo {
    BroadcastTabInfo {
        tab_id: tab_id.to_owned(),
        session_nonce,
        title: format!("{tab_id} shell"),
        is_ssh: true,
        is_visible,
        connection_state,
    }
}

fn connected(tab_id: &str) -> BroadcastTabInfo {
    tab_info(tab_id, 1, true, BroadcastConnectionState::Connected)
}

fn three_tabs() -> Vec<BroadcastTabInfo> {
    vec![
        connected(SOURCE_TAB),
        tab_info("second", 1, true, BroadcastConnectionState::Connected),
        tab_info("third", 1, false, BroadcastConnectionState::Connected),
    ]
}

fn written(tab_id: &str) -> PtyWriteResult {
    PtyWriteResult {
        tab_id: tab_id.to_owned(),
        status: PtyWriteStatus::Written,
        error: None,
    }
}

fn failed(tab_id: &str) -> PtyWriteResult {
    PtyWriteResult {
        tab_id: tab_id.to_owned(),
        status: PtyWriteStatus::Failed,
        error: Some("the session is gone".to_owned()),
    }
}

#[cfg(test)]
mod store_tests {
    use super::*;

    #[test]
    fn selecting_visible_or_all_replaces_the_selection() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), Some(SOURCE_TAB.to_owned()));
        store.select_visible();
        assert_eq!(
            store.selected_tab_ids(),
            ["source".to_owned(), "second".to_owned()]
        );
        store.select_all();
        assert_eq!(store.selected_tab_ids().len(), 3);
        store.clear();
        assert!(store.selected_tab_ids().is_empty());
        assert_eq!(store.selected_count(), 0);
    }

    #[test]
    fn live_mode_never_selects_its_own_primary_input() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), Some(SOURCE_TAB.to_owned()));
        store.set_mode(BroadcastMode::Live);
        store.select_all();
        assert_eq!(
            store.selected_tab_ids(),
            ["second".to_owned(), "third".to_owned()]
        );
        assert_eq!(store.selected_count(), 2);
        assert!(!store.toggle_target(SOURCE_TAB));
        assert_eq!(store.live_target_count(), 2);

        store.set_primary_input("second");
        assert!(!store.selected_tab_ids().contains(&"second".to_owned()));
        assert_eq!(store.effective_primary_input_tab_id(), Some("second"));
    }

    #[test]
    fn a_closed_source_stops_the_live_broadcast() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), Some(SOURCE_TAB.to_owned()));
        store.select_all();
        assert!(store.start_live(SOURCE_TAB).is_ok());
        assert_eq!(store.mode(), BroadcastMode::Live);

        let stopped = store.sync_tabs(vec![connected("second")], Some("second".to_owned()));
        assert!(stopped, "the live broadcast stops with its source tab");
        assert_eq!(store.live_state(), LiveBroadcastState::Idle);
        assert_eq!(store.mode(), BroadcastMode::Command);
        assert!(store.source().is_none());
    }

    #[test]
    fn a_changed_source_session_stops_the_live_broadcast() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), None);
        store.select_all();
        assert!(store.start_live(SOURCE_TAB).is_ok());

        let reopened = tab_info(SOURCE_TAB, 2, true, BroadcastConnectionState::Connected);
        assert!(store.sync_tabs(vec![reopened], None));
        assert!(!store.is_live_running());
    }

    #[test]
    fn a_disconnected_source_stops_the_live_broadcast() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), None);
        store.select_all();
        assert!(store.start_live(SOURCE_TAB).is_ok());
        let offline = tab_info(SOURCE_TAB, 1, true, BroadcastConnectionState::Disconnected);
        assert!(store.sync_tabs(vec![offline], None));
        assert!(!store.is_live_running());
    }

    #[test]
    fn mode_switching_is_held_by_a_running_broadcast() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), None);
        store.select_all();
        store.set_mode(BroadcastMode::Live);
        assert!(store.start_live(SOURCE_TAB).is_ok());
        assert!(!store.set_mode(BroadcastMode::Command));
        assert_eq!(store.mode(), BroadcastMode::Live);
        store.stop_live();
        assert!(store.set_mode(BroadcastMode::Live));
        assert_eq!(store.mode(), BroadcastMode::Live);
    }

    #[test]
    fn a_live_broadcast_pauses_resumes_and_stops() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), None);
        store.select_all();
        let source = store.start_live(SOURCE_TAB).expect("the source tab");
        assert_eq!(source.tab_id, SOURCE_TAB);
        assert!(store.accepts_live_input(SOURCE_TAB));
        let started = store.generation();

        assert!(store.pause_live());
        assert_eq!(store.live_state(), LiveBroadcastState::Paused);
        assert!(!store.accepts_live_input(SOURCE_TAB));
        assert!(!store.pause_live());

        assert!(store.resume_live());
        assert!(store.accepts_live_input(SOURCE_TAB));
        assert!(!store.resume_live());
        assert_ne!(store.generation(), started);

        assert!(store.stop_live());
        assert_eq!(store.live_state(), LiveBroadcastState::Idle);
        assert!(!store.accepts_live_input(SOURCE_TAB));
        assert!(!store.stop_live());
    }

    #[test]
    fn a_live_broadcast_starts_only_from_a_connected_primary_input() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(
            vec![tab_info(
                SOURCE_TAB,
                1,
                true,
                BroadcastConnectionState::Connecting,
            )],
            Some(SOURCE_TAB.to_owned()),
        );
        assert!(!store.can_start_live());
        assert!(store.start_live(SOURCE_TAB).is_err());
        assert!(store.start_live("missing").is_err());
    }

    #[test]
    fn a_partial_live_failure_drops_the_failed_targets() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), None);
        store.select_all();
        assert!(store.start_live(SOURCE_TAB).is_ok());
        let outcome = store.apply_live_results(
            SOURCE_TAB,
            &[written(SOURCE_TAB), written("second"), failed("third")],
        );
        assert!(!outcome.source_stopped);
        assert_eq!(outcome.failed_targets, ["third".to_owned()]);
        assert_eq!(outcome.total, 2);
        assert_eq!(store.selected_tab_ids(), ["second".to_owned()]);
        assert!(store.is_unavailable("third"));
        assert_eq!(
            store
                .latest_result("third")
                .map(|result| result.status.clone()),
            Some(PtyWriteStatus::Failed)
        );
        assert!(store.is_live_running());
    }

    #[test]
    fn an_unwritten_source_stops_the_live_broadcast() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), None);
        store.select_all();
        assert!(store.start_live(SOURCE_TAB).is_ok());
        let outcome = store.apply_live_results(SOURCE_TAB, &[failed(SOURCE_TAB)]);
        assert!(outcome.source_stopped);
        assert!(!store.is_live_running());
        assert!(store.selected_tab_ids().contains(&"second".to_owned()));
    }

    #[test]
    fn command_results_count_the_written_targets() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), None);
        store.select_all();
        let outcome =
            store.apply_command_results(&[written("second"), failed("third"), written("source")]);
        assert_eq!(outcome.written, 2);
        assert_eq!(outcome.total, 3);
        assert_eq!(
            store
                .latest_result("second")
                .map(|result| result.status.clone()),
            Some(PtyWriteStatus::Written)
        );
    }

    #[test]
    fn writable_targets_skip_unavailable_and_reconnecting_sessions() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(
            vec![
                connected("a"),
                connected("b"),
                tab_info("c", 1, true, BroadcastConnectionState::Reconnecting),
            ],
            None,
        );
        store.select_all();
        assert_eq!(
            store.writable_targets(),
            [
                PtyWriteTarget {
                    tab_id: "a".to_owned(),
                    session_nonce: 1,
                },
                PtyWriteTarget {
                    tab_id: "b".to_owned(),
                    session_nonce: 1,
                },
            ],
            "a reconnecting session takes no write"
        );

        store.mark_unavailable(&["b".to_owned()]);
        assert_eq!(
            store.writable_targets(),
            [PtyWriteTarget {
                tab_id: "a".to_owned(),
                session_nonce: 1,
            }],
            "an unavailable target waits for its reconnect"
        );
    }

    #[test]
    fn a_reconnect_clears_the_last_write_and_waits_for_the_targets() {
        let mut store = BroadcastStore::new();
        store.sync_tabs(three_tabs(), None);
        store.select_all();
        store.apply_command_results(&[failed("second")]);
        store.prepare_reconnect(&["second".to_owned()]);
        assert!(store.is_preparing());
        assert!(!store.is_unavailable("second"));
        assert!(store.latest_result("second").is_none());

        store.sync_tabs(three_tabs(), None);
        assert!(!store.is_preparing(), "a connected snapshot ends the wait");
    }

    #[test]
    fn a_command_payload_ends_with_one_newline() {
        assert_eq!(command_payload("ls -la"), "ls -la\r");
        assert_eq!(command_payload("printf 'a\\nb'"), "printf 'a\\nb'\r");
        assert!(is_multiline("one\ntwo"));
        assert!(is_multiline("one\rtwo"));
        assert!(!is_multiline("one two"));
    }
}

/// A writer-side record of one batch.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WriteRecord {
    targets: Vec<PtyWriteTarget>,
    guard: Option<PtyWriteTarget>,
    data: Vec<u8>,
}

/// Records every batch and answers with the status each target is set to.
#[derive(Clone)]
struct RecordingWriter {
    records: Arc<Mutex<Vec<WriteRecord>>>,
    failing: Arc<Mutex<HashSet<String>>>,
}

impl RecordingWriter {
    fn new() -> Self {
        Self {
            records: Arc::new(Mutex::new(Vec::new())),
            failing: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    fn batch_writer(&self) -> BroadcastBatchWriter {
        let records = Arc::clone(&self.records);
        let failing = Arc::clone(&self.failing);
        BroadcastBatchWriter::new(move |targets, guard_target, data| {
            let mut results = Vec::new();
            for target in guard_target.iter().chain(targets.iter()) {
                let status = if failing.lock().is_ok_and(|ids| ids.contains(&target.tab_id)) {
                    PtyWriteStatus::Failed
                } else {
                    PtyWriteStatus::Written
                };
                results.push(PtyWriteResult {
                    tab_id: target.tab_id.clone(),
                    status,
                    error: None,
                });
            }
            if let Ok(mut records) = records.lock() {
                records.push(WriteRecord {
                    targets,
                    guard: guard_target,
                    data,
                });
            }
            Box::pin(async move { results })
        })
    }

    fn fail(&self, tab_id: &str) {
        if let Ok(mut failing) = self.failing.lock() {
            failing.insert(tab_id.to_owned());
        }
    }

    fn take(&self) -> Vec<WriteRecord> {
        self.records
            .lock()
            .map(|mut records| std::mem::take(&mut *records))
            .unwrap_or_default()
    }

    fn len(&self) -> usize {
        self.records
            .lock()
            .map(|records| records.len())
            .unwrap_or(0)
    }
}

fn test_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

/// A future that yields once, so a queue's serialization is observable.
struct YieldOnce {
    yielded: bool,
}

impl Future for YieldOnce {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<()> {
        if self.yielded {
            return Poll::Ready(());
        }
        self.yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

/// The start and end of one write, in the order a writer saw them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamEvent {
    Start(usize),
    Done(usize),
}

/// Polls a list of futures in order until every one of them finished.
///
/// The queue takes a write's place in its chain when the future is first
/// polled, so polling in submission order is what makes the test deterministic
/// without a runtime's scheduling deciding it.
fn drive_in_order(
    runtime: &tokio::runtime::Runtime,
    futures: Vec<Pin<Box<dyn Future<Output = Vec<PtyWriteResult>>>>>,
) -> Vec<Vec<PtyWriteResult>> {
    let mut futures = futures;
    let mut outputs: Vec<Option<Vec<PtyWriteResult>>> = futures.iter().map(|_| None).collect();
    {
        let outputs = &mut outputs;
        let all = std::future::poll_fn(|cx| {
            let mut pending = false;
            for (index, future) in futures.iter_mut().enumerate() {
                if outputs[index].is_some() {
                    continue;
                }
                match future.as_mut().poll(cx) {
                    Poll::Ready(results) => outputs[index] = Some(results),
                    Poll::Pending => pending = true,
                }
            }
            if pending {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        });
        runtime.block_on(all);
    }
    outputs
        .into_iter()
        .map(|output| output.unwrap_or_default())
        .collect()
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    #[test]
    fn the_queue_writes_one_batch_at_a_time() {
        let events: Arc<Mutex<Vec<StreamEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let counter = Arc::new(AtomicUsize::new(0));
        let writer = BroadcastBatchWriter::new({
            let events = Arc::clone(&events);
            let counter = Arc::clone(&counter);
            move |targets, guard_target, data| {
                let sequence = counter.fetch_add(1, Ordering::SeqCst);
                events
                    .lock()
                    .expect("the event log")
                    .push(StreamEvent::Start(sequence));
                let results: Vec<PtyWriteResult> = guard_target
                    .iter()
                    .chain(targets.iter())
                    .map(|target| written(&target.tab_id))
                    .collect();
                assert_eq!(
                    String::from_utf8(data.clone()).expect("a text write"),
                    format!("write {sequence}"),
                    "the writes arrive in order"
                );
                let events = Arc::clone(&events);
                Box::pin(async move {
                    YieldOnce { yielded: false }.await;
                    events
                        .lock()
                        .expect("the event log")
                        .push(StreamEvent::Done(sequence));
                    results
                })
            }
        });
        let queue = Arc::new(BroadcastWriteQueue::new(writer));
        let runtime = test_runtime();
        let requests: Vec<BroadcastWriteRequest> = (0..5)
            .map(|index| {
                BroadcastWriteRequest::unguarded(
                    vec![PtyWriteTarget {
                        tab_id: format!("target-{index}"),
                        session_nonce: 1,
                    }],
                    format!("write {index}").into_bytes(),
                )
            })
            .collect();
        let futures: Vec<Pin<Box<dyn Future<Output = Vec<PtyWriteResult>>>>> = requests
            .into_iter()
            .map(|request| {
                let queue = Arc::clone(&queue);
                Box::pin(async move { queue.submit(request).await })
                    as Pin<Box<dyn Future<Output = Vec<PtyWriteResult>>>>
            })
            .collect();
        let outputs = drive_in_order(&runtime, futures);
        assert_eq!(outputs.len(), 5);
        assert!(
            outputs.iter().all(|results| results.len() == 1),
            "every batch reached its target"
        );
        let expected: Vec<StreamEvent> = (0..5)
            .flat_map(|index| [StreamEvent::Start(index), StreamEvent::Done(index)])
            .collect();
        assert_eq!(
            *events.lock().expect("the event log"),
            expected,
            "no write starts before the one before it finished"
        );
    }

    #[test]
    fn ten_targets_receive_twenty_writes_in_the_same_order() {
        let tabs: Vec<String> = (0..10).map(|index| format!("tab-{index}")).collect();
        let streams: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let writer = BroadcastBatchWriter::new({
            let streams = Arc::clone(&streams);
            move |targets, guard_target, data| {
                assert!(guard_target.is_none(), "a command broadcast has no guard");
                let results: Vec<PtyWriteResult> = targets
                    .iter()
                    .map(|target| written(&target.tab_id))
                    .collect();
                if let Ok(mut streams) = streams.lock() {
                    for target in &targets {
                        streams
                            .entry(target.tab_id.clone())
                            .or_default()
                            .extend_from_slice(&data);
                    }
                }
                Box::pin(async move { results })
            }
        });
        let queue = Arc::new(BroadcastWriteQueue::new(writer));
        let runtime = test_runtime();
        let inputs: Vec<Vec<u8>> = (0..20)
            .map(|index| format!("命令 {index} — echo 世界\r\nprintf '{index}'\n").into_bytes())
            .collect();
        let target_list: Vec<PtyWriteTarget> = tabs
            .iter()
            .map(|tab_id| PtyWriteTarget {
                tab_id: tab_id.clone(),
                session_nonce: 1,
            })
            .collect();
        let futures: Vec<Pin<Box<dyn Future<Output = Vec<PtyWriteResult>>>>> = inputs
            .iter()
            .map(|data| {
                let queue = Arc::clone(&queue);
                let request = BroadcastWriteRequest::unguarded(target_list.clone(), data.clone());
                Box::pin(async move { queue.submit(request).await })
                    as Pin<Box<dyn Future<Output = Vec<PtyWriteResult>>>>
            })
            .collect();
        let outputs = drive_in_order(&runtime, futures);
        assert_eq!(outputs.len(), 20);
        assert!(
            outputs.iter().all(|results| results
                .iter()
                .all(|result| result.status == PtyWriteStatus::Written)),
            "every target of every write was written"
        );
        let expected: Vec<u8> = inputs.concat();
        let streams = streams.lock().expect("the per-target streams");
        assert_eq!(streams.len(), 10);
        for tab_id in &tabs {
            let stream = streams.get(tab_id).expect("every target was written");
            assert_eq!(
                stream, &expected,
                "{tab_id} received the writes in submission order"
            );
        }
    }
}

/// One live-state report the window hook received.
type LiveReport = (Option<BroadcastSource>, LiveBroadcastState);

/// One toast the window hook received.
type ToastReport = (ToastVariant, String, Option<String>);

/// The hooks a window test records calls through.
struct HookLog {
    live: Rc<RefCell<Vec<LiveReport>>>,
    activated: Rc<RefCell<Vec<String>>>,
    reconnects: Rc<RefCell<Vec<Vec<String>>>>,
    toasts: Rc<RefCell<Vec<ToastReport>>>,
    closes: Rc<Cell<usize>>,
}

impl HookLog {
    fn new(writer: BroadcastBatchWriter) -> (Self, BroadcastHooks) {
        let live = Rc::new(RefCell::new(Vec::new()));
        let activated = Rc::new(RefCell::new(Vec::new()));
        let reconnects = Rc::new(RefCell::new(Vec::new()));
        let toasts = Rc::new(RefCell::new(Vec::new()));
        let closes = Rc::new(Cell::new(0));
        let hooks = BroadcastHooks {
            write_batch: writer,
            on_live_state_changed: Some(Rc::new({
                let live = Rc::clone(&live);
                move |source, state, _cx: &mut App| {
                    live.borrow_mut().push((source, state));
                }
            })),
            on_activate_tab: Some(Rc::new({
                let activated = Rc::clone(&activated);
                move |tab_id: String, _window, _cx: &mut App| {
                    activated.borrow_mut().push(tab_id);
                }
            })),
            on_reconnect_targets: Some(Rc::new({
                let reconnects = Rc::clone(&reconnects);
                move |tab_ids: Vec<String>, _window, _cx: &mut App| {
                    reconnects.borrow_mut().push(tab_ids);
                }
            })),
            on_toast: Some(Rc::new({
                let toasts = Rc::clone(&toasts);
                move |variant, title: String, description: Option<String>, _cx: &mut App| {
                    toasts.borrow_mut().push((variant, title, description));
                }
            })),
            on_close: Some(Rc::new({
                let closes = Rc::clone(&closes);
                move |_window, _cx: &mut App| closes.set(closes.get() + 1)
            })),
        };
        (
            Self {
                live,
                activated,
                reconnects,
                toasts,
                closes,
            },
            hooks,
        )
    }

    fn last_live(&self) -> Option<LiveReport> {
        self.live.borrow().last().cloned()
    }
}

/// The window-shaped host: the trigger, the overlay and the source banner,
/// exactly as the window composes them.
struct Host {
    manager: Entity<BroadcastManagerView>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let manager = self.manager.clone();
        let trigger = manager.update(cx, |view, cx| view.trigger(cx));
        let controls = manager.update(cx, |view, cx| view.source_controls_for(SOURCE_TAB, cx));
        let overlay = manager.update(cx, |view, cx| view.overlay(window, cx));
        div()
            .size_full()
            .relative()
            .child(trigger)
            .children(controls)
            .children(overlay)
    }
}

struct Harness<'a> {
    _root: Entity<gpui_kit::base::Root>,
    manager: Entity<BroadcastManagerView>,
    writer: RecordingWriter,
    log: HookLog,
    visual: &'a mut VisualTestContext,
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let writer = RecordingWriter::new();
        let (log, hooks) = HookLog::new(writer.batch_writer());
        cx.update(gpui_kit::init);
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            let manager = cx.new(|cx| BroadcastManagerView::new(locale, DARK, hooks, cx));
            built = Some(manager.clone());
            let host = cx.new(|_| Host { manager });
            gpui_kit::base::Root::new(host, window, cx)
        });
        Self {
            _root: root,
            manager: built.expect("the broadcast manager is built with the window"),
            writer,
            log,
            visual,
        }
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.visual
            .simulate_resize(gpui_kit::size(px(width), px(height)));
        self.render();
    }

    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    fn click(&mut self, id: &str) -> bool {
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.visual.run_until_parked();
        self.render();
        true
    }

    fn click_backdrop(&mut self) -> bool {
        let Some(bounds) = self.bounds(BROADCAST_BACKDROP_ID) else {
            return false;
        };
        let target = gpui_kit::point(
            bounds.origin.x + px(8.0),
            bounds.origin.y + bounds.size.height - px(8.0),
        );
        self.visual
            .simulate_mouse_down(target, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(target, MouseButton::Left, Default::default());
        self.visual.run_until_parked();
        self.render();
        true
    }

    fn sync(&mut self, tabs: Vec<BroadcastTabInfo>, active: Option<String>) {
        let manager = self.manager.clone();
        self.visual.update(|_, cx| {
            manager.update(cx, |view, cx| view.sync_tabs(tabs, active, cx));
        });
        self.render();
    }

    fn read<R>(&mut self, f: impl FnOnce(&BroadcastManagerView) -> R) -> R {
        self.manager.read_with(self.visual, |view, _| f(view))
    }

    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut BroadcastManagerView, &mut Window, &mut Context<BroadcastManagerView>) -> R,
    ) -> R {
        let manager = self.manager.clone();
        self.visual
            .update(|window, cx| manager.update(cx, |view, cx| f(view, window, cx)))
    }

    fn open_panel(&mut self) {
        assert!(self.click(BROADCAST_TRIGGER_ID), "the trigger is shown");
        assert!(
            self.read(BroadcastManagerView::is_panel_open),
            "the panel opens"
        );
        assert!(self.shown(BROADCAST_PANEL_ID), "the panel is on screen");
    }

    fn escape(&mut self) -> bool {
        let manager = self.manager.clone();
        self.visual
            .update(|window, cx| manager.update(cx, |view, cx| view.dismiss_escape(window, cx)))
    }

    fn is_live(&mut self) -> bool {
        self.read(|view| view.store.is_live_running())
    }

    fn set_command(&mut self, command: &str) {
        let manager = self.manager.clone();
        self.visual.update(|window, cx| {
            manager.update(cx, |view, cx| {
                let input = view.command.clone().expect("the command field is shown");
                input.update(cx, |state, cx| {
                    state.set_value(command.to_owned(), window, cx)
                });
            });
        });
    }

    fn focus_command(&mut self) {
        let manager = self.manager.clone();
        self.visual.update(|window, cx| {
            manager.update(cx, |view, cx| {
                if let Some(input) = view.command.clone() {
                    input.update(cx, |state, cx| state.focus(window, cx));
                }
            });
            window.render_frame(cx);
        });
        self.render();
    }

    fn command_value(&mut self) -> String {
        let manager = self.manager.clone();
        self.visual.update(|_, cx| {
            manager.update(cx, |view, cx| {
                view.command
                    .as_ref()
                    .map(|input| input.read(cx).value().to_string())
                    .unwrap_or_default()
            })
        })
    }

    fn command_selection(&mut self) -> std::ops::Range<usize> {
        let manager = self.manager.clone();
        self.visual.update(|_, cx| {
            manager.update(cx, |view, cx| {
                view.command
                    .as_ref()
                    .map(|input| input.read(cx).selected_range())
                    .unwrap_or(0..0)
            })
        })
    }
}

fn assert_px(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() < 0.75,
        "{what}: expected {expected}, got {actual}"
    );
}

#[test]
fn the_panel_size_matches_the_css_rules_in_normal_narrow_and_short_windows() {
    let cases = [
        ("normal", 1920.0, 1080.0, 1344.0, 756.0, 16.0),
        ("minimum", 700.0, 600.0, 560.0, 420.0, 16.0),
        ("narrow", 600.0, 800.0, 576.0, 776.0, 12.0),
        ("short", 800.0, 500.0, 776.0, 476.0, 12.0),
        ("max-width breakpoint", 640.0, 800.0, 616.0, 776.0, 12.0),
        ("max-height breakpoint", 800.0, 520.0, 776.0, 496.0, 12.0),
        ("just above breakpoint", 641.0, 521.0, 560.0, 420.0, 16.0),
    ];
    for (label, viewport_width, viewport_height, width, height, padding) in cases {
        let layout = panel_layout(viewport_width, viewport_height);
        assert_px(layout.width, width, &format!("{label} width"));
        assert_px(layout.height, height, &format!("{label} height"));
        assert_px(layout.padding, padding, &format!("{label} padding"));
    }

    let tiny = panel_layout(8.0, 8.0);
    assert_eq!(tiny.width, 0.0);
    assert_eq!(tiny.height, 0.0);
    assert_eq!(tiny.padding, 0.0);
}

struct PanelCase {
    label: &'static str,
    viewport: (f32, f32),
    size: (f32, f32),
    origin: (f32, f32),
    list_inset: Option<f32>,
}

const PANEL_CASES: [PanelCase; 5] = [
    PanelCase {
        label: "normal",
        viewport: (1920.0, 1080.0),
        size: (1344.0, 756.0),
        origin: (288.0, 162.0),
        list_inset: Some(17.0),
    },
    PanelCase {
        label: "tall",
        viewport: (1200.0, 900.0),
        size: (840.0, 630.0),
        origin: (180.0, 135.0),
        list_inset: None,
    },
    PanelCase {
        label: "short",
        viewport: (1200.0, 600.0),
        size: (840.0, 420.0),
        origin: (180.0, 90.0),
        list_inset: None,
    },
    PanelCase {
        label: "narrow",
        viewport: (600.0, 400.0),
        size: (576.0, 376.0),
        origin: (12.0, 12.0),
        list_inset: Some(13.0),
    },
    PanelCase {
        label: "short-only",
        viewport: (1000.0, 500.0),
        size: (976.0, 476.0),
        origin: (12.0, 12.0),
        list_inset: None,
    },
];

#[gpui_kit::test]
fn the_panel_centers_and_the_list_follows_the_available_space(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.resize(1920.0, 1080.0);
    let tabs: Vec<BroadcastTabInfo> = (0..18)
        .map(|index| connected(&format!("tab-{index}")))
        .collect();
    harness.sync(tabs, Some("tab-0".to_owned()));
    harness.open_panel();

    let mut list_heights = HashMap::new();
    for case in PANEL_CASES {
        harness.resize(case.viewport.0, case.viewport.1);
        let panel = harness
            .bounds(BROADCAST_PANEL_ID)
            .expect("the panel stays open");
        assert_px(
            f32::from(panel.size.width),
            case.size.0,
            &format!("{} width", case.label),
        );
        assert_px(
            f32::from(panel.size.height),
            case.size.1,
            &format!("{} height", case.label),
        );
        assert_px(
            f32::from(panel.left()),
            case.origin.0,
            &format!("{} centered left", case.label),
        );
        assert_px(
            f32::from(panel.top()),
            case.origin.1,
            &format!("{} centered top", case.label),
        );
        let list = harness
            .bounds(BROADCAST_TARGET_LIST_ID)
            .expect("the target list stays shown");
        if let Some(inset) = case.list_inset {
            assert_px(
                f32::from(list.left()) - f32::from(panel.left()),
                inset,
                &format!("{} list left inset", case.label),
            );
            assert_px(
                f32::from(panel.right()) - f32::from(list.right()),
                inset,
                &format!("{} list right inset", case.label),
            );
        }
        list_heights.insert(case.label, f32::from(list.size.height));
    }
    assert!(
        list_heights["normal"] > 200.0,
        "the list grows past the old 200 px cap: {}",
        list_heights["normal"]
    );
    assert_px(
        list_heights["tall"] - list_heights["short"],
        210.0,
        "the list absorbs the panel height change",
    );

    harness.resize(40.0, 30.0);
    let tiny_panel = harness
        .bounds(BROADCAST_PANEL_ID)
        .expect("the panel stays open");
    assert!(f32::from(tiny_panel.left()) >= 0.0);
    assert!(f32::from(tiny_panel.top()) >= 0.0);
    assert!(f32::from(tiny_panel.right()) <= 40.5);
    assert!(f32::from(tiny_panel.bottom()) <= 30.5);
}

#[gpui_kit::test]
fn the_trigger_counts_the_selection_and_shows_live(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    assert!(harness.shown(BROADCAST_TRIGGER_ID));
    assert!(!harness.shown(BROADCAST_TRIGGER_BADGE_ID));

    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert_eq!(harness.read(|view| view.store.selected_tab_ids().len()), 3);
    assert!(harness.shown(BROADCAST_TRIGGER_BADGE_ID));

    // A live broadcast replaces the count with the LIVE badge.
    harness.update(|view, _window, cx| {
        view.store.set_mode(BroadcastMode::Live);
        view.store.select_all();
        assert!(view.store.start_live(SOURCE_TAB).is_ok());
        view.publish_live_state(cx);
        cx.notify();
    });
    assert!(harness.is_live());
    assert!(harness.shown(BROADCAST_TRIGGER_BADGE_ID));
    assert_eq!(
        harness.log.last_live().map(|(_, state)| state),
        Some(LiveBroadcastState::Active)
    );
    assert_eq!(
        harness.read(BroadcastManagerView::broadcast_target_count),
        0
    );
}

#[gpui_kit::test]
fn escape_closes_the_confirmation_before_the_panel(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.click(BROADCAST_START_LIVE_ID));
    assert!(harness.shown(BROADCAST_DIALOG_ID));
    assert_eq!(harness.log.closes.get(), 0);

    assert!(harness.escape(), "Escape is consumed by the dialog");
    assert!(!harness.shown(BROADCAST_DIALOG_ID));
    assert!(harness.read(BroadcastManagerView::is_panel_open));
    assert_eq!(harness.log.closes.get(), 0);
    assert!(!harness.is_live());

    assert!(harness.escape(), "Escape then closes the panel");
    assert!(!harness.read(BroadcastManagerView::is_panel_open));
    assert_eq!(harness.log.closes.get(), 1);
    assert!(!harness.escape(), "nothing is left to close");

    harness.open_panel();
    assert!(harness.click_backdrop());
    assert!(!harness.read(BroadcastManagerView::is_panel_open));
    assert_eq!(harness.log.closes.get(), 2);
}

#[gpui_kit::test]
fn a_single_line_command_is_sent_with_its_newline(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(
        harness.shown(BROADCAST_COMMAND_INPUT_ID),
        "the field is shown"
    );
    assert!(harness.shown(BROADCAST_SEND_ID));
    harness.set_command("uname -a");
    assert!(harness.click(BROADCAST_SEND_ID));
    harness.visual.run_until_parked();
    harness.render();

    let records = harness.writer.take();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].data, b"uname -a\r".to_vec());
    assert!(records[0].guard.is_none());
    assert_eq!(records[0].targets.len(), 3);
    assert_eq!(harness.command_value(), "", "the field is cleared");
    {
        let toasts = harness.log.toasts.borrow();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].0, ToastVariant::Default);
    }
    assert!(!harness.shown(BROADCAST_DIALOG_ID));
}

#[gpui_kit::test]
fn send_and_reconnect_wait_for_targets_and_text(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open_panel();
    harness.click(BROADCAST_RECONNECT_ID);
    assert!(
        harness.log.reconnects.borrow().is_empty(),
        "no tabs to reconnect"
    );

    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    harness.click(BROADCAST_SEND_ID);
    assert_eq!(harness.writer.len(), 0, "an empty field sends nothing");

    harness.set_command("   ");
    harness.click(BROADCAST_SEND_ID);
    assert_eq!(
        harness.writer.len(),
        0,
        "whitespace alone does not send either"
    );

    harness.set_command("uptime");
    assert!(harness.click(BROADCAST_SEND_ID));
    harness.visual.run_until_parked();
    assert_eq!(harness.writer.len(), 1);
}

#[gpui_kit::test]
fn enter_sends_the_command_field_and_shift_enter_keeps_the_line(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    harness.set_command("ls -l");
    harness.focus_command();
    harness.visual.simulate_keystrokes("enter");
    harness.visual.run_until_parked();
    harness.render();
    let records = harness.writer.take();
    assert_eq!(records.len(), 1, "Enter sends the line");
    assert_eq!(records[0].data, b"ls -l\r".to_vec());
    assert_eq!(harness.command_value(), "", "the field is cleared");

    harness.set_command("ls");
    harness.focus_command();
    harness.visual.simulate_keystrokes("shift-enter");
    harness.visual.run_until_parked();
    harness.render();
    assert_eq!(harness.writer.len(), 0, "Shift+Enter writes nothing");
    assert_eq!(
        harness.command_value(),
        "\nls",
        "Shift+Enter adds a line at the caret"
    );
}

#[gpui_kit::test]
fn a_multiline_command_waits_for_its_confirmation(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));

    assert!(
        !harness.update(|view, _window, cx| { view.send_command_now("one\ntwo".to_owned(), cx) })
    );
    assert!(harness.shown(BROADCAST_DIALOG_ID));
    assert_eq!(
        harness.writer.len(),
        0,
        "nothing is written before the answer"
    );

    assert!(harness.click(BROADCAST_DIALOG_CANCEL_ID));
    assert!(!harness.shown(BROADCAST_DIALOG_ID));
    assert_eq!(harness.writer.len(), 0);

    assert!(
        !harness.update(|view, _window, cx| { view.send_command_now("one\ntwo".to_owned(), cx) })
    );
    assert!(harness.click(BROADCAST_DIALOG_CONFIRM_ID));
    harness.visual.run_until_parked();
    harness.render();
    let records = harness.writer.take();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].data, b"one\ntwo\r".to_vec());
    assert!(!harness.shown(BROADCAST_DIALOG_ID));
}

#[gpui_kit::test]
fn a_multiline_command_confirms_even_when_the_panel_is_closed(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_CLOSE_ID));
    assert!(!harness.shown(BROADCAST_PANEL_ID));

    assert!(
        !harness.update(|view, _window, cx| { view.send_command_now("one\ntwo".to_owned(), cx) }),
        "a multiline command waits for its confirmation"
    );
    assert!(
        harness.shown(BROADCAST_DIALOG_ID),
        "the confirmation is drawn above the closed panel"
    );
    assert_eq!(harness.writer.len(), 0);

    assert!(harness.click(BROADCAST_DIALOG_CONFIRM_ID));
    harness.visual.run_until_parked();
    harness.render();
    let records = harness.writer.take();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].data, b"one\ntwo\r".to_vec());
    assert!(!harness.shown(BROADCAST_DIALOG_ID));
}

#[gpui_kit::test]
fn the_panel_starts_a_live_broadcast_after_its_confirmation(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.shown(BROADCAST_PRIMARY_SELECT_ID));
    assert!(harness.click(BROADCAST_START_LIVE_ID));
    assert!(harness.shown(BROADCAST_DIALOG_ID));

    assert!(harness.click(BROADCAST_DIALOG_CONFIRM_ID));
    assert!(harness.is_live(), "the confirmation starts the broadcast");
    assert!(!harness.read(BroadcastManagerView::is_panel_open));
    assert_eq!(
        harness.log.activated.borrow().as_slice(),
        [SOURCE_TAB.to_owned()]
    );
    assert_eq!(
        harness.log.last_live(),
        Some((
            Some(BroadcastSource::new(SOURCE_TAB, 1)),
            LiveBroadcastState::Active
        ))
    );
    let selected = harness.read(|view| view.store.selected_tab_ids().to_vec());
    assert!(
        !selected.contains(&SOURCE_TAB.to_owned()),
        "the source is no target"
    );
    assert!(harness.shown(BROADCAST_CONTROLS_ID));
}

#[gpui_kit::test]
fn the_primary_input_chooser_removes_its_tab_from_the_targets(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.click(BROADCAST_PRIMARY_SELECT_ID));
    let option = format!("{BROADCAST_PRIMARY_OPTION_PREFIX}second");
    assert!(harness.shown(&option));
    assert!(harness.click(&option));
    assert_eq!(
        harness.read(|view| view
            .store
            .effective_primary_input_tab_id()
            .map(str::to_owned)),
        Some("second".to_owned())
    );
    assert_eq!(
        harness.read(|view| view.store.selected_tab_ids().to_vec()),
        [SOURCE_TAB.to_owned(), "third".to_owned()]
    );
    assert!(!harness.shown(&option), "choosing closes the chooser");
}

#[gpui_kit::test]
fn the_source_banner_pauses_resumes_and_stops(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.click(BROADCAST_START_LIVE_ID));
    assert!(harness.click(BROADCAST_DIALOG_CONFIRM_ID));
    assert!(harness.shown(BROADCAST_CONTROLS_ID));
    assert!(harness.shown(BROADCAST_PAUSE_ID));
    assert!(!harness.shown(BROADCAST_RESUME_ID));

    assert!(harness.click(BROADCAST_PAUSE_ID));
    assert_eq!(
        harness.read(|view| view.store.live_state()),
        LiveBroadcastState::Paused
    );
    assert!(harness.shown(BROADCAST_RESUME_ID));
    assert_eq!(
        harness.log.last_live().map(|(_, state)| state),
        Some(LiveBroadcastState::Paused)
    );

    assert!(harness.click(BROADCAST_RESUME_ID));
    assert_eq!(
        harness.read(|view| view.store.live_state()),
        LiveBroadcastState::Active
    );
    assert!(harness.shown(BROADCAST_PAUSE_ID));

    assert!(harness.click(BROADCAST_STOP_ID));
    assert!(!harness.is_live());
    assert!(!harness.shown(BROADCAST_CONTROLS_ID));
    assert_eq!(
        harness.log.last_live(),
        Some((None, LiveBroadcastState::Idle)),
        "the window clears the source tab's interceptor"
    );
}

#[gpui_kit::test]
fn live_input_from_the_source_reaches_every_target(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.click(BROADCAST_START_LIVE_ID));
    assert!(harness.click(BROADCAST_DIALOG_CONFIRM_ID));
    assert!(harness.is_live());

    assert!(
        harness.update(|view, _, cx| { view.send_live_input(SOURCE_TAB, b"ls\n".to_vec(), cx) }),
        "the live source is broadcast"
    );
    harness.visual.run_until_parked();
    harness.render();
    let records = harness.writer.take();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].guard,
        Some(PtyWriteTarget {
            tab_id: SOURCE_TAB.to_owned(),
            session_nonce: 1,
        })
    );
    assert_eq!(records[0].data, b"ls\n".to_vec());
    assert_eq!(
        records[0].targets.len(),
        2,
        "the source is the guard, not a target"
    );

    assert!(
        !harness.update(|view, _, cx| { view.send_live_input("second", b"ls\n".to_vec(), cx) }),
        "any other tab keeps its keys"
    );
    harness.update(|view, _, cx| view.pause_live(cx));
    assert!(
        !harness.update(|view, _, cx| { view.send_live_input(SOURCE_TAB, b"ls\n".to_vec(), cx) }),
        "a paused broadcast keeps its keys in the source"
    );
    assert_eq!(harness.writer.len(), 0);
}

#[gpui_kit::test]
fn a_sensitive_prompt_stops_the_live_broadcast(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.click(BROADCAST_START_LIVE_ID));
    assert!(harness.click(BROADCAST_DIALOG_CONFIRM_ID));
    assert!(harness.is_live());

    harness.update(|view, _, cx| view.handle_sensitive_prompt("second", cx));
    assert!(
        harness.is_live(),
        "another tab's prompt is not the source's"
    );

    harness.update(|view, _, cx| view.handle_sensitive_prompt(SOURCE_TAB, cx));
    assert!(!harness.is_live());
    assert!(!harness.shown(BROADCAST_CONTROLS_ID));
    let toasts = harness.log.toasts.borrow();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].0, ToastVariant::Default);
}

#[gpui_kit::test]
fn a_failed_target_is_dropped_and_reported(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.writer.fail("third");
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.click(BROADCAST_START_LIVE_ID));
    assert!(harness.click(BROADCAST_DIALOG_CONFIRM_ID));
    assert!(harness.is_live());

    assert!(harness.update(|view, _, cx| { view.send_live_input(SOURCE_TAB, b"x".to_vec(), cx) }));
    harness.visual.run_until_parked();
    harness.render();
    assert!(harness.is_live(), "the source was written");
    assert!(!harness.read(|view| view.store.selected_tab_ids().contains(&"third".to_owned())));
    assert!(harness.read(|view| view.store.is_unavailable("third")));
    let toasts = harness.log.toasts.borrow();
    assert_eq!(toasts.len(), 1);
    assert_eq!(toasts[0].0, ToastVariant::Destructive);
}

#[gpui_kit::test]
fn the_panel_lists_targets_and_reconnects_them(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.shown(&format!("{BROADCAST_TARGET_PREFIX}second")));
    assert!(harness.click(&format!("{BROADCAST_TARGET_PREFIX}second")));
    assert_eq!(
        harness.read(|view| view.store.selected_tab_ids().to_vec()),
        ["second".to_owned()]
    );

    assert!(harness.click(BROADCAST_CLEAR_ID));
    assert!(harness.read(|view| view.store.selected_tab_ids().is_empty()));

    assert!(harness.click(BROADCAST_SELECT_VISIBLE_ID));
    assert_eq!(
        harness.read(|view| view.store.selected_tab_ids().to_vec()),
        [SOURCE_TAB.to_owned(), "second".to_owned()]
    );

    assert!(harness.shown(BROADCAST_RECONNECT_ID));
    assert!(harness.click(BROADCAST_RECONNECT_ID));
    assert_eq!(
        harness.log.reconnects.borrow().as_slice(),
        [vec![SOURCE_TAB.to_owned(), "second".to_owned()]]
    );
    assert!(harness.read(|view| view.store.is_preparing()));

    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    assert!(!harness.read(|view| view.store.is_preparing()));

    assert!(harness.click(BROADCAST_MODE_LIVE_ID), "live mode");
    assert!(harness.shown(BROADCAST_PRIMARY_SELECT_ID));
    assert!(harness.click(BROADCAST_CLOSE_ID));
    assert!(!harness.read(BroadcastManagerView::is_panel_open));
    assert_eq!(harness.log.closes.get(), 1);
}

#[gpui_kit::test]
fn a_closed_source_tab_stops_the_broadcast_and_clears_the_banner(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.click(BROADCAST_START_LIVE_ID));
    assert!(harness.click(BROADCAST_DIALOG_CONFIRM_ID));
    assert!(harness.shown(BROADCAST_CONTROLS_ID));

    let remaining = vec![
        connected("second"),
        tab_info("third", 1, false, BroadcastConnectionState::Connected),
    ];
    harness.sync(remaining, Some("second".to_owned()));
    assert!(!harness.is_live());
    assert!(!harness.shown(BROADCAST_CONTROLS_ID));
    assert_eq!(
        harness.log.last_live(),
        Some((None, LiveBroadcastState::Idle)),
        "the window clears the source tab's interceptor"
    );
    assert!(harness.read(|view| view.store.selected_tab_ids().len()) <= 2);
    assert_eq!(
        harness.read(|view| view.store.mode()),
        BroadcastMode::Command
    );
}

#[gpui_kit::test]
fn a_running_broadcast_holds_the_mode_tabs(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    harness.update(|view, _window, cx| {
        let primary = view
            .store
            .effective_primary_input_tab_id()
            .map(str::to_owned)
            .expect("a primary input");
        assert!(view.store.start_live(&primary).is_ok());
        view.publish_live_state(cx);
        cx.notify();
    });
    assert!(harness.click(BROADCAST_MODE_COMMAND_ID));
    assert_eq!(
        harness.read(|view| view.store.mode()),
        BroadcastMode::Live,
        "a running broadcast holds the mode tabs"
    );
}

#[gpui_kit::test]
fn the_panel_internal_controls_follow_the_stylesheet_layout(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.resize(1920.0, 1080.0);
    let mut tabs: Vec<BroadcastTabInfo> = (0..20)
        .map(|index| connected(&format!("tab-{index}")))
        .collect();
    tabs[0].title =
        "a very long session title that must stay on one ellipsized row without widening the list"
            .to_owned();
    harness.sync(tabs, Some("tab-0".to_owned()));
    harness.open_panel();

    let panel = harness
        .bounds(BROADCAST_PANEL_ID)
        .expect("the panel is shown");
    let content_right = f32::from(panel.right()) - 17.0;

    let title = harness
        .bounds(BROADCAST_HEADER_TITLE_ID)
        .expect("the title is shown");
    let count = harness
        .bounds(BROADCAST_HEADER_COUNT_ID)
        .expect("the selected count is shown");
    assert_px(
        f32::from(title.center().y),
        f32::from(count.center().y),
        "the count shares the title row",
    );
    assert!(
        f32::from(count.left()) >= f32::from(title.right()) + 7.0,
        "the count follows the title with an 8 px gap"
    );
    let close = harness
        .bounds(BROADCAST_CLOSE_ID)
        .expect("the close button is shown");
    assert_px(f32::from(close.size.width), 24.0, "close width");
    assert_px(f32::from(close.size.height), 24.0, "close height");
    assert_px(
        content_right - f32::from(close.right()),
        0.0,
        "the close button ends at the content edge",
    );

    let command = harness
        .bounds(BROADCAST_MODE_COMMAND_ID)
        .expect("the command tab is shown");
    let live = harness
        .bounds(BROADCAST_MODE_LIVE_ID)
        .expect("the live tab is shown");
    assert_px(
        f32::from(command.top()),
        f32::from(live.top()),
        "the mode tabs share one row",
    );
    assert_px(
        f32::from(command.size.width),
        f32::from(live.size.width),
        "the mode tabs split the row evenly",
    );
    assert_px(
        f32::from(live.left()) - f32::from(command.right()),
        0.0,
        "the segmented mode tabs have no gap",
    );

    let reconnect = harness
        .bounds(BROADCAST_RECONNECT_ID)
        .expect("the reconnect action is shown");
    assert_px(
        content_right - f32::from(reconnect.right()),
        0.0,
        "reconnect stays right aligned",
    );

    let list = harness
        .bounds(BROADCAST_TARGET_LIST_ID)
        .expect("the target list is shown");
    let first = harness
        .bounds(&format!("{BROADCAST_TARGET_PREFIX}tab-0"))
        .expect("the long-titled first row is shown");
    let second = harness
        .bounds(&format!("{BROADCAST_TARGET_PREFIX}tab-1"))
        .expect("the second row is shown");
    assert_px(f32::from(first.size.height), 38.0, "target row height");
    assert_px(f32::from(second.size.height), 38.0, "target row height");
    assert_px(
        f32::from(second.top()) - f32::from(first.bottom()),
        0.0,
        "target rows stack without shrinking or gaps",
    );
    assert!(
        f32::from(first.left()) >= f32::from(list.left()) - 0.5
            && f32::from(first.right()) <= f32::from(list.right()) + 0.5,
        "a long title stays inside the scrolling list"
    );

    let input = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the command field is shown");
    assert_px(f32::from(input.size.height), 72.0, "command field height");
    let send = harness
        .bounds(BROADCAST_SEND_ID)
        .expect("the send button is shown");
    assert_px(
        content_right - f32::from(send.right()),
        0.0,
        "send stays right aligned",
    );
    assert!(
        f32::from(send.size.width) < f32::from(input.size.width) - 1.0,
        "send is not stretched to the full width"
    );
    assert_px(
        f32::from(send.top()) - f32::from(input.bottom()),
        8.0,
        "the command editor gap",
    );
}

#[gpui_kit::test]
fn the_command_field_pads_its_placeholder_and_text_by_eight_pixels(cx: &mut TestAppContext) {
    fn assert_insets(
        field: gpui_kit::Bounds<gpui_kit::Pixels>,
        text: gpui_kit::Bounds<gpui_kit::Pixels>,
        label: &str,
    ) {
        // The 1 px border plus the stylesheet's 8 px textarea padding.
        let expected = 1.0 + 8.0;
        assert_px(
            f32::from(text.left() - field.left()),
            expected,
            &format!("{label} left inset"),
        );
        assert_px(
            f32::from(field.right() - text.right()),
            expected,
            &format!("{label} right inset"),
        );
        assert_px(
            f32::from(text.top() - field.top()),
            expected,
            &format!("{label} top inset"),
        );
        assert_px(
            f32::from(field.bottom() - text.bottom()),
            expected,
            &format!("{label} bottom inset"),
        );
    }

    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    harness.focus_command();
    let field = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the command field is shown");
    let manager = harness.manager.clone();

    let (placeholder, placeholder_caret, placeholder_line_height) =
        harness.visual.update(|_, cx| {
            let input = manager
                .read(cx)
                .command
                .clone()
                .expect("the command field exists");
            let state = input.read(cx);
            assert!(state.value().is_empty());
            (
                state.input_bounds(),
                state.cursor_layout().map(|(bounds, _)| bounds),
                state.line_height(),
            )
        });
    assert_eq!(placeholder_line_height, Some(px(22.0)));
    let caret = placeholder_caret.expect("the focused placeholder caret is laid out");
    assert_px(
        f32::from(caret.left()),
        f32::from(placeholder.left()),
        "the placeholder caret starts at the text origin",
    );
    assert_insets(field, placeholder, "placeholder");

    harness.set_command("uname -a");
    harness.focus_command();
    harness.render();
    let (text, first_char, text_line_height) = harness.visual.update(|_, cx| {
        let input = manager
            .read(cx)
            .command
            .clone()
            .expect("the command field exists");
        let state = input.read(cx);
        (
            state.input_bounds(),
            state.range_to_bounds(&(0..1)),
            state.line_height(),
        )
    });
    assert_eq!(text_line_height, Some(px(22.0)));
    let first_char = first_char.expect("the first typed glyph is laid out");
    assert_px(
        f32::from(first_char.left()),
        f32::from(text.left()),
        "typed text starts at the text origin",
    );
    assert_px(
        f32::from(first_char.top()),
        f32::from(text.top()),
        "typed text starts on the first line",
    );
    assert_insets(field, text, "typed text");
}

#[gpui_kit::test]
fn the_live_panel_bounds_the_primary_chooser_and_keeps_its_controls_visible(
    cx: &mut TestAppContext,
) {
    let mut harness = Harness::new(cx);
    harness.resize(1920.0, 1080.0);
    let tabs: Vec<BroadcastTabInfo> = (0..20)
        .map(|index| connected(&format!("live-{index}")))
        .collect();
    harness.sync(tabs, Some("live-0".to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));

    let panel = harness
        .bounds(BROADCAST_PANEL_ID)
        .expect("the panel is shown");
    let content_right = f32::from(panel.right()) - 17.0;
    let primary = harness
        .bounds(BROADCAST_PRIMARY_INPUT_ID)
        .expect("the highlighted primary section is shown");
    let select = harness
        .bounds(BROADCAST_PRIMARY_SELECT_ID)
        .expect("the primary select is shown");
    assert_px(f32::from(select.size.height), 32.0, "primary select height");
    assert_px(
        f32::from(select.size.width),
        260.0,
        "primary select maximum width",
    );
    assert_px(
        f32::from(primary.right()) - f32::from(select.right()),
        13.0,
        "primary select sits inside the 12 px padding",
    );
    let list = harness
        .bounds(BROADCAST_TARGET_LIST_ID)
        .expect("the target list is shown");
    assert_px(
        f32::from(list.top()) - f32::from(primary.bottom()),
        8.0,
        "the primary section keeps its bottom margin",
    );

    assert!(harness.click(BROADCAST_PRIMARY_SELECT_ID));
    let options = harness
        .bounds(BROADCAST_PRIMARY_OPTIONS_ID)
        .expect("the expanded chooser is shown");
    let max_height = primary_options_max_height(panel_layout(1920.0, 1080.0));
    assert!(
        f32::from(options.size.height) <= max_height + 0.75,
        "the expanded chooser is height limited: {} > {max_height}",
        f32::from(options.size.height)
    );
    let start = harness
        .bounds(BROADCAST_START_LIVE_ID)
        .expect("start live stays shown below the chooser");
    let message = harness
        .bounds(BROADCAST_LIVE_MESSAGE_ID)
        .expect("the live hint is shown");
    assert_px(
        f32::from(message.center().y),
        f32::from(start.center().y),
        "the live hint and button share one row",
    );
    assert_px(
        content_right - f32::from(start.right()),
        0.0,
        "the live action sits at the content edge",
    );
    assert!(
        f32::from(start.bottom()) <= f32::from(panel.bottom()) - 16.0 + 0.75,
        "the expanded chooser never pushes the live button out of the panel"
    );

    assert!(harness.click(BROADCAST_PRIMARY_SELECT_ID));
    harness.resize(600.0, 500.0);
    let compact_panel = harness
        .bounds(BROADCAST_PANEL_ID)
        .expect("the compact panel is shown");
    let compact_primary = harness
        .bounds(BROADCAST_PRIMARY_INPUT_ID)
        .expect("the compact primary section is shown");
    let compact_select = harness
        .bounds(BROADCAST_PRIMARY_SELECT_ID)
        .expect("the compact select is shown");
    assert_px(
        f32::from(compact_select.size.width),
        f32::from(compact_primary.size.width) - 26.0,
        "the compact select fills the section's content width",
    );
    assert!(
        f32::from(compact_select.top()) > f32::from(compact_primary.top()) + 1.0,
        "the compact section stacks the select under its heading"
    );
    let compact_start = harness
        .bounds(BROADCAST_START_LIVE_ID)
        .expect("the compact live action is shown");
    assert!(
        f32::from(compact_start.bottom()) <= f32::from(compact_panel.bottom()) - 13.0 + 0.75,
        "the compact panel keeps its bottom controls inside"
    );

    harness.update(|view, _, cx| {
        assert!(view.store.start_live("live-0").is_ok());
        view.publish_live_state(cx);
        cx.notify();
    });
    harness.render();
    let stop = harness
        .bounds(BROADCAST_STOP_LIVE_ID)
        .expect("the stop live button is shown while running");
    let running_message = harness
        .bounds(BROADCAST_LIVE_MESSAGE_ID)
        .expect("the live source line is shown");
    assert_px(
        f32::from(running_message.center().y),
        f32::from(stop.center().y),
        "the running source line and stop button share one row",
    );
}

#[gpui_kit::test]
fn an_empty_target_list_shows_its_centered_empty_state(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.open_panel();
    let list = harness
        .bounds(BROADCAST_TARGET_LIST_ID)
        .expect("the empty list is shown");
    let empty = harness
        .bounds(BROADCAST_EMPTY_ID)
        .expect("the empty state is shown");
    assert_px(
        f32::from(empty.left()),
        f32::from(list.left()),
        "the empty state fills the list width",
    );
    assert_px(
        f32::from(empty.right()),
        f32::from(list.right()),
        "the empty state fills the list width",
    );
    assert_px(f32::from(empty.size.height), 64.0, "empty state padding");
}

#[gpui_kit::test]
fn preparing_a_reconnect_freezes_command_targets_and_send(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    harness.set_command("uptime");
    let before = harness.read(|view| view.store.selected_tab_ids().to_vec());
    assert_eq!(before.len(), 3);

    assert!(harness.click(BROADCAST_RECONNECT_ID));
    assert!(harness.read(|view| view.store.is_preparing()));

    assert!(harness.click(&format!("{BROADCAST_TARGET_PREFIX}second")));
    assert_eq!(
        harness.read(|view| view.store.selected_tab_ids().to_vec()),
        before,
        "target rows stay frozen while the reconnect is preparing"
    );
    assert!(harness.click(BROADCAST_CLEAR_ID));
    assert_eq!(
        harness.read(|view| view.store.selected_tab_ids().to_vec()),
        before,
        "the clear action is held while preparing"
    );
    assert!(harness.click(BROADCAST_SEND_ID));
    harness.visual.run_until_parked();
    assert_eq!(harness.writer.len(), 0, "send is held while preparing");
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert_eq!(
        harness.read(|view| view.store.mode()),
        BroadcastMode::Command,
        "the mode switch is held while preparing"
    );

    let pending = vec![
        connected(SOURCE_TAB),
        tab_info("second", 1, true, BroadcastConnectionState::Connecting),
        tab_info("third", 1, false, BroadcastConnectionState::Connected),
    ];
    harness.sync(pending, Some(SOURCE_TAB.to_owned()));
    assert!(harness.read(|view| view.store.is_preparing()));

    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    assert!(!harness.read(|view| view.store.is_preparing()));
    assert!(harness.click(&format!("{BROADCAST_TARGET_PREFIX}second")));
    assert!(
        !harness
            .read(|view| view.store.selected_tab_ids().to_vec())
            .contains(&"second".to_owned()),
        "target rows unlock once the reconnect finishes"
    );
}

#[gpui_kit::test]
fn preparing_a_reconnect_freezes_live_targets_and_primary_chooser(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    assert!(harness.click(BROADCAST_MODE_LIVE_ID));
    assert!(harness.click(BROADCAST_SELECT_ALL_ID));
    let before = harness.read(|view| view.store.selected_tab_ids().to_vec());
    assert_eq!(before, ["second".to_owned(), "third".to_owned()]);

    assert!(harness.click(BROADCAST_RECONNECT_ID));
    assert!(harness.read(|view| view.store.is_preparing()));
    assert_eq!(
        harness.read(|view| view.store.mode()),
        BroadcastMode::Live,
        "the idle live panel stays in live mode while preparing"
    );

    assert!(harness.click(&format!("{BROADCAST_TARGET_PREFIX}second")));
    assert_eq!(
        harness.read(|view| view.store.selected_tab_ids().to_vec()),
        before,
        "live target rows stay frozen while preparing"
    );
    assert!(harness.click(BROADCAST_PRIMARY_SELECT_ID));
    assert!(
        !harness.shown(BROADCAST_PRIMARY_OPTIONS_ID),
        "the primary chooser cannot expand while preparing"
    );
    assert!(harness.click(BROADCAST_START_LIVE_ID));
    assert!(
        !harness.shown(BROADCAST_DIALOG_ID),
        "start live is held while preparing"
    );
    assert!(harness.click(BROADCAST_MODE_COMMAND_ID));
    assert_eq!(
        harness.read(|view| view.store.mode()),
        BroadcastMode::Live,
        "the live mode is held while preparing"
    );

    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    assert!(!harness.read(|view| view.store.is_preparing()));
    assert!(harness.click(BROADCAST_PRIMARY_SELECT_ID));
    assert!(
        harness.shown(BROADCAST_PRIMARY_OPTIONS_ID),
        "the primary chooser unlocks once the reconnect finishes"
    );
}

#[gpui_kit::test]
fn the_command_resize_handle_grows_and_shrinks_from_its_corner(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.resize(1200.0, 900.0);
    let tabs: Vec<BroadcastTabInfo> = (0..12)
        .map(|index| connected(&format!("tab-{index}")))
        .collect();
    harness.sync(tabs, Some("tab-0".to_owned()));
    harness.open_panel();
    harness.set_command("echo kept");
    harness.focus_command();

    let field = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the command field is shown");
    let handle = harness
        .bounds(BROADCAST_COMMAND_RESIZE_ID)
        .expect("the resize handle is shown");
    assert_px(f32::from(field.size.height), 72.0, "default command height");
    assert!(f32::from(handle.size.width) > 0.0 && f32::from(handle.size.height) > 0.0);
    assert!(f32::from(handle.right()) <= f32::from(field.right()));
    assert!(f32::from(handle.bottom()) <= f32::from(field.bottom()));
    assert!(f32::from(handle.right()) > f32::from(field.right()) - 24.0);
    assert!(f32::from(handle.bottom()) > f32::from(field.bottom()) - 24.0);
    let list_before = harness
        .bounds(BROADCAST_TARGET_LIST_ID)
        .expect("the list is shown");
    let selection_before = harness.command_selection();
    let start = handle.center();

    harness
        .visual
        .simulate_mouse_down(start, MouseButton::Left, Default::default());
    // Leave the handle horizontally while dragging so window tracking is covered.
    let dragged = gpui_kit::point(start.x - px(240.0), start.y + px(100.0));
    harness
        .visual
        .simulate_mouse_move(dragged, Some(MouseButton::Left), Default::default());
    harness.render();

    let field_dragged = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the resized field is shown");
    let list_dragged = harness
        .bounds(BROADCAST_TARGET_LIST_ID)
        .expect("the resized list is shown");
    let send_dragged = harness.bounds(BROADCAST_SEND_ID).expect("send stays shown");
    assert_px(
        f32::from(field_dragged.size.height),
        172.0,
        "dragged height",
    );
    assert_px(
        f32::from(field_dragged.size.width),
        f32::from(field.size.width),
        "width stays fixed",
    );
    assert_px(
        f32::from(list_before.size.height) - f32::from(list_dragged.size.height),
        100.0,
        "the list yields height",
    );
    assert_px(
        f32::from(send_dragged.top()) - f32::from(field_dragged.bottom()),
        8.0,
        "send stays below the field",
    );
    assert_eq!(harness.command_value(), "echo kept");
    assert_eq!(
        harness.command_selection(),
        selection_before,
        "dragging selects no text"
    );

    harness
        .visual
        .simulate_mouse_up(dragged, MouseButton::Left, Default::default());
    harness.render();
    harness.visual.simulate_mouse_move(
        gpui_kit::point(start.x, start.y + px(260.0)),
        None,
        Default::default(),
    );
    harness.render();
    let released = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the field stays shown");
    assert_px(
        f32::from(released.size.height),
        172.0,
        "release ends the drag",
    );

    let handle = harness
        .bounds(BROADCAST_COMMAND_RESIZE_ID)
        .expect("the handle stays shown");
    let up_start = handle.center();
    harness
        .visual
        .simulate_mouse_down(up_start, MouseButton::Left, Default::default());
    let shrunk = gpui_kit::point(up_start.x, up_start.y - px(300.0));
    harness
        .visual
        .simulate_mouse_move(shrunk, Some(MouseButton::Left), Default::default());
    harness.render();
    let field_min = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the field stays shown");
    let list_min = harness
        .bounds(BROADCAST_TARGET_LIST_ID)
        .expect("the list stays shown");
    assert_px(
        f32::from(field_min.size.height),
        72.0,
        "minimum command height",
    );
    assert_px(
        f32::from(list_min.size.height),
        f32::from(list_before.size.height),
        "the list regains its height",
    );
    harness
        .visual
        .simulate_mouse_up(shrunk, MouseButton::Left, Default::default());
}

#[gpui_kit::test]
fn closing_the_panel_ends_a_command_resize_drag(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.sync(three_tabs(), Some(SOURCE_TAB.to_owned()));
    harness.open_panel();
    let handle = harness
        .bounds(BROADCAST_COMMAND_RESIZE_ID)
        .expect("the handle is shown");
    let start = handle.center();
    harness
        .visual
        .simulate_mouse_down(start, MouseButton::Left, Default::default());
    harness.visual.simulate_mouse_move(
        gpui_kit::point(start.x, start.y + px(40.0)),
        Some(MouseButton::Left),
        Default::default(),
    );
    harness.render();
    assert!(harness.escape(), "Escape closes the panel during a drag");
    assert!(!harness.read(BroadcastManagerView::is_panel_open));
    harness.open_panel();
    let reopened = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the field reopens");
    harness.visual.simulate_mouse_move(
        gpui_kit::point(start.x, start.y + px(200.0)),
        Some(MouseButton::Left),
        Default::default(),
    );
    harness.render();
    let after_close = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the field stays shown");
    assert_px(
        f32::from(after_close.size.height),
        f32::from(reopened.size.height),
        "closing ends the drag",
    );
}

#[gpui_kit::test]
fn shrinking_the_window_caps_the_command_editor_and_keeps_controls_visible(
    cx: &mut TestAppContext,
) {
    let mut harness = Harness::new(cx);
    harness.resize(1200.0, 900.0);
    let tabs: Vec<BroadcastTabInfo> = (0..12)
        .map(|index| connected(&format!("tab-{index}")))
        .collect();
    harness.sync(tabs, Some("tab-0".to_owned()));
    harness.open_panel();
    let handle = harness
        .bounds(BROADCAST_COMMAND_RESIZE_ID)
        .expect("the handle is shown");
    let start = handle.center();
    let dragged = gpui_kit::point(start.x, start.y + px(300.0));
    harness
        .visual
        .simulate_mouse_down(start, MouseButton::Left, Default::default());
    harness
        .visual
        .simulate_mouse_move(dragged, Some(MouseButton::Left), Default::default());
    harness
        .visual
        .simulate_mouse_up(dragged, MouseButton::Left, Default::default());
    harness.render();
    let grown = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the field is shown");
    assert!(
        f32::from(grown.size.height) > 200.0,
        "the field grows before the window shrinks"
    );

    harness.resize(600.0, 400.0);
    let panel = harness
        .bounds(BROADCAST_PANEL_ID)
        .expect("the panel stays open");
    let field = harness
        .bounds(BROADCAST_COMMAND_INPUT_ID)
        .expect("the field stays shown");
    let list = harness
        .bounds(BROADCAST_TARGET_LIST_ID)
        .expect("the list stays shown");
    let send = harness.bounds(BROADCAST_SEND_ID).expect("send stays shown");
    assert!(f32::from(field.size.height) >= 72.0);
    assert!(
        f32::from(field.size.height) < f32::from(grown.size.height),
        "the field is capped after shrinking the window"
    );
    assert!(
        f32::from(list.size.height) >= 38.0,
        "part of the list stays usable: {}",
        f32::from(list.size.height)
    );
    assert!(
        f32::from(send.bottom()) <= f32::from(panel.bottom()) - 13.0 + 0.75,
        "send stays inside the panel"
    );
    let handle = harness
        .bounds(BROADCAST_COMMAND_RESIZE_ID)
        .expect("the handle stays shown");
    assert!(f32::from(handle.right()) <= f32::from(field.right()) + 0.75);
    assert!(f32::from(handle.bottom()) <= f32::from(field.bottom()) + 0.75);
}
