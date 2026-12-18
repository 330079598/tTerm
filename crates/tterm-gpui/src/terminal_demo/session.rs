//! One core-owned GPUI terminal session and its output parser.
//!
//! A view subscribes to this object; it never owns or stops it. The session
//! keeps the model and parser across view destruction, so a reattached view
//! sees every byte parsed while it was gone.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use tokio::sync::watch;
use tterm_core::core::create::PtyIdentity;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::ssh::{SshConnectionProgressPayload, SshEvent};
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::events::{AppEvent, EventSink};
use tterm_core::prompts::SessionKey;
use tterm_core::serial::echo::SentEcho;
use tterm_core::services::AppServices;
use tterm_core::session::sink::SessionSink;
use tterm_core::terminal::io_batcher::OutputFlow;
use tterm_core::terminal::output::TerminalOutput;
use tterm_terminal::grid::{CellSize, GridSize, WindowSize};
use tterm_terminal::palette::TerminalPalette;
use tterm_terminal::snapshot::CursorShape;
use tterm_terminal::terminal::{ClipboardPolicy, Config, Terminal};

use super::clipboard::store::ClipboardWrites;
use super::injection::InputPath;
use super::pipeline::mouse_guard::{ForegroundProbe, MouseGuard};
use super::pipeline::{self, BellNotifier, QueueSender, RefreshSignal, SessionState};
use crate::terminal_demo::binding::serial::SerialDisplayState;

mod export;
mod input;
pub(crate) mod reports;
mod resize;
mod serial;
use reports::Reports;
use resize::ResizeRelay;
use serial::SerialSessionDisplay;

/// What the terminal shows when a program ends by itself.
pub(super) const EXIT_NOTICE: &[u8] = b"\r\n\x1b[33m[Process exited]\x1b[0m\r\n";

/// The only clipboard policy the OSC 52 setting selects: stores, never reads.
pub(crate) fn clipboard_write_policy(enabled: bool) -> ClipboardPolicy {
    if enabled {
        ClipboardPolicy::CopyOnly
    } else {
        ClipboardPolicy::Disabled
    }
}

/// A Tauri-era snapshot replayed into a new model before its transport starts.
pub(crate) struct RestoredHistory {
    /// The serialized escape sequences the old terminal showed.
    pub(crate) content: String,
    /// The localized line that marks where the restored content ends.
    pub(crate) banner: String,
}

/// What one session generation inherits from its tab when it opens.
///
/// The palette stays out of [`Config`] on purpose: the model never stores
/// theme colors, while the parser needs the same palette the view draws with
/// to answer color queries.
pub(super) struct SessionOptions {
    /// The transport and connection details of the new generation.
    pub(super) connection: PtyConnectionOptions,
    /// The grid and cell size the generation starts with.
    pub(super) size: WindowSize,
    /// The model options inherited from the application settings.
    pub(super) config: Config,
    /// The palette the attached view draws with.
    pub(super) palette: TerminalPalette,
    /// A Tauri-era snapshot to replay before the transport starts.
    pub(super) restored: Option<RestoredHistory>,
    /// The display a serial generation shares with its tab.
    pub(super) serial_display: Option<Arc<SerialDisplayState>>,
}

/// A running core session, its model and the parser that feeds the model.
///
/// Clones are not made; the session manager and attachments share it through
/// an `Arc`. Dropping an attachment therefore has no effect on the session.
pub struct Session {
    services: Arc<AppServices>,
    key: SessionKey,
    state: SessionState,
    flow: Arc<OutputFlow>,
    reports: Arc<Reports>,
    queue: Mutex<Option<QueueSender>>,
    parser: Mutex<Option<JoinHandle<()>>>,
    alive: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
    input_open: Arc<AtomicBool>,
    input_path: InputPath,
    resize_relay: ResizeRelay,
    refresh: Arc<RefreshSignal>,
    clipboard: Arc<ClipboardWrites>,
    /// What a serial generation shows itself; empty for every other kind.
    ///
    /// It is written once when the generation is built, so it never changes
    /// under a running session.
    serial: std::sync::OnceLock<Arc<SerialSessionDisplay>>,
}

