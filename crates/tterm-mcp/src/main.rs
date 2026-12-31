//! Standalone console bridge binary for the tTerm MCP endpoint.
//!
//! This binary intentionally has no GPUI dependency and no Windows GUI
//! subsystem marker, so its stdio pipes stay reliable under GUI release
//! sessions and it never pulls the window runtime into an MCP client process.

use std::path::PathBuf;

use tterm_core::paths::AppPaths;
use tterm_mcp::bridge::{BridgeConfig, run_stdio};

const DEFAULT_IDENTIFIER: &str = env!("TTERM_APP_IDENTIFIER");
const ENV_IDENTIFIER: &str = "TTERM_MCP_IDENTIFIER";
const ENV_CACHE_DIR: &str = "TTERM_MCP_CACHE_DIR";

fn main() {
    let code = match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tterm-mcp: {error}");
            2
        }
    };
    std::process::exit(code);
}

fn run() -> Result<i32, String> {
    let identifier =
        non_empty_env(ENV_IDENTIFIER).unwrap_or_else(|| DEFAULT_IDENTIFIER.to_string());
    let mut paths = AppPaths::native(&identifier)?;
    if let Some(path) = non_empty_env(ENV_CACHE_DIR) {
        paths.cache_dir = PathBuf::from(path);
    }
    let config = BridgeConfig::for_current_process(identifier, paths)?;
    Ok(run_stdio(config))
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
