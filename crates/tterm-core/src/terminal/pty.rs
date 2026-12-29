use super::types::ActivePty;
use portable_pty::{CommandBuilder, PtySize};
use serde::Serialize;
use std::ffi::OsStr;
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::sync::OnceLock;

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalShellProfile {
    pub shell: String,
    pub label: String,
    pub source: String,
    /// The WSL distribution a `wsl` shell starts; the default one when unset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wsl_distro: Option<String>,
    /// Whether `wsl_distro` is the one WSL starts when none is named.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub default_wsl_distro: bool,
}

pub fn build_terminal_command(
    shell_config: Option<crate::core::session::types::TerminalShellConfig>,
) -> Result<CommandBuilder, String> {
    let config = shell_config.unwrap_or_default();
    let home = resolve_home_dir();
    let start_dir = resolve_local_start_dir_with_home(config.cwd.as_deref(), &home)
        .unwrap_or_else(|| home.clone());

    #[cfg(target_os = "windows")]
    let mut cmd = super::windows_shell::build_windows_command(&config)?;

    #[cfg(not(target_os = "windows"))]
    let mut cmd = super::unix_shell::build_command(&config, &home)?;

    // After the shell is chosen: $SHELL tells which shell starts.
    #[cfg(unix)]
    super::local_integration::apply(&mut cmd);

    cmd.env("TERM", "xterm-256color");
    // xterm.js supports RGB colors; TUI programs otherwise quantize theme-derived fills.
    cmd.env("COLORTERM", "truecolor");
    cmd.env("HOME", &home);
    if std::env::var_os("LANG").is_none() {
        cmd.env("LANG", "en_US.UTF-8");
    }
    cmd.cwd(&start_dir);
    Ok(cmd)
}

/// The directory to start in when it is an absolute path that still exists.
/// A leading `~` is the home directory, so a saved local connection can
/// name the same folder on machines whose home directories differ.
pub fn resolve_local_start_dir_with_home(cwd: Option<&str>, home: &str) -> Option<String> {
    let cwd = expand_home(cwd?.trim(), home);
    // Git Bash reports `/c/dir`, where any Windows shell can start.
    #[cfg(target_os = "windows")]
    let cwd = super::shell_integration::msys_drive_path(&cwd).unwrap_or(cwd);
    let path = std::path::Path::new(&cwd);
    (path.is_absolute() && path.is_dir()).then_some(cwd)
}

/// [`resolve_local_start_dir_with_home`] using this device's home directory.
pub fn resolve_local_start_dir(cwd: Option<&str>) -> Option<String> {
    resolve_local_start_dir_with_home(cwd, &resolve_home_dir())
}

/// `path` with a leading `~`, alone or before a separator, replaced by `home`.
fn expand_home(path: &str, home: &str) -> String {
    match path.strip_prefix('~') {
        Some("") => home.to_string(),
        Some(rest) if rest.starts_with('/') || rest.starts_with('\\') => {
            format!("{}{rest}", home.trim_end_matches(['/', '\\']))
        }
        _ => path.to_string(),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn apply_macos_login_shell_env(cmd: &mut CommandBuilder) {
    for (key, value) in macos_login_shell_env() {
        if should_import_macos_login_shell_env(key) {
            cmd.env(key, value);
        }
    }

    let mut path = macos_shell_path();
    // `tterm` runs in tTerm's tabs whether or not the command is installed.
    // Last, so that it never stands in for a program of the user's.
    if let Some(bin) = crate::system_integration::tab_bin_dir().and_then(std::path::Path::to_str)
        && !path.split(':').any(|entry| entry == bin)
    {
        path.push(':');
        path.push_str(bin);
    }
    cmd.env("PATH", path);
}

/// The PATH a local tab starts with, before tTerm's own launcher directory:
/// the login shell's, with the common package-manager locations.
#[cfg(target_os = "macos")]
pub(super) fn macos_shell_path() -> String {
    let inherited = std::env::var_os("PATH");
    let login = macos_login_shell_env()
        .iter()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| OsStr::new(value.as_str()));
    resolve_macos_path(login.or(inherited.as_deref()))
}

/// Loads the login shell's environment in the background, so the first local
/// tab does not wait for `$SHELL -l` (which can take seconds with a heavy
/// profile). A tab opened before it finishes waits for the same load.
#[cfg(target_os = "macos")]
pub fn preload_login_shell_env() {
    std::thread::spawn(|| {
        macos_login_shell_env();
    });
}

#[cfg(target_os = "macos")]
fn macos_login_shell_env() -> &'static [(String, String)] {
    static LOGIN_SHELL_ENV: OnceLock<Vec<(String, String)>> = OnceLock::new();
    LOGIN_SHELL_ENV
        .get_or_init(load_macos_login_shell_env)
        .as_slice()
}

