//! Minimal X.509 v3 DER encoding and validity parsing for MCP TLS material.
//!
//! Only the small certificate profile tTerm needs is implemented: an
//! ECDSA P-256 self-signed CA and a CA-signed server certificate with an IP
//! SubjectAltName. Keeping the encoder local avoids adding a certificate
//! generation crate.

use std::net::IpAddr;

use chrono::{DateTime, Datelike, Utc};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, KeyPair};
use sha2::{Digest, Sha256};

const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_PRIME256V1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_ECDSA_WITH_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const OID_BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
const OID_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
const OID_EXT_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x25];
const OID_SUBJECT_ALT_NAME: &[u8] = &[0x55, 0x1d, 0x11];
const OID_SUBJECT_KEY_ID: &[u8] = &[0x55, 0x1d, 0x0e];
const OID_AUTHORITY_KEY_ID: &[u8] = &[0x55, 0x1d, 0x23];
const OID_SERVER_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];

const CA_COMMON_NAME: &str = "tTerm MCP Local CA";
const SERVER_COMMON_NAME: &str = "tTerm MCP Server";
const BACKDATE_SECS: i64 = 5 * 60;
const CA_VALIDITY_SECS: i64 = 3650 * 24 * 60 * 60;
pub(super) const SERVER_VALIDITY_SECS: i64 = 825 * 24 * 60 * 60;

/// A generated self-signed CA certificate and the fields the leaf needs.
pub(super) struct CaCertificate {
    pub(super) der: Vec<u8>,
    subject_der: Vec<u8>,
    ski: [u8; 20],
}

/// The parsed validity window of a certificate.
pub(super) struct CertValidity {
    pub(super) not_before_unix: i64,
    pub(super) not_after_unix: i64,
}

/// Builds a self-signed X.509 v3 CA certificate.
pub(super) fn create_ca_cert(
    key_pair: &EcdsaKeyPair,
    rng: &SystemRandom,
    now_unix: i64,
) -> Result<CaCertificate, String> {
    let public_key = key_pair.public_key().as_ref();
    let subject = der_name(CA_COMMON_NAME);
    let ski = key_identifier(public_key);
    let constraints = der_sequence(vec![vec![0x01, 0x01, 0xff], der_integer_bytes(&[0x00])]);
    let extensions = vec![
        extension(OID_BASIC_CONSTRAINTS, true, &constraints),
        extension(OID_KEY_USAGE, true, &key_usage_cert_sign()),
        extension(OID_SUBJECT_KEY_ID, false, &der_octet_string(&ski)),
    ];
    let validity = der_validity(
        now_unix.saturating_sub(BACKDATE_SECS),
        now_unix.saturating_add(CA_VALIDITY_SECS),
    )?;
    let tbs = der_tbs_certificate(
        random_serial(rng)?,
        &subject,
        &subject,
        validity,
        public_key,
        extensions,
    );
    let der = sign_certificate(&tbs, key_pair, rng)?;
    Ok(CaCertificate {
        der,
        subject_der: subject,
        ski,
    })
}

/// Builds a CA-signed X.509 v3 server certificate for `bind_ip`.
pub(super) fn create_server_cert(
    ca_key_pair: &EcdsaKeyPair,
    ca: &CaCertificate,
    server_key_pair: &EcdsaKeyPair,
    bind_ip: IpAddr,
    rng: &SystemRandom,
    now_unix: i64,
) -> Result<Vec<u8>, String> {
    let public_key = server_key_pair.public_key().as_ref();
    let subject = der_name(SERVER_COMMON_NAME);
    let mut san_parts = vec![der_tlv(0x87, &ip_octets(bind_ip))];
    if bind_ip.is_loopback() {
        san_parts.push(der_tlv(0x82, b"localhost"));
    }
    let subject_alt_name = der_sequence(san_parts);
    let extended_key_usage = der_sequence(vec![der_oid(OID_SERVER_AUTH)]);
    let authority_key_id = der_sequence(vec![der_tlv(0x80, &ca.ski)]);
    let extensions = vec![
        extension(OID_BASIC_CONSTRAINTS, true, &der_sequence(Vec::new())),
        extension(OID_KEY_USAGE, true, &key_usage_digital_signature()),
        extension(OID_EXT_KEY_USAGE, false, &extended_key_usage),
        extension(OID_SUBJECT_ALT_NAME, false, &subject_alt_name),
        extension(OID_AUTHORITY_KEY_ID, false, &authority_key_id),
    ];
    let validity = der_validity(
        now_unix.saturating_sub(BACKDATE_SECS),
        now_unix.saturating_add(SERVER_VALIDITY_SECS),
    )?;
    let tbs = der_tbs_certificate(
        random_serial(rng)?,
        &ca.subject_der,
        &subject,
        validity,
        public_key,
        extensions,
    );
    sign_certificate(&tbs, ca_key_pair, rng)
}

