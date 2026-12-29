//! Unit tests for local endpoint transport, path shortening and token files.

use super::*;

fn test_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tterm-le-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("the test folder must be writable");
    dir
}

#[cfg(unix)]
fn fresh_dir() -> PathBuf {
    PathBuf::from(format!("/tmp/tterm-le-{}", uuid::Uuid::new_v4()))
}

#[cfg(not(unix))]
fn fresh_dir() -> PathBuf {
    std::env::temp_dir().join(format!("tterm-le-{}", uuid::Uuid::new_v4()))
}

fn test_files(prefix: &str) -> EndpointFileNames {
    EndpointFileNames::new(
        format!("{prefix}.mcp.sock"),
        format!("{prefix}.mcp.json"),
        format!("{prefix}.mcp.token"),
    )
}

/// A folder path of exactly `len` bytes. `socket_path` measures the path
/// before it binds anything, so the test needs no such folder on disk.
#[cfg(unix)]
fn folder_of(len: usize) -> PathBuf {
    let prefix = "/tmp/";
    PathBuf::from(format!("{prefix}{}", "a".repeat(len - prefix.len())))
}

/// The length of the path as a Unix socket address holds it.
#[cfg(unix)]
fn socket_path_bytes(path: &Path) -> usize {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().len()
}

#[test]
fn an_endpoint_round_trips_under_caller_file_names() {
    let dir = fresh_dir();
    let files = test_files("round");
    let mut endpoint = listen(&dir, "round", &files).expect("the endpoint must listen");
    let endpoint_path = endpoint.path().to_path_buf();
    #[cfg(windows)]
    let token_path = endpoint
        .token_path()
        .expect("the endpoint publishes a token file")
        .to_path_buf();
    assert!(
        endpoint_path.exists(),
        "the endpoint file must be published"
    );
    #[cfg(windows)]
    assert_eq!(endpoint.token().len(), TOKEN_BYTES * 2);
    #[cfg(unix)]
    assert!(endpoint.token().is_empty());

    let connection = connect(&dir, "round", &files).expect("the client must connect");
    #[cfg(windows)]
    assert_eq!(connection.token(), endpoint.token());
    #[cfg(unix)]
    assert!(connection.token().is_empty());
    let accepted = endpoint.accept().expect("the endpoint must accept");
    drop(connection);
    drop(accepted);
    assert!(endpoint.take_listener().is_some());
    drop(endpoint);
    assert!(!endpoint_path.exists(), "the endpoint file must be removed");
    #[cfg(windows)]
    assert!(!token_path.exists(), "the token file must be removed");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn endpoint_permissions_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let dir = fresh_dir();
    let files = test_files("perm");
    let endpoint = listen(&dir, "perm", &files).expect("the endpoint must listen");
    let dir_mode = std::fs::metadata(&dir)
        .expect("the endpoint folder exists")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    let socket_mode = std::fs::metadata(endpoint.path())
        .expect("the socket exists")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(socket_mode, 0o600);
    drop(endpoint);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_token_file_is_owner_only_and_round_trips() {
    let dir = test_dir();
    let path = dir.join("token");
    let token = new_token(TOKEN_BYTES);
    assert_eq!(token.len(), TOKEN_BYTES * 2);
    write_token_file(&path, &token).expect("the token file must be written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mode = std::fs::metadata(&path)
            .expect("the token file exists")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    assert!(path.exists());
    assert_eq!(read_token_file(&path).expect("the token reads back"), token);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wrong_token_file_is_refused() {
    let dir = test_dir();
    let path = dir.join("wrong.token");
    std::fs::write(&path, "not-a-token\n").expect("the test can write the token file");
    assert!(read_token_file(&path).is_err());
    std::fs::write(&path, "\n").expect("the test can write the token file");
    assert!(read_token_file(&path).is_err());
    let missing = dir.join("missing.token");
    assert!(read_token_file(&missing).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn connecting_with_a_wrong_token_file_is_refused() {
    let dir = test_dir();
    let files = test_files("wrong");
    std::fs::write(dir.join(&files.windows_token), "not-a-token\n")
        .expect("the test can write the wrong token file");
    std::fs::write(dir.join(&files.windows_endpoint), "9\n")
        .expect("the test can write the endpoint file");
    assert!(connect(&dir, "wrong", &files).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn connections_from_another_uid_are_refused() {
    use std::os::unix::net::UnixStream;

    let (local, _peer) = UnixStream::pair().expect("the test can pair two sockets");
    let stream = AcceptedStream::Local(local);
    stream.verify_peer_uid().expect("the same user must pass");
    let AcceptedStream::Local(socket) = &stream;
    verify_peer_uid_matches(socket, current_uid()).expect("the current uid matches");
    assert!(
        verify_peer_uid_matches(socket, current_uid().wrapping_add(1)).is_err(),
        "a different uid must be refused"
    );
}

#[cfg(windows)]
#[test]
fn the_loopback_listener_uses_127_0_0_1_only() {
    use std::net::{IpAddr, Ipv4Addr};

    let listener = bind_loopback().expect("the loopback listener must bind");
    let address = listener.local_addr().expect("the listener has an address");
    assert_eq!(address.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_ne!(address.port(), 0);
    let port = loopback_port(&listener).expect("the listener reports its port");
    assert_eq!(port, address.port());
    let stream = connect_loopback(port, CONNECT_TIMEOUT).expect("loopback must connect");
    let (accepted, _) = listener.accept().expect("the listener must accept");
    drop(stream);
    drop(accepted);
}

#[cfg(unix)]
#[test]
fn shortened_socket_names_are_stable_and_distinct() {
    // FNV-1a's published vectors pin the algorithm, so an edit cannot silently
    // move every socket an installed app already bound.
    assert_eq!(hash_name(""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(hash_name("a"), 0xaf63_dc4c_8601_ec8c);
    assert_ne!(hash_name("a"), hash_name("b"));
    assert_ne!(hash_name("ab"), hash_name("ba"));
    let dir = Path::new("/tmp/example");
    assert_eq!(hash_pair(dir, "a"), hash_pair(dir, "a"));
    assert_ne!(hash_pair(dir, "a"), hash_pair(dir, "b"));
    // The separator keeps a folder and a name from running together.
    assert_ne!(
        hash_pair(Path::new("/tmp/a"), "bc"),
        hash_pair(Path::new("/tmp/ab"), "c")
    );
    assert_ne!(
        hash_pair(Path::new("/tmp/a"), "b"),
        hash_pair(Path::new("/tmp/b"), "a")
    );
}

#[cfg(unix)]
#[test]
fn a_socket_path_shortens_before_it_leaves_the_folder() {
    let name = "com.example.app.check-0123456789abcdef";
    let temp_root = Path::new("/tmp/other");
    let plain_file_name = format!("single-instance-{name}.sock");

    // Room for the readable name.
    let roomy = folder_of(30);
    let plain = socket_path(&roomy, name, &plain_file_name, temp_root);
    assert_eq!(plain, roomy.join(&plain_file_name));

    // A macOS `$TMPDIR` worth of folder leaves room for the hash only.
    let tight = folder_of(70);
    let shortened = socket_path(&tight, name, &plain_file_name, temp_root);
    assert_eq!(
        shortened,
        tight.join(format!("si-{:016x}.sock", hash_name(name)))
    );

    // Not even the hash fits, so the socket moves to the temporary folder.
    let crowded = folder_of(120);
    let pair = hash_pair(&crowded, name);
    let shared = socket_path(&crowded, name, &plain_file_name, temp_root);
    assert_eq!(shared, temp_root.join(format!("tterm-si-{pair:016x}.sock")));

    // A temporary folder that is too long as well leaves only the private
    // folder in `/tmp`, which is short by construction.
    let long_root = folder_of(120);
    let private = socket_path(&crowded, name, &plain_file_name, &long_root);
    assert_eq!(private, private_dir().join(format!("si-{pair:016x}.sock")));

    for path in [plain, shortened, shared, private] {
        assert!(
            socket_path_bytes(&path) <= MAX_SOCKET_PATH_BYTES,
            "{} is {} bytes, over the socket limit",
            path.display(),
            socket_path_bytes(&path)
        );
    }
}

#[cfg(unix)]
#[test]
fn a_caller_supplied_plain_socket_name_is_kept_when_it_fits() {
    let dir = folder_of(30);
    let name = "com.example.app";
    let file_name = format!("{name}.mcp.sock");
    let path = socket_path(&dir, name, &file_name, Path::new("/tmp/other"));
    assert_eq!(path, dir.join(file_name));
}

#[cfg(unix)]
#[test]
fn the_private_fallback_folder_must_be_a_real_folder_of_ours() {
    let dir = test_dir();
    verify_private_dir(&dir).expect("a folder the test made is ours");
    let link = dir.join("link");
    std::os::unix::fs::symlink(&dir, &link).expect("the test can create a symlink");
    assert!(
        verify_private_dir(&link).is_err(),
        "a symlink must not be trusted as the private folder"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