#[cfg(target_os = "macos")]
fn should_import_macos_login_shell_env(key: &str) -> bool {
    !matches!(key, "" | "PWD" | "OLDPWD" | "SHLVL" | "_")
}

#[cfg(target_os = "macos")]
fn load_macos_login_shell_env() -> Vec<(String, String)> {
    let shell = std::env::var("SHELL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/bin/zsh".to_string());

    let Ok(output) = std::process::Command::new(shell)
        .args(["-l", "-c", "/usr/bin/env -0"])
        .output()
    else {
        return Vec::new();
    };

    if !output.status.success() {
        return Vec::new();
    }

    String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .filter(|(key, _)| !key.trim().is_empty())
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

#[cfg(target_os = "macos")]
fn resolve_macos_path(path: Option<&OsStr>) -> String {
    let mut entries: Vec<String> = path
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.into_os_string().into_string().ok())
        .filter(|entry| !entry.trim().is_empty())
        .collect();

    // GUI-launched .app bundles do not inherit the user's terminal PATH.
    // Seed common macOS package-manager locations before the login shell runs.
    for entry in [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/usr/local/sbin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        if !entries.iter().any(|existing| existing == entry) {
            entries.push(entry.to_string());
        }
    }

    entries.join(":")
}

/// Finds `executable` in the directories of `path`, a PATH value.
pub(super) fn find_executable_in(executable: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .map(|dir| dir.join(executable))
        .find(|candidate| candidate.exists())
}

/// The shells a local tab can start. Async, because finding them on macOS
/// waits for the login shell's PATH.
pub async fn list_available_terminal_shells_service() -> Result<Vec<TerminalShellProfile>, String> {
    crate::core::blocking::run_blocking(|| {
        #[cfg(target_os = "windows")]
        let shells = super::windows_shell::list_windows_terminal_shells();
        #[cfg(not(target_os = "windows"))]
        let shells = super::unix_shell::list_shells();
        Ok(shells)
    })
    .await
}

/// Whether WSL has the distribution `name` installed for this user, which
/// never holds outside Windows.
pub fn wsl_distro_installed(name: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        super::windows_shell::wsl_distro_installed(name)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = name;
        false
    }
}

/// The WSL distributions installed for this user, none outside Windows or
/// when the registry can't be read.
pub(crate) fn wsl_distro_names() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        super::wsl_distros::installed_distros()
            .into_iter()
            .map(|distro| distro.name)
            .collect()
    }

    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Whether this device has the shell kind a default names: `auto` and
/// `custom` always, a built-in one such as `pwsh` or `wsl` only where it was
/// found. Other platforms start the login shell for those.
pub fn has_terminal_shell(kind: &str) -> bool {
    match kind {
        "auto" | "custom" => true,
        _ => {
            #[cfg(target_os = "windows")]
            {
                super::windows_shell::list_windows_terminal_shells()
                    .iter()
                    .any(|profile| profile.shell == kind)
            }

            #[cfg(not(target_os = "windows"))]
            {
                false
            }
        }
    }
}

/// The program a custom shell's path leads to on this machine, or why it
/// leads nowhere, for the settings to show before a tab tries it.
pub async fn check_local_shell_service(path: String) -> Result<String, String> {
    crate::core::blocking::run_blocking(move || {
        #[cfg(target_os = "windows")]
        let program = super::windows_shell::resolve_windows_custom_shell(&path);
        #[cfg(not(target_os = "windows"))]
        let program = super::unix_shell::resolve_custom_shell(&path);
        program
    })
    .await
}

