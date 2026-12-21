//! Native GPUI configuration state.
//!
//! The root loads the strict config, applies the shared UI normalization and
//! passes the snapshot here before the application starts. A setting change
//! reaches the in-memory snapshot only after the strict config file accepted
//! it, so a failed write cannot publish an irreversible change such as a
//! smaller scrollback buffer. The write runs on the shared core blocking
//! worker; the UI thread only queues it.

use std::sync::Arc;

use self::custom_themes::{CustomThemeStore, FavoriteThemesWriter};
#[cfg(test)]
use self::isolated_writers::echo_local_shells_writer;
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
use self::isolated_writers::{
    composed_page_saver, echo_terminal_font_writer, isolated_close_behavior_writer,
    isolated_default_proxy_writer, isolated_default_shell_writer, isolated_shell_list_writer,
};
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
use self::theme::isolated_theme_writer;
use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::background::CloseBehavior;
use tterm_core::config::AppConfig;
use tterm_core::config::local_shells::LocalShell;
use tterm_core::config::local_shells_file::{SavedLocalShells, SavedShellLists, ShellListEdit};
use tterm_core::config::panes::PaneLayoutTemplate;
use tterm_core::config::panes_file::canonical_pane_templates;
use tterm_core::config::scrollback::normalize_scrollback_config;
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
use tterm_core::config::terminal_font_file::SavedTerminalFont;
use tterm_core::config::terminal_font_file::TerminalPageSettings;
use tterm_core::config::theme_file::ThemeSettings;
use tterm_core::core::blocking::run_blocking;

use self::errors::{pending_save_error, terminal_page_saver_stopped};
use tterm_core::terminal::pty::TerminalShellProfile;
use tterm_core::theme::types::CustomTheme;
use tterm_core::workspace::local_shells::types::{DefaultShellSettings, LocalShellChoice};
/// Writes one normalized scrollback setting through the shared core path.
pub(crate) type ScrollbackWriter = Arc<dyn Fn(u32) -> Result<(), String> + Send + Sync>;

/// Writes the close behavior through the shared core path.
pub(crate) type CloseBehaviorWriter =
    Arc<dyn Fn(CloseBehavior) -> Result<(), String> + Send + Sync>;

/// Writes this device's default proxy through the shared core path.
pub(crate) type DefaultProxyWriter = Arc<dyn Fn(String) -> Result<(), String> + Send + Sync>;

/// Writes the startup unlock prompt switch through the shared core path.
pub(crate) type PromptUnlockVaultWriter = Arc<dyn Fn(bool) -> Result<(), String> + Send + Sync>;

/// Writes the jump-host notice switch through the shared core path.
pub(crate) type JumpHostInfoWriter = Arc<dyn Fn(bool) -> Result<(), String> + Send + Sync>;

/// Writes one local-shell edit through the shared core path.
pub(crate) type LocalShellsWriter =
    Arc<dyn Fn(LocalShell) -> Result<SavedLocalShells, String> + Send + Sync>;

/// Writes one default-shell choice through the shared core path.
pub(crate) type DefaultShellWriter =
    Arc<dyn Fn(LocalShellChoice) -> Result<SavedLocalShells, String> + Send + Sync>;

/// Writes one theme edit through the shared core path.
pub(crate) type ThemeSettingsWriter =
    Arc<dyn Fn(AppConfig, ThemeSettings) -> Result<ThemeSettings, String> + Send + Sync>;

/// Writes one shell-list edit through the shared core path.
pub(crate) type ShellListWriter =
    Arc<dyn Fn(ShellListEdit) -> Result<SavedShellLists, String> + Send + Sync>;

/// The writers a configuration state saves through, grouped so a new save
/// path does not grow every constructor with another parameter.
struct ConfigWriters {
    scrollback: ScrollbackWriter,
    close_behavior: CloseBehaviorWriter,
    default_proxy: DefaultProxyWriter,
    prompt_unlock_vault: PromptUnlockVaultWriter,
    pane_templates: PaneTemplatesWriter,
    local_shells: LocalShellsWriter,
    shell_list: ShellListWriter,
    default_shell: DefaultShellWriter,
    theme: ThemeSettingsWriter,
    final_page: TerminalPageSaver,
}

