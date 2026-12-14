//! Behaviour tests for the pure-Rust updater: manifest rules, the real
//! Minisign vector, a local HTTP server and the macOS bundle swap.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinHandle;
use tterm_platform::updates::{DownloadEvent, UpdateProgress, Updates};

use super::manifest::{self, Manifest, PlatformAsset};
use super::*;

/// The platform key the manifests below offer, used instead of the host's.
const TEST_TARGET: &str = "test-target";

/// The base64 body of the test vector's Minisign public key.
const RAW_PUBKEY: &str = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";

/// The same key as a Minisign text box, the shape a `.minisign.pub` file has.
const PUBKEY_BOX: &str = "untrusted comment: minisign public key\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n";

/// The signature of `b"test"` by that key, the shape a `.sig` file has.
const SIGNATURE_TEXT: &str = "untrusted comment: signature from minisign secret key\nRUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\ntrusted comment: timestamp:1633700835\tfile:test\tprehashed\nwLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==\n";

/// The bytes the test vector signs.
const SIGNED_BYTES: &[u8] = b"test";

/// Tauri stores a key inside a base64-encoded text box; this is that shape.
fn tauri_wrapped(text: &str) -> String {
    BASE64.encode(text.as_bytes())
}

/// A manifest with one platform asset, parsed the way a server's answer is.
fn manifest_for(version: &str, url: &str, signature: &str) -> Manifest {
    serde_json::from_value(serde_json::json!({
        "version": version,
        "notes": "Fixes things.",
        "pub_date": "2026-01-02T03:04:05Z",
        "platforms": {
            TEST_TARGET: { "url": url, "signature": signature },
        },
    }))
    .expect("manifest parses")
}

/// The JSON body a release manifest endpoint serves.
fn manifest_body(version: &str, url: &str, signature: &str) -> Vec<u8> {
    serde_json::json!({
        "version": version,
        "notes": "Fixes things.",
        "pub_date": "2026-01-02T03:04:05Z",
        "platforms": {
            TEST_TARGET: { "url": url, "signature": signature },
        },
    })
    .to_string()
    .into_bytes()
}

#[test]
fn newer_versions_are_compared_as_semver() {
    for (current, latest, newer) in [
        ("1.0.0", "1.0.1", true),
        ("1.0.0", "1.0.0", false),
        ("1.0.1", "1.0.0", false),
        ("1.0.0-beta.1", "1.0.0-beta.2", true),
        ("1.0.0-beta.2", "1.0.0", true),
        ("1.0.0", "1.0.0-beta.2", false),
        ("v1.0.0", "v1.0.1", true),
        ("0.9.9", "1.0.0", true),
        ("2.0.0+build.7", "2.0.1", true),
    ] {
        let manifest = manifest_for(latest, "https://example.invalid/app.tar.gz", SIGNATURE_TEXT);
        let release = manifest
            .newer_release(current, &[TEST_TARGET])
            .expect("sound manifest");

        assert_eq!(
            release.is_some(),
            newer,
            "current {current} latest {latest}"
        );
        if let Some(release) = release {
            assert_eq!(release.url, "https://example.invalid/app.tar.gz");
            assert_eq!(release.notes.as_deref(), Some("Fixes things."));
            assert_eq!(release.pub_date.as_deref(), Some("2026-01-02T03:04:05Z"));
        }
    }
}

#[test]
fn a_manifest_without_notes_or_date_still_parses() {
    let manifest: Manifest = serde_json::from_value(serde_json::json!({
        "version": "1.2.3",
        "platforms": {
            TEST_TARGET: { "url": "https://example.invalid/app", "signature": "sig" },
        },
    }))
    .expect("manifest parses");

    assert!(manifest.notes.is_none());
    assert!(manifest.pub_date.is_none());
    let release = manifest
        .newer_release("1.2.2", &[TEST_TARGET])
        .expect("sound manifest")
        .expect("newer release");
    assert_eq!(release.version, "1.2.3");
    assert!(release.notes.is_none());
}

#[test]
fn an_unparsable_version_or_missing_target_is_an_error() {
    let bad_version = manifest_for("not-semver", "https://example.invalid/app", SIGNATURE_TEXT);
    assert!(bad_version.newer_release("1.0.0", &[TEST_TARGET]).is_err());

    let missing_target = manifest_for("9.9.9", "https://example.invalid/app", SIGNATURE_TEXT);
    let error = missing_target
        .newer_release("1.0.0", &["windows-aarch64"])
        .expect_err("a missing target is an error");
    assert!(error.contains("windows-aarch64"), "{error}");
    assert!(error.contains("test-target"), "{error}");
}

