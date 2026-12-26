//! The log library over an in-memory backend: loading, selecting, refreshing,
//! failing, deleting and exporting, in a real window, the recording reads its
//! selection starts, the player built from those bytes, and the replay state
//! that needs no window at all.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    ClipboardItem, Entity, IntoElement, Modifiers, Render, TestAppContext, VisualTestContext,
    Window, div, px,
};
use tterm_core::i18n::language::Language;
use tterm_terminal::palette::TerminalPalette;
use tterm_ui::tokens::palette::DARK;

use super::backend::{LogFuture, LogLibraryBackend};
use super::data::{LogEntry, find_tab_log, format_size};
use super::model::{LogViewMode, ReplayLoads, ReplayState};
use super::{
    ACTION_ERROR_ID, CONFIRM_ACCEPT_ID, CONFIRM_CANCEL_ID, CONFIRM_ID, DELETE_ID, EXPORT_ID,
    FILTER_ID, LIST_ERROR_ID, LIST_NO_MATCH_ID, LIST_RETRY_ID, LogCloseCallback, LogLibrary,
    REFRESH_ID, REPLAY_END_ID, REPLAY_ERROR_ID, REPLAY_FASTER_ID, REPLAY_FONT_LARGER_ID,
    REPLAY_FONT_SMALLER_ID, REPLAY_ID, REPLAY_PLAY_ID, REPLAY_RESTART_ID, REPLAY_RETRY_ID,
    REPLAY_SKIP_IDLE_ID, REPLAY_SLOWER_ID, REVEAL_ID, TEXT_ERROR_ID, TEXT_ID, TEXT_RETRY_ID,
    VIEW_REPLAY_ID, VIEW_TEXT_ID, row_id,
};
use crate::frontend_state::ReplayViewPreferences;
use crate::locale::Locale;

/// The sender that answers one recording read the test holds open.
type HeldRecording = tokio::sync::oneshot::Sender<Result<Vec<u8>, String>>;

/// The sender that answers one text read the test holds open.
type HeldText = tokio::sync::oneshot::Sender<Result<String, String>>;

/// What the backend has read or changed so far.
#[derive(Default)]
struct MemoryState {
    entries: Vec<LogEntry>,
    tab_log_ids: HashMap<String, Vec<String>>,
    texts: HashMap<String, String>,
    recordings: HashMap<String, Vec<u8>>,
    list_error: Option<String>,
    text_errors: HashMap<String, String>,
    recording_errors: HashMap<String, String>,
    deleted: Vec<String>,
    exports: Vec<(String, String)>,
    revealed: Vec<String>,
    /// The recording reads the library started, in the order it asked.
    recording_reads: Vec<String>,
    /// Whether a recording read waits for the test instead of answering.
    holding_recordings: bool,
    /// The held reads and the sender that answers one.
    held_recordings: Vec<(String, HeldRecording)>,
    /// Whether a text read waits for the test instead of answering.
    holding_texts: bool,
    /// The held text reads and the sender that answers one.
    held_texts: Vec<(String, HeldText)>,
}

/// The isolated backend every test injects in place of the log directory.
#[derive(Default)]
struct MemoryBackend {
    state: Mutex<MemoryState>,
}

impl MemoryBackend {
    fn with_entries(entries: Vec<LogEntry>) -> Self {
        let backend = Self::default();
        backend.state.lock().expect("the state lock").entries = entries;
        backend
    }

    fn add(&self, entry: LogEntry) {
        self.state
            .lock()
            .expect("the state lock")
            .entries
            .push(entry);
    }

    fn set_text(&self, id: &str, text: &str) {
        self.state
            .lock()
            .expect("the state lock")
            .texts
            .insert(id.to_string(), text.to_string());
    }

    fn fail_list(&self, error: &str) {
        self.state.lock().expect("the state lock").list_error = Some(error.to_string());
    }

    fn recover_list(&self) {
        self.state.lock().expect("the state lock").list_error = None;
    }

    fn fail_text(&self, id: &str, error: &str) {
        self.state
            .lock()
            .expect("the state lock")
            .text_errors
            .insert(id.to_string(), error.to_string());
    }

    fn recover_text(&self, id: &str) {
        self.state
            .lock()
            .expect("the state lock")
            .text_errors
            .remove(id);
    }

    fn set_recording(&self, id: &str, bytes: &[u8]) {
        self.state
            .lock()
            .expect("the state lock")
            .recordings
            .insert(id.to_string(), bytes.to_vec());
    }

    fn fail_recording(&self, id: &str, error: &str) {
        self.state
            .lock()
            .expect("the state lock")
            .recording_errors
            .insert(id.to_string(), error.to_string());
    }

    /// Keeps every recording read open, so a selection can change while the
    /// answer for the log before it is still on its way.
    fn hold_recordings(&self) {
        self.state
            .lock()
            .expect("the state lock")
            .holding_recordings = true;
    }

    /// Answers every held read in the order the library asked for one.
    fn release_recordings(&self) {
        let held = std::mem::take(&mut self.state.lock().expect("the state lock").held_recordings);
        for (id, sender) in held {
            let _ = sender.send(self.recording(&id));
        }
    }

    /// Keeps every text read open, so a log can change while an older text
    /// answer is still on its way.
    fn hold_texts(&self) {
        self.state.lock().expect("the state lock").holding_texts = true;
    }

    /// Answers every held text read in the order the library asked for one.
    fn release_texts(&self) {
        let held = std::mem::take(&mut self.state.lock().expect("the state lock").held_texts);
        for (id, sender) in held {
            let _ = sender.send(self.text(&id));
        }
    }

    /// One session's text as the backend holds it, or why it has none.
    fn text(&self, id: &str) -> Result<String, String> {
        let state = self.state.lock().expect("the state lock");
        match state.text_errors.get(id) {
            Some(error) => Err(error.clone()),
            None => Ok(state.texts.get(id).cloned().unwrap_or_default()),
        }
    }

    fn recording_reads(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("the state lock")
            .recording_reads
            .clone()
    }

    /// One session's recording as the backend holds it, or why it has none.
    fn recording(&self, id: &str) -> Result<Vec<u8>, String> {
        let state = self.state.lock().expect("the state lock");
        match state.recording_errors.get(id) {
            Some(error) => Err(error.clone()),
            None => Ok(state.recordings.get(id).cloned().unwrap_or_default()),
        }
    }

