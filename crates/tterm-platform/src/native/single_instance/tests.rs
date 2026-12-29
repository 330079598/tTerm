//! Unit tests for the single-instance lock and its launch forwarding.

use super::*;
#[cfg(unix)]
use crate::native::local_endpoint;
#[cfg(unix)]
use std::io::Write;

fn test_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tterm-single-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("the test folder must be writable");
    dir
}

fn identifier(label: &str) -> String {
    format!("tterm-single-test-{label}-{}", uuid::Uuid::new_v4())
}

fn acquire(identifier: &str, dir: &Path, args: &[&str], cwd: &str) -> SingleInstanceOutcome {
    let args = args.iter().map(|arg| arg.to_string()).collect();
    acquire_single_instance(identifier, dir, args, cwd.to_string())
        .expect("the lock must be available")
}

/// The length of the path as a Unix socket address holds it.
#[cfg(unix)]
fn socket_path_bytes(path: &Path) -> usize {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().len()
}

fn primary(identifier: &str, dir: &Path) -> SingleInstanceGuard {
    match acquire(identifier, dir, &["tterm"], "/tmp") {
        SingleInstanceOutcome::Primary(guard) => guard,
        SingleInstanceOutcome::Forwarded => panic!("the first acquire must be primary"),
    }
}

fn is_forwarded(outcome: SingleInstanceOutcome) -> bool {
    matches!(outcome, SingleInstanceOutcome::Forwarded)
}

/// Whether the kernel holds `socket` in non-blocking mode, read through `fcntl`
/// so the answer never depends on timing.
#[cfg(unix)]
fn is_nonblocking(socket: &std::os::unix::net::UnixStream) -> bool {
    use std::os::unix::io::AsRawFd;

    // SAFETY: `socket` owns a live descriptor and `F_GETFL` only reads its flags.
    let flags = unsafe { libc::fcntl(socket.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "the test must be able to read the socket flags");
    flags & libc::O_NONBLOCK != 0
}

fn receive(receiver: &mut mpsc::UnboundedReceiver<SecondInstanceMessage>) -> SecondInstanceMessage {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("a test runtime");
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), receiver.recv())
            .await
            .expect("the forwarded launch must arrive")
            .expect("the primary must still listen")
    })
}

#[test]
fn the_first_acquire_owns_the_endpoint() {
    let dir = test_dir();
    let id = identifier("first");
    let mut guard = primary(&id, &dir);
    let path = guard.endpoint_path().to_path_buf();
    assert!(path.exists(), "the endpoint file must be published");
    assert!(guard.take_receiver().is_some());
    assert!(guard.take_receiver().is_none());
    drop(guard);
    assert!(!path.exists(), "the endpoint file must be removed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_acquire_forwards_the_exact_launch() {
    let dir = test_dir();
    let id = identifier("forward");
    let mut guard = primary(&id, &dir);
    let mut receiver = guard
        .take_receiver()
        .expect("the primary receives launches");
    let args = vec![
        "tterm".to_string(),
        r#"C:\Users\someone 用户\a "quoted" folder"#.to_string(),
        "--flag=a b".to_string(),
        "line\nbreak".to_string(),
        String::new(),
        "中文".to_string(),
    ];
    let cwd = r#"C:\Users\someone 用户\projects "x""#.to_string();
    let outcome = acquire_single_instance(&id, &dir, args.clone(), cwd.clone())
        .expect("the second instance forwards its launch");
    assert!(is_forwarded(outcome));
    assert_eq!(
        receive(&mut receiver),
        SecondInstanceMessage {
            args: args.clone(),
            cwd: cwd.clone(),
        }
    );
    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A socket a listener accepted must be made blocking before its first read:
/// macOS may pass the listener's non-blocking flag on, Linux usually does not.
#[cfg(unix)]
#[test]
fn an_inherited_nonblocking_stream_is_made_blocking_before_it_is_read() {
    let timeout = Duration::from_secs(30);
    let message = SecondInstanceMessage {
        args: vec!["delayed".to_string()],
        cwd: "/delayed".to_string(),
    };
    let encoded = encode_message("", &message).expect("the launch encodes");
    let (receiver, mut writer) =
        std::os::unix::net::UnixStream::pair().expect("the test can pair two sockets");
    receiver
        .set_nonblocking(true)
        .expect("the test can make the receiver non-blocking");
    let mut stream = local_endpoint::AcceptedStream::Local(receiver);
    stream
        .set_blocking_with_timeouts(timeout)
        .expect("the paired socket accepts blocking mode and timeouts");

    let local_endpoint::AcceptedStream::Local(socket) = &stream;
    assert!(
        !is_nonblocking(socket),
        "the accepted stream must be blocking before it is read"
    );
    assert_eq!(
        socket
            .read_timeout()
            .expect("the test must read the read timeout back"),
        Some(timeout)
    );
    assert_eq!(
        socket
            .write_timeout()
            .expect("the test must read the write timeout back"),
        Some(timeout)
    );

    // The handshake, not a sleep, starts the read before the write, so only a
    // blocking read can receive the launch.
    let (started_sender, started_receiver) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        started_sender
            .send(())
            .expect("the test still waits for the read");
        read_message(&mut stream)
    });
    started_receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("the reader must start before the write");
    writer
        .write_all(&encoded)
        .expect("the writer must reach the blocking reader");
    let received = reader
        .join()
        .expect("the reader must finish")
        .expect("the delayed launch must decode");
    assert!(received.token.is_empty());
    assert_eq!(received.message, message);
}