#[test]
fn platform_keys_fall_back_to_the_second_candidate() {
    assert_eq!(
        manifest::target_candidates("macos", "aarch64"),
        Some(&["darwin-aarch64", "darwin-aarch64-app"][..])
    );
    assert_eq!(
        manifest::target_candidates("macos", "x86_64"),
        Some(&["darwin-x86_64", "darwin-x86_64-app"][..])
    );
    assert_eq!(
        manifest::target_candidates("windows", "x86_64"),
        Some(&["windows-x86_64", "windows-x86_64-nsis"][..])
    );
    assert_eq!(
        manifest::target_candidates("windows", "aarch64"),
        Some(&["windows-aarch64", "windows-aarch64-nsis"][..])
    );
    assert_eq!(
        manifest::target_candidates("linux", "x86_64"),
        Some(&["linux-x86_64", "linux-x86_64-appimage"][..])
    );
    assert_eq!(
        manifest::target_candidates("linux", "aarch64"),
        Some(&["linux-aarch64", "linux-aarch64-appimage"][..])
    );
    assert_eq!(manifest::target_candidates("linux", "riscv64"), None);

    let mut platforms = HashMap::new();
    platforms.insert(
        "darwin-aarch64-app".to_string(),
        PlatformAsset {
            url: "https://example.invalid/fallback".to_string(),
            signature: "sig".to_string(),
        },
    );
    let candidates = manifest::target_candidates("macos", "aarch64").expect("known platform");
    let asset = manifest::select_asset(&platforms, candidates).expect("fallback asset");
    assert_eq!(asset.url, "https://example.invalid/fallback");

    platforms.insert(
        "darwin-aarch64".to_string(),
        PlatformAsset {
            url: "https://example.invalid/preferred".to_string(),
            signature: "sig".to_string(),
        },
    );
    let asset = manifest::select_asset(&platforms, candidates).expect("preferred asset");
    assert_eq!(asset.url, "https://example.invalid/preferred");
}

#[test]
fn the_real_signature_verifies_in_every_published_encoding() {
    for (signature, pubkey) in [
        (SIGNATURE_TEXT.to_string(), PUBKEY_BOX.to_string()),
        (SIGNATURE_TEXT.to_string(), RAW_PUBKEY.to_string()),
        (SIGNATURE_TEXT.to_string(), tauri_wrapped(PUBKEY_BOX)),
        (tauri_wrapped(SIGNATURE_TEXT), PUBKEY_BOX.to_string()),
        (tauri_wrapped(SIGNATURE_TEXT), tauri_wrapped(PUBKEY_BOX)),
    ] {
        manifest::verify_minisign_signature(SIGNED_BYTES, &signature, &pubkey)
            .expect("the published signature verifies");
    }
}

#[test]
fn the_raw_key_and_the_text_box_hold_the_same_bytes() {
    let raw = BASE64.decode(RAW_PUBKEY).expect("the raw key is base64");
    assert_eq!(raw.len(), 42, "a Minisign key is an algorithm, id and key");
    let boxed = PUBKEY_BOX.lines().nth(1).expect("the box's key line");
    assert_eq!(BASE64.decode(boxed).expect("the boxed key is base64"), raw);
}

#[test]
fn the_default_updater_pubkey_decodes_cleanly() {
    manifest::decode_public_key(DEFAULT_UPDATER_PUBKEY).expect("the shipped key decodes");
}

#[test]
fn a_tampered_payload_or_a_wrong_key_is_refused() {
    let tampered = manifest::verify_minisign_signature(b"tent", SIGNATURE_TEXT, PUBKEY_BOX)
        .expect_err("changed bytes are refused");
    assert!(tampered.contains("not signed"), "{tampered}");

    assert!(
        manifest::verify_minisign_signature(SIGNED_BYTES, SIGNATURE_TEXT, &other_key()).is_err()
    );
}

