//! Turns a saved tab into a launch the native window can perform safely.

use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::profiles::storage::find_profile;
use tterm_core::workspace::local_shells::connections::{
    local_shell_connection, with_current_local_shell,
};
use tterm_core::workspace::local_shells::default_shell::default_shell_choice;
use tterm_core::workspace::local_shells::types::{LocalShellChoice, ShellConfig};
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType};

use crate::app::command::serial::{ProfileLookup, SerialTabSettings, serial_launch_options};
use crate::app::command::{LaunchSource, SshProfileSelector, TabLaunch};

const SHELL_FIELD: &str = "terminalShell";
const SHELL_PATH_FIELD: &str = "terminalShellCustomPath";
const SHELL_ARGS_FIELD: &str = "terminalShellCustomArgs";
const SHELL_ID_FIELD: &str = "terminalShellId";
#[cfg(windows)]
const SHELL_DISTRO_FIELD: &str = "terminalShellWslDistro";
const CWD_FIELD: &str = "cwd";
const SESSION_LOG_FIELD: &str = "sessionLog";

/// A saved tab as a safe launch, or as an inert placeholder that keeps its
/// saved fields for the next save.
pub(crate) fn launch_for_tab(tab: &Tab, config: &AppConfig) -> TabLaunch {
    launch_for_tab_with_profile_source(tab, config, &find_profile)
}

/// The launch for a saved tab, with saved serial connections looked up
/// through `find_serial_profile`, so a test can answer without the database.
pub(crate) fn launch_for_tab_with_profile_source(
    tab: &Tab,
    config: &AppConfig,
    find_serial_profile: &ProfileLookup<'_>,
) -> TabLaunch {
    match tab.tab_type {
        TabType::Terminal => match local_options(tab, config) {
            Ok(options) => {
                TabLaunch::restored_tab(tab.clone(), LaunchSource::Local(Box::new(options)))
            }
            Err(reason) => TabLaunch::unsupported(tab.clone(), reason),
        },
        TabType::Ssh if is_temporary_ssh(tab) => restore_quick(tab),
        TabType::Ssh => match ssh_selector(tab) {
            Some(selector) => {
                TabLaunch::restored_tab(tab.clone(), LaunchSource::SshProfile { selector })
            }
            None => TabLaunch::unsupported(
                tab.clone(),
                "The saved SSH tab has no saved connection to reopen safely.".to_string(),
            ),
        },
        TabType::Telnet | TabType::RawTcp => {
            let kind = if tab.tab_type == TabType::Telnet {
                ConnectionType::Telnet
            } else {
                ConnectionType::RawTcp
            };
            let Some(saved) = tab
                .connection
                .as_ref()
                .filter(|fields| fields.connection_type == Some(kind))
            else {
                return TabLaunch::unsupported(
                    tab.clone(),
                    "The saved network connection type is missing or inconsistent.".into(),
                );
            };
            let options = PtyConnectionOptions {
                connection_type: Some(kind.as_str().into()),
                profile_id: saved.profile_id.clone(),
                profile_name: saved.profile_name.clone(),
                host: saved.host.clone(),
                port: saved.port.map(|p| u16::try_from(p).unwrap_or(0)),
                encoding: saved.encoding.clone(),
                session_log: saved.session_log.clone(),
                ..Default::default()
            };
            TabLaunch::restored_tab(tab.clone(), LaunchSource::Network(Box::new(options)))
        }
        TabType::Serial => match serial_launch(tab, find_serial_profile) {
            Ok(options) => TabLaunch::serial(tab.clone(), options),
            Err(reason) => TabLaunch::unsupported(tab.clone(), reason),
        },
        _ => TabLaunch::unsupported(
            tab.clone(),
            format!(
                "The saved '{}' tab is not supported by the GPUI client yet.",
                String::from(tab.tab_type.clone())
            ),
        ),
    }
}

/// The connection a saved serial tab reopens, from its saved connection or
/// from the port it copied into the workspace.
fn serial_launch(
    tab: &Tab,
    find_serial_profile: &ProfileLookup<'_>,
) -> Result<PtyConnectionOptions, String> {
    let connection = tab
        .connection
        .as_ref()
        .ok_or_else(|| "The saved serial tab has no connection fields.".to_string())?;
    if connection.connection_type != Some(ConnectionType::Serial) {
        return Err("The saved serial tab is not a serial port.".to_string());
    }
    serial_launch_options(
        &SerialTabSettings::from_connection(connection),
        find_serial_profile,
    )
}