impl Session {
    /// Opens `connection` through core and starts parsing its output.
    pub(super) fn spawn(
        services: Arc<AppServices>,
        tab_id: String,
        session_nonce: u32,
        options: SessionOptions,
    ) -> Result<Self, String> {
        let SessionOptions {
            mut connection,
            size,
            config,
            palette,
            restored,
            serial_display,
        } = options;
        let WindowSize { grid, cell } = size;
        prepare_connection(&mut connection);
        // A serial generation shares its tab's display, so a control-bar
        // change reaches the running session without reopening the port.
        let serial = std::sync::OnceLock::new();
        if let Some(display) = serial_display {
            let _ = serial.set(Arc::new(SerialSessionDisplay::new(display)));
        }
        // Only a local term session owns a process this client can inspect.
        // SSH, serial and unknown kinds must not run a host process check.
        let local = matches!(
            connection.connection_type.as_deref(),
            None | Some("terminal")
        );
        let is_ssh = connection.connection_type.as_deref() == Some("ssh");
        let key = SessionKey {
            tab_id,
            session_nonce,
        };
        let clipboard = Arc::new(ClipboardWrites::new(matches!(
            config.clipboard,
            ClipboardPolicy::CopyOnly | ClipboardPolicy::CopyAndPaste
        )));
        let terminal = Arc::new(Terminal::new(config, grid, cell));
        replay_restored(&terminal, local, restored);
        let alive = Arc::new(AtomicBool::new(true));
        let visible = Arc::new(AtomicBool::new(false));
        let input_open = Arc::new(AtomicBool::new(true));
        let input_services = Arc::clone(&services);
        let input_key = key.clone();
        let input_path = InputPath::new(
            Arc::clone(&alive),
            Arc::clone(&input_open),
            Arc::new(move |bytes: &[u8]| input_services.write_pty(&input_key, bytes)),
        );
        let flow = Arc::new(OutputFlow::default());
        let refresh = Arc::new(RefreshSignal::new());
        let prompt_refresh = Arc::new(RefreshSignal::new());
        let reports = Arc::new(Reports::new());
        let bell_services = Arc::clone(&services);
        let bell_key = key.clone();
        let bell = BellNotifier::new(move || {
            let _ = bell_services
                .shared
                .events
                .emit(AppEvent::Terminal(TerminalEvent::Bell {
                    tab_id: bell_key.tab_id.clone(),
                    session_nonce: bell_key.session_nonce,
                }));
        });
        let state = SessionState {
            terminal: Arc::clone(&terminal),
            size: Arc::new(Mutex::new(WindowSize { grid, cell })),
            title: Arc::new(Mutex::new(None)),
            palette: Arc::new(Mutex::new(palette)),
            session_nonce,
            alive: Arc::clone(&alive),
            visible: Arc::clone(&visible),
            refresh: Arc::clone(&refresh),
            prompt_refresh: Arc::clone(&prompt_refresh),
            clipboard: Arc::clone(&clipboard),
            reports: Arc::clone(&reports),
            line_feeds: Arc::new(pipeline::line_feed_counter()),
            count_line_feeds: is_ssh,
            bell,
        };
        let write_services = Arc::clone(&services);
        let write_key = key.clone();
        let write = Arc::new(move |bytes: Vec<u8>| {
            let _ = write_services.write_pty(&write_key, &bytes);
        });
        let acknowledge_flow = Arc::clone(&flow);
        let acknowledge = Arc::new(move |bytes: usize| acknowledge_flow.ack(bytes));
        let foreground = local.then(|| ForegroundProbe::Local {
            ptys: services.session.ptys.clone(),
            tab_id: key.tab_id.clone(),
            session_nonce: key.session_nonce,
        });
        let guard = Arc::new(MouseGuard::new(
            state.clone(),
            services.shared.runtime.clone(),
            foreground,
        ));
        let ssh_queries = is_ssh.then(Default::default);
        let pipeline =
            pipeline::start(state.clone(), write, acknowledge, Some(guard), ssh_queries)?;
        let output = TerminalOutput::new(
            output_sender(pipeline.queue.clone(), serial.get().cloned()),
            Arc::clone(&flow),
        );
        // An SSH or serial session is a connection the window draws itself,
        // with the localized closed banner and the reconnect hint, so the raw
        // exit notice must not land under it.
        let sink = session_sink(
            &key,
            &services,
            &output,
            pipeline.queue.clone(),
            Arc::clone(&input_open),
            !matches!(
                connection.connection_type.as_deref(),
                Some("ssh" | "serial")
            ),
        );

        if let Err(error) = services.create_pty_blocking(
            PtyIdentity {
                tab_id: key.tab_id.clone(),
                session_nonce: key.session_nonce,
                rows: grid_rows(grid),
                cols: grid_cols(grid),
            },
            Some(connection),
            output,
            sink,
        ) {
            alive.store(false, Ordering::Release);
            flow.close();
            drop(pipeline.queue);
            let _ = pipeline.parser.join();
            return Err(error);
        }

        let resize_relay = ResizeRelay::for_session(
            Arc::clone(&services),
            key.clone(),
            Arc::clone(&alive),
            grid_rows(grid),
            grid_cols(grid),
        );

        Ok(Self {
            services,
            key,
            state,
            flow,
            reports,
            queue: Mutex::new(Some(pipeline.queue)),
            parser: Mutex::new(Some(pipeline.parser)),
            alive,
            visible,
            input_open,
            input_path,
            resize_relay,
            refresh,
            clipboard,
            serial,
        })
    }

