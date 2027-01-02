//! A loopback-only SSH fixture. Scripted sessions never start a process.

use std::collections::{HashMap, VecDeque};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::keys::PrivateKey;
use russh::keys::ssh_key::{Algorithm, HashAlg};
use russh::server::{Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId, Pty};
use tokio::net::TcpListener;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

#[derive(Default)]
struct Activity {
    connections: AtomicUsize,
    hold_sample: std::sync::atomic::AtomicBool,
    delay_next_open: std::sync::atomic::AtomicBool,
    delayed_open: Mutex<Option<ChannelOpenHandle>>,
    pending_samples: AtomicUsize,
    cancelled_samples: AtomicUsize,
    peers: Mutex<HashMap<usize, TcpStream>>,
    shells: AtomicUsize,
    inputs: Mutex<Vec<u8>>,
}

/// The shell packets a scripted loopback server sends.
///
/// `initial` is sent once the shell request succeeds. Each entry in
/// `after_input` is sent after the client sends its unique gate, in the same
/// order. Query replies are ordinary client data too, so a gate match keeps
/// them from advancing the script. Packets inside one entry are separated by
/// [`PACKET_GAP`] so a split escape sequence really crosses channel-data
/// boundaries.
pub(super) struct ShellScript {
    #[cfg(unix)]
    pub(super) vim: Option<super::vim::Bridge>,
    before_exec_success: Option<Vec<u8>>,
    initial: Vec<Vec<u8>>,
    after_input: VecDeque<ShellStep>,
}

struct ShellStep {
    gate: Vec<u8>,
    packets: Vec<Vec<u8>>,
}

impl ShellScript {
    /// Creates a script that sends `initial` when the shell opens.
    pub(super) fn new(initial: Vec<Vec<u8>>) -> Self {
        Self {
            #[cfg(unix)]
            vim: None,
            before_exec_success: None,
            initial,
            after_input: VecDeque::new(),
        }
    }

    /// Emulates the integrated shell that prints its first bytes before exec succeeds.
    pub(super) fn before_exec_success(mut self, bytes: Vec<u8>) -> Self {
        self.before_exec_success = Some(bytes);
        self
    }

    /// Adds one group of packets to send after the client sends `gate`.
    pub(super) fn after_input(mut self, gate: &[u8], packets: Vec<Vec<u8>>) -> Self {
        self.after_input.push_back(ShellStep {
            gate: gate.to_vec(),
            packets,
        });
        self
    }
}

const PACKET_GAP: Duration = Duration::from_millis(10);

pub(super) struct ShellServer {
    port: u16,
    fingerprint: String,
    activity: Arc<Activity>,
    script: Arc<Mutex<VecDeque<ShellStep>>>,
    task: JoinHandle<()>,
}

impl ShellServer {
    pub(super) fn start(runtime: &Handle) -> Self {
        Self::start_scripted(
            runtime,
            ShellScript::new(vec![b"SAVED_SSH_READY\r\n".to_vec()]),
        )
    }

    pub(super) fn start_scripted(runtime: &Handle, script: ShellScript) -> Self {
        let host_key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let fingerprint = host_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let mut config = russh::server::Config::default();
        config.keys = vec![host_key];
        let config = Arc::new(config);
        let listener = runtime
            .block_on(TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)))
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let activity = Arc::new(Activity::default());
        let counts = activity.clone();
        let initial = script.initial;
        let after_input = Arc::new(Mutex::new(script.after_input));
        let scheduled = Arc::clone(&after_input);
        let task = runtime.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let id = counts.connections.fetch_add(1, Ordering::SeqCst);
                let peer = stream.into_std().unwrap();
                let stream = tokio::net::TcpStream::from_std(peer.try_clone().unwrap()).unwrap();
                counts.peers.lock().unwrap().insert(id, peer);
                let handler = Shell {
                    #[cfg(unix)]
                    vim: script.vim.clone(),
                    activity: counts.clone(),
                    channels: Vec::new(),
                    shell_channel: None,
                    installer_channel: None,
                    monitor_channels: Default::default(),
                    held_channel: None,
                    before_exec_success: script.before_exec_success.clone(),
                    gate_buffer: Vec::new(),
                    initial: initial.clone(),
                    after_input: Arc::clone(&scheduled),
                };
                let config = config.clone();
                let peers = counts.clone();
                tokio::spawn(async move {
                    if let Ok(session) = russh::server::run_stream(config, stream, handler).await {
                        let _ = session.await;
                    }
                    peers.peers.lock().unwrap().remove(&id);
                });
            }
        });
        Self {
            port,
            fingerprint,
            activity,
            script: after_input,
            task,
        }
    }

    pub(super) fn port(&self) -> u16 {
        self.port
    }
    pub(super) fn fingerprint(&self) -> String {
        self.fingerprint.clone()
    }
    pub(super) fn algorithm(&self) -> String {
        Algorithm::Ed25519.to_string()
    }
    pub(super) fn connections(&self) -> usize {
        self.activity.connections.load(Ordering::SeqCst)
    }
    pub(super) fn active(&self) -> usize {
        self.activity.peers.lock().unwrap().len()
    }
    /// Break the TCP transport without sending an SSH exit or disconnect.
    pub(super) fn drop_connections(&self) {
        let peers = self.activity.peers.lock().unwrap();
        assert!(!peers.is_empty());
        for peer in peers.values() {
            peer.shutdown(Shutdown::Both).unwrap();
        }
    }
    pub(super) fn shells(&self) -> usize {
        self.activity.shells.load(Ordering::SeqCst)
    }
    pub(super) fn inputs(&self) -> Vec<u8> {
        self.activity.inputs.lock().unwrap().clone()
    }
    pub(super) fn script_remaining(&self) -> usize {
        self.script.lock().unwrap().len()
    }
    pub(super) fn expect_round_trip(&self, count: usize, gate: &[u8], reply: &[u8]) {
        let mut script = self.script.lock().unwrap();
        assert!(script.is_empty());
        for _ in 0..count {
            script.push_back(ShellStep {
                gate: gate.to_vec(),
                packets: vec![reply.to_vec()],
            });
        }
    }
}

