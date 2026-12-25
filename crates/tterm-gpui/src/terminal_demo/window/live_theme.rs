//! Live theme propagation from saved settings and the platform appearance.
//!
//! A theme reaches the window through two events: the appearance editor emits
//! a transient preview while the user browses, and the config emits an accepted
//! change after the file saved. Both paths resolve to one palette and repaint
//! every open surface in place, keeping each tab's view, session and draft.

use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, Hsla, IntoElement, ParentElement, Styled,
    Subscription, Window, div, px,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::services::AppServices;
use tterm_terminal::palette::{Rgba as TerminalRgba, TerminalPalette};
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::saved_connections::SavedConnectionsUi;
use super::settings_page::SettingsPage;
use super::tab_actions::TabLifecycleState;
use super::tab_context_menu::TabContextMenu;
use super::template_ui::TemplateUi;
use super::toast::ToastCenter;
use super::tunnel_page::TunnelPage;
use super::update_manager::UpdateManager;
use super::{Prototype, TabFactory, broadcast_panel, collapsed_panel, command_tools};
use crate::about_dialog::AboutDialog;
use crate::app_window::Platform;
use crate::app_window::chrome::buttons::ControlLabels;
use crate::app_window::chrome::shell;
use crate::app_window::chrome::titlebar::TitleBar;
use crate::app_window::chrome::{ActionHandler, TitleBarAction};
use crate::app_window::config::window_background_for;
use crate::app_window::state::WindowGeometry;
use crate::app_window::theme::{self, ResolvedTheme};
use crate::app_window::{macos_backdrop, root_surface, windows_backdrop};
use crate::config_state::general::LanguageChanged;
use crate::config_state::window_appearance::WindowAppearanceChanged;
use crate::config_state::{ConfigState, ThemeChanged};
use crate::locale::Locale;
use crate::theme_setting::{ThemePreviewRequested, ThemeSetting};

/// The theme subscriptions that live as long as the window.
pub(super) struct Subscriptions {
    _preview: Subscription,
    _config: Subscription,
    _config_observer: Subscription,
    _language: Subscription,
    _window_appearance: Subscription,
    appearance: Option<Subscription>,
}

impl Subscriptions {
    /// Subscribes to appearance previews and accepted config changes.
    pub(super) fn install(
        cx: &mut Context<Prototype>,
        page: &Entity<SettingsPage>,
        config: &Entity<ConfigState>,
    ) -> Self {
        let theme_setting = page.read(cx).theme_setting_entity();
        Self {
            _preview: subscribe_theme_preview(cx, &theme_setting),
            _config: subscribe_theme_changes(cx, config),
            // Any accepted config update repaints the window and its tab strip,
            // so tab appearance changes show without reopening the page.
            _config_observer: cx.observe(config, |_, _, cx| cx.notify()),
            _language: subscribe_language_changes(cx, config),
            _window_appearance: subscribe_window_appearance(cx, config),
            appearance: None,
        }
    }

    /// Installs the platform appearance observer once.
    fn install_appearance(&mut self, window: &mut Window, cx: &mut Context<Prototype>) {
        if self.appearance.is_none() {
            self.appearance = Some(cx.observe_window_appearance(
                window,
                |prototype, window, cx| {
                    let system_dark = is_dark_appearance(window.appearance());
                    if system_dark != prototype.system_dark {
                        prototype.system_dark = system_dark;
                        prototype.ui.settings_page.update(cx, |page, cx| {
                            page.set_system_dark(system_dark, cx);
                        });
                        prototype.refresh_theme(cx);
                    }
                },
            ));
        }
    }
}

/// Whether the platform appearance is one of the dark variants.
pub(super) fn is_dark_appearance(appearance: gpui_kit::WindowAppearance) -> bool {
    matches!(
        appearance,
        gpui_kit::WindowAppearance::Dark | gpui_kit::WindowAppearance::VibrantDark
    )
}

/// Subscribes the window to transient previews from the appearance editor.
pub(super) fn subscribe_theme_preview(
    cx: &mut Context<Prototype>,
    theme_setting: &Entity<ThemeSetting>,
) -> Subscription {
    cx.subscribe(
        theme_setting,
        |prototype, _, event: &ThemePreviewRequested, cx| {
            prototype.apply_resolved_theme(event.resolved.clone(), cx);
        },
    )
}

