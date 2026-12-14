//! Installs verified update bytes with each platform's own mechanism, on a
//! worker thread so the window never stalls behind a disk copy.

#[cfg(any(target_os = "macos", test))]
use std::path::{Component, Path, PathBuf};

#[cfg(all(target_os = "linux", not(test)))]
use std::path::PathBuf;

/// Installs the bytes of an update whose signature has already been checked.
pub fn install_verified_bytes(bytes: &[u8]) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        install_macos(bytes)
    }
    #[cfg(target_os = "windows")]
    {
        install_windows(bytes)
    }
    #[cfg(target_os = "linux")]
    {
        install_linux(bytes)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = bytes;
        Err("Installing updates is not supported on this platform.".to_string())
    }
}

/// Replaces the running `.app` bundle with the one inside `bytes`.
///
/// A development or command-line binary has no bundle to replace, and its
/// error says so instead of failing at the first rename.
#[cfg(target_os = "macos")]
fn install_macos(bytes: &[u8]) -> Result<(), String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Cannot locate the running application: {error}"))?;
    let bundle =
        crate::updater::macos_app_bundle_path_from_executable(&executable).ok_or_else(|| {
            "This binary is not inside a macOS .app bundle, so it cannot replace itself. \
             Install the update from a release build."
                .to_string()
        })?;
    install_macos_app_bundle(bytes, &bundle)
}

/// Replaces `target_bundle` with the `.app` bundle inside a `.app.tar.gz`.
///
/// The archive is unpacked into a staging directory beside the bundle and the
/// bundle is swapped in with two renames, so a failed update leaves the running
/// application where it was.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn install_macos_app_bundle(
    archive_bytes: &[u8],
    target_bundle: &Path,
) -> Result<(), String> {
    if !target_bundle.is_dir() {
        return Err(format!(
            "The application bundle '{}' does not exist.",
            target_bundle.display()
        ));
    }
    let parent = target_bundle.parent().ok_or_else(|| {
        format!(
            "The application bundle '{}' has no parent directory.",
            target_bundle.display()
        )
    })?;
    let staging = unique_sibling(parent, target_bundle, "staging")?;
    std::fs::create_dir_all(&staging).map_err(|error| {
        format!(
            "Cannot create the update staging directory '{}': {error}",
            staging.display()
        )
    })?;
    let result = swap_app_bundle(archive_bytes, target_bundle, &staging);
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Extracts the archive and renames the extracted bundle into place.
#[cfg(any(target_os = "macos", test))]
fn swap_app_bundle(
    archive_bytes: &[u8],
    target_bundle: &Path,
    staging: &Path,
) -> Result<(), String> {
    extract_archive(archive_bytes, staging)?;
    let extracted = find_extracted_app(staging)?;
    let parent = target_bundle.parent().ok_or_else(|| {
        format!(
            "The application bundle '{}' has no parent directory.",
            target_bundle.display()
        )
    })?;
    let backup = unique_sibling(parent, target_bundle, "backup")?;
    std::fs::rename(target_bundle, &backup).map_err(|error| {
        format!(
            "Cannot move the current application bundle '{}' aside: {error}",
            target_bundle.display()
        )
    })?;
    if let Err(error) = std::fs::rename(&extracted, target_bundle) {
        // Put the running bundle back rather than leave the user without one.
        let detail = match std::fs::rename(&backup, target_bundle) {
            Ok(()) => String::new(),
            Err(restore_error) => format!(
                " The previous bundle is kept at '{}' because restoring it failed: {restore_error}",
                backup.display()
            ),
        };
        return Err(format!(
            "Cannot move the downloaded application bundle into place: {error}.{detail}"
        ));
    }
    let _ = std::fs::remove_dir_all(&backup);
    Ok(())
}

/// A unique path beside `target_bundle` for a staging or backup directory.
#[cfg(any(target_os = "macos", test))]
fn unique_sibling(parent: &Path, target_bundle: &Path, kind: &str) -> Result<PathBuf, String> {
    let name = target_bundle
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| {
            format!(
                "The application bundle '{}' has no file name.",
                target_bundle.display()
            )
        })?;
    Ok(parent.join(format!(".{name}.{kind}-{}", uuid::Uuid::new_v4())))
}

