use crate::core::session::stop::StopPtyContext;
use crate::core::session::stop::stop_pty_session;
use crate::core::state::{
    ActiveSession, AtomicTerminalSize, ChannelContext, PtyMap, PtySession, SessionExitSignal,
    SessionTasks, TabZmodem, ZmodemArmedSendMap, ZmodemManualDetectMap, ZmodemMap,
};
use crate::core::supervisor::{TabConnection, spawn_ssh_attempt, spawn_supervisor};
use crate::ssh::context::ConnectionContext;
use crate::zmodem::session::ZmodemSettings;
use crate::{core::session::normalize_connection, core::session::resolve_ssh_password};
use std::sync::{Arc, PoisonError, atomic::AtomicBool};
use tokio::sync::{Mutex as TokioMutex, mpsc, watch};

pub struct CreateContext {
    pub connection: ConnectionContext,
    pub ptys: PtyMap,
    pub secrets: crate::ssh::secret_store::types::SecretStoreState,
    pub runtime: tokio::runtime::Handle,
    pub zmodem: ZmodemMap,
    pub armed: ZmodemArmedSendMap,
    pub manual: ZmodemManualDetectMap,
}

pub struct PtyIdentity {
    pub tab_id: String,
    pub session_nonce: u32,
    pub rows: u16,
    pub cols: u16,
}

pub fn create_pty_blocking(
    context: CreateContext,
    identity: PtyIdentity,
    connection: Option<crate::core::session::types::PtyConnectionOptions>,
    output_channel: crate::terminal::output::TerminalOutput,
    sink: Arc<dyn crate::session::sink::SessionSink>,
) -> Result<u32, String> {
    let PtyIdentity {
        tab_id,
        session_nonce,
        rows,
        cols,
    } = identity;
    let app = context.connection;
    let state = context.ptys;
    let prompt_state = app.prompts.clone();
    let secret_state = context.secrets;
    let zmodem_state = context.zmodem;
    let zmodem_armed_send_state = context.armed;
    let zmodem_manual_detect_state = context.manual;
    let runtime_handle = context.runtime;
    let mut plan = normalize_connection(connection)?;
    resolve_ssh_password(&secret_state, &mut plan)?;

    let mut sessions = state.blocking_write();
    let reattached = sessions
        .get(&tab_id)
        .and_then(|session| session.reattach(session_nonce, rows, cols, &output_channel));
    if let Some(pid) = reattached {
        return Ok(pid);
    }

    if let Some(session) = sessions.remove(&tab_id) {
        stop_pty_session(
            StopPtyContext {
                prompts: &prompt_state,
                tab_id: &tab_id,
            },
            session,
            &zmodem_state,
            &zmodem_armed_send_state,
            &zmodem_manual_detect_state,
        );
    }

    prompt_state.open_session(&crate::prompts::SessionKey {
        tab_id: tab_id.clone(),
        session_nonce,
    });
    crate::session_log::start_session(&app.log, &tab_id, session_nonce, &plan, rows, cols);

    let (exit_tx, exit_rx) = mpsc::unbounded_channel::<SessionExitSignal>();
    let active = Arc::new(TokioMutex::new(None));
    let (stop_tx, stop_rx) = watch::channel(false);
    let size = Arc::new(AtomicTerminalSize::new(rows, cols));
    let tasks = SessionTasks::default();
    // Lives for the tab's whole lifetime (unlike `ZmodemMap`, only present
    // while a transfer is in flight) so the manual "Send/Receive Files via
    // ZMODEM" keymap actions can force detection on later, even across a
    // reconnect.
    let zmodem_manual_override = Arc::new(AtomicBool::new(false));
    zmodem_manual_detect_state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(tab_id.clone(), zmodem_manual_override.clone());

    let tab = TabConnection {
        app: app.clone(),
        channel: ChannelContext {
            sink: sink.clone(),
            tab_id: tab_id.clone(),
            session_nonce,
            active: active.clone(),
            zmodem: TabZmodem {
                map: zmodem_state.clone(),
                armed_send_map: zmodem_armed_send_state.clone(),
                manual_override: zmodem_manual_override,
            },
            tasks: tasks.clone(),
        },
        plan: plan.clone(),
        prompt_state,
        stop_rx: stop_rx.clone(),
        exit_tx,
        runtime_handle: runtime_handle.clone(),
    };

    let (pid, initial_active, reader_done) =
        spawn_initial_session(&tab, rows, cols).inspect_err(|_| {
            tab.prompt_state
                .cancel_session(&crate::prompts::SessionKey {
                    tab_id: tab_id.clone(),
                    session_nonce,
                });
        })?;

    {
        let mut guard = runtime_handle.block_on(active.lock());
        *guard = Some(initial_active);
    }

    let supervisor = spawn_supervisor(tab, exit_rx, size.clone(), reader_done);

    let session = PtySession {
        pid,
        session_nonce,
        active,
        stop_tx,
        supervisor,
        size,
        output: output_channel,
        sink,
        tasks,
        serial_view: plan.serial.as_ref().map(|serial| serial.view.clone()),
    };

    sessions.insert(tab_id, session);

    Ok(pid)
}

