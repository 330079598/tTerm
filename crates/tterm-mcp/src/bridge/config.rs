//! Parsing of bridge CLI flags and environment variables.

use std::path::PathBuf;
use tterm_core::mcp::{ClientNarrowing, ENV_SESSION_NONCE, ENV_TAB_ID, McpAccessLevel};

use super::BridgeConfig;
use super::parent;
use crate::backend::TabContext;

/// Environment variable capping the bridge's maximum access level.
pub(crate) const ENV_MAX_ACCESS: &str = "TTERM_MCP_MAX_ACCESS";

impl BridgeConfig {
    /// Builds the bridge configuration from the current process arguments and
    /// environment, including best-effort parent process details.
    pub fn for_current_process(
        identifier: impl Into<String>,
        ipc_dir: impl Into<PathBuf>,
    ) -> Result<Self, String> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        Self::for_current_process_with_args(identifier, ipc_dir, &args)
    }

    /// Builds the bridge configuration from explicit arguments and the
    /// current process environment.
    pub fn for_current_process_with_args(
        identifier: impl Into<String>,
        ipc_dir: impl Into<PathBuf>,
        args: &[String],
    ) -> Result<Self, String> {
        Self::from_args_with_env(identifier.into(), ipc_dir.into(), args, |key| {
            std::env::var(key).ok()
        })
    }

    pub(crate) fn from_args_with_env(
        identifier: String,
        ipc_dir: PathBuf,
        args: &[String],
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let narrowing = parse_narrowing(args, &env)?;
        let tab_context = parse_tab_context(&env)?;
        let (parent_pid, parent_name) = parent::detect_parent();
        Ok(Self {
            identifier,
            ipc_dir,
            narrowing,
            tab_context,
            parent_pid,
            parent_name,
        })
    }
}

/// Parses `--read-only`, repeatable `--group` and the max-access environment.
pub(crate) fn parse_narrowing(
    args: &[String],
    env: &impl Fn(&str) -> Option<String>,
) -> Result<ClientNarrowing, String> {
    let mut max_access = match env(ENV_MAX_ACCESS)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        Some(value) => Some(parse_access_level(&value)?),
        None => None,
    };
    let mut groups = Vec::new();
    let mut read_only = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--read-only" => read_only = true,
            "--group" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "The --group flag needs a group path after it.".to_string())?;
                if value.is_empty() {
                    return Err("The --group flag needs a non-empty group path.".to_string());
                }
                groups.push(value.clone());
            }
            other => {
                if let Some(value) = other.strip_prefix("--group=") {
                    if value.is_empty() {
                        return Err("The --group flag needs a non-empty group path.".to_string());
                    }
                    groups.push(value.to_string());
                }
            }
        }
    }
    if read_only {
        max_access = Some(match max_access {
            Some(level) => level.capped_at(McpAccessLevel::ReadOnly),
            None => McpAccessLevel::ReadOnly,
        });
    }
    Ok(ClientNarrowing { max_access, groups })
}

/// Parses tab id and session nonce environment variables.
pub(crate) fn parse_tab_context(
    env: &impl Fn(&str) -> Option<String>,
) -> Result<Option<TabContext>, String> {
    let Some(tab_id) = env(ENV_TAB_ID).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let session_nonce = match env(ENV_SESSION_NONCE)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        Some(text) => Some(text.parse::<u64>().map_err(|_| {
            format!("Set {ENV_SESSION_NONCE} to a non-negative integer or unset it.")
        })?),
        None => None,
    };
    Ok(Some(TabContext {
        tab_id,
        session_nonce,
    }))
}

fn parse_access_level(value: &str) -> Result<McpAccessLevel, String> {
    let normalized: String = value
        .chars()
        .filter(|character| !matches!(character, '-' | '_') && !character.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    match normalized.as_str() {
        "hidden" => Ok(McpAccessLevel::Hidden),
        "readonly" => Ok(McpAccessLevel::ReadOnly),
        "confirm" => Ok(McpAccessLevel::Confirm),
        "trusted" => Ok(McpAccessLevel::Trusted),
        "fullytrusted" => Ok(McpAccessLevel::FullyTrusted),
        _ => Err(format!(
            "Unsupported {ENV_MAX_ACCESS} value \"{value}\". Use hidden, readOnly, confirm, trusted or fullyTrusted."
        )),
    }
}