/// Unpacks a gzipped tar archive, refusing every entry that would escape
/// `destination`.
#[cfg(any(target_os = "macos", test))]
fn extract_archive(archive_bytes: &[u8], destination: &Path) -> Result<(), String> {
    let decoder = flate2::read::GzDecoder::new(archive_bytes);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|error| format!("Cannot read the downloaded update archive: {error}"))?;
    for entry in entries {
        let mut entry =
            entry.map_err(|error| format!("Cannot read one update archive entry: {error}"))?;
        let path = entry
            .path()
            .map_err(|error| format!("Cannot read one update archive path: {error}"))?
            .into_owned();
        if !is_safe_archive_path(&path) {
            return Err(format!(
                "The update archive entry '{}' is outside the application bundle.",
                path.display()
            ));
        }
        let unpacked = entry.unpack_in(destination).map_err(|error| {
            format!(
                "Cannot unpack '{}' from the update archive: {error}",
                path.display()
            )
        })?;
        if !unpacked {
            return Err(format!(
                "The update archive entry '{}' is not safe to unpack.",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Whether every component of an archive entry stays below the destination.
#[cfg(any(target_os = "macos", test))]
fn is_safe_archive_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

/// The `.app` directory the archive unpacked, which must be a real bundle.
#[cfg(any(target_os = "macos", test))]
fn find_extracted_app(staging: &Path) -> Result<PathBuf, String> {
    let entries = std::fs::read_dir(staging)
        .map_err(|error| format!("Cannot list the extracted update: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("Cannot read the extracted update: {error}"))?;
        let path = entry.path();
        let is_app_bundle =
            path.is_dir() && path.extension().is_some_and(|extension| extension == "app");
        if is_app_bundle && path.join("Contents").join("MacOS").is_dir() {
            return Ok(path);
        }
    }
    Err("The downloaded update has no .app bundle inside it.".to_string())
}

/// Runs the installer the release workflow publishes for Windows.
#[cfg(target_os = "windows")]
fn install_windows(bytes: &[u8]) -> Result<(), String> {
    let installer = std::env::temp_dir().join(format!("tTerm-update-{}.exe", uuid::Uuid::new_v4()));
    std::fs::write(&installer, bytes).map_err(|error| {
        format!(
            "Cannot write the update installer to '{}': {error}",
            installer.display()
        )
    })?;
    std::process::Command::new(&installer)
        .args(["/P", "/UPDATE", "/R"])
        .spawn()
        .map_err(|error| {
            format!(
                "Cannot run the update installer '{}': {error}",
                installer.display()
            )
        })?;
    Ok(())
}

/// Replaces the AppImage this process was started from.
#[cfg(target_os = "linux")]
fn install_linux(bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let Some(appimage) = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    else {
        return Err(
            "This build is not an AppImage, so it cannot replace itself. Update it with the \
             package manager that installed it, or download the latest release."
                .to_string(),
        );
    };
    let parent = appimage.parent().ok_or_else(|| {
        format!(
            "The AppImage path '{}' has no parent directory.",
            appimage.display()
        )
    })?;
    let name = appimage
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "appimage".to_string());
    let staged = parent.join(format!(".{name}.update-{}", uuid::Uuid::new_v4()));
    std::fs::write(&staged, bytes).map_err(|error| {
        format!(
            "Cannot write the update beside the AppImage '{}': {error}",
            staged.display()
        )
    })?;
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).map_err(|error| {
        format!(
            "Cannot make the update at '{}' executable: {error}",
            staged.display()
        )
    })?;
    if let Err(error) = std::fs::rename(&staged, &appimage) {
        let _ = std::fs::remove_file(&staged);
        return Err(format!(
            "Cannot replace the AppImage '{}': {error}",
            appimage.display()
        ));
    }
    Ok(())
}
