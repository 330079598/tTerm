//! Ties a terminal view to a core-owned session without owning the session.
//!
//! The manager lives as long as the application, the binding lives as long as
//! its tab, and an attachment lives only while a view is on screen. Dropping
//! a view drops its attachment; the binding and the core session stay, and a
//! replacement view subscribes to the same model and parser.

mod input;
pub mod jump_route;
pub mod scoped;
mod scrollback;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::watch;
use tterm_core::connections::quick_connect::QuickConnection;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::prompts::SessionKey;
use tterm_core::services::AppServices;
use tterm_core::workspace::tab_attention::{TabAttentionLevel, TabAttentionStore};
use tterm_terminal::grid::{CellSize, GridSize, WindowSize};
use tterm_terminal::palette::TerminalPalette;
use tterm_terminal::snapshot::CursorShape;
use tterm_terminal::terminal::{Config, Terminal};

use self::jump_route::JumpHostRouteInfo;
use self::scoped::{ConnectionState, SessionScopedState};
use super::session::{RefreshWatch, RestoredHistory, Session, SessionOptions};

/// The application-owned sessions, one binding per tab.
pub struct SessionManager {
    services: Arc<AppServices>,
    attention: Rc<RefCell<TabAttentionStore>>,
    terminal_config: RefCell<Config>,
    next_nonce: AtomicU32,
    tabs: Mutex<HashMap<String, Rc<TabBinding>>>,
}

impl SessionManager {
    /// Creates a manager whose tabs share the application's services and
    /// attention store.
    pub fn new(services: Arc<AppServices>, attention: Rc<RefCell<TabAttentionStore>>) -> Self {
        Self {
            services,
            attention,
            terminal_config: RefCell::new(Config::default()),
            next_nonce: AtomicU32::new(1),
            tabs: Mutex::new(HashMap::new()),
        }
    }

    /// The attention store every tab shares, for the announcement
    /// controller.
    pub fn attention(&self) -> Rc<RefCell<TabAttentionStore>> {
        Rc::clone(&self.attention)
    }

    /// Sets the model options inherited by each new session.
    pub fn with_terminal_config(mut self, config: Config) -> Self {
        *self.terminal_config.get_mut() = config;
        self
    }

    /// Changes the scrollback capacity of every managed session.
    ///
    /// `lines` is the already resolved buffer size, as
    /// [`tterm_core::config::scrollback::resolve_scrollback_lines`] returns it; a
    /// configuration sentinel is not accepted here. Sessions opened later
    /// inherit the same capacity. Existing sessions keep their generation,
    /// parser and model identity; only the history capacity changes, and an
    /// attached visible view is woken so it repaints evicted rows and a
    /// clamped viewport immediately.
    pub fn set_scrollback(&self, lines: usize) {
        self.terminal_config.borrow_mut().scrollback = lines;
        for binding in self.tabs().values() {
            binding.set_scrollback(lines);
        }
    }

    /// Changes the default cursor shape of every managed session.
    ///
    /// Sessions opened later inherit the same shape. An application's live
    /// DECSCUSR override is kept, because the model, not the view, applies
    /// the default; the next reset returns to this shape.
    pub fn set_default_cursor_shape(&self, shape: CursorShape) {
        self.terminal_config.borrow_mut().cursor_shape = shape;
        for binding in self.tabs().values() {
            binding.set_default_cursor_shape(shape);
        }
    }

    /// Updates the default for future sessions and the policy for live sessions.
    pub fn set_clipboard_write_enabled(&self, enabled: bool) {
        self.terminal_config.borrow_mut().clipboard =
            super::session::clipboard_write_policy(enabled);
        for binding in self.tabs().values() {
            if let Some(session) = binding.session() {
                session.set_clipboard_write_enabled(enabled);
            }
        }
    }

