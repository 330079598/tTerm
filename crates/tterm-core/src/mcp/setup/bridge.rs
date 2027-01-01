//! The stable MCP bridge path: the Unix `exec` shim, the Windows copy and the
//! copied configuration snippet.

use std::fs;
use std::path::{Path, PathBuf};

use super::SetupEnvironment;

/// The file next to the stable bridge that records the desktop executable path.
pub const DESKTOP_PATH_FILE: &str = "tterm-desktop.path";

/// Returns a sibling standalone `tterm-mcp` console bridge next to `app_executable`,
/// when present as a separate file.
pub fn companion_bridge_executable(app_executable: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "tterm-mcp.exe"
    } else {
        "tterm-mcp"
    };
    let parent = app_executable.parent()?;
    let candidate = parent.join(name);
    if !fs::metadata(&candidate).is_ok_and(|metadata| metadata.is_file()) {
        return None;
    }
    if candidate == app_executable {
        return None;
    }
    if let (Ok(candidate_path), Ok(app_path)) =
        (candidate.canonicalize(), app_executable.canonicalize())
        && candidate_path == app_path
    {
        return None;
    }
    Some(candidate)
}

/// The stable path client configurations point at.
pub(super) fn stable_bridge_path(env: &SetupEnvironment) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        let base = env.local_app_data()?;
        Ok(base.join("tTerm").join("bin").join("tterm-mcp.exe"))
    }
    #[cfg(not(windows))]
    {
        let home = env.home()?;
        Ok(home.join(".tterm").join("bin").join("tterm-mcp"))
    }
}

/// The running application's executable, refusing a temporary macOS copy.
pub(super) fn application_executable() -> Result<PathBuf, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Failed to find tTerm's executable: {error}"))?;
    #[cfg(target_os = "macos")]
    if is_temporary(executable.as_path()) {
        return Err(
            "tTerm is running from a disk image or from a temporary copy macOS made of \
             it. Move tTerm to the Applications folder, open it from there and try again."
                .to_string(),
        );
    }
    Ok(executable)
}

#[cfg(target_os = "macos")]
fn is_temporary(exe: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;

    if exe
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return true;
    }
    let Ok(path) = std::ffi::CString::new(exe.as_os_str().as_bytes()) else {
        return false;
    };
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is NUL-terminated and outlives the call, and `stat` is
    // read only once the call has filled it in.
    unsafe {
        libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) == 0
            && stat.assume_init().f_flag & libc::ST_RDONLY != 0
    }
}

