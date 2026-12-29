//! `--mcp` helper resolution before any window, database or lock exists.
//!
//! The bridge uses the same identifier and isolated cache path as the running
//! application, including numbered debug instances, so it reaches the matching
//! endpoint without starting the application itself.

use std::ffi::OsString;

#[cfg(debug_assertions)]
use crate::check_instance::debug_identifier;
use crate::check_instance::runtime_paths;

/// Runs the MCP bridge when the command line asks for it; returns its exit
/// code, or `None` for an ordinary application launch.
pub fn run_helper_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !is_mcp_invocation(&args) {
        return None;
    }
    Some(match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tterm-gpui: {error}");
            2
        }
    })
}

fn is_mcp_invocation(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--mcp")
}

fn run() -> Result<i32, String> {
    let identifier = resolve_identifier(std::env::var_os("TTERM_GPUI_CHECK_INSTANCE"))?;
    let paths = runtime_paths(&identifier)?;
    let config =
        tterm_mcp::bridge::BridgeConfig::for_current_process(&identifier, paths.cache_dir)?;
    Ok(tterm_mcp::bridge::run_stdio(config))
}

#[cfg(debug_assertions)]
fn resolve_identifier(instance: Option<OsString>) -> Result<String, String> {
    debug_identifier(instance)
}

#[cfg(not(debug_assertions))]
fn resolve_identifier(_instance: Option<OsString>) -> Result<String, String> {
    Ok(crate::check_instance::IDENTIFIER.to_owned())
}

/// The cache directory for an already-resolved identifier.
#[cfg(test)]
fn cache_dir_for_identifier(identifier: &str) -> Result<std::path::PathBuf, String> {
    runtime_paths(identifier).map(|paths| paths.cache_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tterm_core::paths::AppPaths;

    #[test]
    fn mcp_flag_is_detected_anywhere_in_the_arguments() {
        assert!(is_mcp_invocation(&["--mcp".to_string()]));
        assert!(is_mcp_invocation(&[
            "--read-only".to_string(),
            "--mcp".to_string()
        ]));
        assert!(!is_mcp_invocation(&["--agent-report".to_string()]));
        assert!(!is_mcp_invocation(&[]));
    }

    #[test]
    fn normal_identifier_uses_the_native_cache_dir() {
        let identifier = resolve_identifier(None).expect("the normal identifier resolves");
        assert_eq!(identifier, crate::check_instance::IDENTIFIER);
        let cache = cache_dir_for_identifier(&identifier).expect("the cache dir resolves");
        let native = AppPaths::native(&identifier).expect("native paths resolve");
        assert_eq!(cache, native.cache_dir);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn numbered_instance_uses_an_isolated_cache_dir() {
        let identifier =
            resolve_identifier(Some("42".into())).expect("the numbered identifier resolves");
        assert_eq!(
            identifier,
            format!("{}.check-42", crate::check_instance::IDENTIFIER)
        );
        let cache = cache_dir_for_identifier(&identifier).expect("the cache dir resolves");
        assert_eq!(cache, std::env::temp_dir().join(&identifier).join("cache"));
        assert!(resolve_identifier(Some("not-a-number".into())).is_err());
    }
}