/// Records font edits in isolated tests and captures.
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
pub(crate) type TerminalFontWriter =
    Arc<dyn Fn(String, u16) -> Result<SavedTerminalFont, String> + Send + Sync>;

/// Writes the complete Terminal page as one configuration edit, for tests that
/// inject the page writer directly.
#[cfg(test)]
pub(crate) type TerminalPageWriter =
    Arc<dyn Fn(TerminalPageSettings) -> Result<TerminalPageSettings, String> + Send + Sync>;

/// Saves one page edit against the snapshot the state last published, so the
/// production writer can leave the fields that snapshot did not change alone.
type TerminalPageSaver = Arc<
    dyn Fn(AppConfig, TerminalPageSettings) -> Result<TerminalPageSettings, String> + Send + Sync,
>;

/// Writes the complete saved template list through the shared core path.
pub(crate) type PaneTemplatesWriter =
    Arc<dyn Fn(Vec<PaneLayoutTemplate>) -> Result<(), String> + Send + Sync>;

/// Emitted after the strict config file accepted a scrollback change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollbackChanged {
    /// The normalized capacity; `0` keeps unlimited history.
    pub lines: u32,
}

/// Emitted after the strict config file accepted a close-behavior change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseBehaviorChanged {
    /// The behavior the window applies when the user closes it.
    pub behavior: CloseBehavior,
}

/// Emitted after the strict config file accepted a pane-template change.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneTemplatesChanged {
    /// The complete saved template list, in display order.
    pub templates: Vec<PaneLayoutTemplate>,
}

/// Emitted after the strict config file accepted a local-shell change.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalShellsChanged {
    /// The complete saved list, in display order and without replaced entries.
    pub local_shells: Vec<LocalShell>,
    /// The keys of the detected shells the user hid.
    pub hidden_shells: Vec<String>,
    /// The default shell settings the save also moved, when it did.
    pub default_shell: DefaultShellSettings,
}

/// Emitted after the strict config file accepted a Terminal page change.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalFontChanged {
    /// The CSS font-family chain the file holds.
    pub family: String,
    /// The font size in logical pixels the file holds.
    pub size: u16,
    /// The line-height multiplier the file holds.
    pub line_height: f64,
    /// The extra cell spacing in pixels the file holds.
    pub letter_spacing: i8,
    /// Whether a multiline paste asks before it reaches the shell.
    pub confirm_multiline_paste: bool,
    /// Whether releasing the mouse selection copies it.
    pub copy_on_select: bool,
    /// Whether right-clicking pastes instead of opening the context menu.
    pub right_click_paste: bool,
    /// Whether shells mark each command's prompt and output (OSC 133).
    pub command_marks: bool,
}

/// Emitted after the strict config file accepted a theme change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeChanged {
    /// The theme fields the next launch will load.
    pub settings: ThemeSettings,
}