    /// Gives a test's session the display a serial generation is built with,
    /// for a tab that was opened as a local shell and marked serial after.
    #[cfg(test)]
    pub(crate) fn attach_test_serial_display(&self, display: Arc<SerialDisplayState>) {
        let _ = self
            .serial
            .set(Arc::new(SerialSessionDisplay::new(display)));
    }

    /// The generation this session belongs to.
    pub fn key(&self) -> &SessionKey {
        &self.key
    }

    /// The generation number this session was created with.
    pub fn session_nonce(&self) -> u32 {
        self.key.session_nonce
    }

    /// The model every attached view draws.
    pub fn model(&self) -> Arc<Terminal> {
        Arc::clone(&self.state.terminal)
    }

    /// The latest title a program set, if the window has not shown it yet.
    pub fn title(&self) -> Arc<Mutex<Option<String>>> {
        Arc::clone(&self.state.title)
    }

    /// Replaces the palette color queries are answered with.
    ///
    /// The attached view must be given the same palette so its pixels and the
    /// replies agree. The model, parser and transport keep running.
    pub fn set_palette(&self, palette: TerminalPalette) {
        self.state.set_palette(palette);
    }

    /// The palette color queries are answered with.
    pub fn palette(&self) -> TerminalPalette {
        self.state.palette()
    }

    /// The watch channel that wakes every attached view for new output.
    pub fn subscribe(&self) -> RefreshWatch {
        RefreshWatch {
            receiver: self.refresh.subscribe(),
            refresh: Arc::clone(&self.refresh),
        }
    }

    /// Wakes the password-prompt check for SSH output, even without a line feed.
    ///
    /// A tab in the background still waits at its prompt, and its card has to
    /// say so before the user looks at it.
    pub(crate) fn subscribe_prompts(&self) -> RefreshWatch {
        RefreshWatch {
            receiver: self.state.prompt_refresh.subscribe(),
            refresh: Arc::clone(&self.state.prompt_refresh),
        }
    }

