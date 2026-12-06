//! Answers a sudo password prompt from the passwords a connection saved.
//!
//! Both clients ask the same two questions: which saved password would answer
//! a sudo prompt, and whether to type it into a session that is still waiting.
//! The checks live here so the clients only translate their command arguments.

use crate::core::arguments::{
    GetSudoPasswordSourceInput, SudoPasswordContext, WriteSavedPasswordForSudoInput,
};
use crate::core::state::ActiveSession;
use crate::ssh::context::ConnectionContext;
use crate::ssh::secret_store::types::SecretStoreState;

use super::{SudoPasswordSource, load_saved_sudo_password};

/// The saved password a sudo prompt in this profile would be answered with, or
/// `None` when the profile turned sudo autofill off or has none.
///
/// The credential store is read on a worker thread: the password may sit in
/// the vault behind a key derivation.
pub async fn get_sudo_password_source(
    secret_state: SecretStoreState,
    arguments: GetSudoPasswordSourceInput,
) -> Result<Option<SudoPasswordSource>, String> {
    let GetSudoPasswordSourceInput {
        profile_id,
        profile_name,
    } = arguments;
    let secret_state = secret_state.clone();
    crate::core::blocking::run_blocking(move || {
        Ok(load_saved_sudo_password(
            &secret_state,
            profile_id.as_deref(),
            profile_name.as_deref(),
        )?
        .map(|(_, source)| source))
    })
    .await
}

/// Writes the saved sudo password to an SSH session, but only while `prompt`
/// is still the session's last output line.
///
/// Returns false when there is no saved password, the session moved on, or the
/// prompt is no longer waiting. The session map and the saved password are read
/// on a worker thread: the locks are taken with blocking calls and the password
/// may sit behind the credential store.
pub async fn write_saved_password_for_sudo(
    app: ConnectionContext,
    secret_state: SecretStoreState,
    arguments: WriteSavedPasswordForSudoInput,
) -> Result<bool, String> {
    let WriteSavedPasswordForSudoInput {
        tab_id,
        session_nonce,
        profile_id,
        profile_name,
        prompt,
    } = arguments;

    crate::core::blocking::run_blocking(move || {
        write_saved_password_for_sudo_blocking(
            SudoPasswordContext {
                app: &app,
                secret_state: &secret_state,
            },
            &tab_id,
            session_nonce,
            profile_id.as_deref(),
            profile_name.as_deref(),
            &prompt,
        )
    })
    .await
}

/// Writes the saved password to the session when its generation and its last
/// output line still name the prompt, never to a reconnecting session.
fn write_saved_password_for_sudo_blocking(
    context: SudoPasswordContext<'_>,
    tab_id: &str,
    session_nonce: u32,
    profile_id: Option<&str>,
    profile_name: Option<&str>,
    prompt: &str,
) -> Result<bool, String> {
    let SudoPasswordContext { app, secret_state } = context;
    let state = app.ptys.upgrade().ok_or("Prompt session is closed")?;
    let map = state.blocking_read();
    let session = map
        .get(tab_id)
        .ok_or_else(|| format!("PTY session {} not found", tab_id))?;
    if session.session_nonce != session_nonce {
        return Ok(false);
    }

    let mut active_guard = session.active.blocking_lock();
    let active = active_guard
        .as_mut()
        .ok_or_else(|| format!("PTY session {} is reconnecting", tab_id))?;
    let ActiveSession::Ssh(ssh) = active else {
        return Err("Saved SSH password cannot be written to a local terminal.".to_string());
    };
    if !ssh.output_tail.awaits_prompt(prompt) {
        return Ok(false);
    }

    let Some((password, _)) = load_saved_sudo_password(secret_state, profile_id, profile_name)?
    else {
        return Ok(false);
    };

    // The channel takes ownership, so only this copy can be wiped here.
    let encoded = ssh.encoding.encode_input(password.as_bytes());
    let mut data = zeroize::Zeroizing::new(Vec::with_capacity(encoded.len() + 1));
    data.extend_from_slice(&encoded);
    data.push(b'\n');
    if let std::borrow::Cow::Owned(mut converted) = encoded {
        zeroize::Zeroize::zeroize(&mut converted);
    }

    // Behind any paste still being sent, like the keys typed before it.
    ssh.input
        .send(data.to_vec())
        .map_err(|_| format!("PTY session {} is not writable", tab_id))?;
    crate::session_log::record_credential_injection(&app.log, tab_id);
    Ok(true)
}