/// Installs or refreshes the stable bridge and returns its path.
pub(super) fn refresh_shim(env: &SetupEnvironment, executable: &Path) -> Result<PathBuf, String> {
    let path = stable_bridge_path(env)?;
    let parent = path
        .parent()
        .ok_or_else(|| format!("The MCP bridge path '{}' has no parent.", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Failed to create '{}': {error}", parent.display()))?;
    let bridge_source =
        companion_bridge_executable(executable).unwrap_or_else(|| executable.to_path_buf());
    #[cfg(unix)]
    install_unix_shim(&path, &bridge_source)?;
    #[cfg(windows)]
    install_windows_copy(&path, &bridge_source)?;
    write_desktop_path(parent, executable)?;
    Ok(path)
}

/// Records the desktop executable next to the stable bridge for launch requests.
fn write_desktop_path(parent: &Path, executable: &Path) -> Result<(), String> {
    let is_bridge = executable
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| stem.contains("mcp"));
    if is_bridge {
        return Ok(());
    }
    let path = parent.join(DESKTOP_PATH_FILE);
    crate::config::atomic::atomic_write(&path, executable.to_string_lossy().as_bytes())
}

/// The exact shell script the Unix shim holds.
#[cfg(unix)]
pub(super) fn shim_content(executable: &Path) -> Result<String, String> {
    let executable = executable
        .to_str()
        .ok_or_else(|| "The application executable path is not valid UTF-8.".to_string())?;
    Ok(format!("#!/bin/sh\nexec {} \"$@\"\n", sh_quote(executable)))
}

#[cfg(unix)]
fn install_unix_shim(path: &Path, executable: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let content = shim_content(executable)?;
    if fs::read_to_string(path).ok().as_deref() != Some(content.as_str()) {
        crate::config::atomic::atomic_write(path, &content)?;
    }
    let permissions = fs::Permissions::from_mode(0o755);
    fs::set_permissions(path, permissions)
        .map_err(|error| format!("Failed to make '{}' executable: {error}", path.display()))
}

#[cfg(windows)]
fn install_windows_copy(path: &Path, executable: &Path) -> Result<(), String> {
    if same_file_contents(executable, path) {
        return Ok(());
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let temp = parent.join(format!(".tterm-mcp-{}.tmp", std::process::id()));
    if let Err(error) = fs::copy(executable, &temp) {
        let _ = fs::remove_file(&temp);
        return Err(format!(
            "Failed to copy tTerm to the MCP bridge path '{}': {error}",
            path.display()
        ));
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(format!(
            "The MCP bridge copy at '{}' is in use and could not be replaced. Close applications using it and try again: {error}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn same_file_contents(left: &Path, right: &Path) -> bool {
    use std::io::Read;

    let (Ok(mut left), Ok(mut right)) = (fs::File::open(left), fs::File::open(right)) else {
        return false;
    };
    let (Ok(left_meta), Ok(right_meta)) = (left.metadata(), right.metadata()) else {
        return false;
    };
    if left_meta.len() != right_meta.len() {
        return false;
    }
    let mut left_buffer = [0u8; 16 * 1024];
    let mut right_buffer = [0u8; 16 * 1024];
    loop {
        let Ok(left_read) = left.read(&mut left_buffer) else {
            return false;
        };
        let Ok(right_read) = right.read(&mut right_buffer) else {
            return false;
        };
        if left_read != right_read || left_buffer[..left_read] != right_buffer[..right_read] {
            return false;
        }
        if left_read == 0 {
            return true;
        }
    }
}

#[cfg(unix)]
fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Whether the stable shim is missing or points at a deleted executable.
pub(super) fn shim_is_broken(shim: &Path) -> bool {
    if !shim.is_file() {
        return true;
    }
    shim_target_missing(shim)
}

fn shim_target_missing(shim: &Path) -> bool {
    #[cfg(unix)]
    {
        let Ok(text) = fs::read_to_string(shim) else {
            return true;
        };
        shim_target(&text).is_none_or(|target| !Path::new(&target).exists())
    }
    #[cfg(not(unix))]
    {
        let _ = shim;
        false
    }
}

#[cfg(unix)]
fn shim_target(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim_start();
        if let Some(rest) = line.strip_prefix("exec")
            && rest.starts_with(char::is_whitespace)
        {
            return unquote_shell_word(rest.trim_start());
        }
    }
    None
}

#[cfg(unix)]
fn unquote_shell_word(text: &str) -> Option<String> {
    let mut output = String::new();
    let mut chars = text.chars().peekable();
    let mut in_single = false;
    while let Some(character) = chars.next() {
        if in_single {
            if character == '\'' {
                in_single = false;
            } else {
                output.push(character);
            }
            continue;
        }
        match character {
            ' ' | '\t' | '\n' => break,
            '\'' => in_single = true,
            '\\' => output.push(chars.next()?),
            _ => output.push(character),
        }
    }
    (!output.is_empty()).then_some(output)
}

/// The generic JSON snippet for a client, using the stable bridge path.
pub fn configuration_snippet(shim: &Path) -> Result<String, String> {
    let command = shim
        .to_str()
        .ok_or_else(|| "The MCP bridge path is not valid UTF-8.".to_string())?;
    let value = serde_json::json!({
        "mcpServers": {
            (super::SERVER_NAME): {
                "command": command,
                "args": ["--mcp"],
            }
        }
    });
    serde_json::to_string_pretty(&value)
        .map_err(|error| format!("Failed to format the MCP configuration: {error}"))
}
