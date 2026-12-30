//! Local owner-only bearer token for remote MCP access.
//!
//! The remote token is stored in its own file under the config directory. It
//! is never the Windows local IPC token, is never synced and is never backed
//! up. The file is written atomically with owner-only permissions so a crash
//! cannot leave a partial token.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use rand::Rng;

use crate::config::atomic::atomic_write_private;

/// The remote access token file in the config directory.
pub const MCP_REMOTE_TOKEN_FILE: &str = "mcp-remote.token";

const TOKEN_BYTES: usize = 32;
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
const PREVIEW_PREFIX_CHARS: usize = 6;
const PREVIEW_SUFFIX_CHARS: usize = 4;
const MASKED_PREVIEW: &str = "••••";

/// Where the remote MCP token lives under `config_dir`.
pub fn remote_token_path(config_dir: &Path) -> PathBuf {
    config_dir.join(MCP_REMOTE_TOKEN_FILE)
}

/// Generates a random 64-character lowercase hexadecimal bearer token.
pub fn generate_remote_token() -> String {
    let mut bytes = [0u8; TOKEN_BYTES];
    rand::rng().fill_bytes(&mut bytes);
    let mut token = String::with_capacity(TOKEN_BYTES * 2);
    for byte in bytes {
        token.push(HEX_DIGITS[usize::from(byte >> 4)] as char);
        token.push(HEX_DIGITS[usize::from(byte & 0x0f)] as char);
    }
    token
}

/// Loads the remote token under `config_dir`; a missing file is `Ok(None)`.
///
/// An existing but empty or whitespace-only file is treated as invalid so a
/// damaged token file is reported instead of producing an empty bearer token.
pub fn load_remote_token_in(config_dir: &Path) -> Result<Option<String>, String> {
    let path = remote_token_path(config_dir);
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "Failed to read the MCP remote token at '{}': {error}",
                path.display()
            ));
        }
    };
    let token = content.trim();
    if token.is_empty() {
        return Err(format!(
            "The MCP remote token at '{}' is empty. Rotate or delete the file before retrying.",
            path.display()
        ));
    }
    Ok(Some(token.to_string()))
}

/// Loads the remote token under `config_dir`, creating one on first use.
pub fn load_or_create_remote_token_in(config_dir: &Path) -> Result<String, String> {
    if let Some(token) = load_remote_token_in(config_dir)? {
        return Ok(token);
    }
    let token = generate_remote_token();
    let path = remote_token_path(config_dir);
    atomic_write_private(&path, &token)?;
    Ok(token)
}

/// Replaces the remote token under `config_dir` with a fresh random value.
pub fn rotate_remote_token_in(config_dir: &Path) -> Result<String, String> {
    let token = generate_remote_token();
    let path = remote_token_path(config_dir);
    atomic_write_private(&path, &token)?;
    Ok(token)
}

/// Deletes the remote token under `config_dir`; a missing file is not an error.
pub fn delete_remote_token_in(config_dir: &Path) -> Result<(), String> {
    let path = remote_token_path(config_dir);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Failed to delete the MCP remote token at '{}': {error}",
            path.display()
        )),
    }
}

/// Compares two tokens without short-circuiting on the first differing byte.
///
/// Lengths are compared first because the caller already knows the expected
/// length and cannot hide it from a timing attacker; equal-length inputs are
/// checked with an accumulated XOR so no byte position leaks through timing.
pub fn constant_time_token_eq(expected: &str, supplied: &str) -> bool {
    let expected = expected.as_bytes();
    let supplied = supplied.as_bytes();
    if expected.len() != supplied.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in expected.iter().zip(supplied) {
        difference |= *left ^ *right;
    }
    difference == 0
}