#[test]
fn malformed_encodings_are_refused() {
    for (signature, pubkey) in [
        (SIGNATURE_TEXT, "not base64 at all!"),
        ("not base64 at all!", PUBKEY_BOX),
        (SIGNATURE_TEXT, ""),
        ("", PUBKEY_BOX),
    ] {
        assert!(
            manifest::verify_minisign_signature(SIGNED_BYTES, signature, pubkey).is_err(),
            "signature {signature:?} and key {pubkey:?} must be refused"
        );
    }
}

/// The test vector's key with one key byte flipped, so the signature no longer
/// matches while the encoding stays valid.
fn other_key() -> String {
    let mut bytes = BASE64.decode(RAW_PUBKEY).expect("the raw key is base64");
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    BASE64.encode(bytes)
}

/// Records the progress events the updater reports.
#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);

impl Recorder {
    fn events(&self) -> Vec<String> {
        self.0.lock().expect("event log").clone()
    }

    fn reported_bytes(&self) -> usize {
        self.events()
            .iter()
            .filter_map(|event| event.strip_prefix("progress:"))
            .map(|length| length.parse::<usize>().expect("chunk length"))
            .sum()
    }
}

impl UpdateProgress for Recorder {
    fn report(&self, event: DownloadEvent) {
        let text = match event {
            DownloadEvent::Started { content_length } => format!("started:{content_length:?}"),
            DownloadEvent::Progress { chunk_length } => format!("progress:{chunk_length}"),
            DownloadEvent::Finished => "finished".to_string(),
        };
        self.0.lock().expect("event log").push(text);
    }
}

/// A bound but not yet serving mock server, so a manifest can name its own URL.
struct PendingServer {
    listener: tokio::net::TcpListener,
    requests: Arc<AtomicUsize>,
}

impl PendingServer {
    async fn bind() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind the mock update server");
        Self {
            listener,
            requests: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn address(&self) -> String {
        self.listener
            .local_addr()
            .expect("the mock server address")
            .to_string()
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address())
    }

    /// Serves one queued status and body per accepted request.
    fn serve(self, responses: Vec<(u16, Vec<u8>)>) -> MockServer {
        let PendingServer { listener, requests } = self;
        let address = listener
            .local_addr()
            .expect("the mock server address")
            .to_string();
        let counter = requests.clone();
        let server = tokio::spawn(async move {
            for (status, body) in responses {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                counter.fetch_add(1, Ordering::SeqCst);
                read_request(&mut stream).await;
                let head = format!(
                    "HTTP/1.1 {status} Mock\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                if stream.write_all(head.as_bytes()).await.is_err()
                    || stream.write_all(&body).await.is_err()
                {
                    return;
                }
                let _ = stream.flush().await;
                let _ = stream.shutdown().await;
            }
        });
        MockServer {
            address,
            requests,
            server,
        }
    }
}

/// The mock server while its task is still queued or running.
struct MockServer {
    address: String,
    requests: Arc<AtomicUsize>,
    server: JoinHandle<()>,
}

impl MockServer {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Reads one request up to the end of its headers, so the response is not sent
/// before the client finished asking.
async fn read_request(stream: &mut tokio::net::TcpStream) {
    let mut buffer = [0u8; 1024];
    let mut received = Vec::new();
    while !received.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => received.extend_from_slice(&buffer[..read]),
        }
    }
}

fn test_updates(pubkey: &str) -> NativeUpdates {
    NativeUpdates::with_config("1.0.0", pubkey.to_string())
        .with_target(TEST_TARGET)
        .with_retry_base_delay(Duration::ZERO)
}

fn expect_ok<T>(result: Result<T, String>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("unexpected update error: {error}"),
    }
}

fn expect_error<T>(result: Result<T, String>) -> String {
    match result {
        Ok(_) => panic!("expected an update error"),
        Err(error) => error,
    }
}

#[tokio::test]
async fn check_finds_a_newer_release_and_none_when_up_to_date() {
    for (current, newer) in [("1.0.0", true), ("1.0.1", false)] {
        let pending = PendingServer::bind().await;
        let body = manifest_body(
            "1.0.1",
            &pending.url("/app.tar.gz"),
            &tauri_wrapped(SIGNATURE_TEXT),
        );
        let server = pending.serve(vec![(200, body)]);
        let updates =
            NativeUpdates::with_config(current, tauri_wrapped(PUBKEY_BOX)).with_target(TEST_TARGET);

        let release = expect_ok(updates.check(server.url("/latest.json")).await);

        assert_eq!(release.is_some(), newer, "current {current}");
        if let Some(release) = release {
            let metadata = release.metadata();
            assert_eq!(metadata.version, "1.0.1");
            assert_eq!(metadata.current_version, current);
            assert_eq!(metadata.body.as_deref(), Some("Fixes things."));
            assert_eq!(metadata.date.as_deref(), Some("2026-01-02T03:04:05Z"));
        }
        assert_eq!(server.requests(), 1);
    }
}