    /// Whether a view currently shows this session.
    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Acquire)
    }

    /// The number of line feeds the parser has applied to this generation.
    ///
    /// Only an SSH generation counts them; a password prompt is keyed by the
    /// count so a repeated check of the same line changes nothing.
    pub fn line_feeds(&self) -> u64 {
        self.state.line_feeds.load(Ordering::Relaxed)
    }

    /// Whether this generation counts applied line feeds (true for SSH sessions).
    pub(crate) fn counts_line_feeds(&self) -> bool {
        self.state.count_line_feeds
    }

    /// Whether this generation can still receive input and clipboard work.
    pub fn is_live(&self) -> bool {
        self.alive.load(Ordering::Acquire) && self.input_open.load(Ordering::Acquire)
    }

    /// The bounded OSC 52 write slot for this generation.
    pub(crate) fn clipboard_writes(&self) -> Arc<ClipboardWrites> {
        Arc::clone(&self.clipboard)
    }

    /// The prompt, directory and agent reports parsed from this generation.
    pub(crate) fn reports(&self) -> Arc<Reports> {
        Arc::clone(&self.reports)
    }

    /// Shows or hides the session.
    ///
    /// Hiding only stops frame wake-ups; the parser keeps consuming and
    /// acknowledging output so the scrollback stays current and the reader is
    /// never blocked by a hidden tab. Showing requests one frame so the view
    /// catches up with everything parsed while it was hidden.
    pub fn set_visible(&self, visible: bool) {
        if self.visible.swap(visible, Ordering::AcqRel) == visible {
            return;
        }
        if visible {
            self.wake();
        }
    }

    /// Changes the scrollback capacity of this session's model.
    ///
    /// The session keeps its generation and parser. A visible view is woken
    /// because shrinking the capacity can evict history and clamp the viewport
    /// without another PTY batch arriving to request the frame.
    pub fn set_scrollback(&self, lines: usize) {
        let model = self.model();
        if model.scrollback() == lines {
            return;
        }
        model.set_scrollback(lines);
        self.wake();
    }

    /// Changes the shape a reset cursor returns to in this session's model.
    pub fn set_default_cursor_shape(&self, shape: CursorShape) {
        let model = self.model();
        model.set_default_cursor_shape(shape);
        self.wake();
    }

    /// Turns shell-integration command marks on or off for this generation.
    ///
    /// Disabling drops the positions already collected, so the overview ruler
    /// stops drawing them; the parser, PTY and model identity stay the same.
    /// A visible view is woken because no new output has to arrive for its
    /// scrollbar to change.
    pub fn set_command_marks_enabled(&self, enabled: bool) {
        self.model().set_command_marks_enabled(enabled);
        self.wake();
    }

    /// Applies a committed OSC 52 write setting to this generation.
    ///
    /// The model's bounded scanner starts or stops recognizing stores, and the
    /// UI slot starts or stops applying them. Disabling revokes a store that
    /// has not reached the clipboard yet; the parser and the model identity
    /// stay the same, and a query never becomes a clipboard read.
    pub fn set_clipboard_write_enabled(&self, enabled: bool) {
        self.model().set_clipboard_write_enabled(enabled);
        self.clipboard.set_enabled(enabled);
    }

    /// Requests one frame when the session is both visible and live.
    fn wake(&self) {
        if self.visible.load(Ordering::Acquire) && self.alive.load(Ordering::Acquire) {
            self.refresh.notify();
        }
    }

    /// Records the latest model size and queues a non-blocking PTY resize when
    /// the character grid dimensions actually changed.
    pub fn resizer(&self) -> impl Fn(GridSize, CellSize) + 'static {
        let relay = self.resize_relay.clone();
        let size = Arc::clone(&self.state.size);
        move |grid, cell| {
            if let Ok(mut current) = size.lock() {
                *current = WindowSize { grid, cell };
            }
            relay.request(grid_rows(grid), grid_cols(grid));
        }
    }

    /// Applies output only when it belongs to this live generation.
    ///
    /// The parser uses the same check internally. Callers that deliver
    /// already-routed output, such as a late cold-path event, get the same
    /// nonce gate here.
    pub fn accept_output(&self, session_nonce: u32, bytes: &[u8]) -> bool {
        self.state.apply(session_nonce, bytes)
    }

    /// Applies device output, stamping a serial generation's lines first.
    ///
    /// The window's own lines (banners, send-bar echo, local echo) go through
    /// [`Session::accept_output`] instead: they already sit where the display
    /// put them, so they must not be stamped a second time.
    pub fn accept_device_output(&self, session_nonce: u32, bytes: &[u8]) -> bool {
        let Some(serial) = self.serial.get() else {
            return self.state.apply(session_nonce, bytes);
        };
        if !serial.timestamps() {
            return self.state.apply(session_nonce, bytes);
        }
        self.state.apply(session_nonce, &serial.stamp_output(bytes))
    }

    /// Starts the next serial output at a new line, after a line the window
    /// wrote itself.
    pub(crate) fn start_timestamp_line(&self) {
        if let Some(serial) = self.serial.get() {
            serial.start_timestamp_line();
        }
    }

    /// Shows what the send bar sent in a serial generation's display.
    ///
    /// Returns whether the line reached a live generation.
    pub(crate) fn echo_serial_send(&self, sent: SentEcho<'_>) -> bool {
        let Some(serial) = self.serial.get() else {
            return false;
        };
        let cursor_col = self.model().snapshot().cursor().point.column;
        let line = serial.format_send_echo(sent, cursor_col, &chrono::Local::now());
        let applied = self.accept_output(self.key.session_nonce, line.as_bytes());
        if applied {
            self.start_timestamp_line();
        }
        applied
    }

    /// Stops the core session and the parser. Safe to call more than once.
    pub fn close(&self) {
        self.alive.store(false, Ordering::Release);
        self.visible.store(false, Ordering::Release);
        self.input_open.store(false, Ordering::Release);
        let _ = self.services.kill_pty(&self.key);
        self.flow.close();
        if let Ok(mut queue) = self.queue.lock() {
            queue.take();
        }
        if let Ok(mut parser) = self.parser.lock()
            && let Some(parser) = parser.take()
        {
            std::thread::spawn(move || {
                let _ = parser.join();
            });
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

/// A view's subscription to the session's coalesced frame wake-ups.
pub struct RefreshWatch {
    receiver: watch::Receiver<u64>,
    refresh: Arc<RefreshSignal>,
}

impl RefreshWatch {
    /// Waits for the next refresh, returning false once the session is gone.
    pub async fn changed(&mut self) -> bool {
        self.receiver.changed().await.is_ok()
    }

    /// Marks the current refresh as handled, so the next parsed batch can
    /// request another frame.
    pub fn acknowledge(&self) {
        self.refresh.acknowledge();
    }
}

/// The sender a transport writes its output through.
type OutputSender = Arc<dyn Fn(Vec<u8>) -> Result<(), String> + Send + Sync>;

/// The sender the transport writes into, stamping serial lines when asked.
///
/// The serial display owns the timestamper, so the hot path only pays for a
/// copy when timestamps are on; every other session sends the bytes through.
fn output_sender(queue: QueueSender, serial: Option<Arc<SerialSessionDisplay>>) -> OutputSender {
    Arc::new(move |bytes| {
        let bytes = match &serial {
            Some(serial) if serial.timestamps() => serial.stamp_output(&bytes),
            _ => bytes,
        };
        queue.send(bytes)
    })
}

/// The sink that reports one generation's output, exit and connection phases.
fn session_sink(
    key: &SessionKey,
    services: &AppServices,
    output: &TerminalOutput,
    queue: QueueSender,
    input_open: Arc<AtomicBool>,
    announces_exit: bool,
) -> Arc<dyn SessionSink> {
    Arc::new(GpuiSessionSink {
        tab_id: key.tab_id.clone(),
        events: Arc::clone(&services.shared.events),
        output: output.clone(),
        queue,
        input_open,
        announces_exit,
    })
}

/// Replays a Tauri-era snapshot before the parser or transport exists, so the
/// old content can never land below output from the new session.
fn replay_restored(terminal: &Terminal, local: bool, restored: Option<RestoredHistory>) {
    let Some(restored) = restored else {
        return;
    };
    if cfg!(windows) && local {
        terminal.restore_before_redraw(&restored.content, &restored.banner);
    } else {
        terminal.restore_legacy_history(&restored.content, &restored.banner);
    }
}

/// Supplies the default only when an SSH connection names no method.
///
/// A password profile keeps `password` even without a saved password: core
/// asks once after the host key is verified, then sends the standard password
/// method. Interactive, key, agent and auto profiles stay as configured.
fn prepare_connection(connection: &mut PtyConnectionOptions) {
    if connection.connection_type.as_deref() == Some("ssh") && connection.auth_method.is_none() {
        connection.auth_method = Some("auto".to_string());
    }
}

struct GpuiSessionSink {
    tab_id: String,
    events: Arc<dyn EventSink>,
    output: TerminalOutput,
    queue: QueueSender,
    input_open: Arc<AtomicBool>,
    /// Whether the session writes the generic exit notice when it ends. An
    /// SSH session's exit is drawn by the window instead.
    announces_exit: bool,
}

impl EventSink for GpuiSessionSink {
    fn emit(&self, event: AppEvent) -> Result<(), String> {
        self.events.emit(event)
    }
}

impl SessionSink for GpuiSessionSink {
    fn send_bytes(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.output.send(bytes)
    }

    fn state_changed(&self, payload: SshConnectionProgressPayload) -> Result<(), String> {
        self.emit(AppEvent::Ssh(SshEvent::ConnectionProgress {
            tab_id: self.tab_id.clone(),
            payload,
        }))
    }

    fn exited(&self, reason: Option<String>) -> Result<(), String> {
        if self.input_open.swap(false, Ordering::AcqRel) && self.announces_exit {
            let _ = self.queue.send_synthetic(EXIT_NOTICE.to_vec());
        }
        self.emit(AppEvent::Terminal(TerminalEvent::Exit {
            tab_id: self.tab_id.clone(),
            reason,
        }))
    }

    fn ack_output(&self, bytes: usize) {
        self.output.flow().ack(bytes);
    }

    fn close_output(&self) {
        self.output.flow().close();
    }

    fn note_input(&self) {
        self.output.note_input();
    }

    fn answers_input(&self) -> bool {
        self.output.answers_input()
    }

    fn owns_ssh_queries(&self) -> bool {
        true
    }
}

fn grid_rows(grid: GridSize) -> u16 {
    u16::try_from(grid.screen_lines).unwrap_or(u16::MAX)
}

fn grid_cols(grid: GridSize) -> u16 {
    u16::try_from(grid.columns).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use tterm_core::core::session::types::PtyConnectionOptions;
    use tterm_core::events::{AppEvent, EventSink};
    use tterm_core::session::sink::SessionSink;
    use tterm_core::terminal::io_batcher::OutputFlow;
    use tterm_core::terminal::output::TerminalOutput;
    use tterm_terminal::grid::{CellSize, GridSize, WindowSize};
    use tterm_terminal::terminal::{Config, Terminal};

    use super::pipeline::{self, RefreshSignal, SessionState};
    use super::{GpuiSessionSink, prepare_connection};

    const GRID: GridSize = GridSize {
        columns: 80,
        screen_lines: 24,
    };
    const CELL: CellSize = CellSize {
        width: 8,
        height: 16,
    };

    struct NoopEvents;

    impl EventSink for NoopEvents {
        fn emit(&self, _event: AppEvent) -> Result<(), String> {
            Ok(())
        }
    }

    fn ssh_options(auth_method: Option<&str>) -> PtyConnectionOptions {
        PtyConnectionOptions {
            connection_type: Some("ssh".to_string()),
            auth_method: auth_method.map(str::to_string),
            profile_name: Some("Production".to_string()),
            ..PtyConnectionOptions::default()
        }
    }

    #[test]
    fn a_password_profile_without_a_saved_password_keeps_password_auth() {
        let mut options = ssh_options(Some("password"));
        prepare_connection(&mut options);
        assert_eq!(options.auth_method.as_deref(), Some("password"));
    }

    #[test]
    fn explicit_ssh_auth_methods_are_preserved() {
        for method in ["interactive", "key", "agent", "auto"] {
            let mut options = ssh_options(Some(method));
            prepare_connection(&mut options);
            assert_eq!(options.auth_method.as_deref(), Some(method));
        }
    }

    #[test]
    fn an_unset_ssh_auth_method_defaults_to_auto() {
        let mut options = ssh_options(None);
        prepare_connection(&mut options);
        assert_eq!(options.auth_method.as_deref(), Some("auto"));
    }

    #[test]
    fn the_exit_notice_does_not_consume_pty_flow_control_credit() {
        let model = Arc::new(Terminal::new(Config::default(), GRID, CELL));
        let state = SessionState {
            terminal: Arc::clone(&model),
            size: Arc::new(Mutex::new(WindowSize {
                grid: GRID,
                cell: CELL,
            })),
            title: Arc::new(Mutex::new(None)),
            palette: Arc::new(Mutex::new(
                tterm_terminal::palette::TerminalPalette::default(),
            )),
            clipboard: Arc::new(
                crate::terminal_demo::clipboard::store::ClipboardWrites::disabled(),
            ),
            session_nonce: 1,
            alive: Arc::new(AtomicBool::new(true)),
            visible: Arc::new(AtomicBool::new(false)),
            refresh: Arc::new(RefreshSignal::new()),
            reports: Arc::new(super::reports::Reports::new()),
            prompt_refresh: Arc::new(super::pipeline::RefreshSignal::new()),
            line_feeds: Arc::new(super::pipeline::line_feed_counter()),
            count_line_feeds: false,
            bell: super::pipeline::BellNotifier::disabled(),
        };
        let acknowledged = Arc::new(AtomicUsize::new(0));
        let acknowledge = Arc::clone(&acknowledged);
        let pipeline = pipeline::start(
            state,
            Arc::new(|_| {}),
            Arc::new(move |bytes| {
                acknowledge.fetch_add(bytes, Ordering::Relaxed);
            }),
            None,
            None,
        )
        .expect("start parser");
        let output = TerminalOutput::new(Arc::new(|_| Ok(())), Arc::new(OutputFlow::default()));
        let sink = GpuiSessionSink {
            tab_id: "p2-02-exit".to_string(),
            events: Arc::new(NoopEvents),
            output,
            queue: pipeline.queue.clone(),
            input_open: Arc::new(AtomicBool::new(true)),
            announces_exit: true,
        };

        sink.exited(None).expect("emit exit");
        drop(sink);
        drop(pipeline.queue);
        pipeline.parser.join().expect("parser exits");

        assert_eq!(
            acknowledged.load(Ordering::Acquire),
            0,
            "the synthetic exit notice has no PTY reservation to acknowledge"
        );
        let screen: String = model
            .snapshot()
            .rows()
            .iter()
            .flat_map(|row| row.cells())
            .map(|cell| cell.ch)
            .collect();
        assert!(screen.contains("[Process exited]"));
    }
}