/// Subscribes the window to theme changes the config accepted and saved.
pub(super) fn subscribe_theme_changes(
    cx: &mut Context<Prototype>,
    config: &Entity<ConfigState>,
) -> Subscription {
    cx.subscribe(config, |prototype, _, _: &ThemeChanged, cx| {
        prototype.refresh_theme(cx)
    })
}

/// Subscribes the window to language changes the config accepted and saved, so
/// every label reads from the shared catalogue in the new language at once.
pub(super) fn subscribe_language_changes(
    cx: &mut Context<Prototype>,
    config: &Entity<ConfigState>,
) -> Subscription {
    cx.subscribe(config, |prototype, _, event: &LanguageChanged, cx| {
        prototype
            .ui
            .locale
            .update(cx, |locale, cx| locale.set_language(event.language, cx));
        // The About dialog keeps its own copy of the language, so it repaints
        // in the new one without being reopened.
        let language = event.language;
        prototype.ui.about_dialog.update(cx, |dialog, cx| {
            dialog.set_locale(Locale::new(language), cx);
        });
        prototype.ui.startup_unlock.dialog.update(cx, |dialog, cx| {
            dialog.set_locale(Locale::new(language), cx);
        });
        // A hovered link's hint is translated text, so it follows the switch
        // in every open pane.
        prototype.refresh_link_open_hint(cx);
        // The toast stack translates its own close label, so it repaints too.
        prototype.ui.toast_center.update(cx, |_, cx| cx.notify());
        // The collapsed tabs read every label from the same locale, so they
        // repaint in the new language as well.
        prototype
            .ui
            .collapsed_tabs
            .view
            .update(cx, |_, cx| cx.notify());
        cx.notify();
    })
}

/// Subscribes the window to accepted Window Appearance edits.
///
/// The platform window's blur, the frame tints and the toast text all read the
/// new values in the next frame, which [`Prototype::sync_window_appearance`]
/// applies once instead of on every frame.
pub(super) fn subscribe_window_appearance(
    cx: &mut Context<Prototype>,
    config: &Entity<ConfigState>,
) -> Subscription {
    cx.subscribe(config, |prototype, _, _: &WindowAppearanceChanged, cx| {
        // A blur change leaves the theme id alone, but its view background
        // still has to become transparent or opaque again.
        prototype.reapply_view_palettes(cx);
    })
}

impl TabFactory {
    /// The ANSI palette for a tab, including the theme of the connection it
    /// was opened from and the saved custom themes that theme may name.
    pub(super) fn palette_for_tab(
        &self,
        tab: &tterm_core::workspace::tab::Tab,
        cx: &App,
    ) -> TerminalPalette {
        self.theme
            .palette_for_tab(tab, self.config.read(cx).custom_themes())
    }

    /// The palette a terminal view paints with: the tab's palette with a
    /// transparent background when the saved window blur is on.
    pub(super) fn view_palette(&self, palette: &TerminalPalette, cx: &App) -> TerminalPalette {
        let saved = self.config.read(cx).config();
        ResolvedTheme::view_palette(
            palette,
            saved.window_blur,
            saved.window_blur_cells,
            saved.window_opacity_percent,
        )
    }
}

/// The long-lived page entities the window mounts beside its workspaces.
pub(super) struct WindowUiPages {
    pub(super) settings_page: Entity<SettingsPage>,
    pub(super) template_ui: Entity<TemplateUi>,
    pub(super) saved_connections: Entity<SavedConnectionsUi>,
    pub(super) tunnel_page: TunnelPage,
    /// The window's About dialog, which the menu, the General page and the
    /// window all show from one entity.
    pub(super) about_dialog: Entity<AboutDialog>,
    /// The services the startup unlock prompt reads the vault through.
    pub(super) services: Arc<AppServices>,
}

impl WindowUiPages {
    pub(super) fn new(
        settings_page: Entity<SettingsPage>,
        template_ui: Entity<TemplateUi>,
        saved_connections: Entity<SavedConnectionsUi>,
        tunnel_page: TunnelPage,
        about_dialog: Entity<AboutDialog>,
        services: Arc<AppServices>,
    ) -> Self {
        Self {
            settings_page,
            template_ui,
            saved_connections,
            tunnel_page,
            about_dialog,
            services,
        }
    }
}