/// Returns a short masked preview of a token for safe display in the UI.
///
/// Tokens of ten characters or fewer return a fixed mask so the preview never
/// reveals every character of a short value.
pub fn mask_token_preview(token: &str) -> String {
    let char_count = token.chars().count();
    if char_count <= PREVIEW_PREFIX_CHARS + PREVIEW_SUFFIX_CHARS {
        return MASKED_PREVIEW.to_string();
    }
    let prefix: String = token.chars().take(PREVIEW_PREFIX_CHARS).collect();
    let suffix: String = token
        .chars()
        .skip(char_count - PREVIEW_SUFFIX_CHARS)
        .collect();
    format!("{prefix}…{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("a temporary directory")
    }

    #[test]
    fn generated_tokens_are_64_lowercase_hex_chars_and_unique() {
        let first = generate_remote_token();
        let second = generate_remote_token();
        assert_eq!(first.len(), 64);
        assert!(
            first
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
        );
        assert_ne!(first, second);
    }

    #[test]
    fn missing_token_loads_as_none() {
        let dir = temp_dir();
        assert_eq!(
            load_remote_token_in(dir.path()).expect("missing token is not an error"),
            None
        );
    }

    #[test]
    fn empty_token_file_is_invalid() {
        let dir = temp_dir();
        let path = remote_token_path(dir.path());
        fs::write(&path, "  \n").expect("write empty token file");
        let error = load_remote_token_in(dir.path()).expect_err("empty token must fail");
        assert!(error.contains(&path.display().to_string()), "{error}");
    }

    #[test]
    fn load_or_create_persists_the_same_token() {
        let dir = temp_dir();
        let created = load_or_create_remote_token_in(dir.path()).expect("create token");
        assert_eq!(created.len(), 64);
        assert_eq!(
            load_remote_token_in(dir.path()).expect("load token"),
            Some(created.clone())
        );
        let loaded_again = load_or_create_remote_token_in(dir.path()).expect("reload token");
        assert_eq!(loaded_again, created);
        let raw = fs::read_to_string(remote_token_path(dir.path())).expect("raw token file");
        assert_eq!(raw, created);
    }

    #[test]
    fn rotate_replaces_the_existing_token() {
        let dir = temp_dir();
        let first = load_or_create_remote_token_in(dir.path()).expect("create token");
        let rotated = rotate_remote_token_in(dir.path()).expect("rotate token");
        assert_ne!(first, rotated);
        assert_eq!(
            load_remote_token_in(dir.path()).expect("load rotated token"),
            Some(rotated)
        );
    }

    #[test]
    fn delete_removes_the_token_and_missing_is_ok() {
        let dir = temp_dir();
        load_or_create_remote_token_in(dir.path()).expect("create token");
        delete_remote_token_in(dir.path()).expect("delete token");
        assert_eq!(
            load_remote_token_in(dir.path()).expect("missing token"),
            None
        );
        delete_remote_token_in(dir.path()).expect("deleting a missing token is ok");
    }

    #[cfg(unix)]
    #[test]
    fn token_file_is_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir();
        load_or_create_remote_token_in(dir.path()).expect("create token");
        let path = remote_token_path(dir.path());
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{} has mode {mode:o}", path.display());

        rotate_remote_token_in(dir.path()).expect("rotate token");
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{} has mode {mode:o}", path.display());
    }

    #[test]
    fn constant_time_comparison_handles_equal_and_different_tokens() {
        let token = generate_remote_token();
        assert!(constant_time_token_eq(&token, &token));
        let mut changed = token.as_bytes().to_vec();
        changed[31] ^= 1;
        let changed = String::from_utf8(changed).expect("utf8 token");
        assert!(!constant_time_token_eq(&token, &changed));
        assert!(!constant_time_token_eq(&token, &token[..63]));
        assert!(!constant_time_token_eq(&token, ""));
    }

    #[test]
    fn token_preview_hides_the_middle_of_long_tokens() {
        let token = ["abcdef", "ghijklmnop", "qrstuvwxyz"].concat();
        assert_eq!(mask_token_preview(&token), ["abcdef", "…", "wxyz"].concat());
        assert_eq!(mask_token_preview("short"), "••••");
        assert_eq!(mask_token_preview("abcdefghij"), "••••");
        assert_eq!(mask_token_preview(""), "••••");
    }
}