/// Parses the `notBefore` and `notAfter` timestamps from a leaf certificate.
pub(super) fn parse_cert_validity(cert_der: &[u8]) -> Result<CertValidity, String> {
    let (tag, cert_content, trailing) = read_tlv(cert_der)?;
    if tag != 0x30 || !trailing.is_empty() {
        return Err("the certificate is not a single DER SEQUENCE".to_string());
    }
    let (tag, tbs_content, _) = read_tlv(cert_content)?;
    if tag != 0x30 {
        return Err("the certificate TBS field is not a DER SEQUENCE".to_string());
    }
    let mut fields = tbs_content;
    let (tag, _, after) = read_tlv(fields)?;
    fields = if tag == 0xa0 {
        let (serial_tag, _, after_serial) = read_tlv(after)?;
        if serial_tag != 0x02 {
            return Err("the certificate serial number is missing".to_string());
        }
        after_serial
    } else {
        if tag != 0x02 {
            return Err("the certificate serial number is missing".to_string());
        }
        after
    };
    for _ in 0..2 {
        let (tag, _, after) = read_tlv(fields)?;
        if tag != 0x30 {
            return Err("the certificate issuer or signature field is malformed".to_string());
        }
        fields = after;
    }
    let (tag, validity_content, _) = read_tlv(fields)?;
    if tag != 0x30 {
        return Err("the certificate validity field is not a DER SEQUENCE".to_string());
    }
    let (before_tag, before_bytes, after_before) = read_tlv(validity_content)?;
    let (after_tag, after_bytes, trailing) = read_tlv(after_before)?;
    if !trailing.is_empty() {
        return Err("the certificate validity has extra fields".to_string());
    }
    let not_before_unix = parse_asn1_time(before_tag, before_bytes)?;
    let not_after_unix = parse_asn1_time(after_tag, after_bytes)?;
    if not_after_unix < not_before_unix {
        return Err("the certificate validity ends before it begins".to_string());
    }
    Ok(CertValidity {
        not_before_unix,
        not_after_unix,
    })
}

fn der_tbs_certificate(
    serial: Vec<u8>,
    issuer: &[u8],
    subject: &[u8],
    validity: Vec<u8>,
    public_key: &[u8],
    extensions: Vec<Vec<u8>>,
) -> Vec<u8> {
    let version = der_tlv(0xa0, &der_integer_bytes(&[0x02]));
    let algorithm = ecdsa_sha256_algorithm();
    let extensions_holder = der_tlv(0xa3, &der_sequence(extensions));
    der_sequence(vec![
        version,
        serial,
        algorithm,
        issuer.to_vec(),
        validity,
        subject.to_vec(),
        der_spki(public_key),
        extensions_holder,
    ])
}

fn sign_certificate(
    tbs: &[u8],
    key_pair: &EcdsaKeyPair,
    rng: &SystemRandom,
) -> Result<Vec<u8>, String> {
    let signature = key_pair
        .sign(rng, tbs)
        .map_err(|_| "Failed to sign the X.509 certificate.".to_string())?;
    let signature_bytes: &[u8] = signature.as_ref();
    let mut bits = Vec::with_capacity(signature_bytes.len() + 1);
    bits.push(0);
    bits.extend_from_slice(signature_bytes);
    Ok(der_sequence(vec![
        tbs.to_vec(),
        ecdsa_sha256_algorithm(),
        der_tlv(0x03, &bits),
    ]))
}