    fn deleted(&self) -> Vec<String> {
        self.state.lock().expect("the state lock").deleted.clone()
    }

    fn exports(&self) -> Vec<(String, String)> {
        self.state.lock().expect("the state lock").exports.clone()
    }

    fn revealed(&self) -> Vec<String> {
        self.state.lock().expect("the state lock").revealed.clone()
    }

    fn set_tab_log_ids(&self, tab_id: &str, ids: &[&str]) {
        self.state
            .lock()
            .expect("the state lock")
            .tab_log_ids
            .insert(
                tab_id.to_string(),
                ids.iter().map(|id| (*id).to_string()).collect(),
            );
    }
}

impl LogLibraryBackend for MemoryBackend {
    fn list(&self) -> LogFuture<'_, Vec<LogEntry>> {
        let (result, entries) = {
            let state = self.state.lock().expect("the state lock");
            match &state.list_error {
                Some(error) => (Err(error.clone()), Vec::new()),
                None => (Ok(()), state.entries.clone()),
            }
        };
        Box::pin(async move { result.map(|()| entries) })
    }

    fn tab_log_ids(&self, tab_id: String) -> LogFuture<'_, Vec<String>> {
        let ids = self
            .state
            .lock()
            .expect("the state lock")
            .tab_log_ids
            .get(&tab_id)
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(ids) })
    }

    fn load_text(&self, id: String) -> LogFuture<'_, String> {
        let held = {
            let mut state = self.state.lock().expect("the state lock");
            if state.holding_texts {
                let (sender, receiver) = tokio::sync::oneshot::channel();
                state.held_texts.push((id.clone(), sender));
                Some(receiver)
            } else {
                None
            }
        };
        if let Some(receiver) = held {
            return Box::pin(async move {
                receiver
                    .await
                    .map_err(|error| format!("the held text read was dropped: {error}"))?
            });
        }
        let result = self.text(&id);
        Box::pin(async move { result })
    }

    fn load_recording(&self, id: String) -> LogFuture<'_, Vec<u8>> {
        let held = {
            let mut state = self.state.lock().expect("the state lock");
            state.recording_reads.push(id.clone());
            if state.holding_recordings {
                let (sender, receiver) = tokio::sync::oneshot::channel();
                state.held_recordings.push((id.clone(), sender));
                Some(receiver)
            } else {
                None
            }
        };
        if let Some(receiver) = held {
            return Box::pin(async move {
                receiver
                    .await
                    .map_err(|error| format!("the held recording read was dropped: {error}"))?
            });
        }
        let result = self.recording(&id);
        Box::pin(async move { result })
    }

    fn export_asciicast(&self, id: String, path: String) -> LogFuture<'_, ()> {
        self.state
            .lock()
            .expect("the state lock")
            .exports
            .push((id, path));
        Box::pin(async { Ok(()) })
    }

    fn delete(&self, id: String) -> LogFuture<'_, ()> {
        {
            let mut state = self.state.lock().expect("the state lock");
            state.entries.retain(|entry| entry.id != id);
            state.deleted.push(id);
        }
        Box::pin(async { Ok(()) })
    }

    fn reveal(&self, id: String) -> LogFuture<'_, ()> {
        self.state.lock().expect("the state lock").revealed.push(id);
        Box::pin(async { Ok(()) })
    }
}

/// The window's content: the library overlay.
struct Harness {
    library: Entity<LogLibrary>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.library.clone())
    }
}

fn setup(
    cx: &mut TestAppContext,
    backend: Arc<MemoryBackend>,
) -> (Entity<Harness>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_ui::init(cx);
    });
    let view_backend = Arc::clone(&backend);
    cx.add_window_view(move |_, cx| {
        let locale = cx.new(|_| Locale::new(Language::En));
        let close: LogCloseCallback = Rc::new(|_, _| {});
        let library = cx.new(|cx| {
            LogLibrary::new(
                view_backend as Arc<dyn LogLibraryBackend>,
                locale,
                DARK,
                TerminalPalette::default(),
                close,
                cx,
            )
        });
        Harness { library }
    })
}

fn redraw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

fn pump(visual: &mut VisualTestContext) {
    for _ in 0..8 {
        visual.run_until_parked();
        redraw(visual);
    }
}

fn open(harness: &Entity<Harness>, visual: &mut VisualTestContext, tab: Option<&str>) {
    let tab = tab.map(str::to_owned);
    visual.update(|_, cx| {
        let library = harness.read(cx).library.clone();
        library.update(cx, |library, cx| library.open(tab, cx));
    });
    pump(visual);
}

fn click(visual: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is laid out"));
    visual.simulate_click(bounds.center(), Modifiers::default());
    redraw(visual);
}

/// A dynamic selector for [`VisualTestContext::debug_bounds`].
fn selector(id: String) -> &'static str {
    Box::leak(id.into_boxed_str())
}

fn press(visual: &mut VisualTestContext, key: &str) {
    visual.update(|window, cx| window.press(key, cx));
}

fn type_text(visual: &mut VisualTestContext, text: &str) {
    visual.update(|window, cx| window.input(text, cx));
}

fn text_pane(
    library: &Entity<LogLibrary>,
    visual: &mut VisualTestContext,
) -> Entity<TextareaState> {
    visual.update(|_, cx| {
        library
            .read(cx)
            .loaded_text_pane()
            .cloned()
            .expect("the loaded text pane has an entity")
    })
}

fn library(harness: &Entity<Harness>, visual: &mut VisualTestContext) -> Entity<LogLibrary> {
    visual.update(|_, cx| harness.read(cx).library.clone())
}

/// How many frames the library's player holds, while the test holds the app.
fn player_frames(library: &Entity<LogLibrary>, visual: &mut VisualTestContext) -> Option<usize> {
    visual.update(|_, cx| {
        library.update(cx, |library, _cx| {
            library.replay.player().map(|player| player.frame_count())
        })
    })
}

/// One resize frame in the format the log service writes.
fn resize_frame(at_ms: f64, cols: u16, rows: u16) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend(((at_ms * 1000.0).round() as u64).to_le_bytes());
    bytes.extend(cols.to_le_bytes());
    bytes.extend(rows.to_le_bytes());
    bytes
}