/// Creates the window's About dialog over the shared services.
///
/// It reads the version the running services report, so an isolated
/// development build shows its own identity rather than the crate's.
pub(super) fn new_about_dialog(
    theme: Theme,
    locale: &Entity<Locale>,
    services: &Arc<AppServices>,
    cx: &mut Context<Prototype>,
) -> Entity<AboutDialog> {
    let version = services.shared.identity.version.clone();
    let language = locale.read(cx).language();
    cx.new(|cx| {
        AboutDialog::new(
            theme,
            Locale::new(language),
            version,
            Some(Arc::clone(services)),
            cx,
        )
    })
}

/// Creates the toast stack the window paints above every other surface.
pub(super) fn new_toast_center(
    theme: Theme,
    config: &Entity<ConfigState>,
    locale: &Entity<Locale>,
    cx: &mut Context<Prototype>,
) -> Entity<ToastCenter> {
    let (typography, max_visible) = {
        let saved = config.read(cx).config();
        (
            UiTypography::for_scale(saved.ui_scale_percent),
            usize::from(saved.toast_max_visible),
        )
    };
    let center_locale = locale.clone();
    cx.new(|_| ToastCenter::new(theme, typography, max_visible, center_locale))
}

/// The window surfaces built after the pages: the SFTP drawer and the
/// transfer manager that listens on it.
pub(super) struct WindowSurfaces {
    pub(super) sftp_drawer: Entity<crate::sftp_drawer::panel::SftpDrawerView>,
    pub(super) transfer_manager: Entity<crate::transfer_manager::TransferManagerView>,
    /// The command library, the compose bar and their shared recent list.
    pub(super) command_tools: command_tools::CommandTools,
    /// The broadcast panel, its trigger and the live-input relay.
    pub(super) broadcast: broadcast_panel::BroadcastUi,
    /// The collapsed tabs, their title-bar trigger and their panel.
    pub(super) collapsed_tabs: collapsed_panel::CollapsedTabsUi,
}

/// Every surface the window owns besides its session tabs.
pub(super) struct WindowUi {
    pub(super) locale: Entity<Locale>,
    pub(super) geometry: Entity<WindowGeometry>,
    pub(super) theme: Theme,
    /// The opaque interface background, painted by the frame when no blur is
    /// on. The blur path tints the theme colour instead.
    pub(super) background: gpui_kit::Rgba,
    pub(super) settings_page: Entity<SettingsPage>,
    pub(super) template_ui: Entity<TemplateUi>,
    pub(super) saved_connections: Entity<SavedConnectionsUi>,
    pub(super) tunnel_page: TunnelPage,
    /// The tab strip's right-click menu, painted above the window frame.
    pub(super) tab_context_menu: TabContextMenu,
    /// The tabs the session log service reports as recording.
    pub(super) tab_log: super::tab_log::TabLogRecording,
    /// The rename dialog, the reopen history and the close confirmations.
    pub(super) lifecycle: TabLifecycleState,
    /// The SFTP drawer, drawn as a sheet over the active pane, installed once
    /// the services exist.
    pub(super) sftp_drawer: Option<Entity<crate::sftp_drawer::panel::SftpDrawerView>>,
    /// The window-wide transfer list, its title-bar trigger and its panel.
    pub(super) transfer_manager: Entity<crate::transfer_manager::TransferManagerView>,
    /// Cached SSH connection options per tab id so paused transfers can still
    /// resume or clean up checkpoints after their terminal tab is closed.
    pub(super) transfer_connections: HashMap<String, PtyConnectionOptions>,
    /// The command library and the compose bar.
    pub(super) command_tools: command_tools::CommandTools,
    /// The broadcast manager and the live broadcast it installed.
    pub(super) broadcast: broadcast_panel::BroadcastUi,
    /// The tabs put away, the trigger among the title bar's right tools and
    /// their panel.
    pub(super) collapsed_tabs: collapsed_panel::CollapsedTabsUi,
    /// The window's toasts, painted above every other surface.
    pub(super) toast_center: Entity<ToastCenter>,
    /// The About dialog, painted above every page and prompt.
    pub(super) about_dialog: Entity<AboutDialog>,
    /// The updater: background checks, the update toast and its modal.
    pub(super) update_manager: Entity<UpdateManager>,
    /// The startup unlock prompt and the restored SSH tabs it holds.
    pub(super) startup_unlock: super::startup_unlock::StartupUnlockState,
    /// The settings page's window-level requests, forwarded while the window
    /// lives. It stays `None` until the first frame, because subscribing needs
    /// the window the page is mounted in.
    pub(super) settings_events: Option<Subscription>,
}

