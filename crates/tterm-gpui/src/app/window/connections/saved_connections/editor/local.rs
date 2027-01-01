//! Local profiles have no sign-in fields. Their program arguments never share SSH inputs.

use super::super::EDITOR_NAME_ID;
use super::serial_view::serial_chip;
use super::view::{labeled_input, section_label};
use super::{Editor, SavedConnectionsUi};
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::profiles::types::LocalTerminalOptions;

pub(super) struct LocalEditor {
    shell: String,
    linked: Option<LocalTerminalOptions>,
    path: Entity<InputState>,
    args: Entity<InputState>,
    distro: Entity<InputState>,
    directory: Entity<InputState>,
}

impl LocalEditor {
    pub(super) fn new(window: &mut Window, cx: &mut Context<SavedConnectionsUi>) -> Self {
        let mut field = || cx.new(|cx| InputState::new(window, cx));
        Self {
            shell: "auto".into(),
            linked: None,
            path: field(),
            args: field(),
            distro: field(),
            directory: field(),
        }
    }

    pub(super) fn apply(
        &mut self,
        options: &LocalTerminalOptions,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.shell = options.shell.clone();
        self.linked = Some(options.clone());
        for (field, value) in [
            (&self.directory, &options.start_directory),
            (&self.path, &options.custom_path),
            (&self.args, &options.custom_args),
            (&self.distro, &options.wsl_distro),
        ] {
            field.update(cx, |input, cx| {
                input.set_value(value.clone().unwrap_or_default(), window, cx)
            });
        }
    }

    pub(super) fn options(&self, cx: &App) -> LocalTerminalOptions {
        let read = |field: &Entity<InputState>| {
            let text = field.read(cx).value().trim().to_string();
            (!text.is_empty()).then_some(text)
        };
        let custom = self.shell == "custom";
        let custom_path = read(&self.path).filter(|_| custom);
        let custom_args = read(&self.args).filter(|_| custom);
        let shell_id = self
            .linked
            .as_ref()
            .filter(|original| {
                custom && original.custom_path == custom_path && original.custom_args == custom_args
            })
            .and_then(|original| original.shell_id.clone());
        LocalTerminalOptions {
            shell: self.shell.clone(),
            custom_path,
            custom_args,
            shell_id,
            wsl_distro: read(&self.distro).filter(|_| self.shell == "wsl"),
            start_directory: read(&self.directory),
        }
    }
}

impl SavedConnectionsUi {
    pub(super) fn local_columns(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let local = &editor.local;
        let mut choices = div().flex().flex_wrap().gap(px(5.));
        for (name, label) in [
            ("auto", keys::SHELL_LAUNCH_AUTO),
            ("cmd", keys::SHELL_LAUNCH_CMD),
            ("powershell", keys::SHELL_LAUNCH_POWERSHELL),
            ("pwsh", keys::SHELL_LAUNCH_PWSH),
            ("git-bash", keys::SHELL_LAUNCH_GIT_BASH),
            ("wsl", keys::SHELL_LAUNCH_WSL),
            ("custom", keys::SHELL_LAUNCH_CUSTOM),
        ] {
            if !cfg!(windows) && !matches!(name, "auto" | "custom") && name != local.shell {
                continue;
            }
            choices = choices.child(serial_chip(
                format!("profile-local-{name}"),
                self.text(cx, label),
                local.shell == name && (name != "custom" || local.options(cx).shell_id.is_none()),
                editor.saving,
                theme,
                Box::new(cx.listener(move |this, _, _, cx| {
                    if let Some(editor) = this.editor.as_mut() {
                        editor.local.shell = name.into();
                        if name == "custom" {
                            editor.local.linked = None;
                        }
                        cx.notify();
                    }
                })),
            ));
        }
        if let Some(workspace) = self.workspace.upgrade() {
            let shells = workspace
                .read(cx)
                .factory
                .config
                .read(cx)
                .config()
                .local_shells
                .clone();
            for shell in shells {
                let active = local.shell == "custom"
                    && local.options(cx).shell_id.as_ref() == Some(&shell.id);
                choices = choices.child(serial_chip(
                    format!("profile-linked-{}", shell.id),
                    shell.name.clone(),
                    active,
                    editor.saving,
                    theme,
                    Box::new(cx.listener(move |this, _, window, cx| {
                        if let Some(editor) = this.editor.as_mut() {
                            let mut options = editor.local.options(cx);
                            options.shell = "custom".to_owned();
                            options.custom_path = Some(shell.path.clone());
                            options.custom_args =
                                (!shell.args.is_empty()).then(|| shell.args.clone());
                            options.wsl_distro = None;
                            options.shell_id = Some(shell.id.clone());
                            editor.local.apply(&options, window, cx);
                            cx.notify();
                        }
                    })),
                ));
            }
        }
        let mut body = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(12.))
            .child(labeled_input(
                EDITOR_NAME_ID,
                self.text(cx, keys::CONNECTION_TITLE),
                &editor.name,
                theme,
            ))
            .child(self.group_field(cx, editor))
            .child(section_label(
                theme,
                self.text(cx, keys::LOCAL_TERMINAL_SHELL),
            ))
            .child(choices);
        if local.shell == "custom" {
            body = body
                .child(labeled_input(
                    "profile-local-path",
                    self.text(cx, keys::LOCAL_SHELLS_PROGRAM),
                    &local.path,
                    theme,
                ))
                .child(labeled_input(
                    "profile-local-args",
                    self.text(cx, keys::LOCAL_SHELLS_ARGS),
                    &local.args,
                    theme,
                ));
        } else if local.shell == "wsl" {
            body = body.child(labeled_input(
                "profile-local-distro",
                self.text(cx, keys::SHELL_LAUNCH_WSL),
                &local.distro,
                theme,
            ));
        }
        body.child(labeled_input(
            "profile-local-directory",
            self.text(cx, keys::LOCAL_START_DIRECTORY),
            &local.directory,
            theme,
        ))
        .child(self.session_login_script_field(cx, editor))
        .child(self.editor_serial_session_section(cx, editor))
    }
}