/// One output frame in the format the log service writes.
fn output_frame(at_ms: f64, data: &str) -> Vec<u8> {
    let mut bytes = vec![0];
    bytes.extend(((at_ms * 1000.0).round() as u64).to_le_bytes());
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data.as_bytes());
    bytes
}

/// A recording that prints one line, then a second one a second later.
fn two_line_recording() -> Vec<u8> {
    [
        output_frame(0.0, "first"),
        output_frame(1_000.0, "\r\nsecond"),
    ]
    .concat()
}

fn entry(id: &str, tab_id: &str, started_at_ms: u64) -> LogEntry {
    LogEntry {
        id: id.to_string(),
        session_type: "ssh".to_string(),
        profile: format!("profile-{id}"),
        host: "host.example.com".to_string(),
        port: 22,
        username: "alice".to_string(),
        tab_id: tab_id.to_string(),
        started_at_ms,
        modified_at_ms: started_at_ms,
        raw_bytes: 1024,
        plain_bytes: 2048,
        has_raw: true,
        has_plain: true,
        recording: false,
    }
}

#[test]
fn a_size_is_printed_in_the_units_the_panel_uses() {
    assert_eq!(format_size(0), "0 B");
    assert_eq!(format_size(512), "512 B");
    assert_eq!(format_size(2_048), "2.0 KiB");
    assert_eq!(format_size(15 * 1024 * 1024), "15 MiB");
    assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3.0 GiB");
}

#[test]
fn a_tab_log_is_the_newest_one_with_its_id() {
    let entries = vec![
        entry("older", "gpui-1", 10),
        entry("other", "gpui-2", 30),
        entry("newer", "gpui-1", 20),
    ];
    assert_eq!(
        find_tab_log(&entries, "gpui-1", &[]).map(|entry| entry.id.as_str()),
        Some("newer")
    );
    assert_eq!(
        find_tab_log(&entries, "gpui-1", &["older".to_string()]).map(|entry| entry.id.as_str()),
        Some("older")
    );
    assert!(find_tab_log(&entries, "missing", &[]).is_none());
}

#[test]
fn a_finished_replay_read_keeps_only_its_byte_length() {
    let mut replay = ReplayLoads::default();
    let ticket = replay.begin("one".to_string());

    assert_eq!(replay.id(), Some("one"));
    assert!(matches!(replay.state(), Some(ReplayState::Loading)));

    assert!(replay.apply(&ticket, Ok(vec![1, 2, 3]), None));
    assert!(matches!(
        replay.state(),
        Some(ReplayState::Ready { byte_len }) if *byte_len == 3
    ));
}

#[test]
fn a_failed_replay_read_keeps_the_error() {
    let mut replay = ReplayLoads::default();
    let ticket = replay.begin("one".to_string());

    assert!(replay.apply(
        &ticket,
        Err("this session has no raw log".to_string()),
        None
    ));
    assert!(matches!(
        replay.state(),
        Some(ReplayState::Failed(error)) if error == "this session has no raw log"
    ));
}

#[test]
fn another_log_makes_an_older_read_stale() {
    let mut replay = ReplayLoads::default();
    let older = replay.begin("one".to_string());
    let newer = replay.begin("two".to_string());

    assert!(!replay.apply(&older, Ok(vec![1]), None));
    assert_eq!(replay.id(), Some("two"));
    assert!(matches!(replay.state(), Some(ReplayState::Loading)));

    assert!(replay.apply(&newer, Ok(vec![2]), None));
    assert!(matches!(
        replay.state(),
        Some(ReplayState::Ready { byte_len }) if *byte_len == 1
    ));
}

#[test]
fn reading_the_same_log_again_makes_the_first_answer_stale() {
    let mut replay = ReplayLoads::default();
    let first = replay.begin("one".to_string());
    let second = replay.begin("one".to_string());

    assert!(!replay.apply(&first, Ok(vec![1]), None));
    assert!(replay.apply(&second, Err("the log was removed".to_string()), None));
    assert!(matches!(
        replay.state(),
        Some(ReplayState::Failed(error)) if error == "the log was removed"
    ));
}

#[test]
fn a_ready_recording_builds_a_paused_player() {
    let mut replay = ReplayLoads::default();
    let ticket = replay.begin("one".to_string());
    assert!(replay.player().is_none());

    assert!(replay.apply(&ticket, Ok(two_line_recording()), None));

    let player = replay.player().expect("the recording has a player");
    assert_eq!(player.frame_count(), 2);
    assert!(!player.is_playing());
    assert_eq!(player.position_ms(), player.duration_ms());
}

#[test]
fn a_new_recording_drops_the_player_of_the_last_one() {
    let mut replay = ReplayLoads::default();
    let first = replay.begin("one".to_string());
    assert!(replay.apply(&first, Ok(two_line_recording()), None));
    assert!(replay.player().is_some());

    // The next selection forgets the old frames before its own arrive, and a
    // recording that cannot be read leaves nothing to play.
    let second = replay.begin("two".to_string());
    assert!(replay.player().is_none());
    assert!(replay.apply(
        &second,
        Err("this session has no raw log".to_string()),
        None
    ));
    assert!(replay.player().is_none());
}

#[test]
fn a_stale_answer_builds_no_player() {
    let mut replay = ReplayLoads::default();
    let older = replay.begin("one".to_string());
    let _ = replay.begin("two".to_string());

    assert!(!replay.apply(&older, Ok(two_line_recording()), None));
    assert!(replay.player().is_none());
}

#[test]
fn clearing_a_recording_drops_its_player() {
    let mut replay = ReplayLoads::default();
    let ticket = replay.begin("one".to_string());
    assert!(replay.apply(&ticket, Ok(two_line_recording()), None));
    assert!(replay.player().is_some());

    replay.clear();
    assert!(replay.player().is_none());
}

#[gpui_kit::test]
fn picking_another_log_reads_its_recording(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![
        entry("one", "gpui-1", 10),
        entry("two", "gpui-1", 20),
    ]));
    backend.set_recording("one", &[1, 2]);
    backend.set_recording("two", &[3]);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    visual.update(|_, cx| {
        let read = library.read(cx);
        let (id, state) = read.replay_snapshot().expect("the recording was read");
        assert_eq!(id, "one");
        assert!(matches!(state, ReplayState::Ready { byte_len } if *byte_len == 2));
    });

    click(visual, &row_id("two"));
    pump(visual);

    visual.update(|_, cx| {
        let read = library.read(cx);
        let (id, state) = read.replay_snapshot().expect("the recording was read");
        assert_eq!(id, "two");
        assert!(matches!(state, ReplayState::Ready { byte_len } if *byte_len == 1));
    });
    assert_eq!(
        backend.recording_reads(),
        vec!["one".to_string(), "two".to_string()]
    );
}

