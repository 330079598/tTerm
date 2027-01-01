//! Preferred client CLI invocations, always with separate arguments and no
//! shell.

use super::McpClient;
use super::SetupEnvironment;
use super::edits;

/// Runs the client's add command when its CLI is available.
pub(super) fn try_add(
    env: &SetupEnvironment,
    client: McpClient,
    shim: &str,
) -> Option<Result<(), String>> {
    let program_name = cli_program(client)?;
    let program = env.find_program(program_name)?;
    let name = edits::read_client(env, client)
        .ok()?
        .name
        .unwrap_or(super::SERVER_NAME);
    let args = add_args(client, shim, name);
    Some(run(&program, program_name, &args))
}

/// Runs the client's remove command when its CLI is available.
pub(super) fn try_remove(env: &SetupEnvironment, client: McpClient) -> Option<Result<(), String>> {
    let program_name = cli_program(client)?;
    let program = env.find_program(program_name)?;
    let name = edits::read_client(env, client)
        .ok()?
        .name
        .unwrap_or(super::SERVER_NAME);
    let args = remove_args(client, name);
    Some(run(&program, program_name, &args))
}

fn cli_program(client: McpClient) -> Option<&'static str> {
    match client {
        McpClient::ClaudeCode => Some("claude"),
        McpClient::Codex => Some("codex"),
        McpClient::Antigravity => Some("agy"),
        McpClient::Cursor | McpClient::OpenCode | McpClient::Pi => None,
    }
}

fn add_args(client: McpClient, shim: &str, name: &str) -> Vec<String> {
    match client {
        McpClient::ClaudeCode => vec![
            "mcp".to_string(),
            "add".to_string(),
            "--scope".to_string(),
            "user".to_string(),
            "--transport".to_string(),
            "stdio".to_string(),
            name.to_string(),
            "--".to_string(),
            shim.to_string(),
            "--mcp".to_string(),
        ],
        McpClient::Codex | McpClient::Antigravity => vec![
            "mcp".to_string(),
            "add".to_string(),
            name.to_string(),
            "--".to_string(),
            shim.to_string(),
            "--mcp".to_string(),
        ],
        McpClient::Cursor | McpClient::OpenCode | McpClient::Pi => Vec::new(),
    }
}

fn remove_args(client: McpClient, name: &str) -> Vec<String> {
    match client {
        McpClient::ClaudeCode => vec![
            "mcp".to_string(),
            "remove".to_string(),
            name.to_string(),
            "--scope".to_string(),
            "user".to_string(),
        ],
        McpClient::Codex | McpClient::Antigravity => {
            vec!["mcp".to_string(), "remove".to_string(), name.to_string()]
        }
        McpClient::Cursor | McpClient::OpenCode | McpClient::Pi => Vec::new(),
    }
}

fn run(program: &std::path::Path, program_name: &str, args: &[String]) -> Result<(), String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("Failed to run {program_name}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stderr.is_empty() {
        Err(format!(
            "{program_name} failed with status {}.",
            output.status
        ))
    } else {
        Err(format!("{program_name} failed: {stderr}"))
    }
}
