//! The resume agent name mapping and directory matching helpers.

use tterm_terminal::js_text::contains_control;

/// The settings key a resume record stores for an agent report id.
pub(super) fn resume_agent_name(agent: &str) -> String {
    match agent {
        "claude" => "claudeCode".to_owned(),
        "opencode" => "openCode".to_owned(),
        _ => agent.to_owned(),
    }
}

/// Whether a hook's reported directory matches the shell's start directory.
pub(super) fn agent_resume_cwd_matches(hook_cwd: Option<&str>, shell_cwd: Option<&str>) -> bool {
    let (Some(hook_cwd), Some(shell_cwd)) = (hook_cwd, shell_cwd) else {
        return false;
    };
    if hook_cwd.is_empty() || shell_cwd.is_empty() {
        return false;
    }
    if contains_control(&format!("{hook_cwd}{shell_cwd}")) {
        return false;
    }
    normalize_resume_cwd(hook_cwd) == normalize_resume_cwd(shell_cwd)
}

pub(super) fn normalize_resume_cwd(path: &str) -> String {
    let slashes = path.replace('\\', "/");
    let unprefixed = if let Some(rest) = slashes.strip_prefix("//?/") {
        if rest
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC/"))
        {
            format!("//{}", &rest[4..])
        } else {
            rest.to_owned()
        }
    } else {
        slashes
    };
    let bytes = unprefixed.as_bytes();
    let windows_drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/';
    if windows_drive || unprefixed.starts_with("//") {
        unprefixed.to_lowercase()
    } else {
        path.to_owned()
    }
}
