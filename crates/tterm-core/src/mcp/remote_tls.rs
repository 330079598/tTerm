//! Local CA and server certificates for the LAN MCP HTTPS listener.
//!
//! Certificates and private keys live under `<config_dir>/mcp-tls/`, outside
//! synced and backed-up settings. Private keys are written atomically with
//! owner-only permissions. The server configuration always selects the ring
//! provider explicitly so tests and startup never depend on a process-default
//! provider.

use std::fs;
use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};

use crate::config::atomic::{atomic_write, atomic_write_private};

mod x509;

#[cfg(test)]
mod tests;

const TLS_DIR_NAME: &str = "mcp-tls";
const CA_CERT_FILE: &str = "ca-cert.pem";
const CA_KEY_FILE: &str = "ca-key.pem";
const SERVER_CERT_FILE: &str = "server-cert.pem";
const SERVER_KEY_FILE: &str = "server-key.pem";
const PEM_CERT_LABEL: &str = "CERTIFICATE";
const PEM_KEY_LABEL: &str = "PRIVATE KEY";
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

/// The public description of the active MCP TLS server certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpTlsMaterial {
    /// Full PEM certificate chain (leaf first, followed by CA when self-signed).
    pub cert_chain_pem: String,
    /// Leaf certificate SHA-256 fingerprint (`AA:BB:...:FF`).
    pub fingerprint_sha256: String,
    /// Leaf certificate expiration timestamp in Unix seconds.
    pub not_after_unix: i64,
    /// Whether a tTerm-generated CA certificate is available to export.
    pub has_local_ca: bool,
}

/// The TLS directory under `config_dir`.
pub fn tls_dir(config_dir: &Path) -> PathBuf {
    config_dir.join(TLS_DIR_NAME)
}

/// The local CA certificate path under `config_dir`.
pub fn ca_cert_path(config_dir: &Path) -> PathBuf {
    tls_dir(config_dir).join(CA_CERT_FILE)
}

fn ca_key_path(config_dir: &Path) -> PathBuf {
    tls_dir(config_dir).join(CA_KEY_FILE)
}

fn server_cert_path(config_dir: &Path) -> PathBuf {
    tls_dir(config_dir).join(SERVER_CERT_FILE)
}

fn server_key_path(config_dir: &Path) -> PathBuf {
    tls_dir(config_dir).join(SERVER_KEY_FILE)
}

/// Generates a local ECDSA P-256 CA and a CA-signed server certificate.
///
/// Existing files in the TLS directory are replaced atomically. The server
/// certificate is valid for 825 days and carries `bind_ip` as an IP
/// SubjectAltName (plus `localhost` when the address is a loopback address).
pub fn generate_local_ca_and_server_cert_in(
    config_dir: &Path,
    bind_ip: IpAddr,
) -> Result<McpTlsMaterial, String> {
    let rng = SystemRandom::new();
    let ca_pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
        .map_err(|_| "Failed to generate the MCP local CA key pair.".to_string())?;
    let ca_key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, ca_pkcs8.as_ref(), &rng)
        .map_err(|error| format!("Failed to load the generated MCP CA key pair: {error}"))?;
    let server_pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
        .map_err(|_| "Failed to generate the MCP server key pair.".to_string())?;
    let server_key =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, server_pkcs8.as_ref(), &rng)
            .map_err(|error| {
                format!("Failed to load the generated MCP server key pair: {error}")
            })?;
    let now_unix = chrono::Utc::now().timestamp();
    let ca = x509::create_ca_cert(&ca_key, &rng, now_unix)?;
    let server_der = x509::create_server_cert(&ca_key, &ca, &server_key, bind_ip, &rng, now_unix)?;

    let ca_cert_pem = pem_encode(PEM_CERT_LABEL, &ca.der);
    let cert_chain_pem = format!("{}{}", pem_encode(PEM_CERT_LABEL, &server_der), ca_cert_pem);
    let ca_key_pem = pem_encode(PEM_KEY_LABEL, ca_pkcs8.as_ref());
    let server_key_pem = pem_encode(PEM_KEY_LABEL, server_pkcs8.as_ref());

    atomic_write(&ca_cert_path(config_dir), &ca_cert_pem)?;
    atomic_write_private(&ca_key_path(config_dir), &ca_key_pem)?;
    atomic_write(&server_cert_path(config_dir), &cert_chain_pem)?;
    atomic_write_private(&server_key_path(config_dir), &server_key_pem)?;

    Ok(McpTlsMaterial {
        cert_chain_pem,
        fingerprint_sha256: cert_sha256_fingerprint(&server_der),
        not_after_unix: now_unix.saturating_add(x509::SERVER_VALIDITY_SECS),
        has_local_ca: true,
    })
}