/// The application's live configuration entity.
pub struct ConfigState {
    config: AppConfig,
    runtime: tokio::runtime::Handle,
    scrollback_writer: ScrollbackWriter,
    close_behavior_writer: CloseBehaviorWriter,
    default_proxy_writer: DefaultProxyWriter,
    prompt_unlock_vault_writer: PromptUnlockVaultWriter,
    pane_templates_writer: PaneTemplatesWriter,
    local_shells_writer: LocalShellsWriter,
    shell_list_writer: ShellListWriter,
    default_shell_writer: DefaultShellWriter,
    theme_saver: ThemeSettingsWriter,
    custom_theme_store: CustomThemeStore,
    favorite_themes_writer: FavoriteThemesWriter,
    terminal_page_saver: TerminalPageSaver,
    jump_host_info_writer: JumpHostInfoWriter,
    connection_settings_writer: connection::ConnectionSettingsWriter,
    notification_settings_writer: notifications::NotificationSettingsWriter,
    custom_agents_writer: custom_agents::CustomAgentsWriter,
    logging_settings_writer: logging::LoggingSettingsWriter,
    keyword_highlight_writer: keyword_highlight::KeywordHighlightWriter,
    keymap_writer: keymap::KeymapWriter,
    general_settings_writer: general::GeneralSettingsWriter,
    update_settings_writer: updates::UpdateSettingsWriter,
    tab_appearance_writer: tab_appearance::TabAppearanceWriter,
    window_appearance_writer: window_appearance::WindowAppearanceWriter,
    detected_shells: Vec<TerminalShellProfile>,
    shell_discovery_started: bool,
    /// The saved custom themes and preset overrides, in display order.
    custom_themes: Vec<CustomTheme>,
    /// Whether a custom-theme edit is still waiting for its store.
    custom_themes_pending: bool,
    pending: bool,
}

impl EventEmitter<ScrollbackChanged> for ConfigState {}
impl EventEmitter<CloseBehaviorChanged> for ConfigState {}
impl EventEmitter<PaneTemplatesChanged> for ConfigState {}
impl EventEmitter<LocalShellsChanged> for ConfigState {}
impl EventEmitter<TerminalFontChanged> for ConfigState {}
impl EventEmitter<ThemeChanged> for ConfigState {}

impl ConfigState {
    /// Creates the state from the strict config the root loaded and normalized
    /// before the application started.
    pub fn new(config: AppConfig, runtime: &tokio::runtime::Handle) -> Self {
        let mut state = Self::from_writers(
            config,
            runtime,
            ConfigWriters {
                scrollback: Arc::new(tterm_core::config::scrollback_file::save_scrollback_lines),
                close_behavior: Arc::new(
                    tterm_core::config::close_behavior_file::save_close_behavior,
                ),
                default_proxy: Arc::new(|id: String| {
                    tterm_core::config::default_proxy_file::save_default_proxy_id(&id)
                }),
                prompt_unlock_vault: Arc::new(
                    tterm_core::config::security_file::save_prompt_unlock_vault_on_startup,
                ),
                pane_templates: Arc::new(tterm_core::config::panes_file::save_pane_templates),
                local_shells: Arc::new(tterm_core::config::local_shells_file::save_local_shell),
                shell_list: Arc::new(tterm_core::config::local_shells_file::edit_shell_list),
                default_shell: Arc::new(tterm_core::config::local_shells_file::save_default_shell),
                theme: Arc::new(|previous, settings| {
                    tterm_core::config::theme_file::save_theme_settings(&previous, settings)
                }),
                final_page: Arc::new(|previous, settings| {
                    tterm_core::config::terminal_font_file::save_terminal_page(&previous, settings)
                }),
            },
        );
        state.jump_host_info_writer =
            Arc::new(tterm_core::config::jump_host_info_file::save_show_jump_host_connection_info);
        state.connection_settings_writer =
            Arc::new(tterm_core::config::connection_file::save_connection_settings);
        state.notification_settings_writer =
            Arc::new(tterm_core::config::notification_file::save_notification_settings);
        state.custom_agents_writer =
            Arc::new(tterm_core::config::custom_agents_file::save_custom_agents);
        // The page passes the log manager of its own services, so a window
        // without them still writes the file and only skips the live apply.
        state.logging_settings_writer = Arc::new(|log, edit| match log {
            Some(log) => {
                tterm_core::config::logging_file::save_and_apply_logging_settings(log, edit)
            }
            None => tterm_core::config::logging_file::save_logging_settings(edit),
        });
        state.keyword_highlight_writer =
            Arc::new(tterm_core::config::keyword_highlight_file::save_keyword_highlight_settings);
        state.keymap_writer = Arc::new(tterm_core::config::keymap_file::save_keymap_settings);
        state.general_settings_writer =
            Arc::new(tterm_core::config::general_file::save_general_settings);
        state.update_settings_writer = updates::production_update_settings_writer();
        state.tab_appearance_writer =
            Arc::new(tterm_core::config::tab_appearance_file::save_tab_appearance);
        state.window_appearance_writer =
            Arc::new(tterm_core::config::window_appearance_file::save_window_appearance);
        state.custom_theme_store = CustomThemeStore::persisted();
        state.favorite_themes_writer =
            Arc::new(|favorites| tterm_core::config::theme_file::save_favorite_themes(&favorites));
        state
    }