/// Starts a tab's first connection attempt, returning the pid of its local
/// shell (0 when there is none), the live session, and the local reader's
/// completion signal when there is one.
fn spawn_initial_session(
    tab: &TabConnection,
    rows: u16,
    cols: u16,
) -> Result<(u32, ActiveSession, Option<watch::Receiver<bool>>), String> {
    let channel = &tab.channel;
    match tab.plan.kind {
        crate::core::state::SessionKind::Terminal => {
            let (pid, pty) = crate::terminal::pty::spawn_local_pty(
                rows,
                cols,
                tab.plan.terminal_shell.clone(),
                &channel.tab_id,
                channel.session_nonce,
                tab.channel.tasks.clone(),
            )?;

            let reader = pty.input.track_output(
                pty.master
                    .try_clone_reader()
                    .map_err(|e| format!("Failed to clone reader: {}", e))?,
            );
            spawn_local_exit_monitor(
                pty.child.clone(),
                tab.exit_tx.clone(),
                tab.stop_rx.clone(),
                channel.tasks.clone(),
            );

            let sender = crate::terminal::io_batcher::TerminalOutputSender::spawn(
                &channel.tab_id,
                channel.sink.clone(),
            );
            let reader_done = crate::terminal::reader::spawn_reader_thread(
                reader,
                channel.clone(),
                tab.exit_tx.clone(),
                Some(sender),
                ZmodemSettings::load(),
                None,
                crate::terminal::reader::reader_log(&tab.app.log, &channel.tab_id),
            );

            #[cfg(unix)]
            crate::terminal::cwd_watch::spawn_cwd_watcher(
                tab.app.events.clone(),
                channel.tab_id.clone(),
                channel.session_nonce,
                pid,
                tab.stop_rx.clone(),
            );

            Ok((pid, ActiveSession::Local(pty), Some(reader_done)))
        }
        crate::core::state::SessionKind::Ssh => {
            let ssh = spawn_ssh_attempt(tab.clone(), rows, cols, ZmodemSettings::load());

            Ok((0, ActiveSession::Ssh(ssh), None))
        }
        crate::core::state::SessionKind::Telnet | crate::core::state::SessionKind::RawTcp => Ok((
            0,
            ActiveSession::Network(crate::network::spawn(tab, rows, cols)),
            None,
        )),
        crate::core::state::SessionKind::Serial => {
            let serial = crate::serial::session::spawn_first_serial_attempt(tab)?;

            Ok((0, ActiveSession::Serial(serial), None))
        }
    }
}

/// Reports when a local shell exits. ConPTY may keep its output handle open
/// after the process ends, so waiting only for the reader to reach EOF can
/// leave the session stuck as running.
fn spawn_local_exit_monitor(
    child: Arc<std::sync::Mutex<Box<dyn portable_pty::Child + Send>>>,
    exit_tx: mpsc::UnboundedSender<SessionExitSignal>,
    stop_rx: watch::Receiver<bool>,
    tasks: SessionTasks,
) {
    let task = tasks.begin();
    std::thread::spawn(move || {
        let _task = task;
        loop {
            if *stop_rx.borrow() {
                return;
            }
            let ended = match child.lock() {
                Ok(mut child) => !matches!(child.try_wait(), Ok(None)),
                Err(_) => true,
            };
            if ended {
                let _ = exit_tx.send(SessionExitSignal::Terminated);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });
}
