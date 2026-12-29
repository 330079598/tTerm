//! Environment paths and program lookup for MCP agent setup.
//!
//! The production constructors read the process environment once; tests build
//! the same shape from temporary directories so they never touch the real
//! user home.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// The directories and environment variables setup detection and edits use.
#[derive(Clone, Debug)]
pub(crate) struct SetupEnvironment {
    pub(super) home: Option<PathBuf>,
    #[cfg(windows)]
    pub(super) local_app_data: Option<PathBuf>,
    pub(super) env: BTreeMap<String, String>,
    pub(super) path_dirs: Vec<PathBuf>,
}

impl SetupEnvironment {
    /// Captures the current process environment for one setup operation.
    pub(super) fn current() -> Self {
        let home =
            crate::profiles::parser::paths::home_dir().filter(|path| !path.as_os_str().is_empty());
        #[cfg(windows)]
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::data_local_dir);
        let env = std::env::vars().collect();
        let path_dirs = std::env::var_os("PATH")
            .map(|value| {
                std::env::split_paths(&value)
                    .filter(|path| !path.as_os_str().is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            home,
            #[cfg(windows)]
            local_app_data,
            env,
            path_dirs,
        }
    }

    #[cfg(test)]
    pub(super) fn from_parts(
        home: Option<PathBuf>,
        local_app_data: Option<PathBuf>,
        env: BTreeMap<String, String>,
        path_dirs: Vec<PathBuf>,
    ) -> Self {
        #[cfg(not(windows))]
        let _ = local_app_data;
        Self {
            home,
            #[cfg(windows)]
            local_app_data,
            env,
            path_dirs,
        }
    }

    pub(super) fn home(&self) -> Result<&Path, String> {
        self.home
            .as_deref()
            .ok_or_else(|| "Could not resolve your home directory for MCP agent setup.".to_string())
    }

    #[cfg(windows)]
    pub(super) fn local_app_data(&self) -> Result<&Path, String> {
        self.local_app_data.as_deref().ok_or_else(|| {
            "Could not resolve the local application data directory for MCP agent setup."
                .to_string()
        })
    }

    pub(super) fn var(&self, key: &str) -> Option<&str> {
        self.env
            .get(key)
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// A path-valued variable, expanding `~` and ignoring relative values.
    pub(super) fn env_path(&self, key: &str) -> Option<PathBuf> {
        let value = self.var(key)?;
        let path = expand_path(value, self.home.as_deref());
        path.is_absolute().then_some(path)
    }

    /// Finds an executable named `name` in the captured `PATH`.
    pub(super) fn find_program(&self, name: &str) -> Option<PathBuf> {
        for directory in &self.path_dirs {
            for candidate in program_names(name) {
                let path = directory.join(candidate);
                if is_executable(&path) {
                    return Some(path);
                }
            }
        }
        None
    }
}

fn expand_path(value: &str, home: Option<&Path>) -> PathBuf {
    let trimmed = value.trim().trim_matches('"');
    if trimmed == "~" {
        return home
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(trimmed));
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = home
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

fn program_names(name: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        let mut names = vec![name.to_string()];
        for extension in ["exe", "cmd", "bat"] {
            names.push(format!("{name}.{extension}"));
        }
        names
    }
    #[cfg(not(windows))]
    {
        vec![name.to_string()]
    }
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