impl WindowUi {
    /// Builds the window UI with the theme it starts on.
    pub(super) fn new(
        locale: Entity<Locale>,
        geometry: Entity<WindowGeometry>,
        theme: &ResolvedTheme,
        mut pages: WindowUiPages,
        surfaces: WindowSurfaces,
        toast_center: Entity<ToastCenter>,
        cx: &mut Context<Prototype>,
    ) -> Self {
        // The page announces its card-action failures and copied addresses on
        // the window's stack, matching the React client's `useTunnelActions`.
        pages.tunnel_page.set_toast_center(toast_center.clone(), cx);
        let startup_unlock =
            super::startup_unlock::StartupUnlockState::new(theme.ui, &locale, &pages.services, cx);
        let update_manager = cx.new(|cx| {
            UpdateManager::new(
                Arc::clone(&pages.services),
                pages.settings_page.clone(),
                toast_center.clone(),
                locale.clone(),
                theme.ui,
                cx,
            )
        });
        Self {
            locale,
            geometry,
            theme: theme.ui,
            background: theme.background(),
            settings_page: pages.settings_page,
            template_ui: pages.template_ui,
            saved_connections: pages.saved_connections,
            tunnel_page: pages.tunnel_page,
            tab_context_menu: TabContextMenu::new(),
            tab_log: Default::default(),
            lifecycle: TabLifecycleState::default(),
            sftp_drawer: Some(surfaces.sftp_drawer),
            transfer_manager: surfaces.transfer_manager,
            transfer_connections: HashMap::new(),
            command_tools: surfaces.command_tools,
            broadcast: surfaces.broadcast,
            collapsed_tabs: surfaces.collapsed_tabs,
            toast_center,
            about_dialog: pages.about_dialog,
            update_manager,
            startup_unlock,
            settings_events: None,
        }
    }
}

