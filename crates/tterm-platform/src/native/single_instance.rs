//! One running instance per application identifier, with the arguments and
//! working directory of a second launch forwarded to the instance that owns it.
//!
//! Windows decides ownership with a named kernel mutex and forwards over a
//! loopback socket whose port and token are published next to the application's
//! data. Unix owners listen on a socket in the same folder; a second launch
//! either connects to it or takes the lock over from a stale file.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::mpsc;

/// The launch a second process handed to the running instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecondInstanceMessage {
    /// The second process's arguments, unchanged.
    pub args: Vec<String>,
    /// The directory the second process started in.
    pub cwd: String,
}

/// The result of asking for the single-instance lock.
pub enum SingleInstanceOutcome {
    /// This process owns the application and receives later launches here.
    Primary(SingleInstanceGuard),
    /// Another process owns the application and already received this launch.
    Forwarded,
}

/// Owns the lock and listens for later launches for as long as it lives.
pub struct SingleInstanceGuard {
    receiver: Option<mpsc::UnboundedReceiver<SecondInstanceMessage>>,
    shutdown: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    endpoint: LockedEndpoint,
}

impl SingleInstanceGuard {
    /// Takes the stream of later launches. Call it once, before the event loop
    /// starts, so no launch is missed.
    pub fn take_receiver(&mut self) -> Option<mpsc::UnboundedReceiver<SecondInstanceMessage>> {
        self.receiver.take()
    }

    /// The endpoint a second launch finds this instance through.
    pub fn endpoint_path(&self) -> &Path {
        self.endpoint.path()
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Claims the single-instance lock for `identifier`, forwarding this launch to
/// an instance that already owns it.
///
/// The identifier keeps the release build, the development build and each test
/// apart, so their endpoints and locks never meet.
pub fn acquire_single_instance(
    identifier: &str,
    ipc_dir: &Path,
    args: Vec<String>,
    cwd: String,
) -> Result<SingleInstanceOutcome, String> {
    let name = endpoint_name(identifier);
    std::fs::create_dir_all(ipc_dir).map_err(|error| {
        format!(
            "Failed to prepare the single-instance folder {}: {error}",
            ipc_dir.display()
        )
    })?;
    let message = SecondInstanceMessage { args, cwd };
    let mut endpoint = match platform::acquire(ipc_dir, &name, &message)? {
        platform::Acquired::Forwarded => return Ok(SingleInstanceOutcome::Forwarded),
        platform::Acquired::Primary(endpoint) => endpoint,
    };
    let (sender, receiver) = mpsc::unbounded_channel();
    let shutdown = Arc::new(AtomicBool::new(false));
    let worker = endpoint.start_listener(sender, shutdown.clone())?;
    Ok(SingleInstanceOutcome::Primary(SingleInstanceGuard {
        receiver: Some(receiver),
        shutdown,
        worker: Some(worker),
        endpoint,
    }))
}

/// A name that is safe on disk and in a named mutex, and that keeps identifiers
/// such as `com.example.app` and `com.example.app.gpui-dev` apart.
fn endpoint_name(identifier: &str) -> String {
    let mut name = String::with_capacity(identifier.len());
    for byte in identifier.trim().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_') {
            // Named mutexes are case-insensitive, so endpoint names are too.
            name.push(byte.to_ascii_lowercase() as char);
        } else {
            name.push_str(&format!("_{byte:02x}"));
        }
    }
    if name.is_empty() {
        "default".to_string()
    } else {
        name
    }
}

/// The first bytes of a forwarded launch, so a stray local connection is not
/// mistaken for one.
const WIRE_MAGIC: &[u8] = b"tTerm-single-instance/1\n";
/// The largest launch accepted, which bounds the memory a client can claim.
const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
/// How long a second launch waits for the owner to publish its endpoint.
const CONNECT_DEADLINE: Duration = Duration::from_millis(500);
/// How long one connection may take before it is dropped.
const IO_TIMEOUT: Duration = Duration::from_secs(2);
/// How often the listener checks for a connection and for shutdown.
const ACCEPT_INTERVAL: Duration = Duration::from_millis(25);
/// How often a second launch reads the endpoint file again.
const RETRY_INTERVAL: Duration = Duration::from_millis(25);

