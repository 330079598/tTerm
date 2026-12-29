//! Local endpoint transport shared by the single-instance lock and MCP.
//!
//! Unix endpoints are domain sockets in the IPC folder, with a deterministic
//! path shortening ladder for long `sun_path` limits. Windows endpoints are
//! loopback listeners published as a port file and a token file readable only
//! by the current user. Every listener is bound for the current user only.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The number of random bytes in a general-purpose endpoint token.
pub const TOKEN_BYTES: usize = 32;
/// How long a loopback connect may take before the endpoint is considered gone.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// File names an endpoint publishes inside its IPC folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointFileNames {
    /// The Unix socket file name before any shortening, such as `<id>.mcp.sock`.
    pub unix_socket: String,
    /// The Windows endpoint file name that publishes the loopback port.
    pub windows_endpoint: String,
    /// The Windows token file name that holds the connection token.
    pub windows_token: String,
}

impl EndpointFileNames {
    /// Builds the file-name set for one named local endpoint.
    pub fn new(
        unix_socket: impl Into<String>,
        windows_endpoint: impl Into<String>,
        windows_token: impl Into<String>,
    ) -> Self {
        Self {
            unix_socket: unix_socket.into(),
            windows_endpoint: windows_endpoint.into(),
            windows_token: windows_token.into(),
        }
    }
}

/// A local socket listener for the current platform.
pub enum Listener {
    #[cfg(windows)]
    Loopback(std::net::TcpListener),
    #[cfg(unix)]
    Local(std::os::unix::net::UnixListener),
}

/// One connection on a local endpoint.
pub enum AcceptedStream {
    #[cfg(windows)]
    Loopback(std::net::TcpStream),
    #[cfg(unix)]
    Local(std::os::unix::net::UnixStream),
}

impl Listener {
    /// Accepts nothing while `nonblocking`, so a listener thread can notice shutdown.
    pub fn set_nonblocking(&self, nonblocking: bool) -> std::io::Result<()> {
        match self {
            #[cfg(windows)]
            Listener::Loopback(listener) => listener.set_nonblocking(nonblocking),
            #[cfg(unix)]
            Listener::Local(listener) => listener.set_nonblocking(nonblocking),
        }
    }

