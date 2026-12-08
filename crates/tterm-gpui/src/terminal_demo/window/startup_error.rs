//! The standalone startup error window and the workspace warning banner.
//!
//! A launch that cannot reach its database or its services never builds
//! `AppServices`, so this window owns nothing but the failure it reports. It
//! still uses the shared catalogue, the UI theme and the platform opener, so
//! it looks like the application and its buttons act like its buttons.
//!
//! The same module paints the dismissible banner for startup problems that
//! were recovered from, which is why the warning list also lives here.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, FontWeight, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px,
    size,
};
use tterm_core::config::AppConfig;
use tterm_core::i18n::catalogue::{Catalogue, CatalogueError};
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_platform::native::open::url::NativeOpenTargets;
use tterm_platform::open::OpenTargets;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::Prototype;
use super::live_theme::is_dark_appearance;
use crate::app_window::theme;
use crate::locale::Locale;
use crate::terminal_demo::runtime::exit::relaunch;
use crate::terminal_demo::runtime::{StartupFailure, StartupFailureKind, record_startup_warning};

/// The root element of the error window, which tests scope their queries to.
const ERROR_ID: &str = "startup-error";
const TITLE_ID: &str = "startup-error-title";
const GUIDANCE_ID: &str = "startup-error-guidance";
const MESSAGE_ID: &str = "startup-error-message";
const DATA_DIR_ID: &str = "startup-error-data-dir";
const LOG_DIR_ID: &str = "startup-error-log-dir";
const ACTION_ERROR_ID: &str = "startup-error-action-error";
const OPEN_DATA_ID: &str = "startup-error-open-data";
const RETRY_ID: &str = "startup-error-retry";
const QUIT_ID: &str = "startup-error-quit";
/// The workspace banner that lists recovered startup problems.
const WARNING_BANNER_ID: &str = "startup-warning-banner";
const WARNING_TITLE_ID: &str = "startup-warning-title";
const WARNING_SUMMARY_ID: &str = "startup-warning-summary";
const WARNING_DISMISS_ID: &str = "startup-warning-dismiss";
/// How often the window checks whether the background opener finished.
///
/// The opener runs on its own thread, so the update has to come back on a
/// timer instead of a channel: a channel would wake this view from that
/// thread, which GPUI's test scheduler cannot replay.
const OPEN_POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Shows `failure` in a window that needs no database and no services, and
/// returns once the user quits or the window closes.
///
/// The language and theme are read from the saved settings when they are
/// readable, so the report follows the user's own interface instead of
/// falling back to a hard-coded look.
pub(crate) fn run_startup_error_window(failure: StartupFailure) {
    let config = tterm_core::config::load_config_file().ok();
    let language = config.as_ref().map_or_else(Language::system, |config| {
        Language::from_locale(&config.language)
    });
    let text = StartupErrorText::resolve(language);
    let app_config = config.unwrap_or_default();
    let open_targets: Arc<dyn OpenTargets> = Arc::new(NativeOpenTargets);
    let application = gpui_kit::application();
    application.run(move |cx: &mut App| {
        gpui_kit::init(cx);
        tterm_ui::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(640.0), px(560.0)), cx)),
            titlebar: Some(TitlebarOptions {
                title: Some(text.title.clone().into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            ..WindowOptions::default()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            let theme =
                theme::resolve(&app_config, &[], is_dark_appearance(window.appearance())).ui;
            tterm_ui::sync_toolkit_theme(theme, cx);
            cx.new(|_| StartupErrorView::new(failure, text, theme, open_targets))
        });
        if let Err(error) = opened {
            eprintln!("tterm-gpui: failed to open the startup error window: {error}");
            cx.quit();
            return;
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}

/// The labels the error window paints, resolved once in one language.
#[derive(Clone, Debug, PartialEq, Eq)]
struct StartupErrorText {
    title: String,
    config_dir: String,
    database: String,
    runtime: String,
    single_instance: String,
    data_dir: String,
    log_dir: String,
    open_data_dir: String,
    retry: String,
    quit: String,
}

impl StartupErrorText {
    /// Resolves the labels, or the static English ones when the embedded
    /// catalogue could not be built.
    fn resolve(language: Language) -> Self {
        Self::from_catalogue(Catalogue::embedded(), language)
    }

    /// Resolves the labels from `catalogue`, or the static English ones when
    /// the catalogue failed, so the error window always has readable text.
    fn from_catalogue(
        catalogue: Result<&'static Catalogue, CatalogueError>,
        language: Language,
    ) -> Self {
        let catalogue = match catalogue {
            Ok(catalogue) => catalogue,
            Err(error) => {
                eprintln!("tterm-gpui: failed to load the startup error translations: {error}");
                return Self::english();
            }
        };
        let text = Self::english();
        Self {
            title: translated(catalogue, language, keys::startup::TITLE, &text.title),
            config_dir: translated(
                catalogue,
                language,
                keys::startup::CONFIG_DIR_DESC,
                &text.config_dir,
            ),
            database: translated(
                catalogue,
                language,
                keys::startup::DATABASE_DESC,
                &text.database,
            ),
            runtime: translated(
                catalogue,
                language,
                keys::startup::RUNTIME_DESC,
                &text.runtime,
            ),
            single_instance: translated(
                catalogue,
                language,
                keys::startup::SINGLE_INSTANCE_DESC,
                &text.single_instance,
            ),
            data_dir: translated(catalogue, language, keys::startup::DATA_DIR, &text.data_dir),
            log_dir: translated(catalogue, language, keys::startup::LOG_DIR, &text.log_dir),
            open_data_dir: translated(
                catalogue,
                language,
                keys::startup::OPEN_DATA_DIR,
                &text.open_data_dir,
            ),
            retry: translated(catalogue, language, keys::startup::RETRY, &text.retry),
            quit: translated(catalogue, language, keys::startup::QUIT, &text.quit),
        }
    }

    /// The last-resort labels, copied from `src/i18n/locales/en.json`.
    fn english() -> Self {
        Self {
            title: "tTerm could not start".to_string(),
            config_dir: "The configuration folder could not be created or read.".to_string(),
            database: "The database could not be opened. It may be damaged, or another program may be using it."
                .to_string(),
            runtime: "The app's background services could not start.".to_string(),
            single_instance: "Another copy of tTerm is already running.".to_string(),
            data_dir: "Data folder".to_string(),
            log_dir: "Log folder".to_string(),
            open_data_dir: "Open data folder".to_string(),
            retry: "Try again".to_string(),
            quit: "Quit".to_string(),
        }
    }

    /// What the user can do about the step that failed.
    fn guidance(&self, kind: StartupFailureKind) -> &str {
        match kind {
            StartupFailureKind::ConfigDir => &self.config_dir,
            StartupFailureKind::Database => &self.database,
            StartupFailureKind::Runtime => &self.runtime,
            StartupFailureKind::SingleInstance => &self.single_instance,
        }
    }
}

/// One catalogue lookup that falls back to the static English label.
fn translated(
    catalogue: &Catalogue,
    language: Language,
    key: TranslationKey,
    fallback: &str,
) -> String {
    catalogue
        .translate(language, TranslationRequest::new(key))
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a startup error label: {error}");
            fallback.to_string()
        })
}

