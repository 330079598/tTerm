//! Connection options built from a saved profile for clients that open sessions.

use crate::core::session::types::{JumpHostOptions, PtyConnectionOptions};
use crate::profiles::types::SavedProfile;

/// Builds the connection a saved remote or serial profile describes.
///
/// Secrets are left unset; `resolve_ssh_password` fills them from the store.
pub fn connection_options_for_profile(
    profile: &SavedProfile,
) -> Result<PtyConnectionOptions, String> {
    match profile.connection_type.as_str() {
        "ssh" => ssh_connection_options_for_profile(profile),
        "telnet" | "tcp" => Ok(PtyConnectionOptions {
            connection_type: Some(profile.connection_type.clone()),
            profile_id: Some(profile.id.clone()),
            profile_name: Some(profile.name.clone()),
            host: profile.host.clone(),
            port: profile.port,
            encoding: profile.encoding.clone(),
            session_log: profile.session_log.clone(),
            ..Default::default()
        }),
        "serial" => Ok(serial_connection_options_for_profile(profile)),
        _ => Err(format!(
            "'{}' is not a supported remote or serial connection",
            profile.name
        )),
    }
}

/// Builds the connection a saved SSH profile describes, for callers that only
/// work over SSH, such as tunnels.
pub fn ssh_connection_options_for_profile(
    profile: &SavedProfile,
) -> Result<PtyConnectionOptions, String> {
    if profile.connection_type != "ssh" {
        return Err(format!("'{}' is not an SSH connection", profile.name));
    }
    let uses_key = profile.auth_method.as_deref() == Some("key");
    let jump_hosts = if profile.uses_jump_host() {
        profile
            .jump_hosts
            .iter()
            .map(|jump| JumpHostOptions {
                host: Some(jump.host.clone()),
                port: Some(jump.port),
                username: Some(jump.username.clone()),
                password: None,
                auth_method: Some(jump.auth_method.clone()),
                private_key_path: (jump.auth_method == "key")
                    .then(|| jump.private_key_path.clone())
                    .flatten(),
                private_key_passphrase: None,
                certificate_path: (jump.auth_method == "key")
                    .then(|| jump.certificate_path.clone())
                    .flatten(),
                profile_id: jump.profile_id.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };

    Ok(PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        profile_id: Some(profile.id.clone()),
        profile_name: Some(profile.name.clone()),
        host: profile.host.clone(),
        port: profile.port,
        username: profile.username.clone(),
        ignore_saved_password: profile.ignore_saved_password,
        keepalive_interval_secs: Some(profile.keepalive_interval_secs.min(u16::MAX as u32) as u16),
        keepalive_count_max: Some(profile.keepalive_count_max.min(u16::MAX as u32) as u16),
        private_key_path: uses_key.then(|| profile.private_key_path.clone()).flatten(),
        certificate_path: uses_key.then(|| profile.certificate_path.clone()).flatten(),
        auth_method: profile.auth_method.clone(),
        agent_forward: profile.agent_forward,
        jump_hosts,
        encoding: profile.encoding.clone(),
        ssh_shell_integration: profile.ssh_shell_integration,
        session_log: profile.session_log.clone(),
        proxy: profile.proxy.clone(),
        ..PtyConnectionOptions::default()
    })
}

/// Only the desktop picker may launch local programs. SSH-only callers must
/// continue to reject local profiles, even on a name collision.
pub(super) fn local_connection_options(
    profile: &SavedProfile,
) -> Result<PtyConnectionOptions, String> {
    let mut options = PtyConnectionOptions {
        connection_type: Some("terminal".into()),
        profile_id: Some(profile.id.clone()),
        profile_name: Some(profile.name.clone()),
        session_log: profile.session_log.clone(),
        terminal_shell: Some("auto".into()),
        ..Default::default()
    };
    if let Some(local) = profile
        .local_terminal
        .clone()
        .map(|value| value.normalized())
    {
        if local.shell == "custom" && local.custom_path.is_none() {
            return Err("Choose a program for the custom shell.".into());
        }
        if [
            Some(&local.shell),
            local.custom_path.as_ref(),
            local.start_directory.as_ref(),
            local.custom_args.as_ref(),
            local.wsl_distro.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|s| s.chars().any(char::is_control))
        {
            return Err("Remove control characters from the local shell settings.".into());
        }
        options.terminal_shell = Some(local.shell);
        options.terminal_shell_custom_path = local.custom_path;
        options.terminal_shell_custom_args = local.custom_args;
        #[cfg(windows)]
        {
            options.terminal_shell_wsl_distro = local.wsl_distro;
        }
        options.cwd = local.start_directory;
    }
    Ok(options)
}

/// Builds the connection a saved serial profile describes.
///
/// Saved settings are normalized first, so a record written by an older
/// version still opens with values the port accepts.
fn serial_connection_options_for_profile(profile: &SavedProfile) -> PtyConnectionOptions {
    let raw = serde_json::to_value(&profile.serial).unwrap_or(serde_json::Value::Null);
    let serial = crate::serial::settings::normalize_serial_settings(&raw);
    PtyConnectionOptions {
        connection_type: Some("serial".to_string()),
        profile_id: Some(profile.id.clone()),
        profile_name: Some(profile.name.clone()),
        encoding: profile.encoding.clone(),
        session_log: profile.session_log.clone(),
        serial: Some(serial),
        ..PtyConnectionOptions::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(json: serde_json::Value) -> SavedProfile {
        serde_json::from_value(json).expect("profile should deserialize")
    }

    #[test]
    fn options_carry_key_auth_and_enabled_jump_hosts() {
        let profile = profile(serde_json::json!({
            "id": "p1", "name": "prod", "connection_type": "ssh",
            "host": "10.0.0.5", "port": 2222, "username": "deploy",
            "auth_method": "key", "private_key_path": "/keys/id",
            "use_jump_host": true,
            "jump_hosts": [{"host": "bastion", "port": 22, "username": "ops", "auth_method": "password"}]
        }));
        let options = connection_options_for_profile(&profile).expect("connection options");
        assert_eq!(options.host.as_deref(), Some("10.0.0.5"));
        assert_eq!(options.port, Some(2222));
        assert_eq!(options.private_key_path.as_deref(), Some("/keys/id"));
        assert_eq!(options.jump_hosts.len(), 1);
        assert_eq!(options.jump_hosts[0].host.as_deref(), Some("bastion"));
    }

    #[test]
    fn options_skip_a_disabled_jump_chain_and_password_profiles_carry_no_key() {
        let profile = profile(serde_json::json!({
            "id": "p1", "name": "prod", "connection_type": "ssh",
            "host": "h", "username": "u", "auth_method": "password",
            "private_key_path": "/stale/key",
            "use_jump_host": false,
            "jump_hosts": [{"host": "bastion", "port": 22, "username": "ops"}]
        }));
        let options = connection_options_for_profile(&profile).expect("connection options");
        assert!(options.jump_hosts.is_empty());
        assert!(options.private_key_path.is_none());
    }

    #[test]
    fn non_ssh_and_non_serial_profiles_are_rejected() {
        let profile = profile(serde_json::json!({
            "id": "p1", "name": "local", "connection_type": "terminal"
        }));
        let error = connection_options_for_profile(&profile).expect_err("rejected");
        assert_eq!(
            error,
            "'local' is not a supported remote or serial connection"
        );
        assert!(ssh_connection_options_for_profile(&profile).is_err());
    }

    #[test]
    fn serial_options_carry_the_saved_settings_encoding_and_session_log() {
        let profile = profile(serde_json::json!({
            "id": "p1", "name": "console", "connection_type": "serial",
            "encoding": "gbk", "session_log": "always",
            "serial": {
                "port": " /dev/ttyUSB0 ", "baudRate": 9600, "dataBits": 7,
                "parity": "even", "stopBits": 2, "flowControl": "hardware",
                "lineEnding": "crlf", "receiveNewline": "lf",
                "localEcho": true, "timestamps": true, "hexView": true
            }
        }));

        let options = connection_options_for_profile(&profile).expect("connection options");
        let serial = options.serial.expect("serial settings");

        assert_eq!(options.connection_type.as_deref(), Some("serial"));
        assert_eq!(options.profile_id.as_deref(), Some("p1"));
        assert_eq!(options.profile_name.as_deref(), Some("console"));
        assert_eq!(options.encoding.as_deref(), Some("gbk"));
        assert_eq!(options.session_log.as_deref(), Some("always"));
        assert_eq!(serial.port, "/dev/ttyUSB0");
        assert_eq!(serial.baud_rate, 9600);
        assert_eq!(serial.data_bits, 7);
        assert_eq!(serial.parity, crate::serial::SerialParity::Even);
        assert_eq!(serial.stop_bits, 2);
        assert_eq!(
            serial.flow_control,
            crate::serial::SerialFlowControl::Hardware
        );
        assert_eq!(serial.line_ending, crate::serial::SerialLineEnding::Crlf);
        assert_eq!(
            serial.receive_newline,
            crate::serial::SerialReceiveNewline::Lf
        );
        assert!(serial.local_echo);
        assert!(serial.timestamps);
        assert!(serial.hex_view);
        assert!(options.host.is_none());
        assert!(ssh_connection_options_for_profile(&profile).is_err());
    }

    #[test]
    fn serial_profiles_without_saved_settings_open_with_the_defaults() {
        let profile = profile(serde_json::json!({
            "id": "p1", "name": "console", "connection_type": "serial"
        }));

        let options = connection_options_for_profile(&profile).expect("connection options");
        let serial = options.serial.expect("serial settings");

        assert_eq!(serial.port, "");
        assert_eq!(serial.baud_rate, 115_200);
        assert_eq!(serial.data_bits, 8);
        assert_eq!(serial.stop_bits, 1);
        assert_eq!(serial.parity, crate::serial::SerialParity::None);
        assert!(!serial.local_echo);
        assert!(!serial.timestamps);
        assert!(!serial.hex_view);
        assert!(options.encoding.is_none());
        assert!(options.session_log.is_none());
    }

    #[test]
    fn options_keep_the_profiles_connection_and_session_choices() {
        let profile = profile(serde_json::json!({
            "id": "p1", "name": "prod", "connection_type": "ssh",
            "host": "h", "username": "u", "auth_method": "agent",
            "agent_forward": true, "encoding": "gbk",
            "ssh_shell_integration": false, "session_log": "always"
        }));

        let options = connection_options_for_profile(&profile).expect("connection options");

        assert!(options.agent_forward);
        assert_eq!(options.encoding.as_deref(), Some("gbk"));
        assert_eq!(options.ssh_shell_integration, Some(false));
        assert_eq!(options.session_log.as_deref(), Some("always"));
    }
}