pub struct LocalTerminalShellNameInput {
    pub shell: Option<String>,
    pub custom_path: Option<String>,
}

pub fn local_terminal_shell_name_service(arguments: LocalTerminalShellNameInput) -> Option<String> {
    let LocalTerminalShellNameInput { shell, custom_path } = arguments;

    #[cfg(target_os = "windows")]
    {
        super::windows_shell::shell_name(shell, custom_path)
    }

    #[cfg(not(target_os = "windows"))]
    {
        if shell.is_some_and(|shell| shell.trim().eq_ignore_ascii_case("custom")) {
            return shell_program_name(&custom_path?);
        }
        shell_program_name(&std::env::var("SHELL").ok()?)
    }
}

pub(super) fn shell_program_name(program: &str) -> Option<String> {
    let name = std::path::Path::new(program.trim()).file_stem()?.to_str()?;
    match name.to_ascii_lowercase().as_str() {
        "" => None,
        "powershell" => Some("PowerShell".to_string()),
        "cmd" | "pwsh" => Some(name.to_ascii_lowercase()),
        _ => Some(name.to_string()),
    }
}

pub(super) fn resolve_home_dir() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Ok(userprofile) = std::env::var("USERPROFILE") {
            let userprofile = userprofile.trim();
            if !userprofile.is_empty() {
                return userprofile.to_string();
            }
        }

        if let (Ok(home_drive), Ok(home_path)) =
            (std::env::var("HOMEDRIVE"), std::env::var("HOMEPATH"))
        {
            let home_drive = home_drive.trim();
            let home_path = home_path.trim();
            if !home_drive.is_empty() && !home_path.is_empty() {
                return format!("{}{}", home_drive, home_path);
            }
        }

        if let Ok(home) = std::env::var("HOME") {
            let home = home.trim();
            if !home.is_empty() {
                return home.to_string();
            }
        }

        "C:\\".to_string()
    }

    #[cfg(not(target_os = "windows"))]
    {
        std::env::var("HOME")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "/".to_string())
    }
}

pub fn spawn_local_pty(
    rows: u16,
    cols: u16,
    shell_config: Option<crate::core::session::types::TerminalShellConfig>,
    tab_id: &str,
    session_nonce: u32,
    tasks: crate::core::state::SessionTasks,
) -> Result<(u32, ActivePty), String> {
    let pty_system = portable_pty::native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("Failed to open PTY: {}", e))?;
    #[cfg(target_os = "windows")]
    log_conpty_source();

    let mut cmd = build_terminal_command(shell_config)?;
    super::local_env::apply_tab_env(&mut cmd, tab_id, session_nonce);
    #[cfg(target_os = "windows")]
    restore_child_ctrl_c_handling();
    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("Failed to spawn process: {}", e))?;

    let pid = child.process_id().unwrap_or(0);
    drop(pair.slave);

    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("Failed to take writer: {}", e))?;

    let active = ActivePty::new(writer, pair.master, child, tasks);

    Ok((pid, active))
}

/// Says once which ConPTY the local terminals got. portable-pty falls back to
/// the system one silently when the bundled `conpty.dll` is missing, and the
/// older system ones drop the color queries TUIs send at startup.
#[cfg(target_os = "windows")]
fn log_conpty_source() {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::core::w;

    static LOGGED: std::sync::Once = std::sync::Once::new();
    LOGGED.call_once(|| {
        // SAFETY: GetModuleHandleW only looks up a module this process already loaded.
        if unsafe { GetModuleHandleW(w!("conpty.dll")) }.is_ok() {
            eprintln!("Local terminals use the bundled ConPTY");
        } else {
            eprintln!(
                "Bundled conpty.dll is missing beside tTerm; local terminals use the system ConPTY"
            );
        }
    });
}

