//! The hooks and chrome values one remote editor tab is built with.
//!
//! Every hook reaches the window weakly: the window owns the tab, so a strong
//! handle back from the tab would keep the window, and through it the tab,
//! alive for good.

use std::rc::Rc;

use gpui_kit::{App, WeakEntity};
use tterm_core::config::AppConfig;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::config::{KeymapConfig, get_shortcut_label, resolve_effective_keymap};
use tterm_ui::components::spinner::WorkingStyle;

use crate::app::window::Prototype;
use crate::app::window::remote::remote_editor_pane::{
    RemoteEditorCloseHook, RemoteEditorMetadataHook, RemoteEditorMetadataUpdate,
    RemoteEditorToastHook,
};

/// Builds the hook that removes the editor tab `id`.
pub(super) fn close_hook(workspace: WeakEntity<Prototype>, id: usize) -> RemoteEditorCloseHook {
    Rc::new(move |window, cx| {
        let Some(workspace) = workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |prototype, cx| {
            prototype.discard_remote_editor(id, window, cx);
        });
    })
}

/// Builds the hook that writes the tab's canonical metadata, and lists the
/// source drawer's folder again once a save has changed the file in it.
pub(super) fn metadata_hook(
    workspace: WeakEntity<Prototype>,
    id: usize,
) -> RemoteEditorMetadataHook {
    Rc::new(move |update, cx| {
        let Some(workspace) = workspace.upgrade() else {
            return;
        };
        let saved = matches!(update, RemoteEditorMetadataUpdate::Saved { .. });
        workspace.update(cx, |prototype, cx| {
            if !prototype.remote_editors.apply_metadata(id, update) {
                return;
            }
            if saved {
                refresh_drawer(prototype, id, cx);
            }
            cx.notify();
        });
    })
}

/// Builds the hook that shows one toast above the window.
pub(super) fn toast_hook(workspace: WeakEntity<Prototype>) -> RemoteEditorToastHook {
    Rc::new(move |variant, title, description, cx| {
        let Some(workspace) = workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |prototype, cx| {
            prototype.push_toast(variant, title, description, cx);
        });
    })
}

/// The spinner style the window animates its loading and saving marks with.
pub(super) fn working_style(config: &AppConfig) -> WorkingStyle {
    WorkingStyle::from_id(&config.tab_agent_indicator.working)
}

/// The chord that saves the editor in front, spelled the way tooltips show it.
pub(super) fn save_shortcut(config: &AppConfig) -> Option<String> {
    let bindings = KeymapConfig {
        bindings: config.keymap.bindings.clone(),
    };
    let effective = resolve_effective_keymap(&bindings, cfg!(target_os = "macos"));
    get_shortcut_label(
        &effective,
        KeymapActionId::EditorSave,
        cfg!(target_os = "macos"),
    )
}

/// Lists the source drawer's folder again when it shows the folder the saved
/// file came from, so the row's size and time follow the write.
fn refresh_drawer(prototype: &Prototype, id: usize, cx: &App) {
    let Some((source, connection, saved_path)) =
        prototype.remote_editors.get(id).and_then(|entry| {
            let saved_path = entry.saved_path()?;
            Some((
                entry.source_tab_id.clone(),
                entry.connection.clone(),
                saved_path.to_owned(),
            ))
        })
    else {
        return;
    };
    let Some(drawer) = prototype.ui.sftp_drawer.clone() else {
        return;
    };
    drawer
        .read(cx)
        .controller()
        .refresh_directory_for_saved_file(&source, connection, &saved_path);
}
