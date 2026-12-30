//! Local path allowlist checks for MCP SFTP download and upload tools.
//!
//! Every local path an agent reads or writes must live inside one of the
//! user-configured folders. Paths are canonicalized before the containment
//! check so `..` components and symlinked parent directories cannot escape an
//! allowed folder.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const NO_ALLOWED_ROOTS_MESSAGE: &str = "No local directories are allowed for MCP file transfers. Ask the user to add an allowed folder under AI access (MCP) in tTerm's settings.";
const INVALID_ALLOWED_ROOTS_MESSAGE: &str = "The configured local directories for MCP file transfers do not exist or are not directories. Ask the user to check the allowed local folders under AI access (MCP) in tTerm's settings.";

/// Result of validating a local destination path for `sftp_download`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedLocalDownload {
    /// The canonical parent directory inside an allowed root.
    pub parent_dir: PathBuf,
    /// The resolved destination file path (`parent_dir.join(file_name)`).
    pub target_path: PathBuf,
    /// Whether a regular file already exists at `target_path`.
    pub exists: bool,
    /// Existing file size in bytes when `exists` is true.
    pub existing_size: Option<u64>,
}

/// Resolves configured allowlist directories to canonical existing directories.
pub fn normalize_allowed_roots(configured: &[String]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for raw in configured {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            continue;
        }
        let path = Path::new(trimmed);
        if !path.is_absolute() {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(path) else {
            continue;
        };
        if !fs::metadata(&canonical).is_ok_and(|metadata| metadata.is_dir()) {
            continue;
        }
        if !roots.contains(&canonical) {
            roots.push(canonical);
        }
    }
    roots
}

/// Validates a local source file for `sftp_upload` against `allowed_roots`.
/// Returns the canonical path of the regular source file.
pub fn validate_local_upload_source(
    local_path: &str,
    allowed_roots: &[String],
) -> Result<PathBuf, String> {
    let roots = resolve_allowed_roots(allowed_roots)?;
    let trimmed = validate_local_path_text(local_path)?;
    let metadata = fs::symlink_metadata(trimmed).map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            format!("The local source file '{trimmed}' does not exist.")
        } else {
            format!("Cannot inspect the local source file '{trimmed}': {error}")
        }
    })?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "The local source path '{trimmed}' must not be a symbolic link."
        ));
    }
    if !metadata.is_file() {
        return Err(format!(
            "The local source path '{trimmed}' must be a regular file."
        ));
    }
    let canonical = fs::canonicalize(trimmed)
        .map_err(|error| format!("Cannot resolve the local source path '{trimmed}': {error}"))?;
    if !roots.iter().any(|root| canonical.starts_with(root)) {
        return Err(format!(
            "The local source path '{trimmed}' is outside the allowed local folders. Ask the user to add its folder under AI access (MCP) in tTerm's settings."
        ));
    }
    Ok(canonical)
}

/// Validates a local destination path for `sftp_download` against `allowed_roots`.
pub fn validate_local_download_target(
    local_path: &str,
    allowed_roots: &[String],
    overwrite: bool,
) -> Result<ValidatedLocalDownload, String> {
    let roots = resolve_allowed_roots(allowed_roots)?;
    let trimmed = validate_local_path_text(local_path)?;
    let path = Path::new(trimmed);
    let last_segment = trimmed.rsplit(['/', '\\']).next().unwrap_or_default();
    if last_segment.is_empty() || last_segment == "." || last_segment == ".." {
        return Err(format!(
            "The local destination '{trimmed}' must name a file inside an allowed folder."
        ));
    }
    let Some(file_name) = path.file_name() else {
        return Err(format!(
            "The local destination '{trimmed}' must name a file inside an allowed folder."
        ));
    };
    let Some(parent) = path.parent() else {
        return Err(format!(
            "The local destination '{trimmed}' has no parent directory."
        ));
    };
    if parent.as_os_str().is_empty() {
        return Err(format!(
            "The local destination '{trimmed}' has no parent directory."
        ));
    }
    let parent_metadata = fs::metadata(parent).map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            format!(
                "The local destination folder '{}' does not exist.",
                parent.display()
            )
        } else {
            format!(
                "Cannot inspect the local destination folder '{}': {error}",
                parent.display()
            )
        }
    })?;
    if !parent_metadata.is_dir() {
        return Err(format!(
            "The local destination folder '{}' is not a directory.",
            parent.display()
        ));
    }
    let parent_dir = fs::canonicalize(parent).map_err(|error| {
        format!(
            "Cannot resolve the local destination folder '{}': {error}",
            parent.display()
        )
    })?;
    if !roots.iter().any(|root| parent_dir.starts_with(root)) {
        return Err(format!(
            "The local destination folder '{}' is outside the allowed local folders. Ask the user to add its folder under AI access (MCP) in tTerm's settings.",
            parent_dir.display()
        ));
    }
    let target_path = parent_dir.join(file_name);
    match fs::symlink_metadata(&target_path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err(format!(
                    "The local destination '{}' must not be a symbolic link.",
                    target_path.display()
                ));
            }
            if !metadata.is_file() {
                return Err(format!(
                    "The local destination '{}' is not a regular file.",
                    target_path.display()
                ));
            }
            if !overwrite {
                return Err(format!(
                    "The local destination '{}' already exists. Set overwrite: true to replace it.",
                    target_path.display()
                ));
            }
            Ok(ValidatedLocalDownload {
                parent_dir,
                target_path,
                exists: true,
                existing_size: Some(metadata.len()),
            })
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(ValidatedLocalDownload {
            parent_dir,
            target_path,
            exists: false,
            existing_size: None,
        }),
        Err(error) => Err(format!(
            "Cannot inspect the local destination '{}': {error}",
            target_path.display()
        )),
    }
}

fn validate_local_path_text(local_path: &str) -> Result<&str, String> {
    let trimmed = local_path.trim();
    if trimmed.is_empty() {
        return Err("The local path must not be empty.".to_string());
    }
    if trimmed.contains('\0') {
        return Err("The local path must not contain NUL characters.".to_string());
    }
    if !Path::new(trimmed).is_absolute() {
        return Err(format!(
            "The local path '{trimmed}' must be an absolute path."
        ));
    }
    Ok(trimmed)
}

fn resolve_allowed_roots(configured: &[String]) -> Result<Vec<PathBuf>, String> {
    let has_configured_entry = configured
        .iter()
        .any(|entry| !entry.trim().is_empty() && !entry.contains('\0'));
    let roots = normalize_allowed_roots(configured);
    if roots.is_empty() {
        return Err(if has_configured_entry {
            INVALID_ALLOWED_ROOTS_MESSAGE.to_string()
        } else {
            NO_ALLOWED_ROOTS_MESSAGE.to_string()
        });
    }
    Ok(roots)
}

#[cfg(test)]
mod tests;
