//! Agent integration on an SSH host, for agents that run there: the same
//! hooks and plugin files as on this computer, read and written over the
//! tab's SFTP connection. A config directory comes from the host's
//! environment as an interactive login shell sets it up, where users export
//! such variables, or else from its default under the home directory.
//!
//! SFTP's rename will not replace an existing file on OpenSSH, so files are
//! rewritten in place, which also writes a symlinked settings file (dotfile
//! managers) through its link. A settings file's previous text is kept
//! beside it as `<name>.tterm-bak` first, as on this computer.
//!
//! Manual agents are not listed for remote installation: they have no hooks
//! or plugin file to install on the server, and their protocol snippet is
//! shown locally instead.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use russh::client::{Handle, Handler};
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::StatusCode;
use tokio::io::AsyncWriteExt;

use crate::agents::custom::CustomAgent;
use crate::agents::integration::AgentIntegrationStatus;
use crate::agents::integration::ConfigSource;
use crate::agents::integration::IntegrationState;
use crate::agents::integration::json;
use crate::agents::integration::json::Object;
use crate::agents::integration::registry::AgentSpec;
use crate::agents::integration::registry::Integration;
use crate::agents::integration::registry::find_spec;
use crate::agents::integration::registry::specs;
use crate::agents::integration::status_of;
use crate::sftp::internal::exec::RemoteScript;

/// Bounds reading the host's environment: a login shell that takes longer
/// leaves the variables only it sets unread.
const ENV_TIMEOUT: Duration = Duration::from_secs(10);

/// Separates the environment `sh` got from the one the login shell set up.
const LOGIN_MARKER: &str = "TTERM-AGENT-LOGIN-ENV";

/// Prints the environment twice: as `sh` got it, then as the user's
/// interactive login shell sets it up. Its noise goes to /dev/null, and
/// shells that refuse `-l -i -c` (csh) leave the first.
const ENV_SCRIPT: &str = concat!(
    "env\n",
    "echo TTERM-AGENT-LOGIN-ENV\n",
    "\"${SHELL:-/bin/sh}\" -l -i -c env </dev/null 2>/dev/null\n",
);

const NO_HOME: &str = "The server did not say where its home directory is. \
                       tTerm asks with sh, which this server may not have.";

/// The variables in `env` output that the config directories depend on;
/// the login shell's values win over those `sh` got.
fn parse_env(output: &str, specs: &[AgentSpec]) -> HashMap<String, String> {
    let mut wanted: Vec<&str> = vec!["HOME"];
    for spec in specs {
        if !spec.variable.is_empty() && !wanted.contains(&spec.variable.as_str()) {
            wanted.push(&spec.variable);
        }
    }
    let mut env = HashMap::new();
    for line in output.lines() {
        if line.trim_end() == LOGIN_MARKER {
            continue;
        }
        if let Some((name, value)) = line.split_once('=')
            && wanted.contains(&name)
        {
            env.insert(name.to_string(), value.to_string());
        }
    }
    env
}

fn join(base: &str, parts: &[String]) -> String {
    parts
        .iter()
        .fold(base.trim_end_matches('/').to_string(), |path, part| {
            format!("{path}/{part}")
        })
}

/// The agent's variable when it holds an absolute path (`~` is the home
/// directory), else its default under the home directory.
fn config_dir(spec: &AgentSpec, env: &HashMap<String, String>) -> Option<(String, ConfigSource)> {
    let home = env.get("HOME").filter(|home| home.starts_with('/'));
    let from_variable = if spec.variable.is_empty() {
        None
    } else {
        env.get(&spec.variable)
    }
    .map(|dir| dir.trim())
    .and_then(|dir| match dir.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            home.map(|home| join(home, &[]) + rest)
        }
        _ => Some(dir.to_string()),
    })
    .filter(|dir| dir.starts_with('/'));
    if let Some(dir) = from_variable {
        return Some((join(&dir, &spec.under_variable), ConfigSource::Environment));
    }
    home.map(|home| (join(home, &spec.default_dir), ConfigSource::Default))
}