impl Prototype {
    /// Re-resolves the effective theme after a saved change or a system
    /// appearance change and repaints every open surface in place.
    fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        let config = self.factory.config.read(cx);
        let resolved = theme::resolve(config.config(), config.custom_themes(), self.system_dark);
        self.apply_resolved_theme(resolved, cx);
    }

    /// The ANSI palette for a saved tab, including the theme of the connection
    /// it was opened from and the saved custom themes that theme may name.
    pub(super) fn tab_palette(
        &self,
        tab: &tterm_core::workspace::tab::Tab,
        cx: &App,
    ) -> TerminalPalette {
        self.factory.palette_for_tab(tab, cx)
    }

    /// The opacity a tab card paints over the saved window blur.
    pub(super) fn tab_alpha(&self, cx: &App) -> f32 {
        let saved = self.factory.config.read(cx).config();
        shell::content_alpha(saved.window_blur, saved.window_opacity_percent)
    }

    /// Paints one resolved palette across every open surface. A transient
    /// library preview and an accepted configuration edit share this path.
    fn apply_resolved_theme(&mut self, resolved: ResolvedTheme, cx: &mut Context<Self>) {
        if resolved == self.factory.theme {
            return;
        }
        self.factory.theme = resolved.clone();
        self.ui.theme = resolved.ui;
        self.ui.background = resolved.background();
        let ui_theme = resolved.ui;
        let saved = self.factory.config.read(cx).config();
        let settings_theme =
            blurred_settings_theme(ui_theme, saved.window_blur, saved.window_opacity_percent);
        tterm_ui::sync_toolkit_theme(ui_theme, cx);
        self.ui.settings_page.update(cx, |page, cx| {
            page.set_theme(settings_theme, cx);
            page.set_terminal_palette(resolved.terminal_palette(), cx);
        });
        self.ui
            .template_ui
            .update(cx, |template_ui, cx| template_ui.set_theme(ui_theme, cx));
        self.ui
            .about_dialog
            .update(cx, |dialog, cx| dialog.set_theme(ui_theme, cx));
        self.ui
            .update_manager
            .update(cx, |manager, cx| manager.set_theme(ui_theme, cx));
        self.ui
            .startup_unlock
            .dialog
            .update(cx, |dialog, cx| dialog.set_theme(ui_theme, cx));
        self.ui.saved_connections.update(cx, |profiles, cx| {
            profiles.set_theme(ui_theme, cx);
        });
        self.ui.tunnel_page.set_theme(ui_theme, cx);
        self.ui.tab_context_menu.set_theme(ui_theme, cx);
        self.ui
            .transfer_manager
            .update(cx, |manager, cx| manager.set_theme(ui_theme, cx));
        self.ui
            .command_tools
            .library
            .update(cx, |library, cx| library.set_theme(ui_theme, cx));
        self.ui
            .command_tools
            .composer
            .update(cx, |composer, cx| composer.set_theme(ui_theme, cx));
        self.ui
            .broadcast
            .manager
            .update(cx, |manager, cx| manager.set_theme(ui_theme, cx));
        self.ui
            .collapsed_tabs
            .view
            .update(cx, |view, cx| view.set_theme(ui_theme, cx));
        if let Some(drawer) = self.ui.sftp_drawer.clone() {
            drawer.update(cx, |drawer, cx| drawer.set_theme(ui_theme, cx));
        }
        // The log library keeps its own theme and palette, so a preview or an
        // accepted change repaints it in place while it is open.
        if let Some(library) = self.log_library.clone() {
            let terminal_palette = resolved.terminal_palette();
            library.update(cx, |library, cx| {
                library.set_theme(ui_theme, terminal_palette, cx);
            });
        }
        // Remote editor tabs keep their own text and code editor, so they
        // repaint in place like every other surface.
        self.remote_editors.set_theme(ui_theme, cx);

        // Every tab keeps its view, session and draft. A connection theme
        // still wins for its own palette and OSC replies, while the window
        // chrome follows the application theme.
        self.apply_tab_palettes(&resolved, cx);
        // The monitor bars draw with the window palette, so a preview or an
        // accepted theme repaints them in place too.
        self.set_server_monitor_theme(ui_theme, cx);
        cx.notify();
    }

    /// Reapplies the view palettes from the current theme and saved blur after
    /// a Window Appearance change, which leaves the theme id unchanged.
    fn reapply_view_palettes(&mut self, cx: &mut Context<Self>) {
        let resolved = self.factory.theme.clone();
        self.apply_tab_palettes(&resolved, cx);
        cx.notify();
    }

    /// Paints one resolved palette on every tab, keeping each session and
    /// binding palette opaque for OSC replies while the view follows the blur.
    fn apply_tab_palettes(&mut self, resolved: &ResolvedTheme, cx: &mut Context<Self>) {
        let config = self.factory.config.read(cx);
        let custom_themes = config.custom_themes().to_vec();
        let saved = config.config();
        let window_blur = saved.window_blur;
        let window_blur_cells = saved.window_blur_cells;
        let opacity_percent = saved.window_opacity_percent;
        let ui_theme = resolved.ui;
        for (_, tab) in self.tabs.ordered() {
            let palette = resolved.palette_for_tab(&tab.saved, &custom_themes);
            let view_palette = ResolvedTheme::view_palette(
                &palette,
                window_blur,
                window_blur_cells,
                opacity_percent,
            );
            tab.view
                .update(cx, |view, cx| view.set_palette(view_palette, cx));
            if let Some(binding) = &tab.binding {
                binding.set_palette(palette);
            }
            if let Some(menu) = &tab.context_menu {
                menu.update(cx, |menu, cx| menu.set_theme(ui_theme, cx));
            }
            if let Some(search_bar) = &tab.search_bar {
                search_bar.update(cx, |bar, cx| bar.set_theme(ui_theme, cx));
            }
            if let Some(serial_bar) = &tab.serial_bar {
                serial_bar.update(cx, |bar, cx| bar.set_theme(ui_theme, cx));
            }
        }
    }

    /// Installs the platform appearance observer once and applies any change
    /// that happened before the first frame.
    pub(super) fn observe_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_subscriptions.install_appearance(window, cx);
        // The window learns once whether it starts in front, then follows
        // activation, so an announcement knows where it belongs.
        self.install_notification_window(window, cx);
        let system_dark = is_dark_appearance(window.appearance());
        if system_dark != self.system_dark {
            self.system_dark = system_dark;
            self.ui
                .settings_page
                .update(cx, |page, cx| page.set_system_dark(system_dark, cx));
            self.refresh_theme(cx);
        }
    }

    /// Drives the same appearance path as the platform observer in a native
    /// window test, where the test platform cannot emit the native callback.
    #[cfg(test)]
    pub(super) fn set_system_dark_for_test(&mut self, system_dark: bool, cx: &mut Context<Self>) {
        if self.system_dark == system_dark {
            return;
        }
        self.system_dark = system_dark;
        self.ui
            .settings_page
            .update(cx, |page, cx| page.set_system_dark(system_dark, cx));
        self.refresh_theme(cx);
    }
}