#[tokio::test]
async fn check_retries_a_server_error_and_a_missing_manifest() {
    for status in [500, 404] {
        let pending = PendingServer::bind().await;
        let body = manifest_body(
            "1.0.1",
            &pending.url("/app.tar.gz"),
            &tauri_wrapped(SIGNATURE_TEXT),
        );
        let server = pending.serve(vec![
            (status, b"not yet".to_vec()),
            (status, b"not yet".to_vec()),
            (200, body),
        ]);

        let release = expect_ok(
            test_updates(PUBKEY_BOX)
                .check(server.url("/latest.json"))
                .await,
        );

        assert!(release.is_some(), "HTTP {status} must be retried");
        assert_eq!(server.requests(), 3, "HTTP {status} is tried three times");
    }
}

#[tokio::test]
async fn check_stops_after_three_refused_attempts() {
    let pending = PendingServer::bind().await;
    let server = pending.serve(vec![
        (503, b"busy".to_vec()),
        (503, b"busy".to_vec()),
        (503, b"busy".to_vec()),
        (503, b"busy".to_vec()),
    ]);

    let error = expect_error(
        test_updates(PUBKEY_BOX)
            .check(server.url("/latest.json"))
            .await,
    );

    assert!(error.contains("503"), "{error}");
    assert_eq!(server.requests(), 3);
}

#[tokio::test]
async fn check_does_not_retry_other_client_errors_or_bad_json() {
    let pending = PendingServer::bind().await;
    let body = manifest_body(
        "1.0.1",
        &pending.url("/app.tar.gz"),
        &tauri_wrapped(SIGNATURE_TEXT),
    );
    let server = pending.serve(vec![(400, b"bad request".to_vec()), (200, body)]);
    let error = expect_error(
        test_updates(PUBKEY_BOX)
            .check(server.url("/latest.json"))
            .await,
    );
    assert!(error.contains("400"), "{error}");
    assert_eq!(server.requests(), 1, "a 400 is not retried");

    let pending = PendingServer::bind().await;
    let server = pending.serve(vec![(200, b"{".to_vec()), (200, b"{}".to_vec())]);
    let error = expect_error(
        test_updates(PUBKEY_BOX)
            .check(server.url("/latest.json"))
            .await,
    );
    assert!(error.contains("not valid JSON"), "{error}");
    assert_eq!(server.requests(), 1, "bad JSON is not retried");
}

#[tokio::test]
async fn download_streams_the_body_and_verifies_the_real_signature() {
    let pending = PendingServer::bind().await;
    let manifest = manifest_body(
        "1.0.1",
        &pending.url("/app.tar.gz"),
        &tauri_wrapped(SIGNATURE_TEXT),
    );
    let server = pending.serve(vec![(200, manifest), (200, SIGNED_BYTES.to_vec())]);
    let updates = test_updates(&tauri_wrapped(PUBKEY_BOX));

    let release =
        expect_ok(updates.check(server.url("/latest.json")).await).expect("newer release");
    let recorder = Arc::new(Recorder::default());
    let mut download = expect_ok(release.download(recorder.clone()).await);

    assert_eq!(download.take_bytes(), SIGNED_BYTES);
    let events = recorder.events();
    assert_eq!(events.first().map(String::as_str), Some("started:Some(4)"));
    assert_eq!(events.last().map(String::as_str), Some("finished"));
    assert_eq!(recorder.reported_bytes(), SIGNED_BYTES.len());
}

#[tokio::test]
async fn download_reports_a_start_and_a_finish_for_an_empty_body() {
    let pending = PendingServer::bind().await;
    let manifest = manifest_body(
        "1.0.1",
        &pending.url("/app.tar.gz"),
        &tauri_wrapped(SIGNATURE_TEXT),
    );
    let server = pending.serve(vec![(200, manifest), (200, Vec::new())]);
    let updates = test_updates(&tauri_wrapped(PUBKEY_BOX));

    let release =
        expect_ok(updates.check(server.url("/latest.json")).await).expect("newer release");
    let recorder = Arc::new(Recorder::default());
    let error = expect_error(release.download(recorder.clone()).await);

    assert!(error.contains("not signed"), "{error}");
    assert_eq!(
        recorder.events(),
        ["started:Some(0)".to_string(), "finished".to_string()]
    );
}