pub(in crate::app::window) fn local_options(
    tab: &Tab,
    config: &AppConfig,
) -> Result<PtyConnectionOptions, String> {
    let connection = tab
        .connection
        .as_ref()
        .ok_or_else(|| "The saved local tab has no connection fields.".to_string())?;
    if connection.connection_type != Some(ConnectionType::Terminal) {
        return Err("The saved local tab is not a local shell.".to_string());
    }

    // The current settings are trusted; a shell id that no longer exists
    // leaves the saved path untouched and is handled below.
    let current = with_current_local_shell(Some(connection), &config.local_shells)
        .ok_or_else(|| "The saved local shell is unavailable.".to_string())?;
    let shell = saved_text(&current, SHELL_FIELD, "auto");
    let shell_id = saved_text(&current, SHELL_ID_FIELD, "");
    let trusted_custom =
        !shell_id.is_empty() && config.local_shells.iter().any(|saved| saved.id == shell_id);

    let cwd = saved_text(&current, CWD_FIELD, "");
    let mut choice = LocalShellChoice {
        shell: shell.to_string(),
        ..LocalShellChoice::default()
    };

    match shell {
        "auto" | "cmd" | "powershell" | "pwsh" | "git-bash" => {}
        "custom" => {
            if !trusted_custom {
                return Err(
                    "The saved custom shell no longer exists in Settings, so its saved command \
                     was not run."
                        .to_string(),
                );
            }
            let path = saved_text(&current, SHELL_PATH_FIELD, "");
            if path.is_empty() || !valid_text(path) {
                return Err("The saved custom shell has no usable program path.".to_string());
            }
            choice.custom_path = Some(path.to_string());
            let args = saved_text(&current, SHELL_ARGS_FIELD, "");
            choice.custom_args = (!args.is_empty() && valid_text(args)).then(|| args.to_string());
        }
        "wsl" => {
            #[cfg(windows)]
            {
                let distro = saved_text(&current, SHELL_DISTRO_FIELD, "");
                if !distro.is_empty() && !valid_distro(distro) {
                    return Err("The saved WSL distribution name is not safe to start.".to_string());
                }
                choice.wsl_distro = (!distro.is_empty()).then(|| distro.to_string());
            }
            #[cfg(not(windows))]
            {
                return Err("WSL tabs can only be restored on Windows.".to_string());
            }
        }
        _ => {
            return Err(
                "The saved shell is not recognized, so the tab was kept without starting it."
                    .to_string(),
            );
        }
    }

    let mut options = local_options_for_choice(&choice)?;
    options.profile_id = current.profile_id.clone();
    options.profile_name = current.profile_name.clone();
    options.cwd = (!cwd.is_empty() && valid_text(cwd)).then(|| cwd.to_string());
    // A saved tab keeps its own logging choice; an unrecognized or missing one
    // follows the logging setting, which is what `None` already means.
    let session_log = saved_text(&current, SESSION_LOG_FIELD, "");
    if let Some(policy) = tterm_core::connections::profile_connections::normalize_session_log_policy(
        Some(session_log),
    ) {
        options.session_log = Some(policy.to_string());
    }
    Ok(options)
}

/// The options a shell chosen in the launcher starts with. An explicit Auto
/// stays Auto; it is never replaced by the configured default.
pub(in crate::app::window) fn local_options_for_choice(
    choice: &LocalShellChoice,
) -> Result<PtyConnectionOptions, String> {
    let shell = choice.shell.trim();
    let mut options = PtyConnectionOptions {
        connection_type: Some("terminal".to_string()),
        terminal_shell: Some(shell.to_string()),
        ..PtyConnectionOptions::default()
    };

    match shell {
        "auto" | "cmd" | "powershell" | "pwsh" | "git-bash" => {}
        "custom" => {
            let path = choice
                .custom_path
                .as_deref()
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .ok_or_else(|| {
                    "The selected custom shell has no usable program path.".to_string()
                })?;
            if !valid_text(path) {
                return Err(
                    "The selected custom shell's program path is not safe to start.".to_string(),
                );
            }
            options.terminal_shell_custom_path = Some(path.to_string());
            let args = choice
                .custom_args
                .as_deref()
                .map(str::trim)
                .filter(|args| !args.is_empty());
            if let Some(args) = args
                && !valid_text(args)
            {
                return Err(
                    "The selected custom shell's arguments are not safe to start.".to_string(),
                );
            }
            if let Some(args) = args {
                options.terminal_shell_custom_args = Some(args.to_string());
            }
        }
        "wsl" => {
            #[cfg(windows)]
            {
                let distro = choice
                    .wsl_distro
                    .as_deref()
                    .map(str::trim)
                    .filter(|distro| !distro.is_empty());
                if let Some(distro) = distro
                    && !valid_distro(distro)
                {
                    return Err(
                        "The selected WSL distribution name is not safe to start.".to_string()
                    );
                }
                if let Some(distro) = distro {
                    options.terminal_shell_wsl_distro = Some(distro.to_string());
                }
            }
            #[cfg(not(windows))]
            {
                return Err("WSL shells can only start on Windows.".to_string());
            }
        }
        _ => {
            return Err(format!(
                "The selected shell '{shell}' is not supported, so it was not started."
            ));
        }
    }
    Ok(options)
}