    /// Accepts one connection without checking its owner.
    pub fn accept(&self) -> std::io::Result<AcceptedStream> {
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

    /// Accepts one connection, refusing a peer from another user on Unix.
    pub fn accept_verified(&self) -> Result<AcceptedStream, String> {
        let stream = self
            .accept()
            .map_err(|error| format!("Failed to accept a local endpoint connection: {error}"))?;
        stream.verify_peer_uid()?;
        Ok(stream)
    }
}

impl AcceptedStream {
    /// Makes the stream blocking and bounds each read and write with `timeout`.
    ///
    /// A Unix listener can pass its non-blocking flag to accepted sockets, macOS
    /// more often than Linux, so the flag is cleared first. macOS then refuses
    /// both timeouts once the peer has closed; the launch is already queued, so
    /// a non-blocking read returns it instead of dropping it.
    pub fn set_blocking_with_timeouts(&self, timeout: Duration) -> std::io::Result<()> {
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

    /// Refuses a Unix connection whose peer uid is not this process's user.
    ///
    /// Windows connections authenticate with the token in their first frame, so
    /// this check has nothing to add there.
    pub fn verify_peer_uid(&self) -> Result<(), String> {
        #[cfg(unix)]
        {
            match self {
                AcceptedStream::Local(stream) => verify_peer_uid_matches(stream, current_uid()),
            }
        }
        #[cfg(windows)]
        {
            let _ = self;
            Ok(())
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = self;
            Err("Local endpoints are not supported on this platform.".to_string())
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

/// A listening local endpoint owned by this process.
pub struct LocalEndpoint {
    listener: Option<Listener>,
    path: PathBuf,
    token: String,
    token_path: Option<PathBuf>,
}

impl LocalEndpoint {
    /// The endpoint file another process connects through.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The token a Windows client must present in its first frame.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// The file holding the Windows token, when the endpoint publishes one.
    pub fn token_path(&self) -> Option<&Path> {
        self.token_path.as_deref()
    }

    /// Accepts one connection, refusing a peer from another user on Unix.
    pub fn accept(&self) -> Result<AcceptedStream, String> {
        let listener = self
            .listener
            .as_ref()
            .ok_or_else(|| "The local endpoint listener was already taken.".to_string())?;
        listener.accept_verified()
    }

    /// Takes the listener, for example to run it on a dedicated thread.
    pub fn take_listener(&mut self) -> Option<Listener> {
        self.listener.take()
    }
}

impl Drop for LocalEndpoint {
    fn drop(&mut self) {
        // The listener closes first so no client can connect while the files
        // are being removed.
        self.listener.take();
        let _ = std::fs::remove_file(&self.path);
        if let Some(token_path) = &self.token_path {
            let _ = std::fs::remove_file(token_path);
        }
    }
}

/// A connection to a published local endpoint.
pub struct LocalConnection {
    stream: AcceptedStream,
    token: String,
}

impl LocalConnection {
    /// The stream connected to the endpoint.
    pub fn stream(&self) -> &AcceptedStream {
        &self.stream
    }

    /// Takes the stream, dropping the connection metadata.
    pub fn into_stream(self) -> AcceptedStream {
        self.stream
    }

    /// The token a Windows client must present in its first frame.
    pub fn token(&self) -> &str {
        &self.token
    }
}

/// Binds a local endpoint for this user under caller-supplied file names.
#[cfg(unix)]
pub fn listen(
    ipc_dir: &Path,
    name: &str,
    files: &EndpointFileNames,
) -> Result<LocalEndpoint, String> {
    use std::os::unix::net::UnixListener;

    let path = socket_path(ipc_dir, name, &files.unix_socket, &std::env::temp_dir());
    prepare_socket_dir(&path)?;
    // Refuse a live endpoint before removing a stale socket file, so a second
    // listener never replaces an owner that is still accepting connections.
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        return Err(format!(
            "A local endpoint is already listening at {}.",
            path.display()
        ));
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|error| {
        format!(
            "Failed to start the local endpoint listener at {}: {error}",
            path.display()
        )
    })?;
    if let Err(error) = set_owner_only_permissions(&path) {
        let _ = std::fs::remove_file(&path);
        return Err(format!(
            "Failed to protect the local endpoint socket: {error}"
        ));
    }
    Ok(LocalEndpoint {
        listener: Some(Listener::Local(listener)),
        path,
        token: String::new(),
        token_path: None,
    })
}

/// Connects to a local endpoint published under caller-supplied file names.
#[cfg(unix)]
pub fn connect(
    ipc_dir: &Path,
    name: &str,
    files: &EndpointFileNames,
) -> Result<LocalConnection, String> {
    let path = socket_path(ipc_dir, name, &files.unix_socket, &std::env::temp_dir());
    let stream = std::os::unix::net::UnixStream::connect(&path).map_err(|error| {
        format!(
            "Failed to reach the local endpoint at {}: {error}",
            path.display()
        )
    })?;
    Ok(LocalConnection {
        stream: AcceptedStream::Local(stream),
        token: String::new(),
    })
}

/// Binds a local endpoint for this user under caller-supplied file names.
#[cfg(windows)]
pub fn listen(
    ipc_dir: &Path,
    _name: &str,
    files: &EndpointFileNames,
) -> Result<LocalEndpoint, String> {
    std::fs::create_dir_all(ipc_dir).map_err(|error| {
        format!(
            "Failed to prepare the local endpoint folder {}: {error}",
            ipc_dir.display()
        )
    })?;
    let listener = bind_loopback()
        .map_err(|error| format!("Failed to start the local endpoint listener: {error}"))?;
    let port = loopback_port(&listener)
        .map_err(|error| format!("Failed to read the local endpoint port: {error}"))?;
    let token = new_token(TOKEN_BYTES);
    let path = ipc_dir.join(&files.windows_endpoint);
    let token_path = ipc_dir.join(&files.windows_token);
    write_token_file(&token_path, &token)?;
    if let Err(error) = write_port_file(&path, port) {
        let _ = std::fs::remove_file(&token_path);
        return Err(error);
    }
    Ok(LocalEndpoint {
        listener: Some(Listener::Loopback(listener)),
        path,
        token,
        token_path: Some(token_path),
    })
}

/// Connects to a local endpoint published under caller-supplied file names.
#[cfg(windows)]
pub fn connect(
    ipc_dir: &Path,
    _name: &str,
    files: &EndpointFileNames,
) -> Result<LocalConnection, String> {
    let token_path = ipc_dir.join(&files.windows_token);
    let token = read_token_file(&token_path)?;
    let endpoint_path = ipc_dir.join(&files.windows_endpoint);
    let port = read_port_file(&endpoint_path).ok_or_else(|| {
        format!(
            "Failed to read the local endpoint port from {}.",
            endpoint_path.display()
        )
    })?;
    let stream = connect_loopback(port, CONNECT_TIMEOUT).map_err(|error| {
        format!("Failed to connect to the local endpoint on 127.0.0.1:{port}: {error}")
    })?;
    Ok(LocalConnection {
        stream: AcceptedStream::Loopback(stream),
        token,
    })
}

/// Reports that local endpoints are unavailable on this platform.
#[cfg(not(any(unix, windows)))]
pub fn listen(
    _ipc_dir: &Path,
    _name: &str,
    _files: &EndpointFileNames,
) -> Result<LocalEndpoint, String> {
    Err("Local endpoints are not supported on this platform.".to_string())
}

/// Reports that local endpoints are unavailable on this platform.
#[cfg(not(any(unix, windows)))]
pub fn connect(
    _ipc_dir: &Path,
    _name: &str,
    _files: &EndpointFileNames,
) -> Result<LocalConnection, String> {
    Err("Local endpoints are not supported on this platform.".to_string())
}

/// Creates a lowercase hexadecimal token from fresh random UUID bytes.
///
/// `token_bytes` is the number of random bytes, and the result has twice that
/// many hexadecimal characters.
pub fn new_token(token_bytes: usize) -> String {
    let mut token = String::with_capacity(token_bytes * 2);
    while token.len() < token_bytes * 2 {
        let uuid = uuid::Uuid::new_v4();
        for byte in uuid.as_bytes() {
            token.push(hex_digit(byte >> 4));
            token.push(hex_digit(byte & 0x0f));
        }
    }
    token.truncate(token_bytes * 2);
    token
}

fn hex_digit(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        _ => (b'a' + (nibble - 10)) as char,
    }
}

fn is_valid_endpoint_token(token: &str) -> bool {
    token.len() == TOKEN_BYTES * 2
        && token
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Writes a token file readable only by the current user.
pub fn write_token_file(path: &Path, token: &str) -> Result<(), String> {
    if !is_valid_endpoint_token(token) {
        return Err(format!(
            "The endpoint token for {} is not valid.",
            path.display()
        ));
    }
    write_private_file(path, &format!("{token}\n"))
}

/// Reads and validates a token file.
pub fn read_token_file(path: &Path) -> Result<String, String> {
    let contents = std::fs::read_to_string(path).map_err(|error| {
        format!(
            "Failed to read the endpoint token file {}: {error}",
            path.display()
        )
    })?;
    let token = contents.trim();
    if !is_valid_endpoint_token(token) {
        return Err(format!(
            "The endpoint token file {} does not hold a valid token.",
            path.display()
        ));
    }
    Ok(token.to_string())
}

fn write_private_file(path: &Path, contents: &str) -> Result<(), String> {
    std::fs::write(path, contents)
        .map_err(|error| format!("Failed to write {}: {error}", path.display()))?;
    if let Err(error) = set_owner_only_permissions(path) {
        let _ = std::fs::remove_file(path);
        return Err(format!("Failed to protect {}: {error}", path.display()));
    }
    Ok(())
}

/// Binds an IPv4 loopback listener on an ephemeral port.
#[cfg(windows)]
pub fn bind_loopback() -> std::io::Result<std::net::TcpListener> {
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
}

/// Reads the port from a loopback listener.
#[cfg(windows)]
pub fn loopback_port(listener: &std::net::TcpListener) -> std::io::Result<u16> {
    listener.local_addr().map(|address| address.port())
}

/// Connects to a loopback port within `timeout`.
#[cfg(windows)]
pub fn connect_loopback(port: u16, timeout: Duration) -> std::io::Result<std::net::TcpStream> {
    let address = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port));
    std::net::TcpStream::connect_timeout(&address, timeout)
}

/// Writes a one-line port file readable only by the current user.
#[cfg(windows)]
pub fn write_port_file(path: &Path, port: u16) -> Result<(), String> {
    write_private_file(path, &format!("{port}\n"))
}

/// Reads a one-line port file.
#[cfg(windows)]
pub fn read_port_file(path: &Path) -> Option<u16> {
    let contents = std::fs::read_to_string(path).ok()?;
    contents.lines().next()?.trim().parse().ok()
}

/// Writes the `{token}\n{port}\n` file the single-instance endpoint uses.
#[cfg(windows)]
pub fn write_port_token_file(path: &Path, token: &str, port: u16) -> std::io::Result<()> {
    std::fs::write(path, format!("{token}\n{port}\n"))
}

/// Reads the `{token}\n{port}\n` file the single-instance endpoint uses.
#[cfg(windows)]
pub fn read_port_token_file(path: &Path) -> Option<(String, u16)> {
    let contents = std::fs::read_to_string(path).ok()?;
    let mut lines = contents.lines();
    let token = lines.next()?.trim();
    let port = lines.next()?.trim().parse().ok()?;
    (!token.is_empty()).then(|| (token.to_string(), port))
}

/// The longest socket path bound here, which leaves a margin under the
/// shortest `sun_path` in use: macOS keeps 103 bytes and Linux 107.
#[cfg(unix)]
pub const MAX_SOCKET_PATH_BYTES: usize = 100;
/// The folder of last resort, short even when the temporary folder the
/// system reports is not.
#[cfg(unix)]
const PRIVATE_ROOT: &str = "/tmp";
/// The 64-bit FNV-1a basis and prime, so a shortened name is stable across
/// launches without another dependency.
#[cfg(unix)]
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
#[cfg(unix)]
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Picks the socket path for a caller-supplied file name, shortening it while
/// the kernel would refuse it.
///
/// A macOS `$TMPDIR` plus a long user name or an identifier such as
/// `com.example.app.check-1` already fills most of the 103 bytes a `sun_path`
/// holds, so binding next to the data is not always possible. Each step below
/// trades context for room and stays deterministic, so a second launch looks
/// where the owner bound.
#[cfg(unix)]
pub fn socket_path(ipc_dir: &Path, name: &str, file_name: &str, temp_root: &Path) -> PathBuf {
    let plain = ipc_dir.join(file_name);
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
#[cfg(unix)]
fn fits_socket_path(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().len() <= MAX_SOCKET_PATH_BYTES
}

/// A stable hash of the identifier alone, so two identifiers in one folder
/// keep two sockets.
#[cfg(unix)]
pub fn hash_name(name: &str) -> u64 {
    fnv1a(&[name.as_bytes()])
}

/// A stable hash of the folder and the identifier, so identifiers that meet
/// only in the shared temporary folder keep two sockets as well.
#[cfg(unix)]
pub fn hash_pair(ipc_dir: &Path, name: &str) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    // The NUL separator keeps a folder and a name from running together.
    fnv1a(&[ipc_dir.as_os_str().as_bytes(), b"\0", name.as_bytes()])
}

/// 64-bit FNV-1a over `parts`, hashed as they are concatenated.
#[cfg(unix)]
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
/// The socket inside it is removed when the endpoint drops; the folder stays,
/// so the next launch reuses it.
#[cfg(unix)]
pub fn private_dir() -> PathBuf {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let uid = unsafe { libc::geteuid() };
    Path::new(PRIVATE_ROOT).join(format!("tterm-{uid}"))
}

/// Creates the folder the socket is bound in and, before binding in the
/// `/tmp` fallback, proves that folder is ours.
#[cfg(unix)]
pub fn prepare_socket_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;

