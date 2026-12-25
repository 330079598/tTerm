//! A file of tTerm's own that an agent loads from its config directory: an
//! OpenCode plugin, a pi extension or a custom agent's plugin file. Installing
//! writes it whole; removing deletes it. A file at that path that does not
//! report to tTerm belongs to someone else and is left alone.

use std::fs;
use std::path::Path;

use crate::agents::integration::IntegrationState;
use crate::agents::integration::REPORT_MARKER;

/// One plugin file tTerm owns.
#[derive(Clone)]
pub(super) struct PluginFile {
    /// Where the agent looks for it, under its config directory.
    pub path: Vec<String>,
    pub content: String,
}

impl PluginFile {
    pub(super) fn state(&self, path: &Path) -> Result<IntegrationState, String> {
        match fs::read_to_string(path) {
            Ok(text) => self.state_of(&text, &path.display().to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(IntegrationState::NotInstalled)
            }
            Err(error) => Err(format!("Failed to read {}: {error}", path.display())),
        }
    }

    /// The state the file at `path` holding `text` stands for.
    pub(super) fn state_of(&self, text: &str, path: &str) -> Result<IntegrationState, String> {
        if text == self.content {
            Ok(IntegrationState::Installed)
        } else if text.contains(REPORT_MARKER) {
            Ok(IntegrationState::Outdated)
        } else {
            Err(format!("{path} is not tTerm's"))
        }
    }

    pub(super) fn install(&self, path: &Path) -> Result<(), String> {
        self.state(path)?;
        crate::config::atomic::atomic_write(path, &self.content)
    }

    /// Also removes the folder it had to itself, when that is left empty.
    pub(super) fn uninstall(&self, path: &Path) -> Result<(), String> {
        if self.state(path)? == IntegrationState::NotInstalled {
            return Ok(());
        }
        fs::remove_file(path)
            .map_err(|error| format!("Failed to remove {}: {error}", path.display()))?;
        if self.path.len() > 2
            && let Some(folder) = path.parent()
        {
            // Fails, as it should, when something else is in it.
            let _ = fs::remove_dir(folder);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> PluginFile {
        PluginFile {
            path: vec![
                "plugins".to_string(),
                "tterm-agent".to_string(),
                "tui.js".to_string(),
            ],
            content: "write(\"\\x1b]777;tterm-agent;test;done\\x07\")\n".to_string(),
        }
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tterm-agent-plugin-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn installs_updates_and_removes_its_own_file() {
        let file = file();
        let dir = temp_dir("own");
        let path = file
            .path
            .iter()
            .fold(dir.clone(), |path, part| path.join(part));
        assert_eq!(file.state(&path), Ok(IntegrationState::NotInstalled));
        file.install(&path).unwrap();
        assert_eq!(file.state(&path), Ok(IntegrationState::Installed));

        fs::write(&path, "old \u{1b}]777;tterm-agent;test;done").unwrap();
        assert_eq!(file.state(&path), Ok(IntegrationState::Outdated));
        file.install(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), file.content);

        file.uninstall(&path).unwrap();
        assert!(!path.exists());
        assert!(!dir.join("plugins").join("tterm-agent").exists());
        assert!(dir.join("plugins").exists());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn leaves_someone_elses_file_alone() {
        let file = file();
        let dir = temp_dir("foreign");
        let path = file
            .path
            .iter()
            .fold(dir.clone(), |path, part| path.join(part));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "export default {}").unwrap();
        assert!(file.install(&path).is_err());
        assert!(file.uninstall(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "export default {}");
        fs::remove_dir_all(dir).ok();
    }
}
