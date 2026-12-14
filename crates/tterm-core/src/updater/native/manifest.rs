//! The release manifest the update endpoints publish, and the Minisign check
//! Tauri's updater plugin applies to every installer it downloads.
//!
//! The manifest is the same `latest.json` both clients read, so the version
//! rules and the signature encoding must stay identical to the Tauri
//! implementation's.

use std::collections::HashMap;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;

/// One release as the published `latest.json` describes it.
#[derive(Clone, Debug, Deserialize)]
pub struct Manifest {
    /// The release version, with or without a leading `v`.
    pub version: String,
    /// The release notes shown before installing.
    #[serde(default)]
    pub notes: Option<String>,
    /// The publication date in the format the release workflow publishes.
    #[serde(default)]
    pub pub_date: Option<String>,
    /// The installer and its signature for each platform target.
    pub platforms: HashMap<String, PlatformAsset>,
}

/// The installer bytes and Minisign signature for one platform target.
#[derive(Clone, Debug, Deserialize)]
pub struct PlatformAsset {
    /// The absolute URL of the installer archive.
    pub url: String,
    /// The Tauri-base64 Minisign signature of those bytes.
    pub signature: String,
}

/// A release newer than the running version, with the asset for this platform.
#[derive(Clone, Debug)]
pub struct NewerRelease {
    /// The newer version, normalized by the semver parser.
    pub version: String,
    /// The release notes shown before installing.
    pub notes: Option<String>,
    /// The publication date the release workflow published.
    pub pub_date: Option<String>,
    /// The absolute URL of the installer archive.
    pub url: String,
    /// The Minisign signature of the installer archive.
    pub signature: String,
}

impl Manifest {
    /// Returns the release when it is newer than `current_version`, together
    /// with the asset for the first platform target the manifest lists.
    ///
    /// An up-to-date manifest is `Ok(None)`; a malformed version or a missing
    /// platform target is an error the caller must not retry.
    pub fn newer_release(
        &self,
        current_version: &str,
        targets: &[&str],
    ) -> Result<Option<NewerRelease>, String> {
        let latest = parse_version(&self.version)?;
        if latest <= parse_version(current_version)? {
            return Ok(None);
        }
        let Some(asset) = select_asset(&self.platforms, targets) else {
            return Err(format!(
                "The update manifest for {latest} has no installer for this platform; \
                 it lists {} and this client asks for {}.",
                self.platforms
                    .keys()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
                targets.join(", ")
            ));
        };
        Ok(Some(NewerRelease {
            version: latest.to_string(),
            notes: self.notes.clone(),
            pub_date: self.pub_date.clone(),
            url: asset.url.clone(),
            signature: asset.signature.clone(),
        }))
    }
}

/// Parses a manifest version, tolerating the `v` prefix release tags carry.
pub fn parse_version(value: &str) -> Result<Version, String> {
    let trimmed = value.trim();
    let without_prefix = trimmed.strip_prefix('v').unwrap_or(trimmed);
    Version::parse(without_prefix).map_err(|error| {
        format!("The update version '{value}' is not valid semantic versioning: {error}")
    })
}

/// The platform keys a manifest may use for one target, most specific first.
pub fn target_candidates(os: &str, arch: &str) -> Option<&'static [&'static str]> {
    let candidates: &'static [&'static str] = match (os, arch) {
        ("macos", "aarch64") => &["darwin-aarch64", "darwin-aarch64-app"],
        ("macos", "x86_64") => &["darwin-x86_64", "darwin-x86_64-app"],
        ("windows", "x86_64") => &["windows-x86_64", "windows-x86_64-nsis"],
        ("windows", "aarch64") => &["windows-aarch64", "windows-aarch64-nsis"],
        ("linux", "x86_64") => &["linux-x86_64", "linux-x86_64-appimage"],
        ("linux", "aarch64") => &["linux-aarch64", "linux-aarch64-appimage"],
        _ => return None,
    };
    Some(candidates)
}

/// The asset a manifest offers for the first candidate key it lists.
pub fn select_asset<'a>(
    platforms: &'a HashMap<String, PlatformAsset>,
    targets: &[&str],
) -> Option<&'a PlatformAsset> {
    targets.iter().find_map(|target| platforms.get(*target))
}

/// Checks that `bytes` carry the Minisign signature `signature_str` advertises
/// under `pubkey_str`.
///
/// Tauri stores both the public key and the signature as base64-encoded
/// Minisign text boxes, while a plain `.minisign.pub` or `.sig` file holds the
/// same lines as text, so both shapes are accepted.
pub fn verify_minisign_signature(
    bytes: &[u8],
    signature_str: &str,
    pubkey_str: &str,
) -> Result<(), String> {
    let public_key = decode_public_key(pubkey_str)?;
    let signature = decode_signature(signature_str)?;
    public_key.verify(bytes, &signature, true).map_err(|error| {
        format!("The update is not signed by the published key or its bytes changed: {error}")
    })
}

/// The public key in a signature-checkable form, whichever encoding Tauri saved.
pub(crate) fn decode_public_key(pubkey_str: &str) -> Result<PublicKey, String> {
    let trimmed = pubkey_str.trim();
    let decoded = BASE64.decode(trimmed).ok();
    let decoded_text = decoded.and_then(|bytes| String::from_utf8(bytes).ok());
    for text in [decoded_text.as_deref(), Some(trimmed)]
        .into_iter()
        .flatten()
    {
        if let Ok(key) = PublicKey::decode(text) {
            return Ok(key);
        }
        if let Ok(key) = PublicKey::from_base64(text.trim()) {
            return Ok(key);
        }
    }
    Err("The update public key is not a valid Minisign key.".to_string())
}

/// The signature in a signature-checkable form, whichever encoding Tauri saved.
pub(crate) fn decode_signature(signature_str: &str) -> Result<Signature, String> {
    let trimmed = signature_str.trim();
    let decoded = BASE64.decode(trimmed).ok();
    let decoded_text = decoded.and_then(|bytes| String::from_utf8(bytes).ok());
    if let Some(signature) = decoded_text
        .as_deref()
        .and_then(|text| Signature::decode(text).ok())
    {
        return Ok(signature);
    }
    if trimmed.starts_with("untrusted comment:") {
        return Signature::decode(trimmed).map_err(|error| {
            format!("The update signature is not a valid Minisign file: {error}")
        });
    }
    Err("The update signature is not a valid Minisign signature.".to_string())
}