fn der_spki(public_key: &[u8]) -> Vec<u8> {
    let algorithm = der_sequence(vec![der_oid(OID_EC_PUBLIC_KEY), der_oid(OID_PRIME256V1)]);
    let mut bits = Vec::with_capacity(public_key.len() + 1);
    bits.push(0);
    bits.extend_from_slice(public_key);
    der_sequence(vec![algorithm, der_tlv(0x03, &bits)])
}

fn der_name(common_name: &str) -> Vec<u8> {
    let attribute = der_sequence(vec![
        der_oid(OID_COMMON_NAME),
        der_tlv(0x0c, common_name.as_bytes()),
    ]);
    der_sequence(vec![der_tlv(0x31, &attribute)])
}

fn ecdsa_sha256_algorithm() -> Vec<u8> {
    der_sequence(vec![der_oid(OID_ECDSA_WITH_SHA256)])
}

fn key_usage_cert_sign() -> Vec<u8> {
    der_tlv(0x03, &[0x01, 0x06])
}

fn key_usage_digital_signature() -> Vec<u8> {
    der_tlv(0x03, &[0x07, 0x80])
}

fn extension(oid: &[u8], critical: bool, value_der: &[u8]) -> Vec<u8> {
    let mut parts = vec![der_oid(oid)];
    if critical {
        parts.push(vec![0x01, 0x01, 0xff]);
    }
    parts.push(der_octet_string(value_der));
    der_sequence(parts)
}

fn key_identifier(public_key: &[u8]) -> [u8; 20] {
    let digest = Sha256::digest(public_key);
    let mut key_id = [0u8; 20];
    key_id.copy_from_slice(&digest[..20]);
    key_id
}

fn random_serial(rng: &SystemRandom) -> Result<Vec<u8>, String> {
    let mut bytes = [0u8; 16];
    rng.fill(&mut bytes)
        .map_err(|_| "Failed to generate a certificate serial number.".to_string())?;
    bytes[0] &= 0x7f;
    if bytes.iter().all(|byte| *byte == 0) {
        bytes[15] = 1;
    }
    Ok(der_integer_bytes(&bytes))
}

fn ip_octets(ip: IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(v4) => v4.octets().to_vec(),
        IpAddr::V6(v6) => v6.octets().to_vec(),
    }
}

fn der_validity(not_before_unix: i64, not_after_unix: i64) -> Result<Vec<u8>, String> {
    Ok(der_sequence(vec![
        der_time(not_before_unix)?,
        der_time(not_after_unix)?,
    ]))
}

fn der_time(unix: i64) -> Result<Vec<u8>, String> {
    let time = DateTime::<Utc>::from_timestamp(unix, 0)
        .ok_or_else(|| format!("Certificate timestamp {unix} is out of range."))?;
    if time.year() < 2050 {
        let text = time.format("%y%m%d%H%M%SZ").to_string();
        Ok(der_tlv(0x17, text.as_bytes()))
    } else {
        let text = time.format("%Y%m%d%H%M%SZ").to_string();
        Ok(der_tlv(0x18, text.as_bytes()))
    }
}

fn der_sequence(parts: Vec<Vec<u8>>) -> Vec<u8> {
    let mut content = Vec::new();
    for part in parts {
        content.extend_from_slice(&part);
    }
    der_tlv(0x30, &content)
}

fn der_oid(bytes: &[u8]) -> Vec<u8> {
    der_tlv(0x06, bytes)
}

fn der_octet_string(bytes: &[u8]) -> Vec<u8> {
    der_tlv(0x04, bytes)
}

