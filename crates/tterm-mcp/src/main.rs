//! Standalone console bridge binary for the tTerm MCP endpoint.
//!
//! This binary intentionally has no GPUI dependency and no Windows GUI
//! subsystem marker, so its stdio pipes stay reliable under GUI release
//! sessions and it never pulls the window runtime into an MCP client process.

use std::path::PathBuf;

use tterm_core::paths::AppPaths;
use tterm_mcp::bridge::{BridgeConfig, run_stdio};

const DEFAULT_IDENTIFIER: &str = "com.tterm.app";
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
    let cache_dir = match non_empty_env(ENV_CACHE_DIR) {
        Some(path) => PathBuf::from(path),
        None => AppPaths::native(&identifier)?.cache_dir,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = BridgeConfig::for_current_process_with_args(identifier, cache_dir, &args)?;
    Ok(run_stdio(config))
}

fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
