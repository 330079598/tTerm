//! Safe cross-device fallbacks for reopening collapsed local tabs.
//!
//! A collapsed set synced from another machine can name a shell or directory
//! this device does not have. The pane still opens with the configured default
//! shell in the home directory, with a dim notice explaining what changed, so
//! split layouts stay intact and the stored set is never rewritten.

use serde_json::Value;
use tterm_core::config::AppConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::terminal::pty::resolve_local_start_dir;
use tterm_core::workspace::local_shells::default_shell::default_shell_choice;
use tterm_core::workspace::local_shells::types::{LocalShellChoice, ShellConfig};
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection};

use crate::locale::Locale;
use crate::terminal_demo::command::{LaunchSource, TabLaunch};
use crate::terminal_demo::window::session_workspace::launch::{
    local_options, local_options_for_choice,
};

const SHELL_FIELD: &str = "terminalShell";
const SHELL_NAME_FIELD: &str = "terminalShellName";
const CWD_FIELD: &str = "cwd";

/// The launch for a collapsed local tab, with any cross-device degradation
/// recorded as a startup notice, and whether it fell back.
pub(super) fn restored_local_launch(
    mut saved: Tab,
    config: &AppConfig,
    locale: &Locale,
) -> (TabLaunch, bool) {
    let original = local_options(&saved, config);
    let (mut options, missing_shell, fallback_choice) =
        if original.is_ok() && !is_windows_only_on_this_device(&saved) {
            match original {
                Ok(options) => (options, None, None),
                Err(reason) => return (TabLaunch::unsupported(saved, reason), false),
            }
        } else {
            let label = original_shell_label(&saved);
            let choice = default_shell_choice(&ShellConfig::from(config));
            let (choice, options) = match local_options_for_choice(&choice) {
                Ok(options) => (choice, options),
                Err(_) => {
                    let choice = LocalShellChoice::default();
                    match local_options_for_choice(&choice) {
                        Ok(options) => (choice, options),
                        Err(reason) => return (TabLaunch::unsupported(saved, reason), false),
                    }
                }
            };
            (options, Some(label), Some(choice))
        };

    let saved_cwd = saved
        .connection
        .as_ref()
        .and_then(|connection| connection.saved_field(CWD_FIELD))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|cwd| !cwd.trim().is_empty());
    let missing_dir = match saved_cwd {
        Some(cwd) if cwd_is_usable(&cwd) => {
            options.cwd = Some(cwd);
            None
        }
        Some(cwd) => {
            options.cwd = None;
            Some(cwd)
        }
        None => None,
    };

    let fell_back = missing_shell.is_some() || missing_dir.is_some();
    if fell_back {
        let mut connection = saved.connection.clone().unwrap_or_default();
        if let Some(choice) = &fallback_choice {
            apply_choice(&mut connection, choice);
        }
        if missing_dir.is_some() {
            connection.set_cwd(None);
        }
        saved.set_connection(Some(connection));
    }
    let notice = fallback_notice(missing_shell.as_deref(), missing_dir.as_deref(), locale);
    let launch = TabLaunch::restored_tab(saved, LaunchSource::Local(Box::new(options)))
        .with_startup_notice(notice);
    (launch, fell_back)
}

fn cwd_is_usable(cwd: &str) -> bool {
    !cwd.chars().any(char::is_control) && resolve_local_start_dir(Some(cwd)).is_some()
}

/// A human-readable label for the shell the other device saved.
fn original_shell_label(tab: &Tab) -> String {
    let connection = tab.connection.as_ref();
    let candidates = [
        connection.and_then(|connection| connection.saved_field(SHELL_NAME_FIELD)),
        tab.saved_field(SHELL_NAME_FIELD),
    ];
    for value in candidates.into_iter().flatten() {
        if let Some(label) = value
            .as_str()
            .map(str::trim)
            .filter(|label| !label.is_empty())
        {
            return label.to_string();
        }
    }
    if let Some(name) = tab
        .shell_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return name.to_string();
    }
    connection
        .and_then(|connection| connection.saved_field(SHELL_FIELD))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|shell| !shell.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "custom".to_string())
}

/// Replaces a launch connection's shell with the fallback choice while
/// keeping its other saved fields.
fn apply_choice(connection: &mut TabConnection, choice: &LocalShellChoice) {
    connection.set_connection_type(Some(ConnectionType::Terminal));
    connection.set_saved_field(SHELL_FIELD, Some(Value::String(choice.shell.clone())));
    let custom = choice.shell == "custom";
    connection.set_terminal_shell_custom_path(
        custom
            .then(|| choice.custom_path.clone().unwrap_or_default())
            .filter(|path| !path.is_empty()),
    );
    connection.set_terminal_shell_custom_args(
        custom
            .then(|| choice.custom_args.clone().unwrap_or_default())
            .filter(|args| !args.is_empty()),
    );
    connection.set_terminal_shell_id(
        custom
            .then(|| choice.shell_id.clone().unwrap_or_default())
            .filter(|id| !id.is_empty()),
    );
    let wsl = choice.shell == "wsl";
    connection.set_terminal_shell_wsl_distro(
        wsl.then(|| choice.wsl_distro.clone().unwrap_or_default())
            .filter(|distro| !distro.is_empty()),
    );
}