impl Drop for ShellServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Shell {
    #[cfg(unix)]
    vim: Option<super::vim::Bridge>,
    activity: Arc<Activity>,
    channels: Vec<Channel<Msg>>,
    shell_channel: Option<ChannelId>,
    installer_channel: Option<ChannelId>,
    monitor_channels: std::collections::HashSet<ChannelId>,
    held_channel: Option<ChannelId>,
    before_exec_success: Option<Vec<u8>>,
    gate_buffer: Vec<u8>,
    initial: Vec<Vec<u8>>,
    after_input: Arc<Mutex<VecDeque<ShellStep>>>,
}

impl Shell {
    /// Takes the front script step when the accumulated shell input contains
    /// its gate. Query replies are also client data, so the buffer keeps only
    /// a suffix that can still be the start of the expected gate.
    fn take_script_step(&mut self, data: &[u8]) -> Option<ShellStep> {
        self.gate_buffer.extend_from_slice(data);
        let mut queue = self.after_input.lock().unwrap();
        let gate = &queue.front()?.gate;
        if let Some(position) = self
            .gate_buffer
            .windows(gate.len())
            .position(|window| window == gate.as_slice())
        {
            self.gate_buffer.drain(..position + gate.len());
            return queue.pop_front();
        }
        let keep = (0..=self.gate_buffer.len().min(gate.len()))
            .rev()
            .find(|&length| self.gate_buffer[self.gate_buffer.len() - length..] == gate[..length])
            .unwrap_or(0);
        self.gate_buffer.drain(..self.gate_buffer.len() - keep);
        None
    }
}

