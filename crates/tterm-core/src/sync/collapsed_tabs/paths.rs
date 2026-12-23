//! Home-relative working directories in synced collapsed tabs.

/// `cwd` with this device's home directory replaced by `~`.
///
/// Paths outside the home directory, and paths that only share a prefix that
/// is not followed by a separator, stay unchanged. A backslash is a separator
/// only for Windows homes; on Unix it is part of the file name.
pub fn normalize_cwd_for_sync(cwd: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(str::trim).filter(|home| !home.is_empty()) else {
        return cwd.to_string();
    };
    let windows = uses_backslash_separators(home);
    let home = trim_home(home, windows);
    if home.is_empty() {
        return cwd.to_string();
    }
    if path_equals(cwd, home) {
        return "~".to_string();
    }
    let Some(prefix) = path_prefix(cwd, home) else {
        return cwd.to_string();
    };
    let tail = &cwd[prefix.len()..];
    let rest = if windows {
        tail.strip_prefix('/').or_else(|| tail.strip_prefix('\\'))
    } else {
        tail.strip_prefix('/')
    };
    let Some(rest) = rest else {
        return cwd.to_string();
    };
    if windows {
        format!("~/{}", rest.replace('\\', "/"))
    } else {
        format!("~/{rest}")
    }
}

/// A synced `~` path under this device's home directory.
pub(super) fn expand_cwd_from_sync(cwd: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(str::trim).filter(|home| !home.is_empty()) else {
        return cwd.to_string();
    };
    let windows = uses_backslash_separators(home);
    let home = trim_home(home, windows);
    if home.is_empty() {
        return cwd.to_string();
    }
    if cwd == "~" {
        return home.to_string();
    }
    let Some(rest) = cwd.strip_prefix("~/") else {
        return cwd.to_string();
    };
    if windows {
        format!("{home}\\{}", rest.replace('/', "\\"))
    } else {
        format!("{home}/{rest}")
    }
}

/// Whether `home` is a Windows path, where a backslash separates folders.
fn uses_backslash_separators(home: &str) -> bool {
    if cfg!(windows) {
        return true;
    }
    let bytes = home.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    drive || home.starts_with("\\\\")
}

fn trim_home(home: &str, windows: bool) -> &str {
    if windows {
        home.trim_end_matches(['/', '\\'])
    } else {
        home.trim_end_matches('/')
    }
}

fn path_equals(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

fn path_prefix<'a>(path: &'a str, home: &str) -> Option<&'a str> {
    if path.len() < home.len() || !path.is_char_boundary(home.len()) {
        return None;
    }
    let prefix = &path[..home.len()];
    let matches = if cfg!(windows) {
        prefix.eq_ignore_ascii_case(home)
    } else {
        prefix == home
    };
    matches.then_some(prefix)
}