    /// Creates the state with a writer other than the production config file.
    ///
    /// Cross-module tests use this to observe a save without touching the
    /// user's config. Production code should call [`ConfigState::new`].
    #[cfg(test)]
    pub(crate) fn with_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: ScrollbackWriter,
    ) -> Self {
        Self::with_writers(
            config,
            runtime,
            writer,
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        )
    }

    /// Creates the state with a default-shell writer controlled by a test.
    ///
    /// A test that does not use this constructor keeps the initial list and
    /// reports the requested default without touching the user's config.
    #[cfg(test)]
    pub(crate) fn with_default_shell_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: DefaultShellWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.default_shell_writer = writer;
        state
    }

    /// Creates the state with writers controlled by a cross-module test or
    /// the settings capture.
    ///
    /// The Terminal font writer only reports the requested values, so
    /// neither a test nor an automation run can write the user's settings.
    #[cfg(any(test, all(debug_assertions, feature = "automation")))]
    pub(crate) fn with_writers(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        scrollback_writer: ScrollbackWriter,
        pane_templates_writer: PaneTemplatesWriter,
        local_shells_writer: LocalShellsWriter,
    ) -> Self {
        let font_writer = echo_terminal_font_writer();
        let page_saver = composed_page_saver(Arc::clone(&scrollback_writer), font_writer.clone());
        let default_shell_writer = isolated_default_shell_writer(config.local_shells.clone());
        let shell_list_writer = isolated_shell_list_writer(&config);
        let theme_saver = isolated_theme_writer(&config);
        Self::from_writers(
            config,
            runtime,
            ConfigWriters {
                scrollback: scrollback_writer,
                close_behavior: isolated_close_behavior_writer(),
                default_proxy: isolated_default_proxy_writer(),
                prompt_unlock_vault: Arc::new(|_| Ok(())),
                pane_templates: pane_templates_writer,
                local_shells: local_shells_writer,
                shell_list: shell_list_writer,
                default_shell: default_shell_writer,
                theme: theme_saver,
                final_page: page_saver,
            },
        )
    }

    /// Creates the state with a Terminal font writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_terminal_font_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: TerminalFontWriter,
    ) -> Self {
        let page_saver = composed_page_saver(Arc::new(|_| Ok(())), Arc::clone(&writer));
        let default_shell_writer = isolated_default_shell_writer(config.local_shells.clone());
        let shell_list_writer = isolated_shell_list_writer(&config);
        let theme_saver = isolated_theme_writer(&config);
        Self::from_writers(
            config,
            runtime,
            ConfigWriters {
                scrollback: Arc::new(|_| Ok(())),
                close_behavior: isolated_close_behavior_writer(),
                default_proxy: isolated_default_proxy_writer(),
                prompt_unlock_vault: Arc::new(|_| Ok(())),
                pane_templates: Arc::new(|_| Ok(())),
                local_shells: echo_local_shells_writer(),
                shell_list: shell_list_writer,
                default_shell: default_shell_writer,
                theme: theme_saver,
                final_page: page_saver,
            },
        )
    }

    /// Creates the state with a Terminal page writer controlled by a test.
    ///
    /// The complete page goes through one writer, so a route test can fail or
    /// record the single edit without the legacy per-field writers.
    #[cfg(test)]
    pub(crate) fn with_terminal_page_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: TerminalPageWriter,
    ) -> Self {
        let page_saver: TerminalPageSaver = Arc::new(move |_previous, settings| writer(settings));
        let default_shell_writer = isolated_default_shell_writer(config.local_shells.clone());
        let shell_list_writer = isolated_shell_list_writer(&config);
        let theme_saver = isolated_theme_writer(&config);
        Self::from_writers(
            config,
            runtime,
            ConfigWriters {
                scrollback: Arc::new(|_| Ok(())),
                close_behavior: isolated_close_behavior_writer(),
                default_proxy: isolated_default_proxy_writer(),
                prompt_unlock_vault: Arc::new(|_| Ok(())),
                pane_templates: Arc::new(|_| Ok(())),
                local_shells: echo_local_shells_writer(),
                shell_list: shell_list_writer,
                default_shell: default_shell_writer,
                theme: theme_saver,
                final_page: page_saver,
            },
        )
    }

    /// Creates the state with a theme writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_theme_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: ThemeSettingsWriter,
    ) -> Self {
        let default_shell_writer = isolated_default_shell_writer(config.local_shells.clone());
        let shell_list_writer = isolated_shell_list_writer(&config);
        let page_saver: TerminalPageSaver = Arc::new(|_, settings| Ok(settings));
        Self::from_writers(
            config,
            runtime,
            ConfigWriters {
                scrollback: Arc::new(|_| Ok(())),
                close_behavior: isolated_close_behavior_writer(),
                default_proxy: isolated_default_proxy_writer(),
                prompt_unlock_vault: Arc::new(|_| Ok(())),
                pane_templates: Arc::new(|_| Ok(())),
                local_shells: echo_local_shells_writer(),
                shell_list: shell_list_writer,
                default_shell: default_shell_writer,
                theme: writer,
                final_page: page_saver,
            },
        )
    }

    /// Creates the state with a close-behavior writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_close_behavior_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: CloseBehaviorWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.close_behavior_writer = writer;
        state
    }

    fn from_writers(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writers: ConfigWriters,
    ) -> Self {
        Self {
            config,
            runtime: runtime.clone(),
            scrollback_writer: writers.scrollback,
            close_behavior_writer: writers.close_behavior,
            default_proxy_writer: writers.default_proxy,
            prompt_unlock_vault_writer: writers.prompt_unlock_vault,
            pane_templates_writer: writers.pane_templates,
            local_shells_writer: writers.local_shells,
            shell_list_writer: writers.shell_list,
            default_shell_writer: writers.default_shell,
            theme_saver: writers.theme,
            custom_theme_store: CustomThemeStore::isolated(),
            favorite_themes_writer: custom_themes::isolated_favorite_themes_writer(),
            terminal_page_saver: writers.final_page,
            jump_host_info_writer: Arc::new(|_| Ok(())),
            connection_settings_writer: Arc::new(|_| Ok(AppConfig::default())),
            notification_settings_writer: Arc::new(|_| Ok(AppConfig::default())),
            custom_agents_writer: Arc::new(|_| Ok(AppConfig::default())),
            logging_settings_writer: Arc::new(|_, _| Ok(AppConfig::default())),
            keyword_highlight_writer: keyword_highlight::normalized_keyword_highlight_writer(),
            // Tests and captures must never write the user's config file.
            keymap_writer: keymap::normalized_keymap_writer(),
            general_settings_writer: Arc::new(|_| Ok(())),
            update_settings_writer: updates::isolated_update_settings_writer(),
            tab_appearance_writer: Arc::new(|_| Ok(())),
            window_appearance_writer: Arc::new(|_| Ok(())),
            detected_shells: Vec::new(),
            shell_discovery_started: false,
            custom_themes: Vec::new(),
            custom_themes_pending: false,
            pending: false,
        }
    }

    /// The current configuration snapshot.
    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// The runtime the state's blocking work runs on, for a view that needs a
    /// shared async service to run off the UI thread.
    pub(crate) fn runtime(&self) -> &tokio::runtime::Handle {
        &self.runtime
    }

    /// The saved scrollback capacity; `0` means unlimited.
    pub fn scrollback_lines(&self) -> u32 {
        self.config.scrollback_lines
    }

    /// Saves `lines` as the scrollback capacity.
    ///
    /// The value is normalized with the shared core rules. The in-memory
    /// snapshot and [`ScrollbackChanged`] are updated only after the strict
    /// config file write succeeds, because shrinking the buffer evicts
    /// history irreversibly. A second edit is refused while one is pending.
    /// Dropping the returned task still lets the write finish and releases
    /// the pending state instead of leaving the entity locked.
    pub fn save_scrollback_lines(
        &mut self,
        lines: u32,
        cx: &mut Context<Self>,
    ) -> Task<Result<u32, String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let lines = normalize_scrollback_config(Some(f64::from(lines)));
        if lines == self.config.scrollback_lines {
            return Task::ready(Ok(lines));
        }
        self.pending = true;

        let writer = Arc::clone(&self.scrollback_writer);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(lines)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx.await.unwrap_or_else(|_| {
                Err("The scrollback saver stopped before it reported a result.".to_string())
            });
            let committed = result.is_ok();
            let _ = this.update(cx, |state, cx| {
                state.pending = false;
                if committed {
                    state.config.scrollback_lines = lines;
                    cx.emit(ScrollbackChanged { lines });
                    cx.notify();
                }
            });
            let _ = waiter_tx.send(result.map(|()| lines));
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx.await.unwrap_or_else(|_| {
                Err("The scrollback saver stopped before it reported a result.".to_string())
            })
        })
    }

    /// Saves the Terminal font family and size.
    ///
    /// The writer applies the change to the latest config file and reads the
    /// values back, so the snapshot and [`TerminalFontChanged`] publish what
    /// the next launch loads rather than what this window asked for. Both are
    /// updated only after the write succeeds. A second edit is refused while
    /// any setting save is pending. Dropping the returned task still lets the
    /// write finish and releases the pending state.
    #[cfg(test)]
    pub(crate) fn save_terminal_font(
        &mut self,
        family: String,
        size: u16,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let settings = TerminalPageSettings {
            family,
            size,
            ..TerminalPageSettings::from(&self.config)
        };
        self.save_terminal_page(settings, cx)
    }

    fn apply_terminal_page(&mut self, saved: &TerminalPageSettings) {
        self.config.font_family = saved.family.clone();
        self.config.font_size = saved.size;
        self.config.terminal_line_height = saved.line_height;
        self.config.terminal_letter_spacing = saved.letter_spacing;
        self.config.cursor_style = saved.cursor_style.clone();
        self.config.terminal_padding_left_px = saved.padding_left;
        self.config.terminal_padding_right_px = saved.padding_right;
        self.config.terminal_padding_bottom_px = saved.padding_bottom;
        self.config.confirm_multiline_paste = saved.confirm_multiline_paste;
        self.config.copy_on_select = saved.copy_on_select;
        self.config.right_click_paste = saved.right_click_paste;
        self.config.osc52_clipboard_write = saved.osc52_clipboard_write;
        self.config.mac_option_is_meta = saved.mac_option_is_meta;
        self.config.command_marks = saved.command_marks;
        self.config.local_unix_shell_integration = saved.local_unix_shell_integration;
    }

    /// Saves every Terminal page field as one configuration edit.
    ///
    /// The draft covers the font family, size, line height, letter spacing,
    /// scrollback capacity, cursor style, page padding, the clipboard
    /// preferences and the OSC 52 and macOS Option behaviour, so pressing
    /// Enter in any field writes the whole page rather than only the focused
    /// input.
    /// The draft is checked with the shared core rules before a writer runs.
    /// The writer applies only the fields that differ from this state's
    /// snapshot to the latest config file and returns the values the file now
    /// holds; the snapshot, the [`TerminalFontChanged`] event and, when the
    /// capacity moved, the [`ScrollbackChanged`] event are published only
    /// after that succeeds. A second edit is refused while any setting save is
    /// pending.
    pub fn save_terminal_page(
        &mut self,
        settings: TerminalPageSettings,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let settings = match settings.checked() {
            Ok(settings) => settings,
            Err(error) => return Task::ready(Err(error)),
        };
        if settings == TerminalPageSettings::from(&self.config) {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let previous = self.config.clone();
        let previous_lines = self.config.scrollback_lines;
        let saver = Arc::clone(&self.terminal_page_saver);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || saver(previous, settings)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(terminal_page_saver_stopped()));
            let outcome = match result {
                Ok(saved) => {
                    let scrollback_lines = saved.scrollback_lines;
                    let changed = TerminalFontChanged {
                        family: saved.family.clone(),
                        size: saved.size,
                        line_height: saved.line_height,
                        letter_spacing: saved.letter_spacing,
                        confirm_multiline_paste: saved.confirm_multiline_paste,
                        copy_on_select: saved.copy_on_select,
                        right_click_paste: saved.right_click_paste,
                        command_marks: saved.command_marks,
                    };
                    let published = changed.clone();
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.apply_terminal_page(&saved);
                        state.config.scrollback_lines = scrollback_lines;
                        // The event is emitted after the complete snapshot, so a
                        // listener sees cursor, padding and clipboard changes that
                        // the font event fields do not carry alone.
                        cx.emit(published);
                        if scrollback_lines != previous_lines {
                            cx.emit(ScrollbackChanged {
                                lines: scrollback_lines,
                            });
                        }
                        cx.notify();
                    });
                    Ok(())
                }
                Err(error) => {
                    let _ = this.update(cx, |state, _| state.pending = false);
                    Err(error)
                }
            };
            let _ = waiter_tx.send(outcome);
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx
                .await
                .unwrap_or_else(|_| Err(terminal_page_saver_stopped()))
        })
    }

    /// Saves the complete list of pane layout templates.
    ///
    /// The in-memory snapshot and [`PaneTemplatesChanged`] are updated only
    /// after the strict config file write succeeds. A second edit is refused
    /// while any setting save is pending. Dropping the returned task still
    /// lets the write finish and releases the pending state.
    pub fn save_pane_templates(
        &mut self,
        templates: Vec<PaneLayoutTemplate>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let templates = match canonical_pane_templates(&templates) {
            Ok(templates) => templates,
            Err(error) => return Task::ready(Err(error)),
        };
        if templates == self.config.panes.templates {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let writer = Arc::clone(&self.pane_templates_writer);
        let runtime = self.runtime.clone();
        let written = templates.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(written)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx.await.unwrap_or_else(|_| {
                Err("The pane template saver stopped before it reported a result.".to_string())
            });
            let committed = result.is_ok();
            let _ = this.update(cx, |state, cx| {
                state.pending = false;
                if committed {
                    state.config.panes.templates = templates.clone();
                    cx.emit(PaneTemplatesChanged {
                        templates: templates.clone(),
                    });
                    cx.notify();
                }
            });
            let _ = waiter_tx.send(result);
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx.await.unwrap_or_else(|_| {
                Err("The pane template saver stopped before it reported a result.".to_string())
            })
        })
    }

    /// Whether a save is still queued or waiting to apply its result.
    ///
    /// Tests use this to prove a dropped task releases the entity instead of
    /// leaving every later edit refused.
    #[cfg(test)]
    pub(crate) fn is_save_pending(&self) -> bool {
        self.pending
    }
}

#[cfg(any(test, all(debug_assertions, feature = "automation")))]
pub(crate) mod isolated_writers;

mod close_behavior;
pub mod connection;
pub mod custom_agents;
mod custom_themes;
mod default_proxy;
mod errors;
pub mod general;
mod jump_host_info;
pub mod keymap;
pub mod keyword_highlight;
mod local_shells;
pub mod logging;
pub mod notifications;
mod security;
pub mod tab_appearance;
mod theme;
pub mod updates;
pub mod window_appearance;

#[cfg(test)]
mod terminal_page_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod window_appearance_tests;