#[tokio::test]
async fn download_never_returns_bytes_the_signature_does_not_cover() {
    let pending = PendingServer::bind().await;
    let manifest = manifest_body(
        "1.0.1",
        &pending.url("/app.tar.gz"),
        &tauri_wrapped(SIGNATURE_TEXT),
    );
    let server = pending.serve(vec![(200, manifest), (200, b"tent".to_vec())]);
    let updates = test_updates(&tauri_wrapped(PUBKEY_BOX));

    let release =
        expect_ok(updates.check(server.url("/latest.json")).await).expect("newer release");
    let error = expect_error(release.download(Arc::new(Recorder::default())).await);

    assert!(error.contains("not signed"), "{error}");
}

/// A `.app.tar.gz` with one file inside the bundle.
fn app_archive(path: &str, bytes: &[u8]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o755);
    header.set_entry_type(tar::EntryType::Regular);
    // The name is written straight into the header because `set_path` refuses
    // the `..` entries the unsafe-path test needs to produce.
    let name = path.as_bytes();
    assert!(name.len() <= 100, "a tar name field holds 100 bytes");
    header.as_mut_bytes()[..name.len()].copy_from_slice(name);
    header.set_cksum();
    builder
        .append(&header, bytes)
        .expect("append the archive entry");
    builder
        .into_inner()
        .expect("finish the tar archive")
        .finish()
        .expect("finish the gzip stream")
}

/// A fake bundle directory with an old binary inside it.
fn seed_bundle(root: &std::path::Path, name: &str) -> std::path::PathBuf {
    let bundle = root.join(name);
    let executable = bundle.join("Contents").join("MacOS");
    std::fs::create_dir_all(&executable).expect("create the fake bundle");
    std::fs::write(executable.join("tterm"), b"old").expect("write the old binary");
    bundle
}

#[test]
fn a_macos_update_replaces_the_bundle_without_leftovers() {
    let root = tempfile::tempdir().expect("temp dir");
    let bundle = seed_bundle(root.path(), "tTerm.app");
    let archive = app_archive("tTerm.app/Contents/MacOS/tterm", b"new binary");

    install::install_macos_app_bundle(&archive, &bundle).expect("the bundle installs");

    let executable = bundle.join("Contents").join("MacOS").join("tterm");
    assert_eq!(
        std::fs::read(executable).expect("read the new binary"),
        b"new binary"
    );
    let entries: Vec<_> = std::fs::read_dir(root.path())
        .expect("list the bundle's parent")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(entries, ["tTerm.app"], "no staging or backup is left");
}

#[test]
fn a_macos_update_refuses_an_entry_outside_the_bundle() {
    for unsafe_path in ["../escape.txt", "/escape.txt", "tTerm.app/../../escape.txt"] {
        let root = tempfile::tempdir().expect("temp dir");
        let bundle = seed_bundle(root.path(), "tTerm.app");
        let archive = app_archive(unsafe_path, b"evil");

        let error = install::install_macos_app_bundle(&archive, &bundle)
            .expect_err("an unsafe archive entry is refused");

        assert!(error.contains("outside the application bundle"), "{error}");
        let executable = bundle.join("Contents").join("MacOS").join("tterm");
        assert_eq!(
            std::fs::read(executable).expect("the old binary survives"),
            b"old"
        );
        let entries: Vec<_> = std::fs::read_dir(root.path())
            .expect("list the bundle's parent")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(entries, ["tTerm.app"], "no staging is left behind");
    }
}

#[test]
fn a_macos_update_needs_a_real_bundle_in_the_archive() {
    let root = tempfile::tempdir().expect("temp dir");
    let bundle = seed_bundle(root.path(), "tTerm.app");
    let archive = app_archive("not-an-app/Contents/MacOS/tterm", b"new");

    let error = install::install_macos_app_bundle(&archive, &bundle)
        .expect_err("an archive without a bundle is refused");

    assert!(error.contains("no .app bundle"), "{error}");
}