    /// Turns shell-integration command marks on or off for every session and
    /// for sessions opened later.
    pub fn set_command_marks_enabled(&self, enabled: bool) {
        self.terminal_config.borrow_mut().command_marks = enabled;
        for binding in self.tabs().values() {
            if let Some(session) = binding.session() {
                session.set_command_marks_enabled(enabled);
            }
        }
    }

    /// Opens a new generation for `tab_id`, replacing its old session.
    ///
    /// The returned binding exists even when opening fails, so the tab can
    /// keep its reset start-failure state and try again. An existing view is
    /// not attached to the new generation automatically; it attaches through
    /// [`TabBinding::attach`].
    ///
    /// This path has no tab palette, so it opens with the native default one.
    /// That is the palette a default view config draws with, which keeps a
    /// color-query reply equal to the pixels of such a view.
    pub fn open(
        &self,
        tab_id: impl Into<String>,
        connection: PtyConnectionOptions,
        grid: GridSize,
        cell: CellSize,
    ) -> Rc<TabBinding> {
        self.open_with_history(
            tab_id,
            connection,
            grid,
            cell,
            TerminalPalette::default(),
            None,
        )
    }

    /// Opens a new generation and shows a restored snapshot before its
    /// transport can write anything.
    ///
    /// `palette` must be the palette the tab's view draws with, so the parser
    /// answers OSC 4, 10, 11 and 12 with the colors on screen.
    pub(crate) fn open_with_history(
        &self,
        tab_id: impl Into<String>,
        connection: PtyConnectionOptions,
        grid: GridSize,
        cell: CellSize,
        palette: TerminalPalette,
        restored: Option<RestoredHistory>,
    ) -> Rc<TabBinding> {
        let tab_id = tab_id.into();
        let binding = self.tab_or_create(tab_id.clone());
        // SFTP reuses this connection while the tab is open, so the drawer
        // never asks for the password again. It stays in memory with the
        // binding and is never written to the workspace.
        binding.set_sftp_connection(&connection);
        let session_nonce = self.next_nonce.fetch_add(1, Ordering::Relaxed);
        binding.begin_session(session_nonce);
        if let Some(previous) = binding.take_session() {
            previous.close();
        }
        let config = self.terminal_config.borrow().clone();
        match Session::spawn(
            Arc::clone(&self.services),
            tab_id,
            session_nonce,
            SessionOptions {
                connection,
                size: WindowSize { grid, cell },
                config,
                palette,
                restored,
            },
        ) {
            Ok(session) => binding.set_session(Arc::new(session)),
            Err(error) => {
                binding.set_start_error(session_nonce, Some(error));
            }
        }
        binding
    }

    /// The binding for a tab, when it has been opened.
    pub fn tab(&self, tab_id: &str) -> Option<Rc<TabBinding>> {
        self.tabs().get(tab_id).map(Rc::clone)
    }

    /// The services every session in this manager shares.
    pub fn services(&self) -> Arc<AppServices> {
        Arc::clone(&self.services)
    }

    /// Closes a tab and releases every backend state item scoped to it.
    pub fn close_tab(&self, tab_id: &str) -> Result<(), String> {
        let binding = self.tabs().remove(tab_id);
        let ssh = binding.as_ref().is_some_and(|binding| binding.is_ssh());
        if let Some(binding) = binding {
            binding.close_session();
        }
        {
            let mut attention = self.attention.borrow_mut();
            attention.clear_tab_attention(tab_id);
            attention.set_tab_password_prompt(tab_id, false);
        }
        self.release_sftp_pool(tab_id, ssh);
        self.services.close_tab(tab_id)
    }

    /// Closes every tab, as application shutdown does.
    pub fn close_all(&self) {
        let tabs: Vec<(String, Rc<TabBinding>)> = self.tabs().drain().collect();
        for (tab_id, binding) in tabs {
            let ssh = binding.is_ssh();
            binding.close_session();
            {
                let mut attention = self.attention.borrow_mut();
                attention.clear_tab_attention(&tab_id);
                attention.set_tab_password_prompt(&tab_id, false);
            }
            self.release_sftp_pool(&tab_id, ssh);
            let _ = self.services.close_tab(&tab_id);
        }
    }