fn target_path(spec: &AgentSpec, dir: &str) -> String {
    match &spec.integration {
        Integration::Hooks(hooks) => join(dir, std::slice::from_ref(&hooks.file)),
        Integration::Plugin(plugin) => join(dir, &plugin.path),
        Integration::Manual => dir.to_string(),
    }
}

/// What the file at `path` holding `text` (none when missing) means.
fn state_of(spec: &AgentSpec, text: Option<&str>, path: &str) -> Result<IntegrationState, String> {
    match (&spec.integration, text) {
        (Integration::Hooks(hooks), _) => {
            let settings = settings_of(text, path)?;
            hooks.state(&settings)
        }
        (Integration::Plugin(_), None) => Ok(IntegrationState::NotInstalled),
        (Integration::Plugin(plugin), Some(text)) => plugin.state_of(text, path),
        (Integration::Manual, _) => Ok(IntegrationState::NotInstalled),
    }
}

/// A settings file's top-level object; an empty one when it is missing.
fn settings_of(text: Option<&str>, path: &str) -> Result<Object, String> {
    json::parse_object(text.unwrap_or_default()).map_err(|error| format!("{path}: {error}"))
}

/// Reads the variables the config directories depend on.
async fn read_env<H: Handler>(
    ssh: &Handle<H>,
    specs: &[AgentSpec],
) -> Result<HashMap<String, String>, String> {
    let mut script = RemoteScript::start(ssh, ENV_SCRIPT).await?;
    let deadline = tokio::time::Instant::now() + ENV_TIMEOUT;
    let mut output = Vec::new();
    loop {
        match tokio::time::timeout_at(deadline, script.next_output()).await {
            Ok(Some(chunk)) => output.extend_from_slice(&chunk),
            Ok(None) => {
                script.finish().await;
                break;
            }
            Err(_) => {
                script.stop().await;
                break;
            }
        }
    }
    Ok(parse_env(&String::from_utf8_lossy(&output), specs))
}

fn is_missing(error: &SftpError) -> bool {
    matches!(error, SftpError::Status(status) if status.status_code == StatusCode::NoSuchFile)
}

/// The file's text, or None when it does not exist.
async fn read_text(sftp: &SftpSession, path: &str) -> Result<Option<String>, String> {
    match sftp.read(path).await {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{path} is not UTF-8 text")),
        Err(error) if is_missing(&error) => Ok(None),
        Err(error) => Err(format!("Failed to read {path}: {error}")),
    }
}

async fn is_dir(sftp: &SftpSession, path: &str) -> bool {
    sftp.metadata(path)
        .await
        .is_ok_and(|metadata| metadata.is_dir())
}

/// Creates the folders above `path` that do not exist yet.
async fn create_parents(sftp: &SftpSession, path: &str) -> Result<(), String> {
    let mut missing = Vec::new();
    let mut dir = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    while !dir.is_empty() {
        match sftp.try_exists(dir).await {
            Ok(true) => break,
            Ok(false) => missing.push(dir),
            Err(error) => return Err(format!("Failed to look up {dir}: {error}")),
        }
        dir = dir.rsplit_once('/').map_or("", |(parent, _)| parent);
    }
    for dir in missing.into_iter().rev() {
        sftp.create_dir(dir)
            .await
            .map_err(|error| format!("Failed to create {dir}: {error}"))?;
    }
    Ok(())
}

async fn write_text(sftp: &SftpSession, path: &str, text: &str) -> Result<(), String> {
    create_parents(sftp, path).await?;
    let mut file = sftp
        .create(path)
        .await
        .map_err(|error| format!("Failed to write {path}: {error}"))?;
    file.write_all(text.as_bytes())
        .await
        .map_err(|error| format!("Failed to write {path}: {error}"))?;
    file.shutdown()
        .await
        .map_err(|error| format!("Failed to write {path}: {error}"))
}

/// Writes a settings file, keeping its previous text as `<name>.tterm-bak`.
async fn write_settings(
    sftp: &SftpSession,
    path: &str,
    previous: Option<&str>,
    text: &str,
) -> Result<(), String> {
    if let Some(previous) = previous {
        write_text(sftp, &format!("{path}.tterm-bak"), previous).await?;
    }
    write_text(sftp, path, text).await
}