/// A launch written and closed before the listener accepts it must still arrive.
///
/// macOS refuses the timeouts on such a stream, so the reader falls back to the
/// bytes already queued instead of dropping the launch.
#[cfg(unix)]
#[test]
fn a_launch_written_before_the_accept_is_still_read() {
    use std::os::unix::net::{UnixListener, UnixStream};

    // Keep the folder short: macOS holds a socket path in 103 bytes, and a long
    // `$TMPDIR` would push the endpoint into a fallback folder that does not
    // exist here.
    let dir = PathBuf::from(format!("/tmp/tterm-early-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("the test folder must be writable");
    let path = local_endpoint::socket_path(
        &dir,
        "early",
        "single-instance-early.sock",
        Path::new("/tmp"),
    );
    let listener = UnixListener::bind(&path).expect("the test can listen");
    let message = SecondInstanceMessage {
        args: vec!["early".to_string()],
        cwd: "/early".to_string(),
    };
    let encoded = encode_message("", &message).expect("the launch encodes");
    let mut writer = UnixStream::connect(&path).expect("the test can reach the listener");
    writer.write_all(&encoded).expect("the launch is queued");
    // The case under test is the client closing before the accept, not after.
    drop(writer);
    let (socket, _) = listener
        .accept()
        .expect("the closed connection is still accepted");

    let mut stream = local_endpoint::AcceptedStream::Local(socket);
    stream
        .set_blocking_with_timeouts(IO_TIMEOUT)
        .expect("the stream must stay readable");
    let received = read_message(&mut stream).expect("the queued launch must still arrive");
    assert!(received.token.is_empty());
    assert_eq!(received.message, message);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dropping_the_guard_releases_the_identifier() {
    let dir = test_dir();
    let id = identifier("release");
    let guard = primary(&id, &dir);
    drop(guard);
    let again = acquire(&id, &dir, &["tterm"], "/tmp");
    match again {
        SingleInstanceOutcome::Primary(mut guard) => {
            assert!(guard.take_receiver().is_some());
        }
        SingleInstanceOutcome::Forwarded => panic!("the lock must be free again"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn different_identifiers_do_not_collide() {
    let dir = test_dir();
    let first_id = format!("com.stone.tTerm.check-{}", uuid::Uuid::new_v4());
    let second_id = format!("com.stone.tTerm.gpui-dev.check-{}", uuid::Uuid::new_v4());
    let mut first = primary(&first_id, &dir);
    let mut second = primary(&second_id, &dir);
    assert_ne!(first.endpoint_path(), second.endpoint_path());
    let mut first_receiver = first.take_receiver().expect("the first primary listens");
    let mut second_receiver = second.take_receiver().expect("the second primary listens");
    assert!(is_forwarded(acquire(&first_id, &dir, &["first"], "/first")));
    assert!(is_forwarded(acquire(
        &second_id,
        &dir,
        &["second"],
        "/second"
    )));
    assert_eq!(receive(&mut first_receiver).args, vec!["first"]);
    assert_eq!(receive(&mut second_receiver).args, vec!["second"]);
    drop(first);
    drop(second);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn endpoint_names_keep_identifiers_apart() {
    let release = "com.stone.tTerm";
    assert_eq!(endpoint_name(release), release.to_ascii_lowercase());
    assert_ne!(
        endpoint_name(release),
        endpoint_name(&format!("{release}.gpui-dev"))
    );
    assert_ne!(endpoint_name("a/b"), endpoint_name("a-b"));
    assert_eq!(endpoint_name("A B"), "a_20b");
    assert_eq!(endpoint_name("   "), "default");
    assert_eq!(
        endpoint_name(&format!("{release}.check-1")),
        format!("{release}.check-1").to_ascii_lowercase()
    );
}

/// A folder as deep as a macOS `$TMPDIR` plus a long identifier, where the
/// readable socket name no longer fits a `sun_path`.
#[cfg(unix)]
#[test]
fn a_deep_folder_still_owns_one_socket_and_forwards_to_it() {
    let dir = std::env::temp_dir().join(format!("tterm-single-{}", "d".repeat(64)));
    std::fs::create_dir_all(&dir).expect("the test folder must be writable");
    let id = identifier("deep");
    let mut guard = primary(&id, &dir);
    let path = guard.endpoint_path().to_path_buf();
    assert!(
        socket_path_bytes(&path) <= local_endpoint::MAX_SOCKET_PATH_BYTES,
        "{} is {} bytes, over the socket limit",
        path.display(),
        socket_path_bytes(&path)
    );
    assert!(path.exists(), "the endpoint file must be published");
    let mut receiver = guard
        .take_receiver()
        .expect("the primary receives launches");
    assert!(is_forwarded(acquire(&id, &dir, &["second"], "/second")));
    assert_eq!(receive(&mut receiver).args, vec!["second"]);
    drop(guard);
    assert!(!path.exists(), "the endpoint file must be removed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wire_messages_round_trip_every_byte() {
    let message = SecondInstanceMessage {
        args: vec![
            "plain".to_string(),
            "with spaces".to_string(),
            r#"with "quotes""#.to_string(),
            "中文 path".to_string(),
            "line\nbreak".to_string(),
            String::new(),
        ],
        cwd: r#"C:\Users\someone 用户\工作"#.to_string(),
    };
    let encoded = encode_message("token-123", &message).expect("the launch encodes");
    let decoded = decode_message(&encoded).expect("the launch decodes");
    assert_eq!(decoded.token, "token-123");
    assert_eq!(decoded.message, message);
    assert!(decode_message(b"not a launch").is_none());
    assert!(decode_message(&encoded[..encoded.len() - 1]).is_none());
}