#[gpui_kit::test]
fn a_recording_read_for_a_log_the_user_left_does_not_land(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![
        entry("one", "gpui-1", 10),
        entry("two", "gpui-1", 20),
    ]));
    backend.hold_recordings();
    backend.set_recording("one", &[1]);
    backend.set_recording("two", &[2, 2]);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);
    click(visual, &row_id("two"));
    pump(visual);

    // Both answers arrive now, the one for `one` last read first.
    backend.release_recordings();
    pump(visual);

    let library = library(&harness, visual);
    visual.update(|_, cx| {
        let read = library.read(cx);
        let (id, state) = read.replay_snapshot().expect("the recording was read");
        assert_eq!(id, "two");
        assert!(matches!(state, ReplayState::Ready { byte_len } if *byte_len == 2));
    });
}

#[gpui_kit::test]
fn a_failed_recording_read_keeps_the_reason(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.fail_recording("one", "this session has no raw log");
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    visual.update(|_, cx| {
        let read = library.read(cx);
        let (id, state) = read.replay_snapshot().expect("the recording read started");
        assert_eq!(id, "one");
        assert!(
            matches!(state, ReplayState::Failed(error) if error == "this session has no raw log")
        );
    });
    assert!(visual.debug_bounds(REPLAY_ERROR_ID).is_some());
    assert!(visual.debug_bounds(REPLAY_RETRY_ID).is_some());
    // Switching to Text view still shows the plain-text log.
    click(visual, VIEW_TEXT_ID);
    assert!(visual.debug_bounds(TEXT_ID).is_some());
}

#[gpui_kit::test]
fn picking_a_log_builds_the_player_of_its_recording(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    assert_eq!(player_frames(&library, visual), Some(2));
    // Initial open seeks to the end so the full session output is visible immediately.
    let text =
        visual.update(|_, cx| library.update(cx, |library, _| library.replay_text_for_render()));
    assert_eq!(text.as_deref(), Some("first\nsecond"));
    assert!(visual.debug_bounds(REPLAY_ID).is_some());
}

#[gpui_kit::test]
fn picking_another_log_drops_the_old_player(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![
        entry("one", "gpui-1", 10),
        entry("two", "gpui-1", 20),
    ]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);
    let library = library(&harness, visual);
    assert_eq!(player_frames(&library, visual), Some(2));

    // `two` has no recording, so its read lands with nothing to play.
    click(visual, &row_id("two"));
    pump(visual);
    assert_eq!(player_frames(&library, visual), Some(0));
    let text =
        visual.update(|_, cx| library.update(cx, |library, _| library.replay_text_for_render()));
    assert!(text.is_none());
}

#[gpui_kit::test]
fn the_replay_controls_drive_the_player(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    // Test UI controls: restart, play/pause, speed, font size, skip-idle, skip-to-end.
    click(visual, REPLAY_SLOWER_ID);
    click(visual, REPLAY_FASTER_ID);
    click(visual, REPLAY_FASTER_ID);
    click(visual, REPLAY_FONT_LARGER_ID);
    click(visual, REPLAY_FONT_SMALLER_ID);
    click(visual, REPLAY_SKIP_IDLE_ID);
    visual.update(|_, cx| {
        let player = library.read(cx).replay.player().expect("a player");
        assert_eq!(player.speed(), 2.0);
        assert_eq!(player.font_size(), 14.0);
        assert!(!player.skip_idle());
    });

    click(visual, REPLAY_SKIP_IDLE_ID);
    click(visual, REPLAY_RESTART_ID);
    visual.update(|_, cx| {
        let player = library.read(cx).replay.player().expect("a player");
        assert!(player.skip_idle());
        assert!(player.is_playing());
        assert_eq!(player.position_ms(), 0.0);
    });

    click(visual, REPLAY_PLAY_ID);
    click(visual, REPLAY_END_ID);
    visual.update(|_, cx| {
        library.update(cx, |library, _| {
            let player = library.replay.player().expect("a player");
            assert!(!player.is_playing());
            assert_eq!(player.position_ms(), 1_000.0);

            library.replay_seek_fraction(0.5);
            let position = library.replay.player().expect("a player").position_ms();
            assert_eq!(position, 500.0);
            assert_eq!(library.replay_text_for_render().as_deref(), Some("first"));

            library.replay_seek_fraction(2.0);
            let position = library.replay.player().expect("a player").position_ms();
            assert_eq!(position, 1_000.0);
            assert_eq!(
                library.replay_text_for_render().as_deref(),
                Some("first\nsecond")
            );

            // Playing a finished recording starts it over.
            library.replay_toggle_playing();
            let player = library.replay.player().expect("a player");
            assert!(player.is_playing());
            assert_eq!(player.position_ms(), 0.0);
        });
    });
}

#[gpui_kit::test]
fn the_pause_button_stops_playback_and_its_tick(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    click(visual, REPLAY_RESTART_ID);
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(player.is_playing());
        assert!(read.has_active_replay_tick());
    });

    click(visual, REPLAY_PLAY_ID);
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(!player.is_playing(), "the pause button stops playback");
        assert!(
            !read.has_active_replay_tick(),
            "pausing cancels the playback tick without waiting for skip-to-end"
        );
    });
}

#[gpui_kit::test]
fn space_toggles_replay_playback(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    press(visual, "space");
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(player.is_playing(), "space starts a paused replay");
        assert!(read.has_active_replay_tick());
    });

    press(visual, "space");
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(!player.is_playing(), "space pauses a playing replay");
        assert!(!read.has_active_replay_tick());
    });
}

#[gpui_kit::test]
fn space_in_the_filter_does_not_toggle_playback(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    click(visual, FILTER_ID);
    press(visual, "space");
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(!player.is_playing());
        assert!(!read.has_active_replay_tick());
        let filter = read.filter_input.as_ref().expect("the filter input");
        assert_eq!(filter.read(cx).value(), " ", "space types into the filter");
    });
}