/// What travels over the endpoint: the owner's token, if it publishes one, and
/// the launch.
struct WireMessage {
    token: String,
    message: SecondInstanceMessage,
}

/// The listener a primary instance receives second launches on.
enum Listener {
    #[cfg(windows)]
    Loopback(std::net::TcpListener),
    #[cfg(unix)]
    Local(std::os::unix::net::UnixListener),
}

/// One connection from a second launch.
enum AcceptedStream {
    #[cfg(windows)]
    Loopback(std::net::TcpStream),
    #[cfg(unix)]
    Local(std::os::unix::net::UnixStream),
}

impl Listener {
    /// Accepts nothing while `nonblocking`, so the listener thread can notice shutdown.
    fn set_nonblocking(&self, nonblocking: bool) -> std::io::Result<()> {
        match self {
            #[cfg(windows)]
            Listener::Loopback(listener) => listener.set_nonblocking(nonblocking),
            #[cfg(unix)]
            Listener::Local(listener) => listener.set_nonblocking(nonblocking),
        }
    }

    fn accept(&self) -> std::io::Result<AcceptedStream> {
        match self {
            #[cfg(windows)]
            Listener::Loopback(listener) => listener
                .accept()
                .map(|(stream, _)| AcceptedStream::Loopback(stream)),
            #[cfg(unix)]
            Listener::Local(listener) => listener
                .accept()
                .map(|(stream, _)| AcceptedStream::Local(stream)),
        }
    }
}

impl AcceptedStream {
    /// Makes the stream blocking and bounds each read and write with `timeout`.
    ///
    /// A Unix listener can pass its non-blocking flag to accepted sockets, macOS
    /// more often than Linux, so the flag is cleared first. macOS then refuses
    /// both timeouts once the peer has closed; the launch is already queued, so
    /// a non-blocking read returns it instead of dropping it.
    fn set_blocking_with_timeouts(&self, timeout: Duration) -> std::io::Result<()> {
        match self {
            #[cfg(windows)]
            AcceptedStream::Loopback(stream) => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(timeout))?;
                stream.set_write_timeout(Some(timeout))
            }
            #[cfg(unix)]
            AcceptedStream::Local(stream) => {
                stream.set_nonblocking(false)?;
                let timed = stream.set_read_timeout(Some(timeout)).is_ok()
                    && stream.set_write_timeout(Some(timeout)).is_ok();
                if timed {
                    return Ok(());
                }
                stream.set_nonblocking(true)
            }
        }
    }
}

impl Read for AcceptedStream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            #[cfg(windows)]
            AcceptedStream::Loopback(stream) => stream.read(buffer),
            #[cfg(unix)]
            AcceptedStream::Local(stream) => stream.read(buffer),
        }
    }
}

impl Write for AcceptedStream {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        match self {
            #[cfg(windows)]
            AcceptedStream::Loopback(stream) => stream.write(buffer),
            #[cfg(unix)]
            AcceptedStream::Local(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            #[cfg(windows)]
            AcceptedStream::Loopback(stream) => stream.flush(),
            #[cfg(unix)]
            AcceptedStream::Local(stream) => stream.flush(),
        }
    }
}

/// The primary's endpoint: the listener, the file other launches find it in,
/// and the platform's ownership handle if it has one.
struct LockedEndpoint {
    listener: Option<Listener>,
    path: PathBuf,
    token: String,
    #[cfg(windows)]
    mutex: Option<platform::MutexHandle>,
}