impl Prototype {
    /// Applies the saved window appearance to the platform window and pushes
    /// the current theme, scale and toast limit into the toast stack.
    ///
    /// It runs once per frame, so the platform call is made only when the saved
    /// blur or material actually changed.
    pub(super) fn sync_window_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (
            appearance,
            theme,
            scale,
            max_visible,
            window_blur,
            window_blur_cells,
            opacity_percent,
            blur_radius,
            material,
        ) = {
            let saved = self.factory.config.read(cx).config();
            (
                window_background_for(
                    saved.window_blur,
                    &saved.window_blur_material,
                    Platform::current(),
                ),
                self.ui.theme,
                saved.ui_scale_percent,
                usize::from(saved.toast_max_visible),
                saved.window_blur,
                saved.window_blur_cells,
                saved.window_opacity_percent,
                saved.window_blur_radius,
                saved.window_blur_material.clone(),
            )
        };
        let settings_theme = blurred_settings_theme(theme, window_blur, opacity_percent);
        self.ui.settings_page.update(cx, |page, cx| {
            page.set_theme(settings_theme, cx);
        });
        if self.window_background != Some(appearance) {
            window.set_background_appearance(appearance);
            self.window_background = Some(appearance);
            windows_backdrop::reset();
            macos_backdrop::reset();
        }
        root_surface::sync(window, cx, window_blur);
        windows_backdrop::apply(window, window_blur, &material, theme.uses_dark_variant());
        macos_backdrop::apply(window, window_blur, blur_radius);
        self.ui.toast_center.update(cx, |center, cx| {
            center.set_theme(theme, cx);
            center.set_scale(scale, cx);
            center.set_max_visible(max_visible, cx);
        });
        self.ui
            .tunnel_page
            .set_window_appearance(window_blur, opacity_percent, cx);
        if let Some(drawer) = self.ui.sftp_drawer.clone() {
            drawer.update(cx, |drawer, cx| {
                drawer.set_window_appearance(window_blur, opacity_percent, cx);
            });
        }
        self.set_server_monitor_window_appearance(
            window_blur,
            window_blur_cells,
            opacity_percent,
            cx,
        );
        self.ui.command_tools.composer.update(cx, |composer, cx| {
            composer.set_window_appearance(window_blur, opacity_percent, cx);
        });
        self.remote_editors.set_window_blur(window_blur, cx);
    }

    /// The tints and shape of the window frame for the saved look.
    pub(super) fn frame_surface(&self, cx: &App) -> shell::FrameSurface {
        self.drag_layout.island_holes.borrow_mut().take();
        let (window_blur, window_blur_cells, opacity_percent, island_gap) = {
            let saved = self.factory.config.read(cx).config();
            (
                saved.window_blur,
                saved.window_blur_cells,
                saved.window_opacity_percent,
                saved.ui_island_gap,
            )
        };
        let colors = self.ui.theme.colors;
        // An opaque window paints the resolved background exactly. A blurring
        // one tints the single content surface by the saved opacity, using
        // the active connection's own palette so a connection theme keeps
        // its tone through the blur. Split workspaces paint their panes
        // individually, and pages use the window theme.
        let background = if window_blur {
            let alpha = shell::content_alpha(true, opacity_percent);
            let shows_connection_theme = !self.settings_is_open()
                && !self.tunnel_page_is_open()
                && !self.remote_editor_in_front()
                && !self.is_split_workspace();
            if shows_connection_theme {
                if window_blur_cells {
                    gpui_kit::transparent_black()
                } else {
                    let palette = self.tab_palette(&self.tabs.active().saved, cx);
                    terminal_background_hsla(palette.background, alpha)
                }
            } else {
                hsla(colors.background, alpha)
            }
        } else {
            Hsla::from(self.ui.background)
        };
        shell::FrameSurface {
            background,
            titlebar: hsla(
                colors.titlebar,
                shell::titlebar_alpha(window_blur, opacity_percent),
            ),
            islands: self.uses_islands(cx),
            round_content: !self.is_split_workspace(),
            blur: window_blur,
            island_gap: f32::from(island_gap),
        }
    }

    /// Builds the window frame, handing the split workspace's recorded card
    /// bounds to the islands cutout ground.
    pub(super) fn styled_frame(
        &self,
        titlebar: impl IntoElement,
        content: impl IntoElement,
        surface: shell::FrameSurface,
    ) -> Div {
        let holes = self.drag_layout.island_holes.borrow_mut().take();
        shell::styled_frame_with_holes(titlebar, content, surface, holes)
    }

    /// Whether the interface floats each pane as a rounded card.
    pub(super) fn uses_islands(&self, cx: &App) -> bool {
        self.factory.config.read(cx).config().ui_style == "islands"
    }
}