#[gpui_kit::test]
fn space_does_not_toggle_playback_while_delete_confirm_is_open(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    click(visual, DELETE_ID);
    assert!(visual.debug_bounds(CONFIRM_ID).is_some());
    press(visual, "space");
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(!player.is_playing());
        assert!(!read.has_active_replay_tick());
    });
}

#[gpui_kit::test]
fn space_does_not_toggle_playback_in_text_view(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_text("one", "plain log");
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    click(visual, VIEW_TEXT_ID);
    assert!(visual.debug_bounds(TEXT_ID).is_some());
    press(visual, "space");
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(!player.is_playing());
        assert!(!read.has_active_replay_tick());
    });
}

#[gpui_kit::test]
fn scrubbing_while_playing_pauses_playback(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    click(visual, REPLAY_RESTART_ID);
    visual.update(|_, cx| {
        let read = library.read(cx);
        assert!(read.replay.player().expect("a player").is_playing());
        assert!(read.has_active_replay_tick());
    });

    visual.update(|_, cx| {
        library.update(cx, |library, cx| {
            library.replay_scrub_fraction(0.5, cx);
        });
    });
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(!player.is_playing());
        assert!(!read.has_active_replay_tick());
        assert_eq!(player.position_ms(), 500.0);
    });
}

#[gpui_kit::test]
fn switching_to_text_view_pauses_playback(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_text("one", "plain log");
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    click(visual, REPLAY_RESTART_ID);
    visual.update(|_, cx| {
        let read = library.read(cx);
        assert!(read.replay.player().expect("a player").is_playing());
        assert!(read.has_active_replay_tick());
    });

    click(visual, VIEW_TEXT_ID);
    visual.update(|_, cx| {
        let read = library.read(cx);
        let player = read.replay.player().expect("a player");
        assert!(!player.is_playing());
        assert!(!read.has_active_replay_tick());
    });
}

#[gpui_kit::test]
fn closing_the_library_drops_the_recording(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.hold_recordings();
    backend.set_recording("one", &[1]);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    visual.update(|window, cx| {
        library.update(cx, |library, cx| library.close(window, cx));
    });
    pump(visual);

    visual.update(|_, cx| {
        let read = library.read(cx);
        assert!(read.replay_snapshot().is_none());
        assert!(read.replay_task.is_none());
        assert!(read.replay.player().is_none());
    });

    // The answer the closed library stopped waiting for has nothing to fill.
    backend.release_recordings();
    pump(visual);
    visual.update(|_, cx| {
        let read = library.read(cx);
        assert!(read.replay_snapshot().is_none());
        assert!(read.replay.player().is_none());
    });
}

#[gpui_kit::test]
fn deleting_the_selected_log_drops_its_recording(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);
    let library = library(&harness, visual);
    assert_eq!(player_frames(&library, visual), Some(2));

    click(visual, DELETE_ID);
    click(visual, CONFIRM_ACCEPT_ID);
    pump(visual);

    visual.update(|_, cx| assert!(library.read(cx).replay_snapshot().is_none()));
    assert_eq!(player_frames(&library, visual), None);
}

#[gpui_kit::test]
fn opening_a_tab_selects_its_newest_log_and_reads_the_text(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![
        entry("older", "gpui-1", 10),
        entry("newer", "gpui-1", 20),
        entry("other", "gpui-2", 30),
    ]));
    backend.set_recording("newer", &two_line_recording());
    backend.set_text("newer", "the newer text");
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, Some("gpui-1"));

    let library = library(&harness, visual);
    visual.update(|_, cx| {
        let library = library.read(cx);
        assert_eq!(library.selected.as_deref(), Some("newer"));
        assert_eq!(
            library.loaded_text_value(cx).as_deref(),
            Some("the newer text")
        );
    });
    assert!(visual.debug_bounds(selector(row_id("newer"))).is_some());
    assert!(visual.debug_bounds(selector(row_id("other"))).is_some());
    assert!(visual.debug_bounds(REPLAY_ID).is_some());

    click(visual, VIEW_TEXT_ID);
    assert!(visual.debug_bounds(TEXT_ID).is_some());
}

#[gpui_kit::test]
fn a_tab_without_logs_says_so(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-2", 10,
    )]));
    let (harness, visual) = setup(cx, backend);

    open(&harness, visual, Some("gpui-1"));

    let library = library(&harness, visual);
    visual.update(|_, cx| {
        let library = library.read(cx);
        assert_eq!(library.selected, None);
        assert_eq!(
            library.notice.as_deref(),
            Some("No logs found for this tab.")
        );
    });
}

#[gpui_kit::test]
fn refresh_reads_the_list_again(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    backend.add(entry("two", "gpui-1", 20));
    click(visual, REFRESH_ID);
    pump(visual);

    let library = library(&harness, visual);
    visual.update(|_, cx| assert_eq!(library.read(cx).entries.len(), 2));
    assert!(visual.debug_bounds(selector(row_id("two"))).is_some());
}

#[gpui_kit::test]
fn a_failed_list_shows_the_error_and_retry_recovers(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.fail_list("the log directory is unavailable");
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    assert!(visual.debug_bounds(LIST_ERROR_ID).is_some());

    backend.recover_list();
    click(visual, LIST_RETRY_ID);
    pump(visual);

    assert!(visual.debug_bounds(LIST_ERROR_ID).is_none());
    assert!(visual.debug_bounds(selector(row_id("one"))).is_some());
}

#[gpui_kit::test]
fn a_failed_text_load_shows_the_error_and_retry_recovers(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.fail_text("one", "the log file was removed");
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);
    click(visual, VIEW_TEXT_ID);
    assert!(visual.debug_bounds(TEXT_ERROR_ID).is_some());

    backend.recover_text("one");
    backend.set_text("one", "restored");
    click(visual, TEXT_RETRY_ID);
    pump(visual);

    let library = library(&harness, visual);
    visual.update(|_, cx| {
        assert_eq!(
            library.read(cx).loaded_text_value(cx).as_deref(),
            Some("restored")
        );
    });
    assert!(visual.debug_bounds(TEXT_ERROR_ID).is_none());
}