/// Loads the existing server certificate chain, or `None` when absent.
pub fn load_tls_material_in(config_dir: &Path) -> Result<Option<McpTlsMaterial>, String> {
    let path = server_cert_path(config_dir);
    let cert_chain_pem = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Failed to read the MCP TLS server certificate at '{}': {error}",
                path.display()
            ));
        }
    };
    let certs = parse_cert_chain(&cert_chain_pem).map_err(|error| {
        format!(
            "The MCP TLS server certificate at '{}' is invalid: {error}",
            path.display()
        )
    })?;
    let leaf = certs.first().ok_or_else(|| {
        format!(
            "The MCP TLS server certificate at '{}' is empty.",
            path.display()
        )
    })?;
    let validity = x509::parse_cert_validity(leaf.as_ref()).map_err(|error| {
        format!(
            "The MCP TLS server certificate at '{}' is invalid: {error}",
            path.display()
        )
    })?;
    Ok(Some(McpTlsMaterial {
        cert_chain_pem,
        fingerprint_sha256: cert_sha256_fingerprint(leaf.as_ref()),
        not_after_unix: validity.not_after_unix,
        has_local_ca: has_local_ca(config_dir),
    }))
}

/// Builds a rustls server configuration from the stored certificate and key.
///
/// Refuses to start when the leaf certificate is not currently valid or when
/// `expected_fingerprint` does not match the current leaf certificate.
pub fn build_rustls_server_config_in(
    config_dir: &Path,
    expected_fingerprint: Option<&str>,
    now_unix: i64,
) -> Result<(Arc<rustls::ServerConfig>, McpTlsMaterial), String> {
    let cert_path = server_cert_path(config_dir);
    let key_path = server_key_path(config_dir);
    let cert_chain_pem = read_required(&cert_path, "MCP TLS server certificate chain")?;
    let key_pem = read_required(&key_path, "MCP TLS server private key")?;
    let certs = parse_cert_chain(&cert_chain_pem).map_err(|error| {
        format!(
            "The MCP TLS server certificate chain at '{}' is invalid: {error}",
            cert_path.display()
        )
    })?;
    let leaf = certs.first().ok_or_else(|| {
        format!(
            "The MCP TLS server certificate chain at '{}' is empty.",
            cert_path.display()
        )
    })?;
    let validity = x509::parse_cert_validity(leaf.as_ref()).map_err(|error| {
        format!(
            "The MCP TLS server certificate at '{}' is invalid: {error}",
            cert_path.display()
        )
    })?;
    let fingerprint = cert_sha256_fingerprint(leaf.as_ref());
    ensure_validity(
        &validity,
        now_unix,
        &format!("The MCP TLS certificate at '{}'", cert_path.display()),
    )?;
    if let Some(expected) = expected_fingerprint
        && !fingerprints_match(expected, &fingerprint)
    {
        return Err(format!(
            "The MCP TLS server certificate fingerprint changed: expected '{expected}', but the certificate at '{}' has fingerprint {fingerprint}. Confirm and pin the new fingerprint, or regenerate the certificate, before starting the LAN listener.",
            cert_path.display()
        ));
    }
    let key = parse_private_key(&key_pem).map_err(|error| {
        format!(
            "The MCP TLS server private key at '{}' is invalid: {error}",
            key_path.display()
        )
    })?;
    let server_config = build_server_config(certs, key)?;
    let material = McpTlsMaterial {
        cert_chain_pem,
        fingerprint_sha256: fingerprint,
        not_after_unix: validity.not_after_unix,
        has_local_ca: has_local_ca(config_dir),
    };
    Ok((Arc::new(server_config), material))
}

