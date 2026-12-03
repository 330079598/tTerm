//! The path strings the SFTP drawer builds, from
//! `src/components/SftpDrawer/sftpDrawerUtils.ts`.

/// One part of the drawer's path bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpBreadcrumb {
    /// The text the bar shows, `/` for the root.
    pub label: String,
    /// The directory clicking the part opens.
    pub path: String,
}

/// The path bar's parts, from the root down to `path`.
///
/// An empty path shows the root alone, so a drawer that has not loaded a
/// directory yet still has one part to draw.
pub fn sftp_breadcrumbs(path: &str) -> Vec<SftpBreadcrumb> {
    let mut parts = vec![SftpBreadcrumb {
        label: "/".to_owned(),
        path: "/".to_owned(),
    }];
    let mut cursor = String::new();
    for segment in path.split('/').filter(|segment| !segment.is_empty()) {
        cursor.push('/');
        cursor.push_str(segment);
        parts.push(SftpBreadcrumb {
            label: segment.to_owned(),
            path: cursor.clone(),
        });
    }
    parts
}

/// Appends a name to the directory shown in the drawer.
///
/// The drawer keeps the text the server gave it, so a trailing slash remains
/// when the name does not start with one.
pub fn join_remote_path(base_path: &str, name: &str) -> String {
    if base_path == "/" {
        format!("/{name}")
    } else {
        format!("{base_path}/{name}")
    }
}

/// The folder holding `path`; `/` for an entry of the root.
pub fn parent_remote_path(path: &str) -> String {
    match path.rfind('/') {
        Some(slash) if slash > 0 => path[..slash].to_owned(),
        _ => "/".to_owned(),
    }
}

/// Whether the server refused a request because the account may not do it.
pub fn is_permission_denied(error: Option<&str>) -> bool {
    error.is_some_and(|error| error.to_ascii_lowercase().contains("permission denied"))
}