#[gpui_kit::test]
fn deleting_asks_first_and_removes_the_row(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);
    click(visual, DELETE_ID);
    assert!(visual.debug_bounds(CONFIRM_ID).is_some());

    click(visual, CONFIRM_CANCEL_ID);
    assert!(visual.debug_bounds(CONFIRM_ID).is_none());
    assert!(backend.deleted().is_empty());

    click(visual, DELETE_ID);
    click(visual, CONFIRM_ACCEPT_ID);
    pump(visual);

    assert_eq!(backend.deleted(), vec!["one".to_string()]);
    let library = library(&harness, visual);
    visual.update(|_, cx| {
        let library = library.read(cx);
        assert!(library.entries.is_empty());
        assert_eq!(library.selected, None);
    });
    assert!(visual.debug_bounds(selector(row_id("one"))).is_none());
}

#[gpui_kit::test]
fn a_log_still_being_written_cannot_be_deleted(cx: &mut TestAppContext) {
    let mut recording = entry("one", "gpui-1", 10);
    recording.recording = true;
    let backend = Arc::new(MemoryBackend::with_entries(vec![recording]));
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);
    click(visual, DELETE_ID);

    assert!(visual.debug_bounds(CONFIRM_ID).is_none());
    assert!(visual.debug_bounds(ACTION_ERROR_ID).is_some());
    assert!(backend.deleted().is_empty());
}

#[gpui_kit::test]
fn export_and_reveal_reach_the_backend(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    let (harness, visual) = setup(cx, Arc::clone(&backend));
    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    let library = library(&harness, visual);
    visual.update(|_, cx| {
        library.update(cx, |library, cx| {
            library.export_to("one".to_string(), "/tmp/one.cast".to_string(), cx);
            library.reveal("one".to_string(), cx);
        });
    });
    pump(visual);

    assert_eq!(
        backend.exports(),
        vec![("one".to_string(), "/tmp/one.cast".to_string())]
    );
    assert_eq!(backend.revealed(), vec!["one".to_string()]);
    assert!(visual.debug_bounds(EXPORT_ID).is_some());
    assert!(visual.debug_bounds(REVEAL_ID).is_some());
}

#[gpui_kit::test]
fn a_real_recording_starting_with_resize_opens_in_replay_and_stays_visible_at_zero(
    cx: &mut TestAppContext,
) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    let recording = [
        resize_frame(0.0, 80, 24),
        output_frame(500.0, "hello from tlog"),
    ]
    .concat();
    backend.set_recording("one", &recording);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    assert!(visual.debug_bounds(REPLAY_ID).is_some());
    assert!(visual.debug_bounds(REPLAY_PLAY_ID).is_some());

    // Seeking to t=0 leaves only the Resize frame applied (empty screen),
    // yet the replay view and controls must remain visible.
    click(visual, REPLAY_RESTART_ID);
    assert!(visual.debug_bounds(REPLAY_ID).is_some());
    assert!(visual.debug_bounds(REPLAY_PLAY_ID).is_some());
}

#[gpui_kit::test]
fn a_text_only_session_falls_back_to_plain_text_and_switches_views(cx: &mut TestAppContext) {
    let mut text_only = entry("text-only", "gpui-1", 10);
    text_only.has_raw = false;
    text_only.raw_bytes = 0;
    let both = entry("both", "gpui-1", 20);
    let backend = Arc::new(MemoryBackend::with_entries(vec![text_only, both]));
    backend.set_text("text-only", "plain log only");
    backend.set_text("both", "plain log of both");
    backend.set_recording("both", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("text-only"));
    pump(visual);
    assert!(visual.debug_bounds(TEXT_ID).is_some());
    assert!(visual.debug_bounds(REPLAY_ID).is_none());

    click(visual, &row_id("both"));
    pump(visual);
    assert!(visual.debug_bounds(REPLAY_ID).is_some());

    click(visual, VIEW_TEXT_ID);
    assert!(visual.debug_bounds(TEXT_ID).is_some());
    click(visual, VIEW_REPLAY_ID);
    assert!(visual.debug_bounds(REPLAY_ID).is_some());
}

#[gpui_kit::test]
fn typing_in_the_filter_narrows_the_list_and_shows_no_match(cx: &mut TestAppContext) {
    let mut alpha = entry("alpha", "gpui-1", 10);
    alpha.profile = "Alpha Server".to_string();
    let mut beta = entry("beta", "gpui-2", 20);
    beta.profile = "Beta Server".to_string();
    let backend = Arc::new(MemoryBackend::with_entries(vec![alpha, beta]));
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    assert!(visual.debug_bounds(selector(row_id("alpha"))).is_some());
    assert!(visual.debug_bounds(selector(row_id("beta"))).is_some());

    click(visual, FILTER_ID);
    visual.simulate_input("beta");
    pump(visual);
    assert!(visual.debug_bounds(selector(row_id("alpha"))).is_none());
    assert!(visual.debug_bounds(selector(row_id("beta"))).is_some());

    visual.simulate_input("-missing");
    pump(visual);
    assert!(visual.debug_bounds(selector(row_id("beta"))).is_none());
    assert!(visual.debug_bounds(LIST_NO_MATCH_ID).is_some());
}

#[gpui_kit::test]
fn cancel_delete_is_ignored_while_deleting_and_tab_ids_pick_matching_log(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![
        entry("older", "gpui-1", 10),
        entry("logged-id", "other-tab", 5),
    ]));
    backend.set_tab_log_ids("gpui-1", &["logged-id"]);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, Some("gpui-1"));
    let library = library(&harness, visual);
    visual.update(|_, cx| {
        assert_eq!(library.read(cx).selected.as_deref(), Some("logged-id"));
        assert_eq!(library.read(cx).view_mode, LogViewMode::Replay);
        library.update(cx, |library, cx| {
            library.request_delete("logged-id", cx);
            library.deleting = true;
            library.cancel_delete(cx);
            assert!(library.confirm.is_some());
            library.deleting = false;
            library.cancel_delete(cx);
            assert!(library.confirm.is_none());
        });
    });
}

#[test]
fn a_ready_recording_adopts_the_restored_font_size() {
    let mut replay = ReplayLoads::default();
    let ticket = replay.begin("one".to_string());

    assert!(replay.apply(&ticket, Ok(two_line_recording()), Some(20.0)));
    let player = replay.player().expect("the recording has a player");
    assert_eq!(
        player.font_size(),
        20.0,
        "the size restored from Tauri applies as soon as the player exists"
    );
}