async fn status(
    sftp: &SftpSession,
    env: &HashMap<String, String>,
    spec: &AgentSpec,
) -> AgentIntegrationStatus {
    let spec = spec.clone().for_remote();
    let Some((dir, source)) = config_dir(&spec, env) else {
        return status_of(&spec, None, Err(NO_HOME.to_string()), false);
    };
    let path = target_path(&spec, &dir);
    let state = match read_text(sftp, &path).await {
        Ok(text) => state_of(&spec, text.as_deref(), &path),
        Err(error) => Err(error),
    };
    let detected = is_dir(sftp, &dir).await;
    let location = crate::agents::integration::Location { dir, path, source };
    status_of(&spec, Some(location), state, detected)
}

async fn change(
    sftp: &SftpSession,
    env: &HashMap<String, String>,
    spec: &AgentSpec,
    install: bool,
) -> Result<AgentIntegrationStatus, String> {
    let spec = spec.clone().for_remote();
    let (dir, _) = config_dir(&spec, env).ok_or(NO_HOME)?;
    let path = target_path(&spec, &dir);
    let text = read_text(sftp, &path).await?;
    match &spec.integration {
        Integration::Hooks(hooks) => {
            let current = settings_of(text.as_deref(), &path)?;
            let mut settings = current.clone();
            if install {
                hooks.install(&mut settings)?;
            } else {
                hooks.uninstall(&mut settings);
            }
            // Removing nothing must not create the file.
            if settings != current {
                write_settings(sftp, &path, text.as_deref(), &json::to_text(&settings)).await?;
            }
        }
        Integration::Plugin(plugin) => {
            let state = state_of(&spec, text.as_deref(), &path)?;
            if install && state != IntegrationState::Installed {
                write_text(sftp, &path, &plugin.content).await?;
            } else if !install && state != IntegrationState::NotInstalled {
                sftp.remove_file(path.as_str())
                    .await
                    .map_err(|error| format!("Failed to remove {path}: {error}"))?;
                // The folder it had to itself; fails, as it should, when
                // something else is in it.
                if plugin.path.len() > 2
                    && let Some((folder, _)) = path.rsplit_once('/')
                {
                    let _ = sftp.remove_dir(folder).await;
                }
            }
        }
        Integration::Manual => {}
    }
    Ok(status(sftp, env, &spec).await)
}

/// The host's SFTP session and the environment its agents see.
async fn open(
    handles: crate::sftp::internal::types::SftpHandles,
    specs: &[AgentSpec],
) -> Result<(Arc<SftpSession>, HashMap<String, String>), String> {
    let env = read_env(&handles.ssh, specs).await?;
    Ok((handles.sftp, env))
}

/// The agents the SSH remote dialog can install on the host: only those
/// with hooks or a plugin file.
fn installable_specs(custom_agents: &BTreeMap<String, CustomAgent>) -> Vec<AgentSpec> {
    specs(custom_agents)
        .into_iter()
        .filter(|spec| !matches!(spec.integration, Integration::Manual))
        .collect()
}

/// Each installable agent's integration on the tab's SSH host.
pub async fn remote_status(
    handles: crate::sftp::internal::types::SftpHandles,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Result<Vec<AgentIntegrationStatus>, String> {
    let specs = installable_specs(custom_agents);
    let (sftp, env) = open(handles, &specs).await?;
    let mut statuses = Vec::with_capacity(specs.len());
    for spec in &specs {
        statuses.push(status(&sftp, &env, spec).await);
    }
    Ok(statuses)
}

/// Installs or removes one agent's integration on the tab's SSH host.
pub async fn remote_change(
    handles: crate::sftp::internal::types::SftpHandles,
    key: &str,
    install: bool,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Result<AgentIntegrationStatus, String> {
    let spec = find_spec(key, custom_agents)
        .ok_or_else(|| format!("The agent '{key}' is not a known agent."))?;
    if matches!(spec.integration, Integration::Manual) {
        return Err(format!(
            "The agent '{}' has no automatic integration to install on the server.",
            spec.display_name
        ));
    }
    let specs = specs(custom_agents);
    let (sftp, env) = open(handles, &specs).await?;
    change(&sftp, &env, &spec, install).await
}

#[cfg(test)]
mod tests;