impl LockedEndpoint {
    fn new(listener: Listener, path: PathBuf, token: String) -> Self {
        Self {
            listener: Some(listener),
            path,
            token,
            #[cfg(windows)]
            mutex: None,
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// Starts the thread that receives later launches; the guard joins it on drop.
    fn start_listener(
        &mut self,
        sender: mpsc::UnboundedSender<SecondInstanceMessage>,
        shutdown: Arc<AtomicBool>,
    ) -> Result<std::thread::JoinHandle<()>, String> {
        let listener = self
            .listener
            .take()
            .ok_or("The single-instance listener was already started.")?;
        let token = self.token.clone();
        std::thread::Builder::new()
            .name("single-instance".to_string())
            .spawn(move || listen(listener, token, shutdown, sender))
            .map_err(|error| format!("Failed to start the single-instance listener: {error}"))
    }
}

#[cfg(windows)]
impl LockedEndpoint {
    fn with_mutex(mut self, mutex: platform::MutexHandle) -> Self {
        self.mutex = Some(mutex);
        self
    }
}

impl Drop for LockedEndpoint {
    fn drop(&mut self) {
        // The worker thread owned the listener and has been joined by now. The
        // file is what a second launch follows, so it must not outlive the owner;
        // the Windows mutex then closes after it.
        self.listener.take();
        let _ = std::fs::remove_file(&self.path);
    }
}

fn listen(
    listener: Listener,
    token: String,
    shutdown: Arc<AtomicBool>,
    sender: mpsc::UnboundedSender<SecondInstanceMessage>,
) {
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    while !shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok(stream) => receive_launch(stream, &token, &sender),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(ACCEPT_INTERVAL);
            }
            // The listener is gone, so no later launch can arrive.
            Err(_) => return,
        }
    }
}

/// Reads one forwarded launch and passes it on, ignoring anything else.
fn receive_launch(
    mut stream: AcceptedStream,
    token: &str,
    sender: &mpsc::UnboundedSender<SecondInstanceMessage>,
) {
    // A stream that cannot be bounded could wait forever, so drop it.
    if stream.set_blocking_with_timeouts(IO_TIMEOUT).is_err() {
        return;
    }
    let Some(message) = read_message(&mut stream) else {
        return;
    };
    if message.token != token {
        return;
    }
    let _ = sender.send(message.message);
}

fn encode_message(token: &str, message: &SecondInstanceMessage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(WIRE_MAGIC.len() + token.len() + message.cwd.len() + 16);
    bytes.extend_from_slice(WIRE_MAGIC);
    push_text(&mut bytes, token)?;
    push_text(&mut bytes, &message.cwd)?;
    push_len(&mut bytes, message.args.len())?;
    for arg in &message.args {
        push_text(&mut bytes, arg)?;
    }
    Ok(bytes)
}

fn push_len(bytes: &mut Vec<u8>, value: usize) -> Result<(), String> {
    let value =
        u32::try_from(value).map_err(|_| "The launch is too large to forward.".to_string())?;
    bytes.extend_from_slice(&value.to_le_bytes());
    Ok(())
}

fn push_text(bytes: &mut Vec<u8>, text: &str) -> Result<(), String> {
    if text.len() > MAX_MESSAGE_BYTES {
        return Err("The launch is too large to forward.".to_string());
    }
    push_len(bytes, text.len())?;
    bytes.extend_from_slice(text.as_bytes());
    Ok(())
}

fn read_message(stream: &mut impl Read) -> Option<WireMessage> {
    let mut magic = [0u8; WIRE_MAGIC.len()];
    stream.read_exact(&mut magic).ok()?;
    if magic.as_slice() != WIRE_MAGIC {
        return None;
    }
    let token = read_text(stream)?;
    let cwd = read_text(stream)?;
    let count = read_len(stream)?;
    // Every argument needs at least its length field, so a larger count is bogus.
    if count > MAX_MESSAGE_BYTES / 4 {
        return None;
    }
    let mut args = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        args.push(read_text(stream)?);
    }
    Some(WireMessage {
        token,
        message: SecondInstanceMessage { args, cwd },
    })
}

fn read_len(stream: &mut impl Read) -> Option<usize> {
    let mut bytes = [0u8; 4];
    stream.read_exact(&mut bytes).ok()?;
    Some(u32::from_le_bytes(bytes) as usize)
}

