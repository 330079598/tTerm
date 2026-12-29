//! Detecting supported MCP clients and locating their user-level config files.

use std::path::PathBuf;

use super::McpClient;
use super::SetupEnvironment;

/// Where a client's user-level MCP configuration lives.
pub(super) fn config_path(env: &SetupEnvironment, client: McpClient) -> Result<PathBuf, String> {
    match client {
        McpClient::ClaudeCode => Ok(env.home()?.join(".claude.json")),
        McpClient::Codex => Ok(codex_dir(env)?.join("config.toml")),
        McpClient::Cursor => Ok(env.home()?.join(".cursor").join("mcp.json")),
        McpClient::OpenCode => {
            let directory = opencode_dir(env)?;
            let json = directory.join("opencode.json");
            if json.exists() {
                return Ok(json);
            }
            let jsonc = directory.join("opencode.jsonc");
            if jsonc.exists() {
                return Ok(jsonc);
            }
            Ok(json)
        }
        McpClient::Pi => Ok(pi_dir(env)?.join("mcp.json")),
        McpClient::Antigravity => Ok(env
            .home()?
            .join(".gemini")
            .join("config")
            .join("mcp_config.json")),
    }
}

fn codex_dir(env: &SetupEnvironment) -> Result<PathBuf, String> {
    if let Some(path) = env.env_path("CODEX_HOME") {
        return Ok(path);
    }
    Ok(env.home()?.join(".codex"))
}

fn opencode_dir(env: &SetupEnvironment) -> Result<PathBuf, String> {
    if let Some(path) = env.env_path("XDG_CONFIG_HOME") {
        return Ok(path.join("opencode"));
    }
    Ok(env.home()?.join(".config").join("opencode"))
}

fn pi_dir(env: &SetupEnvironment) -> Result<PathBuf, String> {
    if let Some(path) = env.env_path("PI_CODING_AGENT_DIR") {
        return Ok(path);
    }
    Ok(env.home()?.join(".pi").join("agent"))
}

/// Whether a client is installed or has run on this computer.
pub(super) fn detected(env: &SetupEnvironment, client: McpClient) -> bool {
    match client {
        McpClient::ClaudeCode => {
            env.find_program("claude").is_some()
                || home_dir_exists(env, &[".claude"])
                || env
                    .env_path("CLAUDE_CONFIG_DIR")
                    .is_some_and(|path| path.exists())
        }
        McpClient::Codex => {
            env.find_program("codex").is_some() || codex_dir(env).is_ok_and(|path| path.exists())
        }
        McpClient::Cursor => {
            env.find_program("cursor").is_some() || home_dir_exists(env, &[".cursor"])
        }
        McpClient::OpenCode => {
            env.find_program("opencode").is_some()
                || opencode_dir(env).is_ok_and(|path| path.exists())
        }
        McpClient::Pi => {
            env.find_program("pi").is_some() || pi_dir(env).is_ok_and(|path| path.exists())
        }
        McpClient::Antigravity => {
            env.find_program("agy").is_some() || home_dir_exists(env, &[".gemini", "config"])
        }
    }
}

fn home_dir_exists(env: &SetupEnvironment, parts: &[&str]) -> bool {
    let Ok(home) = env.home() else {
        return false;
    };
    let path = parts
        .iter()
        .fold(home.to_path_buf(), |path, part| path.join(part));
    path.exists()
}