    /// Closes the pooled SFTP connections of a closed SSH tab, so its channels
    /// and the side connection under them never outlive the tab, and asks the
    /// backend to drop the monitor session the tab may have pooled.
    fn release_sftp_pool(&self, tab_id: &str, ssh: bool) {
        if !ssh {
            return;
        }
        let services = Arc::clone(&self.services);
        let tab_id = tab_id.to_owned();
        self.services.shared.runtime.spawn(async move {
            crate::sftp_drawer::loader::release_tab_sftp(Arc::clone(&services), tab_id.clone())
                .await;
            // The monitor view already released the nonce it knew; the backend
            // also drops anything left for the tab under another generation.
            if let Err(error) = services
                .release_server_monitor_session(
                    tterm_core::monitor::ReleaseServerMonitorSessionInput {
                        tab_id,
                        session_nonce: None,
                    },
                )
                .await
            {
                eprintln!(
                    "tterm-gpui: failed to release a closed tab's server monitor session: {error}"
                );
            }
        });
    }

    fn tab_or_create(&self, tab_id: String) -> Rc<TabBinding> {
        let mut tabs = self.tabs();
        if let Some(binding) = tabs.get(&tab_id) {
            return Rc::clone(binding);
        }
        let binding = Rc::new(TabBinding::new(tab_id.clone(), Rc::clone(&self.attention)));
        tabs.insert(tab_id, Rc::clone(&binding));
        binding
    }

    fn tabs(&self) -> std::sync::MutexGuard<'_, HashMap<String, Rc<TabBinding>>> {
        self.tabs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        self.close_all();
    }
}

/// One tab's current session generation and its session-scoped state.
pub struct TabBinding {
    tab_id: String,
    session: Mutex<Option<Arc<Session>>>,
    scoped: Mutex<SessionScopedState>,
    scoped_changes: watch::Sender<u64>,
    attention: Rc<RefCell<TabAttentionStore>>,
    active: AtomicBool,
    saved_profile_id: Mutex<Option<String>>,
    quick_connect_target: Mutex<Option<QuickConnection>>,
    jump_host_route: Mutex<Option<JumpHostRouteInfo>>,
    /// The live SSH connection SFTP operations reuse; `None` for local tabs.
    sftp_connection: Mutex<Option<PtyConnectionOptions>>,
}

impl TabBinding {
    fn new(tab_id: String, attention: Rc<RefCell<TabAttentionStore>>) -> Self {
        let (scoped_changes, _) = watch::channel(0);
        Self {
            tab_id,
            session: Mutex::new(None),
            scoped: Mutex::new(SessionScopedState::new(0)),
            scoped_changes,
            attention,
            active: AtomicBool::new(false),
            saved_profile_id: Mutex::new(None),
            quick_connect_target: Mutex::new(None),
            jump_host_route: Mutex::new(None),
            sftp_connection: Mutex::new(None),
        }
    }

    /// Records whether this tab can open an SFTP drawer, keeping the options
    /// that connect it.
    ///
    /// Only SSH sessions get one: a local session opened into a reused tab
    /// clears the previous connection, so its passwords cannot be used again
    /// by a drawer.
    fn set_sftp_connection(&self, connection: &PtyConnectionOptions) {
        let ssh = connection.connection_type.as_deref() == Some("ssh");
        *self
            .sftp_connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = ssh.then(|| connection.clone());
    }