/// The failure report: what failed, why, where its folders are and what the
/// user can do next.
struct StartupErrorView {
    failure: StartupFailure,
    text: StartupErrorText,
    theme: Theme,
    /// The platform opener, injected so a test can see what a click opens.
    open_targets: Arc<dyn OpenTargets>,
    /// How the retry button relaunches, injected so a test never starts one.
    relaunch: Arc<dyn Fn() -> Result<(), String>>,
    /// The last action's failure, shown inline under the buttons.
    action_error: Option<String>,
}

impl StartupErrorView {
    fn new(
        failure: StartupFailure,
        text: StartupErrorText,
        theme: Theme,
        open_targets: Arc<dyn OpenTargets>,
    ) -> Self {
        Self::with_relaunch(failure, text, theme, open_targets, Arc::new(relaunch))
    }

    fn with_relaunch(
        failure: StartupFailure,
        text: StartupErrorText,
        theme: Theme,
        open_targets: Arc<dyn OpenTargets>,
        relaunch: Arc<dyn Fn() -> Result<(), String>>,
    ) -> Self {
        Self {
            failure,
            text,
            theme,
            open_targets,
            relaunch,
            action_error: None,
        }
    }

    /// Opens the data folder off the UI thread.
    ///
    /// `NativeOpenTargets` waits with `tokio::task::spawn_blocking`, which
    /// needs a runtime context. This window has none of the application's
    /// services, so the call runs on its own thread with a current-thread
    /// runtime instead of panicking inside the shared executor.
    fn open_data_dir(&mut self, cx: &mut Context<Self>) {
        let Some(directory) = self.failure.data_dir.clone() else {
            return;
        };
        let targets = Arc::clone(&self.open_targets);
        let outcome = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&outcome);
        std::thread::spawn(move || {
            let result = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(targets.open_file(directory)),
                Err(error) => Err(format!("Failed to start the folder opener: {error}")),
            };
            match slot.lock() {
                Ok(mut slot) => *slot = Some(result),
                Err(poisoned) => *poisoned.into_inner() = Some(result),
            }
        });
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(OPEN_POLL_INTERVAL).await;
                let result = match outcome.lock() {
                    Ok(mut slot) => slot.take(),
                    Err(poisoned) => poisoned.into_inner().take(),
                };
                let Some(result) = result else {
                    continue;
                };
                let _ = view.update(cx, |view, cx| {
                    view.action_error = result.err();
                    cx.notify();
                });
                return;
            }
        })
        .detach();
    }

    /// Relaunches the application, or keeps the window so the user can read
    /// why the relaunch failed.
    fn retry(&mut self, cx: &mut Context<Self>) {
        match (self.relaunch)() {
            Ok(()) => cx.quit(),
            Err(error) => {
                self.action_error = Some(error);
                cx.notify();
            }
        }
    }

    /// Ends the application without reloading anything.
    fn quit(&mut self, cx: &mut Context<Self>) {
        cx.quit();
    }

    /// One folder line, pairing its label with the path.
    fn folder_line(&self, id: &'static str, label: &str, path: &Path) -> impl IntoElement {
        let colors = self.theme.colors;
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .aria_label(format!("{label}: {}", path.display()))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(label.to_string()),
            )
            .child(div().child(path.display().to_string()))
            .test_support()
    }

    /// The button row: open the data folder, retry, or quit.
    fn actions(&self, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let mut row = div().flex().items_center().gap(px(8.0));
        if self.failure.data_dir.is_some() {
            row = row.child(
                button(
                    OPEN_DATA_ID,
                    self.text.open_data_dir.clone(),
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    theme,
                )
                .debug_selector(|| OPEN_DATA_ID.to_string())
                .on_click(cx.listener(|view, _, _, cx| view.open_data_dir(cx)))
                .test_support(),
            );
        }
        row.child(
            button(
                RETRY_ID,
                self.text.retry.clone(),
                Variant::Default,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .debug_selector(|| RETRY_ID.to_string())
            .on_click(cx.listener(|view, _, _, cx| view.retry(cx)))
            .test_support(),
        )
        .child(
            button(
                QUIT_ID,
                self.text.quit.clone(),
                Variant::Ghost,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .debug_selector(|| QUIT_ID.to_string())
            .on_click(cx.listener(|view, _, _, cx| view.quit(cx)))
            .test_support(),
        )
    }
}

impl Render for StartupErrorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let colors = theme.colors;
        let guidance = self.text.guidance(self.failure.kind).to_string();
        let mut content = div()
            .id(ERROR_ID)
            .debug_selector(|| ERROR_ID.to_string())
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(24.0))
            .bg(hsla(colors.background, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .test_support()
            .child(
                div()
                    .id(TITLE_ID)
                    .debug_selector(|| TITLE_ID.to_string())
                    .aria_label(self.text.title.clone())
                    .text_size(px(20.0))
                    .font_weight(FontWeight(600.0))
                    .child(self.text.title.clone())
                    .test_support(),
            )
            .child(
                div()
                    .id(GUIDANCE_ID)
                    .debug_selector(|| GUIDANCE_ID.to_string())
                    .aria_label(guidance.clone())
                    .child(guidance)
                    .test_support(),
            )
            .child(
                div()
                    .id(MESSAGE_ID)
                    .debug_selector(|| MESSAGE_ID.to_string())
                    .aria_label(self.failure.message.clone())
                    .rounded(px(6.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .bg(hsla(colors.muted, 1.0))
                    .p(px(8.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.failure.message.clone())
                    .test_support(),
            );
        if let Some(directory) = self.failure.data_dir.as_ref() {
            content = content.child(self.folder_line(DATA_DIR_ID, &self.text.data_dir, directory));
        }
        if let Some(directory) = self.failure.log_dir.as_ref() {
            content = content.child(self.folder_line(LOG_DIR_ID, &self.text.log_dir, directory));
        }
        if let Some(error) = self.action_error.as_ref() {
            content = content.child(
                div()
                    .id(ACTION_ERROR_ID)
                    .debug_selector(|| ACTION_ERROR_ID.to_string())
                    .aria_label(error.clone())
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error.clone())
                    .test_support(),
            );
        }
        content.child(div().flex_1()).child(self.actions(cx))
    }
}

impl Prototype {
    /// Replaces the non-fatal startup warnings the workspace banner lists.
    pub(super) fn set_startup_warnings(&mut self, warnings: Vec<String>, cx: &mut Context<Self>) {
        self.ui.startup_warnings = warnings;
        cx.notify();
    }

    /// The dismissible bar that reports problems startup recovered from.
    ///
    /// It sits beside the missing-folder notice, because both describe a
    /// launch that succeeded while losing something the user asked for.
    pub(super) fn startup_warning_banner(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if self.ui.startup_warnings.is_empty() {
            return None;
        }
        let (title, summary, dismiss) = {
            let locale = self.ui.locale.read(cx);
            (
                banner_text(locale, keys::startup::WARNING_TITLE),
                banner_summary(locale, self.ui.startup_warnings.len()),
                banner_text(locale, keys::startup::WARNING_DISMISS),
            )
        };
        let theme = self.ui.theme;
        let colors = theme.colors;
        let dismiss_button = button(
            WARNING_DISMISS_ID,
            dismiss,
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| WARNING_DISMISS_ID.to_string())
        .on_click(cx.listener(|prototype, _, _, cx| {
            prototype.ui.startup_warnings.clear();
            cx.notify();
        }))
        .test_support();
        let mut bar = div()
            .id(WARNING_BANNER_ID)
            .debug_selector(|| WARNING_BANNER_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.warning, 0.45))
            .bg(hsla(colors.warning, 0.12))
            .text_color(hsla(colors.foreground, 1.0))
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .id(WARNING_TITLE_ID)
                            .aria_label(title.clone())
                            .flex_1()
                            .min_w_0()
                            .child(title)
                            .test_support(),
                    )
                    .child(dismiss_button),
            )
            .child(
                div()
                    .id(WARNING_SUMMARY_ID)
                    .aria_label(summary.clone())
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(summary)
                    .test_support(),
            );
        for (index, warning) in self.ui.startup_warnings.iter().enumerate() {
            bar = bar.child(
                div()
                    .id(("startup-warning", index))
                    .aria_label(warning.clone())
                    .child(warning.clone())
                    .test_support(),
            );
        }
        Some(bar.test_support())
    }
}

