//! Password handling and output redaction for elevated MCP commands.
//!
//! The dedicated sudo password is resolved without consulting the profile's
//! interactive sudo-autofill switch, fed only through the isolated channel's
//! stdin, and removed from every byte of returned output.

use zeroize::Zeroizing;

use super::ExecOutcome;
use super::connect::{VAULT_LOCKED_ERROR, map_plan_error};
use crate::core::session::load_saved_ssh_password;
use crate::core::session::types::sudo_secret_key;
use crate::mcp::redact::{MIN_SECRET_LEN, REDACTED, redact_text};
use crate::ssh::secret_store::types::SecretStoreState;

const SHORT_SECRET_REDACTED: &str = "[REDACTED]";

/// Resolves the password used for an MCP sudo command.
///
/// Only the saved sudo password and the host login password are considered;
/// the profile's `sudo_autofill` preference is deliberately not read.
pub(crate) fn resolve_mcp_sudo_password(
    secrets: &SecretStoreState,
    profile_id: &str,
    profile_name: &str,
) -> Result<Option<Zeroizing<String>>, String> {
    if !secrets.unlocked().map_err(map_plan_error)? {
        return Err(VAULT_LOCKED_ERROR.to_string());
    }
    let profile_id = profile_id.trim();
    let profile_name = profile_name.trim();
    if !profile_id.is_empty() {
        let sudo_key = sudo_secret_key(profile_id);
        if let Some(password) = secrets.get_password(&sudo_key).map_err(map_plan_error)?
            && !password.is_empty()
        {
            return Ok(Some(Zeroizing::new(password)));
        }
    }
    let id = (!profile_id.is_empty()).then_some(profile_id);
    let name = (!profile_name.is_empty()).then_some(profile_name);
    if let Some(password) = load_saved_ssh_password(secrets, id, name).map_err(map_plan_error)?
        && !password.is_empty()
    {
        return Ok(Some(Zeroizing::new(password)));
    }
    Ok(None)
}

fn quote_shell_word(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Wraps an inner command in a non-interactive sudo invocation.
///
/// When a password may be supplied, a separate `sudo -v` step consumes only
/// the password line so the inner command can never read it as stdin.
pub(crate) fn wrap_sudo_command(inner_command: &str, has_password: bool) -> String {
    let quoted = quote_shell_word(inner_command);
    if has_password {
        format!(
            "if ! sudo -n true 2>/dev/null; then sudo -S -p '' -v </dev/stdin >/dev/null || exit 1; fi; sudo -n -- sh -c {quoted} </dev/null"
        )
    } else {
        format!("sudo -n -- sh -c {quoted} </dev/null")
    }
}

/// Redacts the sudo password from both output streams of an elevated command.
pub(crate) fn redact_sudo_outcome(
    outcome: &mut ExecOutcome,
    sudo_password: Option<&Zeroizing<String>>,
) {
    let Some(password) = sudo_password else {
        return;
    };
    let secret = password.as_str();
    if secret.is_empty() {
        return;
    }
    outcome.stdout = redact_stream(&outcome.stdout, secret);
    outcome.stderr = redact_stream(&outcome.stderr, secret);
}

fn redact_stream(text: &str, secret: &str) -> String {
    let redacted = redact_text(text, &[secret]);
    if !redacted.contains(secret) {
        return redacted;
    }
    let fallback = if secret.chars().count() < MIN_SECRET_LEN {
        redacted.replace(secret, SHORT_SECRET_REDACTED)
    } else {
        redacted
    };
    if !fallback.contains(secret) {
        return fallback;
    }
    let final_text = fallback.replace(secret, REDACTED);
    if final_text.contains(secret) {
        final_text.replace(secret, "")
    } else {
        final_text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(stdout: &str, stderr: &str) -> ExecOutcome {
        ExecOutcome {
            exit_status: Some(0),
            signal: None,
            timed_out: false,
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
            stdout_truncated: false,
            stderr_truncated: false,
            duration_ms: 1,
        }
    }

    #[test]
    fn sudo_wrapper_quotes_the_inner_command_and_picks_the_password_form() {
        assert_eq!(
            wrap_sudo_command("echo 'hi'", false),
            "sudo -n -- sh -c 'echo '\\''hi'\\''' </dev/null"
        );
        let with_password = wrap_sudo_command("echo 'hi'", true);
        assert_eq!(
            with_password,
            "if ! sudo -n true 2>/dev/null; then sudo -S -p '' -v </dev/stdin >/dev/null || exit 1; fi; sudo -n -- sh -c 'echo '\\''hi'\\''' </dev/null"
        );
    }

    #[test]
    fn sudo_wrapper_preserves_newlines_and_special_characters_safely() {
        let inner = "printf 'line one' $HOME `id`; echo done\necho 'line two'";
        let wrapped = wrap_sudo_command(inner, false);
        assert!(
            wrapped.starts_with("sudo -n -- sh -c '"),
            "missing wrapper prefix: {wrapped}"
        );
        assert!(wrapped.ends_with("' </dev/null"), "bad suffix: {wrapped}");
        assert!(
            wrapped.contains("'\\''line one'\\'' $HOME `id`"),
            "unexpected quoting: {wrapped}"
        );
        assert!(
            wrapped.contains("\necho '\\''line two'\\'''"),
            "newline was not preserved: {wrapped}"
        );
        let multiline = wrap_sudo_command("echo 'a'\necho 'b'", true);
        assert!(multiline.contains("'echo '\\''a'\\''\necho '\\''b'\\'''"));
    }

    #[test]
    fn sudo_output_redaction_covers_long_and_short_passwords() {
        let long = Zeroizing::new("supersecret".to_string());
        let mut closed = outcome("value supersecret leaked", "error: supersecret rejected");
        redact_sudo_outcome(&mut closed, Some(&long));
        assert_eq!(closed.stdout, "value [redacted] leaked");
        assert_eq!(closed.stderr, "error: [redacted] rejected");

        let short = Zeroizing::new("pw".to_string());
        let mut short_outcome = outcome("pw pw", "failed with pw");
        redact_sudo_outcome(&mut short_outcome, Some(&short));
        assert!(short_outcome.stdout.contains(SHORT_SECRET_REDACTED));
        assert!(short_outcome.stderr.contains(SHORT_SECRET_REDACTED));
        assert!(!short_outcome.stdout.contains("pw"));
        assert!(!short_outcome.stderr.contains("pw"));

        let mut unchanged = outcome("plain", "error");
        redact_sudo_outcome(&mut unchanged, None);
        assert_eq!(unchanged.stdout, "plain");
        assert_eq!(unchanged.stderr, "error");
    }
}