fn read_text(stream: &mut impl Read) -> Option<String> {
    let length = read_len(stream)?;
    if length > MAX_MESSAGE_BYTES {
        return None;
    }
    let mut bytes = vec![0u8; length];
    stream.read_exact(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

/// Reads a complete encoded message, refusing anything left over after it.
#[cfg(test)]
fn decode_message(bytes: &[u8]) -> Option<WireMessage> {
    let mut cursor = std::io::Cursor::new(bytes);
    let message = read_message(&mut cursor)?;
    (cursor.position() == bytes.len() as u64).then_some(message)
}

#[cfg(windows)]
mod platform {
    use super::{
        CONNECT_DEADLINE, IO_TIMEOUT, Listener, LockedEndpoint, RETRY_INTERVAL,
        SecondInstanceMessage, encode_message,
    };
    use std::io::Write;
    use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::time::Instant;
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::HSTRING;

    /// Whether this process took the identifier or handed its launch to the owner.
    pub(super) enum Acquired {
        Primary(LockedEndpoint),
        Forwarded,
    }

    /// The kernel mutex that decides which process owns the identifier. It has
    /// no thread affinity, so it may be closed from any thread.
    pub(super) struct MutexHandle(HANDLE);

    // SAFETY: a kernel mutex is owned by the process, not the thread that made it.
    unsafe impl Send for MutexHandle {}

    impl MutexHandle {
        /// Creates the mutex, reporting whether another process already holds it.
        fn create(name: &str) -> Result<(Self, bool), String> {
            let name = HSTRING::from(format!("Local\\tTerm-single-{name}"));
            // SAFETY: the name is a live string for the duration of the call.
            let handle = unsafe { CreateMutexW(None, true, &name) }
                .map_err(|error| format!("Failed to take the single-instance lock: {error}"))?;
            // SAFETY: the call above set this thread's last error for its own result.
            let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            Ok((Self(handle), already_exists))
        }
    }

    impl Drop for MutexHandle {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateMutexW and is closed exactly once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub(super) fn endpoint_path(ipc_dir: &Path, name: &str) -> PathBuf {
        ipc_dir.join(format!("single-instance-{name}.port"))
    }

    pub(super) fn acquire(
        ipc_dir: &Path,
        name: &str,
        message: &SecondInstanceMessage,
    ) -> Result<Acquired, String> {
        let (mutex, already_exists) = MutexHandle::create(name)?;
        if already_exists {
            // The owner closes its own handle when it exits; this one must not linger.
            drop(mutex);
            forward(ipc_dir, name, message)?;
            return Ok(Acquired::Forwarded);
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|error| format!("Failed to start the single-instance listener: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("Failed to read the single-instance port: {error}"))?
            .port();
        let token = uuid::Uuid::new_v4().simple().to_string();
        let path = endpoint_path(ipc_dir, name);
        std::fs::write(&path, format!("{token}\n{port}\n")).map_err(|error| {
            format!(
                "Failed to publish the single-instance port {}: {error}",
                path.display()
            )
        })?;
        Ok(Acquired::Primary(
            LockedEndpoint::new(Listener::Loopback(listener), path, token).with_mutex(mutex),
        ))
    }

    /// Follows the owner's published port and hands it the launch.
    fn forward(ipc_dir: &Path, name: &str, message: &SecondInstanceMessage) -> Result<(), String> {
        let path = endpoint_path(ipc_dir, name);
        let deadline = Instant::now() + CONNECT_DEADLINE;
        let mut last_error = format!("{} was not readable", path.display());
        loop {
            if let Some((token, port)) = read_port_file(&path) {
                match connect(port) {
                    Some(mut stream) => match encode_message(&token, message) {
                        Ok(encoded) if stream.write_all(&encoded).is_ok() => return Ok(()),
                        Ok(_) => last_error = "the owner closed the connection".to_string(),
                        Err(error) => last_error = error,
                    },
                    None => last_error = format!("127.0.0.1:{port} refused the connection"),
                }
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "Another instance is running but did not accept the launch: {last_error}"
                ));
            }
            std::thread::sleep(RETRY_INTERVAL);
        }
    }

    fn connect(port: u16) -> Option<TcpStream> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let stream = TcpStream::connect_timeout(&address, IO_TIMEOUT).ok()?;
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
        Some(stream)
    }

    fn read_port_file(path: &Path) -> Option<(String, u16)> {
        let contents = std::fs::read_to_string(path).ok()?;
        let mut lines = contents.lines();
        let token = lines.next()?.trim();
        let port = lines.next()?.trim().parse().ok()?;
        (!token.is_empty()).then(|| (token.to_string(), port))
    }
}

#[cfg(unix)]
mod platform {
    use super::{
        CONNECT_DEADLINE, IO_TIMEOUT, Listener, LockedEndpoint, RETRY_INTERVAL,
        SecondInstanceMessage, encode_message,
    };
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    /// The longest socket path bound here, which leaves a margin under the
    /// shortest `sun_path` in use: macOS keeps 103 bytes and Linux 107.
    pub(super) const MAX_SOCKET_PATH_BYTES: usize = 100;
    /// The folder of last resort, short even when the temporary folder the
    /// system reports is not.
    const PRIVATE_ROOT: &str = "/tmp";
    /// The 64-bit FNV-1a basis and prime, so a shortened name is stable across
    /// launches without another dependency.
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

    /// Whether this process took the identifier or handed its launch to the owner.
    pub(super) enum Acquired {
        Primary(LockedEndpoint),
        Forwarded,
    }

    /// The socket a second launch finds this instance through.
    pub(super) fn endpoint_path(ipc_dir: &Path, name: &str) -> PathBuf {
        socket_path(ipc_dir, name, &std::env::temp_dir())
    }

    /// Picks the socket path for `ipc_dir` and `name`, shortening it while the
    /// kernel would refuse it.
    ///
    /// A macOS `$TMPDIR` plus a long user name or an identifier such as
    /// `com.example.app.check-1` already fills most of the 103 bytes a
    /// `sun_path` holds, so binding next to the data is not always possible.
    /// Each step below trades context for room and stays deterministic, so a
    /// second launch looks where the owner bound.
    pub(super) fn socket_path(ipc_dir: &Path, name: &str, temp_root: &Path) -> PathBuf {
        let plain = ipc_dir.join(format!("single-instance-{name}.sock"));
        if fits_socket_path(&plain) {
            return plain;
        }
        let shortened = ipc_dir.join(format!("si-{:016x}.sock", hash_name(name)));
        if fits_socket_path(&shortened) {
            return shortened;
        }
        let pair = hash_pair(ipc_dir, name);
        let shared = temp_root.join(format!("tterm-si-{pair:016x}.sock"));
        if fits_socket_path(&shared) {
            return shared;
        }
        private_dir().join(format!("si-{pair:016x}.sock"))
    }

    /// Whether `path` fits the socket address field, leaving room for the NUL
    /// the kernel appends.
    fn fits_socket_path(path: &Path) -> bool {
        path.as_os_str().as_bytes().len() <= MAX_SOCKET_PATH_BYTES
    }

    /// A stable hash of the identifier alone, so two identifiers in one folder
    /// keep two sockets.
    pub(super) fn hash_name(name: &str) -> u64 {
        fnv1a(&[name.as_bytes()])
    }

    /// A stable hash of the folder and the identifier, so identifiers that meet
    /// only in the shared temporary folder keep two sockets as well.
    pub(super) fn hash_pair(ipc_dir: &Path, name: &str) -> u64 {
        // The NUL separator keeps a folder and a name from running together.
        fnv1a(&[ipc_dir.as_os_str().as_bytes(), b"\0", name.as_bytes()])
    }

    /// 64-bit FNV-1a over `parts`, hashed as they are concatenated.
    fn fnv1a(parts: &[&[u8]]) -> u64 {
        let mut hash = FNV_OFFSET_BASIS;
        for byte in parts.iter().flat_map(|part| part.iter()) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        hash
    }

    /// The folder of last resort: one private folder per user in `/tmp`.
    ///
    /// The socket inside it is removed when the guard drops; the folder stays,
    /// so the next launch reuses it.
    pub(super) fn private_dir() -> PathBuf {
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        let uid = unsafe { libc::geteuid() };
        Path::new(PRIVATE_ROOT).join(format!("tterm-{uid}"))
    }

    /// Creates the folder the socket is bound in and, before binding in the
    /// `/tmp` fallback, proves that folder is ours.
    fn prepare_socket_dir(path: &Path) -> Result<(), String> {
        let Some(dir) = path.parent() else {
            return Ok(());
        };
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|error| {
                format!(
                    "Failed to prepare the single-instance folder {}: {error}",
                    dir.display()
                )
            })?;
        if dir == private_dir().as_path() {
            verify_private_dir(dir)?;
        }
        Ok(())
    }

    /// Refuses a fallback folder another user could have planted. A symlink is
    /// neither a folder nor owned by us, and `symlink_metadata` does not follow it.
    pub(super) fn verify_private_dir(dir: &Path) -> Result<(), String> {
        let metadata = std::fs::symlink_metadata(dir).map_err(|error| {
            format!(
                "Failed to inspect the single-instance folder {}: {error}",
                dir.display()
            )
        })?;
        // SAFETY: `geteuid` has no preconditions and cannot fail.
        let owned = metadata.is_dir() && metadata.uid() == unsafe { libc::geteuid() };
        if !owned {
            return Err(format!(
                "The single-instance folder {} is not a folder owned by this user.",
                dir.display()
            ));
        }
        Ok(())
    }

    pub(super) fn acquire(
        ipc_dir: &Path,
        name: &str,
        message: &SecondInstanceMessage,
    ) -> Result<Acquired, String> {
        let path = endpoint_path(ipc_dir, name);
        prepare_socket_dir(&path)?;
        if try_connect(&path, message)? {
            return Ok(Acquired::Forwarded);
        }
        // Nobody is listening, so the file is what an earlier instance left behind.
        let _ = std::fs::remove_file(&path);
        match UnixListener::bind(&path) {
            Ok(listener) => {
                if let Err(error) =
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                {
                    let _ = std::fs::remove_file(&path);
                    return Err(format!(
                        "Failed to protect the single-instance socket: {error}"
                    ));
                }
                Ok(Acquired::Primary(LockedEndpoint::new(
                    Listener::Local(listener),
                    path,
                    String::new(),
                )))
            }
            Err(error) => {
                // Another process bound the socket between the connect and the
                // bind, so it owns the identifier now; the launch goes to it.
                let deadline = Instant::now() + CONNECT_DEADLINE;
                loop {
                    if try_connect(&path, message)? {
                        return Ok(Acquired::Forwarded);
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(RETRY_INTERVAL);
                }
                Err(format!(
                    "Failed to start the single-instance listener at {}: {error}",
                    path.display()
                ))
            }
        }
    }

    /// Hands the launch to a listener on `path`; `false` when nobody is listening.
    fn try_connect(path: &Path, message: &SecondInstanceMessage) -> Result<bool, String> {
        match UnixStream::connect(path) {
            Ok(mut stream) => {
                let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
                let encoded = encode_message("", message)?;
                stream.write_all(&encoded).map_err(|error| {
                    format!("Failed to hand the launch to the running instance: {error}")
                })?;
                Ok(true)
            }
            // A missing or refused socket means the previous owner is gone.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(format!(
                "Failed to reach the running instance at {}: {error}",
                path.display()
            )),
        }
    }
}

#[cfg(not(any(windows, unix)))]
mod platform {
    use super::{LockedEndpoint, SecondInstanceMessage};
    use std::path::Path;

    pub(super) enum Acquired {
        Primary(LockedEndpoint),
        Forwarded,
    }

    pub(super) fn acquire(
        _ipc_dir: &Path,
        _name: &str,
        _message: &SecondInstanceMessage,
    ) -> Result<Acquired, String> {
        Err("Single-instance launching is not supported on this platform.".to_string())
    }
}

#[cfg(test)]
mod tests;