fn der_integer_bytes(bytes: &[u8]) -> Vec<u8> {
    let start = bytes
        .iter()
        .position(|byte| *byte != 0)
        .unwrap_or(bytes.len());
    let trimmed: &[u8] = if start == bytes.len() {
        &[0u8]
    } else {
        &bytes[start..]
    };
    let mut content = Vec::with_capacity(trimmed.len() + 1);
    if trimmed.first().is_some_and(|byte| byte & 0x80 != 0) {
        content.push(0);
    }
    content.extend_from_slice(trimmed);
    der_tlv(0x02, &content)
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 6);
    out.push(tag);
    if content.len() < 128 {
        out.push(content.len() as u8);
    } else {
        let length_bytes = content.len().to_be_bytes();
        let first = length_bytes
            .iter()
            .position(|byte| *byte != 0)
            .unwrap_or(length_bytes.len() - 1);
        let significant = &length_bytes[first..];
        out.push(0x80 | significant.len() as u8);
        out.extend_from_slice(significant);
    }
    out.extend_from_slice(content);
    out
}

fn read_tlv(input: &[u8]) -> Result<(u8, &[u8], &[u8]), String> {
    let (&tag, after_tag) = input
        .split_first()
        .ok_or_else(|| "truncated DER tag".to_string())?;
    if tag & 0x1f == 0x1f {
        return Err("unsupported DER high-tag-number".to_string());
    }
    let (&first_length, after_length) = after_tag
        .split_first()
        .ok_or_else(|| "truncated DER length".to_string())?;
    let (length, content) = if first_length & 0x80 == 0 {
        (usize::from(first_length), after_length)
    } else {
        let count = usize::from(first_length & 0x7f);
        if count == 0 || count > 4 || after_length.len() < count {
            return Err("invalid DER length".to_string());
        }
        let mut length = 0usize;
        for &byte in &after_length[..count] {
            length = (length << 8) | usize::from(byte);
        }
        (length, &after_length[count..])
    };
    if content.len() < length {
        return Err("truncated DER value".to_string());
    }
    let (value, rest) = content.split_at(length);
    Ok((tag, value, rest))
}

fn parse_asn1_time(tag: u8, bytes: &[u8]) -> Result<i64, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "the certificate validity time is not valid UTF-8".to_string())?;
    if !text.is_ascii() {
        return Err(format!("invalid certificate validity time '{text}'"));
    }
    let body = text
        .strip_suffix('Z')
        .ok_or_else(|| format!("certificate validity time '{text}' is not UTC"))?;
    if !body.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("invalid certificate validity time '{text}'"));
    }
    let (year, rest) = match tag {
        0x17 => {
            if body.len() != 12 {
                return Err(format!("invalid UTCTime '{text}'"));
            }
            let yy = parse_digits(&body[0..2], "year")?;
            let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
            (year, &body[2..])
        }
        0x18 => {
            if body.len() != 14 {
                return Err(format!("invalid GeneralizedTime '{text}'"));
            }
            let year = parse_digits(&body[0..4], "year")?;
            (year, &body[4..])
        }
        _ => return Err(format!("unsupported certificate time tag 0x{tag:02x}")),
    };
    let month = parse_digits(&rest[0..2], "month")?;
    let day = parse_digits(&rest[2..4], "day")?;
    let hour = parse_digits(&rest[4..6], "hour")?;
    let minute = parse_digits(&rest[6..8], "minute")?;
    let second = parse_digits(&rest[8..10], "second")?;
    let year = i32::try_from(year).map_err(|_| format!("invalid year in '{text}'"))?;
    let date = chrono::NaiveDate::from_ymd_opt(year, month, day)
        .ok_or_else(|| format!("invalid date in certificate validity time '{text}'"))?;
    let time = date
        .and_hms_opt(hour, minute, second)
        .ok_or_else(|| format!("invalid time in certificate validity time '{text}'"))?;
    Ok(time.and_utc().timestamp())
}

fn parse_digits(text: &str, label: &str) -> Result<u32, String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!("invalid {label} in certificate validity time"));
    }
    text.parse::<u32>()
        .map_err(|_| format!("invalid {label} in certificate validity time"))
}