/// The settings page theme, with the card opacity scaled by the window blur.
fn blurred_settings_theme(theme: Theme, window_blur: bool, opacity_percent: u8) -> Theme {
    theme.with_card_alpha(shell::settings_card_alpha(window_blur, opacity_percent))
}

/// Converts a terminal palette RGB colour to GPUI `Hsla` with an explicit alpha.
pub(super) fn terminal_background_hsla(color: TerminalRgba, alpha: f32) -> Hsla {
    Hsla::from(gpui_kit::Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: alpha,
    })
}

impl Prototype {
    /// Whether the window shows tiled panes, each of which paints its own
    /// card instead of the content area painting one card for all of them.
    pub(super) fn is_split_workspace(&self) -> bool {
        if self.settings_is_open() || self.tunnel_page_is_open() {
            return false;
        }
        let active = self.tabs.active_id();
        self.splits.is_split(active) && self.splits.zoomed(active).is_none()
    }

    /// Shows one toast above every other surface.
    pub(crate) fn push_toast(
        &self,
        variant: ToastVariant,
        title: String,
        description: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.ui.toast_center.update(cx, |center, cx| {
            center.push(variant, title, description, cx);
        });
    }

    /// Builds the title bar for the frame being drawn, with the tab strip as
    /// its slot, the collapsed-tabs trigger and Settings on the right and the
    /// window controls wired to this window.
    pub(super) fn title_bar(
        &self,
        strip: impl IntoElement,
        surface: shell::FrameSurface,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let close_root = cx.entity().downgrade();
        let on_action: ActionHandler = Rc::new(move |action, window, cx| match action {
            TitleBarAction::Minimize => window.minimize_window(),
            TitleBarAction::ToggleMaximize => window.zoom_window(),
            TitleBarAction::Close => {
                let _ = close_root.update(cx, |prototype, cx| {
                    prototype.handle_close_requested(cx);
                });
            }
        });
        // Tauri's `AppTitleBar` keeps the drag space between the tab tools and
        // the window tools; the strip carries New Tab, Profiles, the command
        // library, Port Forwarding, the transfer trigger and the broadcast
        // trigger, so only the collapsed-tabs trigger and Settings stay on the
        // right. The funnel sits directly above the right-anchored panel it
        // opens. A tab's View Logs row or Settings opens the log library, so
        // that library has no entry here.
        let settings_button = self.settings_button(cx);
        let collapsed_tabs_button = self.collapsed_tabs_trigger(cx);
        let tools = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(collapsed_tabs_button)
            .child(settings_button);
        let control_labels = ControlLabels::from_locale(self.ui.locale.read(cx));
        TitleBar::new(self.current_title.clone(), self.ui.theme)
            .background_alpha(surface.titlebar.a)
            .slot(strip)
            .tools(tools)
            .control_labels(control_labels)
            .on_action(on_action)
            .render(window)
    }
}