#[cfg(not(windows))]
fn is_windows_only_on_this_device(tab: &Tab) -> bool {
    tab.connection
        .as_ref()
        .and_then(|connection| connection.saved_field(SHELL_FIELD))
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|shell| matches!(shell, "cmd" | "powershell" | "git-bash" | "wsl"))
}

#[cfg(windows)]
fn is_windows_only_on_this_device(_tab: &Tab) -> bool {
    false
}

fn fallback_notice(
    missing_shell: Option<&str>,
    missing_dir: Option<&str>,
    locale: &Locale,
) -> Option<String> {
    match (missing_shell, missing_dir) {
        (Some(shell), Some(dir)) => {
            let arguments = [
                ("shell", ArgumentValue::Text(shell)),
                ("dir", ArgumentValue::Text(dir)),
            ];
            Some(translate_notice(
                locale,
                keys::collapsed_tabs::FALLBACK_BOTH,
                &arguments,
            ))
        }
        (Some(shell), None) => {
            let arguments = [("shell", ArgumentValue::Text(shell))];
            Some(translate_notice(
                locale,
                keys::collapsed_tabs::FALLBACK_UNAVAILABLE_SHELL,
                &arguments,
            ))
        }
        (None, Some(dir)) => {
            let arguments = [("dir", ArgumentValue::Text(dir))];
            Some(translate_notice(
                locale,
                keys::collapsed_tabs::FALLBACK_MISSING_DIR,
                &arguments,
            ))
        }
        (None, None) => None,
    }
}

fn translate_notice(
    locale: &Locale,
    key: TranslationKey,
    arguments: &[(&str, ArgumentValue<'_>)],
) -> String {
    locale
        .translate(TranslationRequest::new(key).arguments(arguments))
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a collapsed-tabs fallback notice: {error}");
            key.as_str().to_string()
        })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use tterm_core::config::AppConfig;
    use tterm_core::i18n::language::Language;
    use tterm_core::workspace::tab::Tab;

    use super::restored_local_launch;
    use crate::locale::Locale;

    fn local_tab(connection: serde_json::Value) -> Tab {
        serde_json::from_value(serde_json::json!({
            "id": "tab-1",
            "title": "Shell",
            "type": "terminal",
            "connection": connection,
        }))
        .expect("local tab")
    }

    fn locale() -> Locale {
        Locale::new(Language::En)
    }

    fn existing_dir() -> String {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/collapsed-fallback-tests")
            .join(format!(
                "case-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&dir).expect("create test directory");
        dir.to_string_lossy().into_owned()
    }

    #[test]
    fn a_normal_local_tab_keeps_its_shell_and_directory_without_a_notice() {
        let dir = existing_dir();
        let tab = local_tab(serde_json::json!({
            "type": "terminal",
            "terminalShell": "auto",
            "cwd": dir,
        }));
        let (launch, fell_back) = restored_local_launch(tab, &AppConfig::default(), &locale());

        assert!(!fell_back);
        let options = launch.connection_options().expect("local shell options");
        assert_eq!(options.cwd.as_deref(), Some(dir.as_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unknown_custom_shell_falls_back_without_keeping_its_path() {
        let tab = local_tab(serde_json::json!({
            "type": "terminal",
            "terminalShell": "custom",
            "terminalShellId": "removed-shell",
            "terminalShellCustomPath": "/untrusted/program",
            "terminalShellCustomArgs": "--run",
        }));
        let config = AppConfig::default();
        let (launch, fell_back) = restored_local_launch(tab, &config, &locale());

        assert!(fell_back);
        let options = launch.connection_options().expect("fallback shell options");
        assert_ne!(options.terminal_shell.as_deref(), Some("custom"));
        assert_eq!(options.terminal_shell_custom_path, None);
        let connection = launch.saved().connection.as_ref().expect("connection");
        assert_eq!(
            connection
                .saved_field("terminalShellCustomPath")
                .and_then(serde_json::Value::as_str),
            None
        );
        assert!(launch.is_restored());
    }

    #[test]
    fn missing_shell_and_directory_both_get_one_notice() {
        let tab = local_tab(serde_json::json!({
            "type": "terminal",
            "terminalShell": "made-up",
            "cwd": "/definitely-missing-collapsed-dir",
        }));
        let (launch, fell_back) = restored_local_launch(tab, &AppConfig::default(), &locale());

        assert!(fell_back);
        let mut launch = launch;
        let notice = launch.take_startup_notice().expect("fallback notice");
        assert!(notice.contains("Shell made-up is unavailable"));
        assert!(notice.contains("/definitely-missing-collapsed-dir"));
        assert!(notice.contains("home directory"));
        let connection = launch.saved().connection.as_ref().expect("connection");
        assert_eq!(
            connection
                .saved_field("cwd")
                .and_then(serde_json::Value::as_str),
            None
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn a_windows_only_shell_falls_back_on_other_platforms() {
        let tab = local_tab(serde_json::json!({
            "type": "terminal",
            "terminalShell": "powershell",
        }));
        let (launch, fell_back) = restored_local_launch(tab, &AppConfig::default(), &locale());

        assert!(fell_back);
        let options = launch.connection_options().expect("fallback shell options");
        assert_ne!(options.terminal_shell.as_deref(), Some("powershell"));
        let mut launch = launch;
        let notice = launch.take_startup_notice().expect("fallback notice");
        assert!(notice.contains("Shell powershell is unavailable"));
    }
}