/// Translates one banner label, or shows the raw key when it is missing.
fn banner_text(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a startup warning label: {error}");
        key.as_str().to_string()
    })
}

/// The banner's count line, falling back to the English plural.
fn banner_summary(locale: &Locale, count: usize) -> String {
    locale
        .translate(TranslationRequest::new(keys::startup::WARNINGS_SUMMARY).count(count as f64))
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the startup warning count: {error}");
            if count == 1 {
                "1 startup warning".to_string()
            } else {
                format!("{count} startup warnings")
            }
        })
}

/// Loads the settings and records a fallback to the defaults as a warning.
///
/// The window still starts from the defaults, as it always has; the banner
/// only makes the loss visible and dismissible.
pub(super) fn load_startup_config_with_warnings(warnings: &mut Vec<String>) -> AppConfig {
    let loaded = tterm_core::config::load_config_file();
    match &loaded {
        Ok(config) => {
            if let Err(error) =
                tterm_core::config::app_config_normalize::normalize_loaded_config(config)
            {
                record_startup_warning(
                    warnings,
                    "Failed to normalize config, using defaults",
                    &error.to_string(),
                );
            }
        }
        Err(error) => {
            record_startup_warning(warnings, "Failed to load config, using defaults", error)
        }
    }
    super::launch::startup_config(loaded)
}

#[cfg(test)]
mod tests;