#[gpui_kit::test]
fn a_restored_replay_view_sets_the_font_and_keeps_fit_panel(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_recording("one", &two_line_recording());
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    let library = library(&harness, visual);
    visual.update(|_, cx| {
        library.update(cx, |library, _| {
            library.restore_replay_view_for_test(ReplayViewPreferences {
                font_size: Some(20.0),
                fit_panel: true,
            });
        });
    });

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);

    visual.update(|_, cx| {
        let library = library.read(cx);
        let player = library.replay.player().expect("a player");
        assert_eq!(player.font_size(), 20.0);
        assert!(library.replay_view.fit_panel);
    });

    visual.update(|_, cx| {
        library.update(cx, |library, _| library.replay_set_font_size(24.0));
    });
    visual.update(|_, cx| {
        let library = library.read(cx);
        let player = library.replay.player().expect("a player");
        assert_eq!(player.font_size(), 24.0);
        assert_eq!(library.replay_view.font_size, Some(24.0));
        assert!(
            library.replay_view.fit_panel,
            "changing the font keeps a Tauri-set fitPanel"
        );
    });
}

#[cfg(target_os = "macos")]
const REPLACE_SHORTCUT: &str = "secondary-shift-f";
#[cfg(not(target_os = "macos"))]
const REPLACE_SHORTCUT: &str = "secondary-h";

#[gpui_kit::test]
fn body_search_navigates_matches_and_escape_returns_focus(cx: &mut TestAppContext) {
    let text = "alpha one\nbeta alpha\nalpha end";
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_text("one", text);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, Some("gpui-1"));
    let library = library(&harness, visual);
    click(visual, VIEW_TEXT_ID);
    pump(visual);
    assert!(visual.debug_bounds(TEXT_ID).is_some());
    let pane = text_pane(&library, visual);

    click(visual, TEXT_ID);
    press(visual, "secondary-a");
    press(visual, "left");
    press(visual, "secondary-f");
    pump(visual);
    visual.update(|window, _| {
        assert_eq!(
            window.find(("input", pane.entity_id())).focused(),
            Some(false)
        );
    });

    type_text(visual, "alpha");
    pump(visual);
    visual.update(|_, cx| {
        let state = pane.read(cx);
        assert!(state.search_session().open);
        assert_eq!(state.search_session().query, "alpha");
        assert_eq!(
            state.search_session().matcher.matched_ranges().as_ref(),
            &[0..5, 15..20, 21..26]
        );
        assert_eq!(state.search_session().matcher.current(), Some(0));
    });

    press(visual, "enter");
    visual.update(|_, cx| {
        assert_eq!(pane.read(cx).search_session().matcher.current(), Some(1));
    });
    press(visual, "shift-enter");
    visual.update(|_, cx| {
        assert_eq!(pane.read(cx).search_session().matcher.current(), Some(0));
    });

    press(visual, "escape");
    pump(visual);
    visual.update(|window, cx| {
        let state = pane.read(cx);
        assert!(!state.search_session().open);
        assert_eq!(state.value(), text);
        assert_eq!(
            window.find(("input", pane.entity_id())).focused(),
            Some(true)
        );
        assert!(library.read(cx).open);
    });
}

#[gpui_kit::test]
fn body_selection_copies_unicode_multiline_text(cx: &mut TestAppContext) {
    let text = "第一行中文\nsecond 行\nend";
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_text("one", text);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, Some("gpui-1"));
    let library = library(&harness, visual);
    click(visual, VIEW_TEXT_ID);
    pump(visual);
    let pane = text_pane(&library, visual);

    click(visual, TEXT_ID);
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("sentinel".to_string()));
    });
    press(visual, "secondary-a");
    press(visual, "secondary-c");
    visual.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(text)
        );
        let state = pane.read(cx);
        assert_eq!(state.selected_range(), 0..text.len());
        assert_eq!(state.value(), text);
    });
}

#[gpui_kit::test]
fn readonly_body_rejects_editing_paste_cut_and_replace(cx: &mut TestAppContext) {
    let text = "保留原样\nsecond 中文";
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_text("one", text);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, Some("gpui-1"));
    let library = library(&harness, visual);
    click(visual, VIEW_TEXT_ID);
    pump(visual);
    let pane = text_pane(&library, visual);

    click(visual, TEXT_ID);
    press(visual, "secondary-a");
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("replacement".to_string()));
    });
    for key in [
        "backspace",
        "delete",
        "enter",
        "shift-enter",
        "secondary-v",
        "secondary-x",
        "secondary-z",
        "secondary-shift-z",
    ] {
        press(visual, key);
        visual.update(|_, cx| {
            assert_eq!(pane.read(cx).value(), text, "readonly {key}");
            assert_eq!(
                pane.read(cx).selected_range(),
                0..text.len(),
                "readonly {key}"
            );
        });
    }
    type_text(visual, "ignored 中文");
    visual.update(|_, cx| {
        assert_eq!(pane.read(cx).value(), text);
        assert_eq!(pane.read(cx).selected_range(), 0..text.len());
    });

    press(visual, "secondary-f");
    pump(visual);
    type_text(visual, "保留");
    pump(visual);
    press(visual, REPLACE_SHORTCUT);
    pump(visual);
    visual.update(|_, cx| {
        let state = pane.read(cx);
        assert!(!state.search_session().replace_mode);
        assert_eq!(state.search_session().query, "保留");
        assert_eq!(state.search_session().matcher.len(), 1);
        assert_eq!(state.value(), text);
    });
    press(visual, "escape");
    pump(visual);
    visual.update(|window, cx| {
        assert_eq!(pane.read(cx).value(), text);
        assert_eq!(
            window.find(("input", pane.entity_id())).focused(),
            Some(true)
        );
    });
}

