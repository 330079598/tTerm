//! Both desktop and standalone MCP binaries must discover the same endpoint.
use std::env;

/// Resolves the channel from the override, defaulting by Cargo profile.
pub fn resolve_channel() -> &'static str {
    match env::var(super::APP_CHANNEL_ENV) {
        Ok(value) if !value.trim().is_empty() => match value.trim() {
            "production" => "production",
            "gpui-dev" => "gpui-dev",
            other => super::fail(&format!(
                "TTERM_APP_CHANNEL '{other}' is invalid; expected 'production' or 'gpui-dev'"
            )),
        },
        _ => match env::var("PROFILE").as_deref() {
            Ok("release") => "production",
            _ => "gpui-dev",
        },
    }
}

/// Maps a channel to its application identifier and display name.
pub fn identity_for(channel: &str) -> (&'static str, &'static str) {
    match channel {
        "production" => ("com.stone.tTerm", "tTerm"),
        _ => ("com.stone.tTerm.gpui-dev", "tTerm GPUI Dev"),
    }
}