    let Some(dir) = path.parent() else {
        return Ok(());
    };
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|error| {
            format!(
                "Failed to prepare the local endpoint folder {}: {error}",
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
#[cfg(unix)]
pub fn verify_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let metadata = std::fs::symlink_metadata(dir).map_err(|error| {
        format!(
            "Failed to inspect the local endpoint folder {}: {error}",
            dir.display()
        )
    })?;
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let owned = metadata.is_dir() && metadata.uid() == unsafe { libc::geteuid() };
    if !owned {
        return Err(format!(
            "The local endpoint folder {} is not a folder owned by this user.",
            dir.display()
        ));
    }
    Ok(())
}

/// Restricts a file to its owner: mode 0600 on Unix, a current-user DACL on
/// Windows.
#[cfg(unix)]
pub fn set_owner_only_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| error.to_string())
}

/// Restricts a file to its owner: mode 0600 on Unix, a current-user DACL on
/// Windows.
#[cfg(windows)]
pub fn set_owner_only_permissions(path: &Path) -> Result<(), String> {
    windows_acl::apply_owner_only_dacl(path)
}

/// Reports that owner-only permissions are unavailable on this platform.
#[cfg(not(any(unix, windows)))]
pub fn set_owner_only_permissions(_path: &Path) -> Result<(), String> {
    Err("Local endpoint permissions are not supported on this platform.".to_string())
}

/// The effective uid of this process.
#[cfg(unix)]
fn current_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// Refuses `stream` unless its peer runs as `expected`.
#[cfg(unix)]
fn verify_peer_uid_matches(
    stream: &std::os::unix::net::UnixStream,
    expected: u32,
) -> Result<(), String> {
    let peer = peer_uid(stream)
        .map_err(|error| format!("Failed to read the local endpoint peer user: {error}"))?;
    if peer != expected {
        return Err("The local endpoint connection is from a different user.".to_string());
    }
    Ok(())
}

/// Reads the peer uid from a connected Unix socket.
#[cfg(target_os = "macos")]
fn peer_uid(stream: &std::os::unix::net::UnixStream) -> std::io::Result<u32> {
    use std::os::unix::io::AsRawFd;

    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    // SAFETY: `stream` owns a live descriptor and both pointers are valid for the call.
    let result = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
    if result == 0 {
        Ok(uid)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Reads the peer uid from a connected Unix socket.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn peer_uid(stream: &std::os::unix::net::UnixStream) -> std::io::Result<u32> {
    use std::os::unix::io::AsRawFd;

    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `stream` owns a live descriptor and `credentials` is a sized buffer.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut credentials as *mut libc::ucred as *mut libc::c_void,
            &mut length,
        )
    };
    if result == 0 {
        Ok(credentials.uid)
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Reports that peer credentials are unavailable on other Unix systems.
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "linux", target_os = "android"))
))]
fn peer_uid(_stream: &std::os::unix::net::UnixStream) -> std::io::Result<u32> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "peer credentials are not supported on this platform",
    ))
}

#[cfg(windows)]
mod windows_acl;

#[cfg(test)]
mod tests;