#[gpui_kit::test]
fn escape_closes_delete_confirm_then_search_then_the_library(cx: &mut TestAppContext) {
    let text = "alpha one\nbeta alpha";
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_text("one", text);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, Some("gpui-1"));
    let library = library(&harness, visual);
    click(visual, VIEW_TEXT_ID);
    pump(visual);
    let pane = text_pane(&library, visual);
    click(visual, TEXT_ID);
    press(visual, "secondary-f");
    pump(visual);
    type_text(visual, "alpha");
    pump(visual);

    visual.update(|_, cx| {
        library.update(cx, |library, cx| library.request_delete("one", cx));
    });
    pump(visual);
    assert!(visual.debug_bounds(CONFIRM_ID).is_some());

    press(visual, "escape");
    pump(visual);
    assert!(visual.debug_bounds(CONFIRM_ID).is_none());
    visual.update(|_, cx| {
        assert!(pane.read(cx).search_session().open);
        assert!(library.read(cx).open);
    });

    press(visual, "escape");
    pump(visual);
    visual.update(|window, cx| {
        assert!(!pane.read(cx).search_session().open);
        assert_eq!(
            window.find(("input", pane.entity_id())).focused(),
            Some(true)
        );
        assert!(library.read(cx).open);
    });

    press(visual, "escape");
    pump(visual);
    visual.update(|_, cx| {
        assert!(!library.read(cx).open);
        assert!(library.read(cx).loaded_text_pane().is_none());
    });
}

#[gpui_kit::test]
fn switching_logs_and_views_starts_the_text_pane_fresh(cx: &mut TestAppContext) {
    let text_one = "alpha one\nalpha two";
    let text_two = "beta one\nbeta two";
    let backend = Arc::new(MemoryBackend::with_entries(vec![
        entry("one", "gpui-1", 10),
        entry("two", "gpui-1", 20),
    ]));
    backend.set_text("one", text_one);
    backend.set_text("two", text_two);
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    let library = library(&harness, visual);
    click(visual, &row_id("one"));
    pump(visual);
    click(visual, VIEW_TEXT_ID);
    pump(visual);
    let pane_one = text_pane(&library, visual);
    click(visual, TEXT_ID);
    press(visual, "secondary-a");
    press(visual, "secondary-f");
    pump(visual);
    type_text(visual, "alpha");
    pump(visual);
    visual.update(|_, cx| {
        let state = pane_one.read(cx);
        assert!(state.search_session().open);
        assert_eq!(state.search_session().query, "alpha");
        assert_eq!(state.selected_range(), 0..text_one.len());
    });

    click(visual, &row_id("two"));
    pump(visual);
    let pane_two = text_pane(&library, visual);
    visual.update(|_, cx| {
        let state = pane_two.read(cx);
        assert_eq!(state.value(), text_two);
        assert!(!state.search_session().open);
        assert_eq!(state.search_session().query, "");
        assert_eq!(state.selected_range(), 0..0);
        assert_eq!(state.scroll_offset().y, px(0.0));
    });

    click(visual, TEXT_ID);
    press(visual, "secondary-a");
    press(visual, "secondary-f");
    pump(visual);
    type_text(visual, "beta");
    pump(visual);
    click(visual, VIEW_REPLAY_ID);
    pump(visual);
    assert!(visual.debug_bounds(REPLAY_ID).is_some());
    assert!(visual.debug_bounds(TEXT_ID).is_none());
    visual.update(|_, cx| {
        let state = pane_two.read(cx);
        assert_eq!(state.value(), text_two);
        assert!(!state.search_session().open);
        assert_eq!(state.search_session().query, "");
        assert_eq!(state.selected_range(), 0..0);
        assert_eq!(state.scroll_offset().y, px(0.0));
    });

    click(visual, VIEW_TEXT_ID);
    pump(visual);
    assert!(visual.debug_bounds(TEXT_ID).is_some());
    let pane_two_again = text_pane(&library, visual);
    visual.update(|_, cx| {
        let state = pane_two_again.read(cx);
        assert_eq!(state.value(), text_two);
        assert!(!state.search_session().open);
        assert_eq!(state.search_session().query, "");
        assert_eq!(state.selected_range(), 0..0);
        assert_eq!(state.scroll_offset().y, px(0.0));
    });

    click(visual, TEXT_ID);
    press(visual, "secondary-a");
    press(visual, "secondary-f");
    pump(visual);
    type_text(visual, "beta");
    pump(visual);
    visual.update(|_, cx| {
        let state = pane_two_again.read(cx);
        assert!(state.search_session().open);
        assert_eq!(state.search_session().query, "beta");
        assert_eq!(state.selected_range(), 0..text_two.len());
    });
    visual.update(|window, cx| {
        library.update(cx, |library, cx| library.close(window, cx));
    });
    pump(visual);
    visual.update(|_, cx| {
        assert!(!library.read(cx).open);
        assert!(library.read(cx).loaded_text_pane().is_none());
        assert!(library.read(cx).loaded_text_value(cx).is_none());
    });
}

#[gpui_kit::test]
fn a_text_answer_for_a_log_the_user_left_does_not_land(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![
        entry("one", "gpui-1", 10),
        entry("two", "gpui-1", 20),
    ]));
    backend.set_text("one", "text one");
    backend.set_text("two", "text two");
    backend.hold_texts();
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);
    let library = library(&harness, visual);
    visual.update(|_, cx| assert_eq!(library.read(cx).selected.as_deref(), Some("one")));

    click(visual, &row_id("two"));
    pump(visual);
    visual.update(|_, cx| assert_eq!(library.read(cx).selected.as_deref(), Some("two")));

    backend.release_texts();
    pump(visual);
    visual.update(|_, cx| {
        let read = library.read(cx);
        assert_eq!(read.selected.as_deref(), Some("two"));
        assert_eq!(read.loaded_text_value(cx).as_deref(), Some("text two"));
    });
    click(visual, VIEW_TEXT_ID);
    pump(visual);
    let pane = text_pane(&library, visual);
    visual.update(|_, cx| assert_eq!(pane.read(cx).value(), "text two"));
}

#[gpui_kit::test]
fn closing_while_text_loads_drops_the_answer(cx: &mut TestAppContext) {
    let backend = Arc::new(MemoryBackend::with_entries(vec![entry(
        "one", "gpui-1", 10,
    )]));
    backend.set_text("one", "late answer");
    backend.hold_texts();
    let (harness, visual) = setup(cx, Arc::clone(&backend));

    open(&harness, visual, None);
    click(visual, &row_id("one"));
    pump(visual);
    let library = library(&harness, visual);
    visual.update(|window, cx| {
        library.update(cx, |library, cx| library.close(window, cx));
    });
    pump(visual);

    backend.release_texts();
    pump(visual);
    visual.update(|_, cx| {
        let read = library.read(cx);
        assert!(!read.open);
        assert!(read.loaded_text_pane().is_none());
        assert!(read.loaded_text_value(cx).is_none());
    });
}