    /// The connection an SFTP drawer of this tab reuses, when the tab is an
    /// SSH session.
    pub fn sftp_connection(&self) -> Option<PtyConnectionOptions> {
        self.sftp_connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Records an SSH connection on a tab that was opened locally, so SFTP
    /// window tests never reach a server.
    #[cfg(test)]
    pub(crate) fn set_test_sftp_connection(&self, connection: &PtyConnectionOptions) {
        self.set_sftp_connection(connection);
    }

    /// Whether this tab runs an SSH session and can show a file drawer.
    pub fn is_ssh(&self) -> bool {
        self.sftp_connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// The saved SSH profile this session was opened from, when there is one.
    /// This is the profile's stable id, never the generated tab id.
    pub fn saved_profile_id(&self) -> Option<String> {
        self.saved_profile_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Sets the saved SSH profile a successful session should credit.
    ///
    /// A tab that becomes a saved profile no longer records the temporary
    /// target it was opened for, matching the WebView clearing `quickConnect`.
    pub(crate) fn set_saved_profile_id(&self, profile_id: Option<String>) {
        let credited = profile_id.is_some();
        *self
            .saved_profile_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = profile_id;
        if credited {
            self.clear_quick_connect_target();
        }
    }

    /// Sets the temporary target this tab records on its first ready
    /// transition. Only an explicit quick launch sets one; a restored tab
    /// never does.
    pub(crate) fn set_quick_connect_target(&self, target: Option<QuickConnection>) {
        *self
            .quick_connect_target
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = target;
    }

    /// Claims the target this tab may record. Taking it makes the claim
    /// one-shot, so a repeated ready or an automatic reconnect records
    /// nothing.
    pub(crate) fn take_quick_connect_target(&self) -> Option<QuickConnection> {
        self.quick_connect_target
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Drops the pending target because the attempt that set it can no longer
    /// deliver its first ready, so a late ready must not record it.
    pub(crate) fn clear_quick_connect_target(&self) {
        self.set_quick_connect_target(None);
    }

    /// Sets or clears the jump-host route this session was opened through.
    ///
    /// A launch without jump hosts stores none, so a reused tab cannot keep
    /// showing an earlier route's notice.
    pub(crate) fn set_jump_host_route(&self, route: Option<JumpHostRouteInfo>) {
        *self
            .jump_host_route
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = route;
    }

    /// The jump-host route this session was opened through, when it had one.
    pub(crate) fn jump_host_route(&self) -> Option<JumpHostRouteInfo> {
        self.jump_host_route
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The tab these values belong to.
    pub fn tab_id(&self) -> &str {
        &self.tab_id
    }

    /// The directory the remote shell last reported, when it reports one.
    ///
    /// The parser records it on the session, so a reader gets the newest
    /// directory without taking the reports the agent-resume controller reads.
    pub fn remote_cwd(&self) -> Option<String> {
        self.session()
            .and_then(|session| session.reports().latest_cwd())
    }

    /// Whether the shell waits at a prompt for input.
    ///
    /// A line typed into a program such as an editor or a pager would be read
    /// by that program, so a caller that composes one asks this first.
    pub fn is_at_prompt(&self) -> bool {
        self.session()
            .is_some_and(|session| session.reports().at_prompt())
    }

    /// The current session, if opening it succeeded.
    pub fn session(&self) -> Option<Arc<Session>> {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(Arc::clone)
    }

    /// Applies a palette change to this tab's current generation.
    ///
    /// A generation opened later receives the palette the window resolves at
    /// that point; this keeps the current parser's color replies in step with
    /// a live repaint.
    pub fn set_palette(&self, palette: TerminalPalette) {
        if let Some(session) = self.session() {
            session.set_palette(palette);
        }
    }

    /// Subscribes a view to the current session.
    pub fn attach(&self) -> Option<SessionAttachment> {
        self.session().map(|session| SessionAttachment { session })
    }

    /// Whether the tab is in sight.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Raises this tab's mark to at least `level`.
    ///
    /// Returns whether the stored level changed.
    pub fn mark_attention(&self, level: TabAttentionLevel) -> bool {
        self.attention
            .borrow_mut()
            .mark_tab_attention(&self.tab_id, level)
    }

    /// The mark on this tab, if any.
    pub fn attention(&self) -> Option<TabAttentionLevel> {
        self.attention.borrow().get_tab_attention(&self.tab_id)
    }

    /// Records whether this tab waits at a password prompt.
    ///
    /// The strip shows a key on the card, and the workspace asks the store
    /// rather than each tab, so the flag lives with the marks.
    pub fn set_password_prompt(&self, waiting: bool) -> bool {
        self.attention
            .borrow_mut()
            .set_tab_password_prompt(&self.tab_id, waiting)
    }

    /// Whether this tab waits at a password prompt.
    pub fn password_prompt(&self) -> bool {
        self.attention
            .borrow()
            .tab_password_prompt(std::slice::from_ref(&self.tab_id))
    }

    /// Enters the tab's view: clears what the tab wanted attention for.
    ///
    /// Returns whether this was the transition from hidden to in sight.
    pub fn enter(&self) -> bool {
        if self.active.swap(true, Ordering::AcqRel) {
            return false;
        }
        if let Some(session) = self.session() {
            session.set_visible(true);
        }
        self.attention
            .borrow_mut()
            .clear_tab_attention(&self.tab_id);
        true
    }

    /// Leaves the tab's view so it stops view-specific activity.
    pub fn leave(&self) {
        self.active.store(false, Ordering::Release);
        if let Some(session) = self.session() {
            session.set_visible(false);
        }
    }

    /// The session-scoped state of the current generation.
    pub fn scoped_state(&self) -> SessionScopedState {
        self.scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Subscribes to changes in this tab's session-scoped state.
    ///
    /// The receiver wakes on connection progress, prompts, failures and a new
    /// session generation, so a tab controller does not need to poll.
    pub fn subscribe_scoped(&self) -> watch::Receiver<u64> {
        self.scoped_changes.subscribe()
    }

    /// Sets or clears the host-key question for `session_nonce`.
    pub fn set_host_key_prompt(
        &self,
        session_nonce: u32,
        prompt: Option<tterm_core::events::ssh::SshHostKeyPromptPayload>,
    ) -> bool {
        let changed = self
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_host_key_prompt(session_nonce, prompt);
        if changed {
            self.notify_scoped();
        }
        changed
    }

    /// Sets the connection status for `session_nonce`.
    ///
    /// Returns whether the status actually changed.
    pub fn set_connection_state(&self, session_nonce: u32, state: ConnectionState) -> bool {
        let changed = self
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_connection_state(session_nonce, state);
        if changed {
            self.notify_scoped();
        }
        changed
    }

    /// Sets or clears the SSH progress message for `session_nonce`.
    pub fn set_connection_progress(
        &self,
        session_nonce: u32,
        progress: Option<tterm_core::events::ssh::SshConnectionProgressPayload>,
    ) -> bool {
        let changed = self
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_connection_progress(session_nonce, progress);
        if changed {
            self.notify_scoped();
        }
        changed
    }

    /// Sets or clears the local-shell start failure for `session_nonce`.
    pub fn set_start_error(&self, session_nonce: u32, error: Option<String>) -> bool {
        let changed = self
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_start_error(session_nonce, error);
        if changed {
            self.notify_scoped();
        }
        changed
    }

    /// Sets or clears the press-any-key-to-reconnect wait for `session_nonce`.
    pub fn set_waiting_for_reconnect(&self, session_nonce: u32, waiting: bool) -> bool {
        let changed = self
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_waiting_for_reconnect(session_nonce, waiting);
        if changed {
            self.notify_scoped();
        }
        changed
    }

    /// Marks whether a `retrying` phase still waits for its `ready`.
    pub fn set_saw_retrying_phase(&self, session_nonce: u32, saw: bool) -> bool {
        let changed = self
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_saw_retrying_phase(session_nonce, saw);
        if changed {
            self.notify_scoped();
        }
        changed
    }

    /// Applies one output chunk to the `[Connecting` fallback scan.
    ///
    /// Returns whether the fallback changed the connection status.
    pub fn record_output(&self, session_nonce: u32, text: &str) -> bool {
        let changed = self
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .record_output(session_nonce, text, self.is_ssh());
        if changed {
            self.notify_scoped();
        }
        changed
    }

    /// Applies a capacity change to this tab's current generation.
    fn set_scrollback(&self, lines: usize) {
        if let Some(session) = self.session() {
            session.set_scrollback(lines);
        }
    }

    fn set_default_cursor_shape(&self, shape: CursorShape) {
        if let Some(session) = self.session() {
            session.set_default_cursor_shape(shape);
        }
    }

    fn begin_session(&self, session_nonce: u32) {
        let changed = self
            .scoped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .begin(session_nonce);
        if changed {
            self.notify_scoped();
        }
    }

    fn notify_scoped(&self) {
        self.scoped_changes
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    fn take_session(&self) -> Option<Arc<Session>> {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn set_session(&self, session: Arc<Session>) {
        session.set_visible(self.active.load(Ordering::Acquire));
        *self.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(session);
    }

    fn close_session(&self) {
        if let Some(session) = self.take_session() {
            session.close();
        }
    }
}

impl Drop for TabBinding {
    fn drop(&mut self) {
        self.close_session();
    }
}

/// The line that takes a remote shell to `path`, Enter included.
///
/// The path is single-quoted, and a quote inside it is closed, escaped and
/// reopened, so bash, zsh and fish all read the line back as one argument.
/// The WebView's `terminalCdCommand` builds the same line and lets
/// `quotePosix` escape the path character by character instead; both spellings
/// mean the same argument to those shells.
pub fn terminal_cd_command(path: &str) -> String {
    let quoted = format!("'{}'", path.replace('\'', "'\\''"));
    format!("cd {quoted}\r")
}

/// A view's subscription to one session generation.
///
/// The attachment does not own the session. Dropping it leaves the session in
/// its binding, so the model keeps parsing and a later attachment sees the
/// complete content.
pub struct SessionAttachment {
    session: Arc<Session>,
}

impl SessionAttachment {
    /// The attached session.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The generation this attachment belongs to.
    pub fn key(&self) -> &SessionKey {
        self.session.key()
    }

    /// The generation number.
    pub fn session_nonce(&self) -> u32 {
        self.session.session_nonce()
    }

    /// The model a new view draws.
    pub fn model(&self) -> Arc<Terminal> {
        self.session.model()
    }

    /// The ordered input path shared by keyboard, clipboard and prompts.
    pub fn input(&self) -> impl Fn(&[u8]) + 'static {
        self.session.input()
    }

    /// The resize path that reaches the PTY or SSH channel.
    pub fn resizer(&self) -> impl Fn(GridSize, CellSize) + 'static {
        self.session.resizer()
    }

    /// Wake-ups for new output.
    pub fn subscribe(&self) -> RefreshWatch {
        self.session.subscribe()
    }

    /// The latest title a program set.
    pub fn title(&self) -> Arc<Mutex<Option<String>>> {
        self.session.title()
    }

    /// Applies already-routed output only from this live generation.
    pub fn accept_output(&self, session_nonce: u32, bytes: &[u8]) -> bool {
        self.session.accept_output(session_nonce, bytes)
    }
}

#[cfg(test)]
mod cd_command_tests {
    use super::terminal_cd_command;

    #[test]
    fn a_directory_without_quotes_is_sent_single_quoted_with_enter() {
        assert_eq!(terminal_cd_command("/var/log"), "cd '/var/log'\r");
        assert_eq!(
            terminal_cd_command("/srv/my app/$HOME"),
            "cd '/srv/my app/$HOME'\r"
        );
    }

    #[test]
    fn a_quote_in_the_path_is_closed_escaped_and_reopened() {
        assert_eq!(terminal_cd_command("/tmp/it's"), "cd '/tmp/it'\\''s'\r");
    }
}