impl russh::server::Handler for Shell {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        let expected = "disposable-test-password";
        #[cfg(unix)]
        let expected = self
            .vim
            .as_ref()
            .map_or(expected, |bridge| bridge.password.as_str());
        Ok(if user == "picker-test" && password == expected {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.push(channel);
        if self.activity.delay_next_open.swap(false, Ordering::SeqCst) {
            *self.activity.delayed_open.lock().unwrap() = Some(reply);
        } else {
            reply.accept().await;
        }
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.activity.shells.fetch_add(1, Ordering::SeqCst);
        self.shell_channel = Some(channel);
        session.channel_success(channel)?;
        #[cfg(unix)]
        if let Some(bridge) = &self.vim {
            let index = self
                .channels
                .iter()
                .position(|shell| shell.id() == channel)
                .unwrap();
            bridge.attach(self.channels.swap_remove(index));
            return Ok(());
        }
        let packets = std::mem::take(&mut self.initial);
        send_packets(session, channel, packets).await
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        command: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.shell_channel.is_some() && command == b"exec sh -s" {
            self.monitor_channels.insert(channel);
            return session.channel_success(channel);
        }
        if self.before_exec_success.is_some() && command == b"exec sh -s" {
            self.installer_channel = Some(channel);
            return session.channel_success(channel);
        }
        if command.ends_with(b"'/synthetic/unix/start.sh' --motd")
            && let Some(early) = self.before_exec_success.take()
        {
            self.activity.shells.fetch_add(1, Ordering::SeqCst);
            self.shell_channel = Some(channel);
            session.data(channel, early)?;
            session.channel_success(channel)?;
            return send_packets(session, channel, std::mem::take(&mut self.initial)).await;
        }
        session.channel_failure(channel)
    }

    async fn channel_close(
        &mut self,
        channel: ChannelId,
        _: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.held_channel == Some(channel) {
            self.held_channel = None;
            self.activity
                .cancelled_samples
                .fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn channel_eof(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.monitor_channels.remove(&channel) {
            if self.held_channel == Some(channel) {
                self.activity.pending_samples.fetch_add(1, Ordering::SeqCst);
                return Ok(());
            }
            session.data(
                channel,
                b"__TTERM_UNAME__ Linux monitor-fixture\n__TTERM_UPTIME__ 456\n".to_vec(),
            )?;
            session.close(channel)?;
        }
        if self.installer_channel == Some(channel) {
            self.installer_channel = None;
            session.data(channel, b"TTERM-SHELL-INTEGRATION ok /synthetic\n".to_vec())?;
            session.close(channel)?;
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if self.monitor_channels.contains(&channel)
            && data
                .windows(b"linux_metrics()".len())
                .any(|w| w == b"linux_metrics()")
            && self.activity.hold_sample.swap(false, Ordering::SeqCst)
        {
            // Leave the monitor unanswered without blocking the server's packet loop.
            self.held_channel = Some(channel);
        }
        if self.shell_channel != Some(channel) {
            // The remote-OS probe opens its own channel. Its bytes are not part
            // of the interactive shell's input transcript.
            return Ok(());
        }
        self.activity.inputs.lock().unwrap().extend_from_slice(data);
        let next = self.take_script_step(data);
        match next {
            Some(step) => send_packets(session, channel, step.packets).await,
            None => Ok(()),
        }
    }
}

async fn send_packets(
    session: &mut Session,
    channel: ChannelId,
    packets: Vec<Vec<u8>>,
) -> Result<(), russh::Error> {
    for (index, packet) in packets.into_iter().enumerate() {
        if index > 0 {
            tokio::time::sleep(PACKET_GAP).await;
        }
        session.data(channel, packet)?;
    }
    Ok(())
}

#[gpui_kit::test]
fn server_monitor_uses_the_authenticated_shell_transport(cx: &mut gpui_kit::TestAppContext) {
    let harness = super::harness(cx);
    let server = ShellServer::start_scripted(
        harness._runtime._runtime.handle(),
        ShellScript::new(vec![b"READY\r\n".to_vec()])
            .after_input(b"ping", vec![b"INTERACTIVE_REPLY\r\n".to_vec()]),
    );
    server.activity.hold_sample.store(true, Ordering::SeqCst);
    super::trust_server("monitor-shared", "Monitor Shared", &server);
    let launch = super::direct_launch("monitor-shared", "Monitor Shared", &server);
    let root = harness.root.clone();
    let id = harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace
                .open_saved_profile_launch(launch, window, cx)
                .unwrap()
        })
    });
    super::pump_until(harness.visual, "the authenticated shell", |_| {
        server.shells() == 1
    });
    let monitor = harness.visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(id)
            .unwrap()
            .server_monitor
            .clone()
            .unwrap()
    });
    harness
        .visual
        .update(|_, cx| monitor.update(cx, |v, cx| v.set_visible(true, cx)));
    super::pump_until(harness.visual, "the blocked monitor command", |_| {
        server.activity.pending_samples.load(Ordering::SeqCst) == 1
    });
    let model = harness.visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(id)
            .unwrap()
            .binding
            .as_ref()
            .unwrap()
            .session()
            .unwrap()
            .model()
    });
    harness.visual.simulate_keystrokes("p i n g enter");
    super::pump_until(
        harness.visual,
        "shell reply while the monitor is blocked",
        |_| super::output(&model).contains("INTERACTIVE_REPLY"),
    );
    assert_eq!(server.activity.cancelled_samples.load(Ordering::SeqCst), 0);
    server
        .activity
        .delay_next_open
        .store(true, Ordering::SeqCst);
    harness.visual.update(|_, cx| {
        monitor.update(cx, |v, cx| {
            assert!(v.snapshot().is_none());
            v.set_visible(false, cx);
            v.set_visible(true, cx);
        })
    });
    super::pump_until(
        harness.visual,
        "close of only the blocked monitor channel",
        |_| server.activity.cancelled_samples.load(Ordering::SeqCst) == 1,
    );
    super::pump_until(harness.visual, "the unconfirmed monitor channel", |_| {
        server.activity.delayed_open.lock().unwrap().is_some()
    });
    harness.visual.simulate_keystrokes("g a t e enter");
    super::pump_until(harness.visual, "typing before channel confirmation", |_| {
        server.inputs().windows(4).any(|w| w == b"gate")
    });
    let open = server.activity.delayed_open.lock().unwrap().take().unwrap();
    harness._runtime._runtime.handle().block_on(open.accept());
    super::pump_until(
        harness.visual,
        "a sample on the existing connection",
        |cx| {
            monitor
                .read(cx)
                .snapshot()
                .is_some_and(|s| s.uptime_secs == Some(456))
        },
    );
    // Restore the shell's actual keyboard focus, without clicking the terminal.
    super::click(harness.visual, crate::server_monitor::bar::BAR_TOGGLE_ID);
    super::click(harness.visual, "monitor-maximize");
    harness.visual.simulate_keystrokes("escape");
    harness.visual.run_until_parked();
    harness.visual.simulate_keystrokes("b a c k enter");
    super::pump_until(harness.visual, "terminal focus after Escape", |_| {
        server.inputs().windows(4).any(|w| w == b"back")
    });
    harness
        .visual
        .update(|_, cx| monitor.update(cx, |v, cx| v.set_visible(false, cx)));
    harness.visual.simulate_keystrokes("s t i l l enter");
    super::pump_until(harness.visual, "typing after monitor release", |_| {
        server.inputs().windows(5).any(|w| w == b"still")
    });
    assert_eq!((server.connections(), server.shells()), (1, 1));
}
