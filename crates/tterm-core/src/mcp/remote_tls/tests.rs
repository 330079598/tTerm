use std::fs;
use std::io::{Read, Write};
use std::net::IpAddr;
use std::sync::Arc;

use rustls_pki_types::ServerName;

use super::*;

fn temp_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("a temporary directory")
}

fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

fn parse_ip(text: &str) -> IpAddr {
    text.parse().expect("valid IP address")
}

fn assert_fingerprint_format(fingerprint: &str) {
    let parts: Vec<&str> = fingerprint.split(':').collect();
    assert_eq!(parts.len(), 32, "unexpected fingerprint {fingerprint}");
    for part in parts {
        assert_eq!(part.len(), 2, "unexpected fingerprint {fingerprint}");
        assert!(
            part.bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'A'..=b'F')),
            "fingerprint must be uppercase hex: {fingerprint}"
        );
    }
}

fn client_config_trusting(ca_pem: &str) -> Arc<rustls::ClientConfig> {
    let ca_der = rustls_pki_types::CertificateDer::from_pem_slice(ca_pem.as_bytes())
        .expect("CA certificate PEM");
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca_der).expect("trust the generated CA");
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("default protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

fn feed_server(server: &mut rustls::ServerConnection, bytes: &mut Vec<u8>) -> Result<(), String> {
    let mut input = bytes.as_slice();
    while !input.is_empty() {
        let read = server
            .read_tls(&mut input)
            .map_err(|error| format!("server TLS read failed: {error}"))?;
        if read == 0 {
            return Err("server TLS read made no progress".to_string());
        }
    }
    bytes.clear();
    server
        .process_new_packets()
        .map_err(|error| format!("server rejected TLS data: {error}"))?;
    Ok(())
}

fn feed_client(client: &mut rustls::ClientConnection, bytes: &mut Vec<u8>) -> Result<(), String> {
    let mut input = bytes.as_slice();
    while !input.is_empty() {
        let read = client
            .read_tls(&mut input)
            .map_err(|error| format!("client TLS read failed: {error}"))?;
        if read == 0 {
            return Err("client TLS read made no progress".to_string());
        }
    }
    bytes.clear();
    client
        .process_new_packets()
        .map_err(|error| format!("client rejected TLS data: {error}"))?;
    Ok(())
}

fn handshake_in_memory(
    server_config: Arc<rustls::ServerConfig>,
    client_config: Arc<rustls::ClientConfig>,
    server_name: &str,
) -> Result<(), String> {
    let mut server = rustls::ServerConnection::new(server_config)
        .map_err(|error| format!("server connection failed: {error}"))?;
    let name = ServerName::try_from(server_name.to_string())
        .map_err(|_| format!("invalid server name '{server_name}'"))?;
    let mut client = rustls::ClientConnection::new(client_config, name)
        .map_err(|error| format!("client connection failed: {error}"))?;
    let mut c2s = Vec::new();
    let mut s2c = Vec::new();
    for _ in 0..32 {
        client
            .write_tls(&mut c2s)
            .map_err(|error| format!("client TLS write failed: {error}"))?;
        feed_server(&mut server, &mut c2s)?;
        server
            .write_tls(&mut s2c)
            .map_err(|error| format!("server TLS write failed: {error}"))?;
        feed_client(&mut client, &mut s2c)?;
        if !client.is_handshaking() && !server.is_handshaking() {
            break;
        }
    }
    if client.is_handshaking() || server.is_handshaking() {
        return Err("TLS handshake did not complete".to_string());
    }

    client
        .writer()
        .write_all(b"ping")
        .map_err(|error| format!("client app write failed: {error}"))?;
    client
        .write_tls(&mut c2s)
        .map_err(|error| format!("client app TLS write failed: {error}"))?;
    feed_server(&mut server, &mut c2s)?;
    let mut received = [0u8; 4];
    server
        .reader()
        .read_exact(&mut received)
        .map_err(|error| format!("server app read failed: {error}"))?;
    if &received != b"ping" {
        return Err("server received unexpected plaintext".to_string());
    }
    server
        .writer()
        .write_all(b"pong")
        .map_err(|error| format!("server app write failed: {error}"))?;
    server
        .write_tls(&mut s2c)
        .map_err(|error| format!("server app TLS write failed: {error}"))?;
    feed_client(&mut client, &mut s2c)?;
    let mut reply = [0u8; 4];
    client
        .reader()
        .read_exact(&mut reply)
        .map_err(|error| format!("client app read failed: {error}"))?;
    if &reply != b"pong" {
        return Err("client received unexpected plaintext".to_string());
    }
    Ok(())
}

#[test]
fn generates_ca_and_server_cert_for_supported_bind_addresses() {
    for bind_ip in ["127.0.0.1", "192.168.1.50", "::1"] {
        let dir = temp_dir();
        let ip = parse_ip(bind_ip);
        let material = generate_local_ca_and_server_cert_in(dir.path(), ip)
            .unwrap_or_else(|error| panic!("generate for {bind_ip}: {error}"));

        assert!(material.has_local_ca);
        assert_fingerprint_format(&material.fingerprint_sha256);
        assert!(material.not_after_unix > now_unix() + 800 * 24 * 60 * 60);
        assert_eq!(
            material
                .cert_chain_pem
                .matches("-----BEGIN CERTIFICATE-----")
                .count(),
            2,
            "chain must contain the leaf and CA"
        );
        assert!(
            material
                .cert_chain_pem
                .starts_with("-----BEGIN CERTIFICATE-----")
        );

        for path in [
            ca_cert_path(dir.path()),
            ca_key_path(dir.path()),
            server_cert_path(dir.path()),
            server_key_path(dir.path()),
        ] {
            assert!(path.is_file(), "missing {}", path.display());
        }
        assert_eq!(tls_dir(dir.path()), dir.path().join("mcp-tls"));
        assert!(
            fs::read_to_string(ca_cert_path(dir.path()))
                .expect("read CA")
                .starts_with("-----BEGIN CERTIFICATE-----")
        );
        assert!(
            fs::read_to_string(ca_key_path(dir.path()))
                .expect("read CA key")
                .starts_with("-----BEGIN PRIVATE KEY-----")
        );
        assert!(
            fs::read_to_string(server_key_path(dir.path()))
                .expect("read server key")
                .starts_with("-----BEGIN PRIVATE KEY-----")
        );

        let loaded = load_tls_material_in(dir.path())
            .expect("load material")
            .expect("material exists");
        assert_eq!(loaded, material);
    }
}

#[test]
fn real_rustls_handshake_trusts_generated_ca_and_server_cert() {
    for bind_ip in ["127.0.0.1", "192.168.1.50", "::1"] {
        let dir = temp_dir();
        let ip = parse_ip(bind_ip);
        generate_local_ca_and_server_cert_in(dir.path(), ip)
            .unwrap_or_else(|error| panic!("generate for {bind_ip}: {error}"));
        let ca_pem = fs::read_to_string(ca_cert_path(dir.path())).expect("read CA PEM");
        let (server_config, material) = build_rustls_server_config_in(dir.path(), None, now_unix())
            .expect("build rustls server config");
        assert!(material.has_local_ca);
        let client_config = client_config_trusting(&ca_pem);
        let names: Vec<&str> = if ip.is_loopback() {
            vec![bind_ip, "localhost"]
        } else {
            vec![bind_ip]
        };
        for name in names {
            handshake_in_memory(Arc::clone(&server_config), Arc::clone(&client_config), name)
                .unwrap_or_else(|error| {
                    panic!("handshake for bind {bind_ip} and name {name} failed: {error}")
                });
        }
    }
}

#[test]
fn build_rejects_changed_or_mismatched_fingerprint() {
    let dir = temp_dir();
    let first = generate_local_ca_and_server_cert_in(dir.path(), parse_ip("127.0.0.1"))
        .expect("first generation");
    let first_fp = first.fingerprint_sha256.clone();

    let (_, matched) =
        build_rustls_server_config_in(dir.path(), Some(&first_fp.to_ascii_lowercase()), now_unix())
            .expect("matching fingerprint with different case must be accepted");
    assert_eq!(matched.fingerprint_sha256, first_fp);

    let error = build_rustls_server_config_in(
        dir.path(),
        Some("00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF"),
        now_unix(),
    )
    .expect_err("mismatched fingerprint must be rejected");
    assert!(error.contains("fingerprint changed"), "{error}");

    let second = generate_local_ca_and_server_cert_in(dir.path(), parse_ip("127.0.0.1"))
        .expect("second generation");
    assert_ne!(second.fingerprint_sha256, first_fp);
    let error = build_rustls_server_config_in(dir.path(), Some(&first_fp), now_unix())
        .expect_err("pinned fingerprint must reject a regenerated certificate");
    assert!(error.contains("fingerprint changed"), "{error}");
}

#[test]
fn build_rejects_expired_and_not_yet_valid_certificates() {
    let dir = temp_dir();
    let material = generate_local_ca_and_server_cert_in(dir.path(), parse_ip("127.0.0.1"))
        .expect("generation");

    let error =
        build_rustls_server_config_in(dir.path(), None, material.not_after_unix.saturating_add(1))
            .expect_err("expired certificate must be rejected");
    assert!(error.contains("expired"), "{error}");
    assert!(
        error.contains("Generate a new local certificate"),
        "{error}"
    );

    let error = build_rustls_server_config_in(dir.path(), None, 0)
        .expect_err("not yet valid certificate must be rejected");
    assert!(error.contains("not valid until"), "{error}");

    build_rustls_server_config_in(dir.path(), None, material.not_after_unix)
        .expect("certificate is still valid at its notAfter timestamp");
}

#[test]
fn import_accepts_valid_chain_and_rejects_bad_inputs() {
    let source = temp_dir();
    let generated = generate_local_ca_and_server_cert_in(source.path(), parse_ip("192.168.1.50"))
        .expect("generate source material");
    let chain = fs::read_to_string(server_cert_path(source.path())).expect("read chain");
    let key = fs::read_to_string(server_key_path(source.path())).expect("read key");

    let target = temp_dir();
    let imported = import_server_cert_in(target.path(), &chain, &key, now_unix())
        .expect("valid chain and key import");
    assert_eq!(imported.fingerprint_sha256, generated.fingerprint_sha256);
    assert_eq!(imported.not_after_unix, generated.not_after_unix);
    assert!(!imported.has_local_ca);
    assert_eq!(
        load_tls_material_in(target.path())
            .expect("load imported")
            .expect("imported material"),
        imported
    );

    let other = temp_dir();
    generate_local_ca_and_server_cert_in(other.path(), parse_ip("127.0.0.1"))
        .expect("generate other material");
    let mismatched_key = fs::read_to_string(server_key_path(other.path())).expect("read other key");
    let error = import_server_cert_in(target.path(), &chain, &mismatched_key, now_unix())
        .expect_err("mismatched private key must be rejected");
    assert!(error.contains("not usable"), "{error}");

    let error = import_server_cert_in(target.path(), "not a certificate", &key, now_unix())
        .expect_err("damaged certificate PEM must be rejected");
    assert!(error.contains("invalid"), "{error}");

    let error = import_server_cert_in(target.path(), &chain, "not a private key", now_unix())
        .expect_err("damaged private key PEM must be rejected");
    assert!(error.contains("invalid"), "{error}");

    let error = import_server_cert_in(
        target.path(),
        &chain,
        &key,
        generated.not_after_unix.saturating_add(1),
    )
    .expect_err("expired imported certificate must be rejected");
    assert!(error.contains("expired"), "{error}");
}

#[test]
fn export_copies_the_local_ca_certificate() {
    let dir = temp_dir();
    let destination = dir.path().join("exports").join("mcp-ca.pem");

    let error = export_ca_cert_in(dir.path(), &destination)
        .expect_err("export without a local CA must fail");
    assert!(error.contains("No local MCP CA certificate"), "{error}");

    generate_local_ca_and_server_cert_in(dir.path(), parse_ip("127.0.0.1"))
        .expect("generate material");
    export_ca_cert_in(dir.path(), &destination).expect("export CA");

    let exported = fs::read(&destination).expect("read exported CA");
    let original = fs::read(ca_cert_path(dir.path())).expect("read local CA");
    assert_eq!(exported, original);
    assert!(String::from_utf8_lossy(&exported).starts_with("-----BEGIN CERTIFICATE-----"));

    let ca_der = rustls_pki_types::CertificateDer::from_pem_slice(&exported)
        .expect("exported CA is valid PEM");
    assert_eq!(cert_sha256_fingerprint(ca_der.as_ref()).len(), 95);
}

#[test]
fn missing_material_loads_as_none() {
    let dir = temp_dir();
    assert_eq!(load_tls_material_in(dir.path()).expect("load"), None);
}

#[cfg(unix)]
#[test]
fn private_keys_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp_dir();
    generate_local_ca_and_server_cert_in(dir.path(), parse_ip("127.0.0.1"))
        .expect("generate material");
    for path in [ca_key_path(dir.path()), server_key_path(dir.path())] {
        let mode = fs::metadata(&path)
            .expect("key metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "{} has mode {mode:o}", path.display());
    }

    let imported_dir = temp_dir();
    let chain = fs::read_to_string(server_cert_path(dir.path())).expect("read chain");
    let key = fs::read_to_string(server_key_path(dir.path())).expect("read key");
    import_server_cert_in(imported_dir.path(), &chain, &key, now_unix()).expect("import");
    let mode = fs::metadata(server_key_path(imported_dir.path()))
        .expect("imported key metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}