/// Clears any inherited `CTRL_C_EVENT`-ignored flag before spawning a local
/// Windows child into ConPTY.
///
/// On Windows, `SetConsoleCtrlHandler(NULL, TRUE)` is inherited across
/// `CreateProcessW`. When tTerm (or a test runner) is started from a shell or
/// launcher that ignores Ctrl+C—such as non-interactive MSYS2 / Git Bash—local
/// shells spawned inside ConPTY inherit that flag and ignore `0x03`.
#[cfg(target_os = "windows")]
fn restore_child_ctrl_c_handling() {
    use windows::Win32::System::Console::SetConsoleCtrlHandler;

    // SAFETY: Passing `None` and `false` only clears this process's inherited
    // ignore-Ctrl+C attribute so children spawned into ConPTY honor Ctrl+C.
    let _ = unsafe { SetConsoleCtrlHandler(None, false) };
}

#[cfg(test)]
mod tests {
    use super::{
        build_terminal_command, expand_home, resolve_local_start_dir_with_home, shell_program_name,
    };

    #[test]
    fn local_shell_advertises_truecolor() {
        let command = build_terminal_command(None).expect("build local shell");
        assert_eq!(command.get_env("TERM"), Some("xterm-256color".as_ref()));
        assert_eq!(command.get_env("COLORTERM"), Some("truecolor".as_ref()));
    }

    #[test]
    fn a_leading_tilde_names_the_home_directory() {
        assert_eq!(expand_home("~", "/home/me"), "/home/me");
        assert_eq!(expand_home("~/src/app", "/home/me/"), "/home/me/src/app");
        assert_eq!(expand_home(r"~\src", r"C:\Users\me"), r"C:\Users\me\src");
        // Another user's home and a name starting with `~` are left alone.
        assert_eq!(expand_home("~bob/src", "/home/me"), "~bob/src");
        assert_eq!(expand_home("/tmp/~", "/home/me"), "/tmp/~");
    }

    #[test]
    fn starts_only_in_a_directory_that_exists() {
        let dir = std::env::temp_dir();
        let home = dir.to_string_lossy().into_owned();
        assert_eq!(
            resolve_local_start_dir_with_home(Some("~"), &home),
            Some(home.clone())
        );
        assert_eq!(
            resolve_local_start_dir_with_home(Some("relative/dir"), &home),
            None
        );
        let missing = dir.join("tterm-missing-start-dir");
        assert_eq!(
            resolve_local_start_dir_with_home(Some(&missing.to_string_lossy()), &home),
            None
        );
        assert_eq!(resolve_local_start_dir_with_home(None, &home), None);
    }

    #[test]
    fn resolves_existing_directories_but_not_missing_ones() {
        let home = std::env::temp_dir().to_string_lossy().into_owned();
        let existing = std::env::temp_dir().to_string_lossy().into_owned();
        assert_eq!(
            resolve_local_start_dir_with_home(Some(&existing), &home),
            Some(existing.clone())
        );
        let tilde_dir = std::path::Path::new(&home).join("tterm-tilde-existing");
        std::fs::create_dir_all(&tilde_dir).expect("create test directory");
        let resolved = resolve_local_start_dir_with_home(Some("~/tterm-tilde-existing"), &home)
            .expect("a tilde path that exists");
        assert!(std::path::Path::new(&resolved).is_dir());
        let _ = std::fs::remove_dir_all(&tilde_dir);
        let missing = std::path::Path::new(&home).join("tterm-missing-cwd");
        assert_eq!(
            resolve_local_start_dir_with_home(Some(&missing.to_string_lossy()), &home),
            None
        );
    }

    #[test]
    fn names_shells_by_program() {
        assert_eq!(shell_program_name("/bin/zsh").as_deref(), Some("zsh"));
        assert_eq!(shell_program_name("pwsh.exe").as_deref(), Some("pwsh"));
        assert_eq!(shell_program_name("CMD.EXE").as_deref(), Some("cmd"));
        assert_eq!(
            shell_program_name("powershell.exe").as_deref(),
            Some("PowerShell")
        );
        assert_eq!(shell_program_name("  ").as_deref(), None);
    }
}

#[cfg(all(test, target_os = "windows"))]
#[path = "windows_color_tests.rs"]
mod windows_color_tests;