/// Validates and imports a certificate chain and matching private key.
///
/// The chain and key must build a rustls server configuration and the leaf
/// certificate must be valid at `now_unix`. The files are replaced atomically.
pub fn import_server_cert_in(
    config_dir: &Path,
    cert_chain_pem: &str,
    private_key_pem: &str,
    now_unix: i64,
) -> Result<McpTlsMaterial, String> {
    if cert_chain_pem.trim().is_empty() {
        return Err("The imported MCP TLS certificate chain is empty.".to_string());
    }
    if private_key_pem.trim().is_empty() {
        return Err("The imported MCP TLS private key is empty.".to_string());
    }
    let certs = parse_cert_chain(cert_chain_pem)
        .map_err(|error| format!("The imported MCP TLS certificate chain is invalid: {error}"))?;
    let leaf = certs
        .first()
        .ok_or_else(|| "The imported MCP TLS certificate chain is empty.".to_string())?;
    let validity = x509::parse_cert_validity(leaf.as_ref())
        .map_err(|error| format!("The imported MCP TLS certificate chain is invalid: {error}"))?;
    let fingerprint = cert_sha256_fingerprint(leaf.as_ref());
    ensure_validity(&validity, now_unix, "The imported MCP TLS certificate")?;
    let key = parse_private_key(private_key_pem)
        .map_err(|error| format!("The imported MCP TLS private key is invalid: {error}"))?;
    let _config = build_server_config(certs, key).map_err(|error| {
        format!("The imported MCP TLS certificate chain and private key are not usable: {error}")
    })?;
    let stored_chain = format!("{}\n", cert_chain_pem.trim_end());
    let stored_key = format!("{}\n", private_key_pem.trim_end());
    atomic_write(&server_cert_path(config_dir), &stored_chain)?;
    atomic_write_private(&server_key_path(config_dir), &stored_key)?;
    Ok(McpTlsMaterial {
        cert_chain_pem: stored_chain,
        fingerprint_sha256: fingerprint,
        not_after_unix: validity.not_after_unix,
        has_local_ca: has_local_ca(config_dir),
    })
}

/// Atomically copies the local CA certificate to `destination`.
pub fn export_ca_cert_in(config_dir: &Path, destination: &Path) -> Result<(), String> {
    let path = ca_cert_path(config_dir);
    let content = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(format!(
                "No local MCP CA certificate exists at '{}'. Generate a local CA before exporting it.",
                path.display()
            ));
        }
        Err(error) => {
            return Err(format!(
                "Failed to read the local MCP CA certificate at '{}': {error}",
                path.display()
            ));
        }
    };
    atomic_write(destination, &content)
}

/// Returns the colon-separated uppercase SHA-256 fingerprint of a DER cert.
pub fn cert_sha256_fingerprint(cert_der: &[u8]) -> String {
    let digest = Sha256::digest(cert_der);
    let mut out = String::with_capacity(digest.len() * 3);
    for (index, byte) in digest.iter().enumerate() {
        if index > 0 {
            out.push(':');
        }
        out.push(HEX_DIGITS[usize::from(byte >> 4)] as char);
        out.push(HEX_DIGITS[usize::from(byte & 0x0f)] as char);
    }
    out
}

fn has_local_ca(config_dir: &Path) -> bool {
    fs::metadata(ca_cert_path(config_dir)).is_ok_and(|metadata| metadata.is_file())
}

fn read_required(path: &Path, label: &str) -> Result<String, String> {
    fs::read_to_string(path)
        .map_err(|error| format!("Failed to read {label} at '{}': {error}", path.display()))
}

fn parse_cert_chain(cert_chain_pem: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(cert_chain_pem.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("failed to parse certificate PEM: {error}"))?;
    if certs.is_empty() {
        return Err("no CERTIFICATE PEM block was found".to_string());
    }
    Ok(certs)
}

fn parse_private_key(private_key_pem: &str) -> Result<PrivateKeyDer<'static>, String> {
    PrivateKeyDer::from_pem_slice(private_key_pem.as_bytes())
        .map_err(|error| format!("failed to parse private key PEM: {error}"))
}

fn build_server_config(
    certs: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> Result<rustls::ServerConfig, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| format!("failed to configure TLS protocol versions: {error}"))?;
    builder
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|error| format!("failed to build the TLS server configuration: {error}"))
}

fn ensure_validity(
    validity: &x509::CertValidity,
    now_unix: i64,
    label: &str,
) -> Result<(), String> {
    if now_unix < validity.not_before_unix {
        return Err(format!(
            "{label} is not valid until unix {} (current time {now_unix}). Check the system clock, or regenerate or import a currently valid certificate.",
            validity.not_before_unix
        ));
    }
    if now_unix > validity.not_after_unix {
        return Err(format!(
            "{label} expired at unix {} (current time {now_unix}). Generate a new local certificate or import a renewed certificate chain before starting the LAN listener.",
            validity.not_after_unix
        ));
    }
    Ok(())
}

fn fingerprints_match(expected: &str, actual: &str) -> bool {
    normalize_fingerprint(expected) == normalize_fingerprint(actual)
}

fn normalize_fingerprint(value: &str) -> String {
    value
        .chars()
        .filter(|character| *character != ':' && !character.is_whitespace())
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

fn pem_encode(label: &str, der: &[u8]) -> String {
    let encoded = BASE64.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.extend(chunk.iter().map(|byte| *byte as char));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}
