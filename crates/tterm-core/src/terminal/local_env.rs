//! Environment variables that let an agent inside a local tab identify it to MCP.

use portable_pty::CommandBuilder;

use crate::mcp::{ENV_SESSION_NONCE, ENV_TAB_ID};

/// Sets the tab id and session nonce on a local shell command, replacing any
/// inherited values so a tTerm launched from another tab cannot leak them.
pub(super) fn apply_tab_env(cmd: &mut CommandBuilder, tab_id: &str, session_nonce: u32) {
    cmd.env_remove(ENV_TAB_ID);
    cmd.env_remove(ENV_SESSION_NONCE);
    cmd.env(ENV_TAB_ID, tab_id);
    cmd.env(ENV_SESSION_NONCE, session_nonce.to_string());
    if is_wsl_command(cmd) {
        apply_wsl_env(cmd);
    }
}

fn is_wsl_command(cmd: &CommandBuilder) -> bool {
    cmd.get_argv()
        .first()
        .and_then(|program| program.to_str())
        .map(|program| program.rsplit(['/', '\\']).next().unwrap_or(program))
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("wsl") || name.eq_ignore_ascii_case("wsl.exe")
        })
}

fn apply_wsl_env(cmd: &mut CommandBuilder) {
    let existing = cmd.get_env("WSLENV").and_then(|value| value.to_str());
    let merged = merge_wsl_env(existing, &[ENV_TAB_ID, ENV_SESSION_NONCE]);
    cmd.env("WSLENV", merged);
}

/// Adds each name as a `/u` entry to a colon-separated `WSLENV` value,
/// keeping existing entries and flags and skipping names already listed.
fn merge_wsl_env(existing: Option<&str>, names: &[&str]) -> String {
    let mut entries: Vec<String> = existing
        .into_iter()
        .flat_map(|value| value.split(':'))
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect();
    for name in names {
        let listed = entries.iter().any(|entry| {
            entry
                .split('/')
                .next()
                .is_some_and(|existing_name| existing_name.eq_ignore_ascii_case(name))
        });
        if !listed {
            entries.push(format!("{name}/u"));
        }
    }
    entries.join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_tab_id_and_nonce_on_the_local_command_and_replaces_stale_values() {
        let mut cmd =
            crate::terminal::pty::build_terminal_command(None).expect("build local shell");
        cmd.env(ENV_TAB_ID, "old-tab");
        cmd.env(ENV_SESSION_NONCE, "41");
        apply_tab_env(&mut cmd, "tab-7", 9);
        assert_eq!(cmd.get_env(ENV_TAB_ID), Some("tab-7".as_ref()));
        assert_eq!(cmd.get_env(ENV_SESSION_NONCE), Some("9".as_ref()));
    }

    #[test]
    fn merges_wsl_env_without_duplicating_listed_names() {
        assert_eq!(
            merge_wsl_env(None, &[ENV_TAB_ID, ENV_SESSION_NONCE]),
            format!("{ENV_TAB_ID}/u:{ENV_SESSION_NONCE}/u")
        );
        assert_eq!(
            merge_wsl_env(
                Some(&format!("PATH/l:{ENV_TAB_ID}/w:EXTRA/p")),
                &[ENV_TAB_ID, ENV_SESSION_NONCE]
            ),
            format!("PATH/l:{ENV_TAB_ID}/w:EXTRA/p:{ENV_SESSION_NONCE}/u")
        );
        assert_eq!(
            merge_wsl_env(
                Some(&format!("{ENV_SESSION_NONCE}:{ENV_TAB_ID}/l")),
                &[ENV_TAB_ID, ENV_SESSION_NONCE]
            ),
            format!("{ENV_SESSION_NONCE}:{ENV_TAB_ID}/l")
        );
    }

    #[test]
    fn adds_wsl_env_only_for_wsl_commands() {
        let mut wsl = CommandBuilder::new("C:\\Windows\\System32\\WSL.EXE");
        wsl.env("WSLENV", "KEEP/w");
        apply_tab_env(&mut wsl, "tab-1", 3);
        let merged = format!("KEEP/w:{ENV_TAB_ID}/u:{ENV_SESSION_NONCE}/u");
        assert_eq!(wsl.get_env("WSLENV"), Some(merged.as_ref()));

        for program in ["cmd.exe", "powershell.exe", "pwsh", "bash.exe", "nu"] {
            let mut cmd = CommandBuilder::new(program);
            apply_tab_env(&mut cmd, "tab-1", 3);
            assert_eq!(cmd.get_env("WSLENV"), None, "{program}");
        }
    }
}
