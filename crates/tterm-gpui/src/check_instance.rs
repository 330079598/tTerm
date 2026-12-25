//! Shared numbered-instance identity and runtime paths.

use std::path::{Path, PathBuf};

#[cfg(debug_assertions)]
use std::ffi::OsString;
use tterm_core::paths::AppPaths;

/// The application identifier for the compiled channel.
pub(crate) const IDENTIFIER: &str = env!("TTERM_APP_IDENTIFIER");

/// The application display name for the compiled channel.
pub(crate) const APP_NAME: &str = env!("TTERM_APP_NAME");

/// The application version compiled into this build.
pub(crate) const APP_VERSION: &str = env!("TTERM_APP_VERSION");

/// The compiled channel, used by the identity tests.
#[cfg(test)]
pub(crate) const APP_CHANNEL: &str = env!("TTERM_APP_CHANNEL");

/// A numbered debug instance keeps manual acceptance runs out of the developer's
/// database, configuration and OS credential namespace, including across restarts.
#[cfg(debug_assertions)]
pub(crate) fn debug_identifier(instance: Option<OsString>) -> Result<String, String> {
    match instance {
        None => Ok(IDENTIFIER.to_owned()),
        Some(value) => value
            .to_str()
            .and_then(|text| text.parse::<u32>().ok())
            .map(|number| format!("{IDENTIFIER}.check-{number}"))
            .ok_or_else(|| {
                "Set TTERM_GPUI_CHECK_INSTANCE to an unsigned integer or unset it.".into()
            }),
    }
}

/// Resolves the paths the GPUI runtime uses for an identifier.
pub(crate) fn runtime_paths(identifier: &str) -> Result<AppPaths, String> {
    if identifier != IDENTIFIER {
        return Ok(isolated_paths(instance_root_in(
            &std::env::temp_dir(),
            identifier,
        )));
    }
    AppPaths::native(identifier)
}

/// All application directories live under one disposable instance root.
pub(crate) fn isolated_paths(root: PathBuf) -> AppPaths {
    AppPaths {
        config_dir: root.join("config"),
        data_dir: root.join("data"),
        local_data_dir: root.join("local-data"),
        cache_dir: root.join("cache"),
        log_dir: root.join("logs"),
        download_dir: None,
        temp_dir: root.join("temp"),
    }
}

/// The only path layout shared by the runtime and tests.
pub(crate) fn instance_root_in(base: &Path, identifier: &str) -> PathBuf {
    base.join(identifier)
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    #[test]
    fn numbered_instances_and_runtime_paths_share_one_root() {
        assert_eq!(debug_identifier(None).unwrap(), IDENTIFIER);
        assert_eq!(
            debug_identifier(Some("42".into())).unwrap(),
            format!("{IDENTIFIER}.check-42")
        );
        for invalid in ["", "../tterm", IDENTIFIER, "4294967296"] {
            assert!(debug_identifier(Some(invalid.into())).is_err());
        }

        let identifier = debug_identifier(Some("42".into())).unwrap();
        let paths = runtime_paths(&identifier).expect("numbered runtime paths");
        let root = instance_root_in(&std::env::temp_dir(), &identifier);
        assert_eq!(paths.config_dir, root.join("config"));
        assert_eq!(paths.data_dir, root.join("data"));
        assert_eq!(paths.temp_dir, root.join("temp"));
    }
}
