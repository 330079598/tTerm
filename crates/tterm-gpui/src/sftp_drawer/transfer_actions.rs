//! The native pickers and the entry points that start an upload or a
//! download, from `useSftpUploads.ts` and `useSftpDownloads.ts`.
//!
//! Answering the platform's picker is asynchronous, so each picker waits on
//! its own task and hands the chosen paths back to the drawer. Everything
//! under the pickers takes plain paths, which is what the drop target, the
//! clipboard action and the window tests call.

use std::path::PathBuf;

use gpui_kit::{
    App, ClipboardEntry, ClipboardItem, Context, ExternalPaths, PathPromptOptions, Window,
};
use tterm_core::i18n::keys;
use tterm_core::sftp::entry::SftpDirectoryEntry;

use super::panel::SftpDrawerView;

impl SftpDrawerView {
    /// Downloads every row the selection bar acts on.
    pub(super) fn download_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return false;
        };
        let targets = self
            .controller
            .with_state(&tab_id, |state| state.selection_entries())
            .unwrap_or_default();
        self.download_targets(targets, window, cx)
    }

    /// Asks for local files and uploads the ones the user picks.
    pub(super) fn prompt_upload_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.text(cx, keys::sftp::UPLOAD_FILES);
        self.pick_upload_paths(
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some(prompt.into()),
            },
            window,
            cx,
        );
    }

    /// Asks for local folders and uploads the ones the user picks.
    pub(super) fn prompt_upload_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.text(cx, keys::sftp::UPLOAD_FOLDER);
        self.pick_upload_paths(
            PathPromptOptions {
                files: false,
                directories: true,
                multiple: true,
                prompt: Some(prompt.into()),
            },
            window,
            cx,
        );
    }

    /// Uploads `paths` into the directory the drawer shows.
    ///
    /// The controller checks the destination for conflicts before anything is
    /// sent, so this is also the entry point the drop target and the tests
    /// use. Returns whether the request was started.
    pub(crate) fn start_upload_paths(
        &mut self,
        paths: Vec<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        let started = self.controller.start_upload(&tab_id, connection, paths);
        if started {
            cx.notify();
        }
        started
    }

    /// Downloads `targets` to `dest_path`.
    ///
    /// One file is saved under exactly that path, while a folder or several
    /// rows land inside it as one batch that runs the conflict pre-flight
    /// first. Returns whether the request was started.
    pub(crate) fn start_download_targets_to(
        &mut self,
        targets: &[SftpDirectoryEntry],
        dest_path: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((tab_id, connection)) = self.active_target() else {
            return false;
        };
        let started = match targets {
            [] => false,
            [target] if !target.is_dir => self.controller.start_download_file(
                &tab_id,
                connection,
                target.path.clone(),
                dest_path,
            ),
            many => {
                let remote_paths = many.iter().map(|target| target.path.clone()).collect();
                self.controller
                    .start_download_paths(&tab_id, connection, remote_paths, dest_path)
            }
        };
        if started {
            cx.notify();
        }
        started
    }

    /// Asks where `targets` should land, then downloads them there.
    ///
    /// The native save dialog already confirms replacing one file, so a lone
    /// file skips the folder picker and the conflict prompt. Returns whether
    /// a picker was opened.
    pub(super) fn download_targets(
        &mut self,
        targets: Vec<SftpDirectoryEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match targets.as_slice() {
            [] => false,
            [target] if !target.is_dir => {
                let directory = self.download_dir.clone().unwrap_or_else(std::env::temp_dir);
                let suggested = target.name.clone();
                let target = target.clone();
                let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
                cx.spawn_in(window, async move |this, cx| {
                    let selected = match receiver.await {
                        Ok(Ok(Some(path))) => path,
                        _ => return,
                    };
                    let destination = path_string(&selected);
                    let _ = cx.update(|_, app| {
                        let _ = this.update(app, |this, cx| {
                            this.start_download_targets_to(&[target], destination, cx);
                        });
                    });
                })
                .detach();
                true
            }
            many => {
                let key = if many.len() > 1 {
                    keys::sftp::DOWNLOAD_SELECTED
                } else {
                    keys::sftp::DOWNLOAD_FOLDER
                };
                let prompt = self.text(cx, key);
                let targets = many.to_vec();
                let receiver = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some(prompt.into()),
                });
                cx.spawn_in(window, async move |this, cx| {
                    let selected = match receiver.await {
                        Ok(Ok(Some(mut paths))) => paths.pop(),
                        _ => return,
                    };
                    let Some(directory) = selected else {
                        return;
                    };
                    let destination = path_string(&directory);
                    let _ = cx.update(|_, app| {
                        let _ = this.update(app, |this, cx| {
                            this.start_download_targets_to(&targets, destination, cx);
                        });
                    });
                })
                .detach();
                true
            }
        }
    }

    /// Waits for the upload picker and starts the upload of what it returns.
    fn pick_upload_paths(
        &mut self,
        options: PathPromptOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths,
                _ => return,
            };
            let paths = paths_strings(&selected);
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    this.start_upload_paths(paths, cx);
                });
            });
        })
        .detach();
    }
}

/// The local paths a drop carries, as the strings an upload request takes.
pub(super) fn external_paths(paths: &ExternalPaths) -> Vec<String> {
    paths_strings(paths.paths())
}

/// The local paths a clipboard holds, whether it carries files or text.
///
/// A file manager puts copied files on the clipboard as `ExternalPaths`,
/// while copied text is read as one path per line and only absolute paths
/// count, so pasting prose never starts an upload.
pub(super) fn clipboard_upload_paths(cx: &App) -> Vec<String> {
    let Some(item) = cx.read_from_clipboard() else {
        return Vec::new();
    };
    clipboard_paths(&item)
}

fn clipboard_paths(item: &ClipboardItem) -> Vec<String> {
    let mut paths = Vec::new();
    for entry in item.entries() {
        match entry {
            ClipboardEntry::ExternalPaths(external) => paths.extend(external_paths(external)),
            ClipboardEntry::String(text) => paths.extend(absolute_lines(&text.text)),
            ClipboardEntry::Image(_) => {}
        }
    }
    paths
}

fn absolute_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && std::path::Path::new(line).is_absolute())
        .map(str::to_owned)
        .collect()
}

fn paths_strings(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|path| path_string(path)).collect()
}

fn path_string(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}