/// The launch for a folder named on the command line: the configured default
/// local shell, starting in that folder. The folder is connection data, so a
/// name with spaces or shell punctuation is never parsed as a command.
pub(in crate::app::window) fn folder_launch(
    saved_id: String,
    directory: &str,
    config: &AppConfig,
) -> TabLaunch {
    let choice = default_shell_choice(&ShellConfig::from(config));
    let mut tab = Tab::new(saved_id, "", TabType::Terminal);
    tab.set_connection(Some(local_shell_connection(&choice, Some(directory))));
    match local_options_for_choice(&choice) {
        Ok(mut options) => {
            options.cwd = Some(directory.to_string());
            TabLaunch::selected_shell(tab, options)
        }
        Err(reason) => TabLaunch::unsupported(tab, reason),
    }
}

// Legacy tabs may have a name only. A temporary connection also stores
// its display name there, which must never select an unrelated host.
fn is_temporary_ssh(tab: &Tab) -> bool {
    tab.connection.as_ref().is_some_and(|conn| {
        conn.profile_id
            .as_deref()
            .is_none_or(|id| id.trim().is_empty())
            && (tab.quick_connect == Some(true)
                || conn.auth_method.as_deref() == Some("auto")
                || conn.host.is_some())
    })
}

fn restore_quick(tab: &Tab) -> TabLaunch {
    use tterm_core::connections::quick_connect::quick_connection_from_tab;
    use tterm_core::connections::quick_launch::connection_options_for_quick;
    let valid = tab.connection.as_ref().is_some_and(|conn| {
        conn.connection_type == Some(ConnectionType::Ssh)
            && conn.port.is_none_or(|port| (1..=65535).contains(&port))
            && conn.saved_field("jumpHosts").is_none_or(|raw| {
                raw.is_null()
                    || serde_json::from_value::<
                        Vec<tterm_core::connections::quick_connect::JumpHostConnection>,
                    >(raw.clone())
                    .is_ok()
            })
    });
    if valid
        && let Some(quick) = quick_connection_from_tab(tab)
        && quick.jump_hosts.as_ref().is_none_or(|hops| {
            hops.iter().all(|hop| {
                hop.port > 0
                    && !hop.host.trim().is_empty()
                    && !hop.username.trim().is_empty()
                    && valid_text(&hop.host)
                    && valid_text(&hop.username)
            })
        })
        && !quick.host.trim().is_empty()
        && !quick.username.trim().is_empty()
        && valid_text(&quick.host)
        && valid_text(&quick.username)
    {
        return TabLaunch::restored_tab(
            tab.clone(),
            LaunchSource::SshOptions(Box::new(connection_options_for_quick(&quick))),
        );
    }
    TabLaunch::unsupported(
        tab.clone(),
        "Check the temporary SSH host, port and username before reconnecting.".into(),
    )
}

fn ssh_selector(tab: &Tab) -> Option<SshProfileSelector> {
    let connection = tab.connection.as_ref()?;
    if connection.connection_type != Some(ConnectionType::Ssh) {
        return None;
    }
    if let Some(id) = connection
        .saved_field("profileId")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        return Some(SshProfileSelector::Id(id.to_string()));
    }
    connection
        .saved_field("profileName")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(|name| SshProfileSelector::Name(name.to_string()))
}

fn saved_text<'a>(connection: &'a TabConnection, key: &str, fallback: &'a str) -> &'a str {
    match connection.saved_field(key) {
        None | Some(serde_json::Value::Null) => fallback,
        Some(serde_json::Value::String(value)) => value,
        Some(_) => fallback,
    }
}

fn valid_text(value: &str) -> bool {
    !value.chars().any(char::is_control)
}

#[cfg(windows)]
fn valid_distro(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

#[cfg(test)]
mod tests;
