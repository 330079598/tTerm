//! Headless tests for the About dialog.
//!
//! Every case renders the real dialog in a test window over a spy opener, so a
//! click records the URL it asks for and never opens a browser. The tests also
//! pin the two decisions this port makes: no license list, and a failure that
//! stays visible inside the card.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, Context, Entity, FocusHandle, IntoElement, Point, Render, Role, TestAppContext,
    VisualTestContext, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::i18n::translate::TranslationKey;
use tterm_platform::PlatformFuture;
use tterm_platform::open::{ApplicationChoice, OpenTargets};
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::projects::{PROJECTS, REPOSITORY_URL};
use super::*;
use crate::locale::Locale;

/// The focus stop the dialog gives the keyboard back to.
const ANCHOR_ID: &str = "about-dialog-test-anchor";

/// The opener a test controls: it records every URL and folder and answers
/// with the failure it was built with.
#[derive(Default)]
struct SpyOpener {
    urls: Mutex<Vec<String>>,
    crash_log_dirs: Mutex<Vec<Option<PathBuf>>>,
    failure: Mutex<Option<String>>,
}

impl SpyOpener {
    fn recording() -> Self {
        Self::default()
    }

    fn failing(message: &str) -> Self {
        Self {
            urls: Mutex::new(Vec::new()),
            crash_log_dirs: Mutex::new(Vec::new()),
            failure: Mutex::new(Some(message.to_string())),
        }
    }

    fn urls(&self) -> Vec<String> {
        self.urls
            .lock()
            .map(|urls| urls.clone())
            .unwrap_or_default()
    }

    fn crash_log_dirs(&self) -> Vec<Option<PathBuf>> {
        self.crash_log_dirs
            .lock()
            .map(|directories| directories.clone())
            .unwrap_or_default()
    }

    fn failure(&self) -> Option<String> {
        self.failure.lock().expect("the opener's failure").clone()
    }
}

impl AboutOpener for SpyOpener {
    fn open_url(&self, url: String) -> AboutActionFuture<'_> {
        self.urls
            .lock()
            .expect("the opener's urls")
            .push(url.clone());
        let failure = self.failure();
        Box::pin(async move {
            match failure {
                Some(message) => Err(message),
                None => Ok(()),
            }
        })
    }

    fn open_crash_reports(&self, log_dir: Option<PathBuf>) -> AboutActionFuture<'_> {
        self.crash_log_dirs
            .lock()
            .expect("the opener's log directories")
            .push(log_dir);
        let failure = self.failure();
        Box::pin(async move {
            match failure {
                Some(message) => Err(message),
                None => Ok(()),
            }
        })
    }
}

/// The platform opener a test controls: it records the folders it opens.
struct RecordingOpen {
    folders: Mutex<Vec<PathBuf>>,
}

impl RecordingOpen {
    fn recording() -> Self {
        Self {
            folders: Mutex::new(Vec::new()),
        }
    }

    fn folders(&self) -> Vec<PathBuf> {
        self.folders
            .lock()
            .map(|folders| folders.clone())
            .unwrap_or_default()
    }
}

impl OpenTargets for RecordingOpen {
    fn open_url(&self, _url: String) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn open_file(&self, path: PathBuf) -> PlatformFuture<'_, ()> {
        self.folders.lock().expect("the opened folders").push(path);
        Box::pin(async { Ok(()) })
    }

    fn reveal(&self, _path: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn open_with(&self, _program: String, _path: PathBuf) -> PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn choose_application(&self, _path: PathBuf) -> PlatformFuture<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn applications_for(&self, _file_name: String) -> PlatformFuture<'_, Vec<ApplicationChoice>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn application_icons(
        &self,
        _programs: Vec<String>,
    ) -> PlatformFuture<'_, HashMap<String, Option<Vec<u8>>>> {
        Box::pin(async { Ok(HashMap::new()) })
    }
}

/// A focusable element outside the dialog, so a test can prove the keyboard
/// comes back where it was.
struct Anchor {
    focus: FocusHandle,
}

impl Render for Anchor {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().id(ANCHOR_ID).size(px(1.0)).track_focus(&self.focus)
    }
}

/// The test window: the dialog above the anchor it can be opened from.
struct Probe {
    dialog: Entity<AboutDialog>,
    anchor: Entity<Anchor>,
}

impl Probe {
    fn new(dialog: Entity<AboutDialog>, anchor: Entity<Anchor>, cx: &mut Context<Self>) -> Self {
        cx.observe(&dialog, |_, _, cx| cx.notify()).detach();
        Self { dialog, anchor }
    }
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .child(self.anchor.clone())
            .children(self.dialog.read(cx).element())
    }
}

/// Builds the dialog over an opener and shows it in a test window.
fn show(
    cx: &mut TestAppContext,
    opener: Arc<dyn AboutOpener>,
) -> (Entity<AboutDialog>, Entity<Anchor>, &mut VisualTestContext) {
    show_with_log_dir(cx, opener, None)
}

/// Builds the dialog over an opener and the log directory its footer opens.
fn show_with_log_dir(
    cx: &mut TestAppContext,
    opener: Arc<dyn AboutOpener>,
    log_dir: Option<PathBuf>,
) -> (Entity<AboutDialog>, Entity<Anchor>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let dialog = cx.new(|cx| {
        AboutDialog::with_opener(
            DARK,
            Locale::new(Language::En),
            "1.2.3",
            opener,
            log_dir,
            cx,
        )
    });
    let anchor = cx.new(|cx| Anchor {
        focus: cx.focus_handle(),
    });
    let (_, visual) = cx.add_window_view(|_, cx| Probe::new(dialog.clone(), anchor.clone(), cx));
    (dialog, anchor, visual)
}

fn open_dialog(
    visual: &mut VisualTestContext,
    dialog: &Entity<AboutDialog>,
    return_focus: Option<FocusHandle>,
) {
    visual.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.open(return_focus.clone(), window, cx)
        });
        window.render_frame(cx);
    });
}

fn redraw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

/// The catalogue text of one key, in the English catalogue the dialog starts
/// in.
fn english(key: TranslationKey) -> String {
    Locale::new(Language::En)
        .text(key)
        .expect("the English catalogue holds every About key")
}

/// The version line in `language`.
fn version_line(language: Language, version: &str) -> String {
    let arguments = [("version", ArgumentValue::Text(version))];
    Locale::new(language)
        .translate(TranslationRequest::new(keys::about::APP_VERSION).arguments(&arguments))
        .expect("the version template takes a version")
}

fn wait_until(visual: &mut VisualTestContext, mut condition: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if visual.update(|_, cx| condition(cx)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the dialog to answer"
        );
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn the_dialog_shows_the_application_identity_and_every_acknowledgement(cx: &mut TestAppContext) {
    let opener = Arc::new(SpyOpener::recording());
    let (dialog, _anchor, visual) = show(cx, opener);
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|window, _| {
        assert!(window.find_by_label(&english(keys::APP_TITLE)).visible());
        assert!(window.find_by_label(&english(keys::APP_SUBTITLE)).visible());
        assert!(
            window
                .find_by_label(&version_line(Language::En, "1.2.3"))
                .visible()
        );
        assert!(window.find_by_label("GitHub").visible());
        assert!(window.find(DIALOG_ID).visible());
        for project in &PROJECTS {
            // The list scrolls, so a card below the fold is registered but not
            // visible until the user scrolls to it.
            assert!(
                window.try_find_by_label(project.name).is_some(),
                "{} should have a card",
                project.name
            );
        }
        let cards = (0..PROJECTS.len())
            .filter(|index| {
                window
                    .try_find(format!("{ACKNOWLEDGEMENT_PREFIX}{index}"))
                    .is_some()
            })
            .count();
        assert_eq!(cards, PROJECTS.len(), "every project has its own card");
        assert!(
            window
                .try_find(format!("{ACKNOWLEDGEMENT_PREFIX}{}", PROJECTS.len()))
                .is_none(),
            "there is no card past the last project"
        );

        // The port shows no license list: the footer holds the repository
        // link and the crash report folder, so the only buttons are the close
        // button, one card per project, GitHub and the crash reports.
        let buttons = window.find_all_by_role(Role::Button);
        assert_eq!(
            buttons.len(),
            PROJECTS.len() + 3,
            "the close button, the cards, GitHub and the crash reports are the only buttons"
        );
        let labels: Vec<String> = buttons
            .iter()
            .filter_map(|button| button.label().map(str::to_string))
            .collect();
        assert!(
            !labels.iter().any(|label| {
                let lowercase = label.to_lowercase();
                lowercase.contains("licen") || lowercase.contains("许可")
            }),
            "no button may offer a license list: {labels:?}"
        );
    });
}

#[gpui_kit::test]
fn clicking_a_project_and_the_repository_link_asks_the_opener_for_their_urls(
    cx: &mut TestAppContext,
) {
    let opener = Arc::new(SpyOpener::recording());
    let (dialog, _anchor, visual) = show(cx, Arc::clone(&opener) as Arc<dyn AboutOpener>);
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|window, cx| window.click(format!("{ACKNOWLEDGEMENT_PREFIX}0"), cx));
    visual.run_until_parked();
    visual.update(|window, cx| window.click(GITHUB_ID, cx));
    visual.run_until_parked();

    assert_eq!(
        opener.urls(),
        vec![PROJECTS[0].url.to_string(), REPOSITORY_URL.to_string()],
        "each click opens the URL its card names"
    );
    visual.update(|_, cx| assert!(dialog.read(cx).error().is_none()));
}

#[gpui_kit::test]
fn a_failed_open_shows_an_inline_error_and_keeps_the_dialog_open(cx: &mut TestAppContext) {
    let message = "the system handler refused to open the link";
    let opener = Arc::new(SpyOpener::failing(message));
    let (dialog, _anchor, visual) = show(cx, Arc::clone(&opener) as Arc<dyn AboutOpener>);
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|window, cx| window.click(GITHUB_ID, cx));
    wait_until(visual, |cx| dialog.read(cx).error().is_some());
    redraw(visual);

    visual.update(|window, cx| {
        assert_eq!(dialog.read(cx).error(), Some(message));
        assert!(window.find(ERROR_ID).visible(), "the failure is visible");
        assert!(window.find_by_label(message).visible());
        assert!(window.find(DIALOG_ID).visible(), "the dialog stays open");
        assert!(dialog.read(cx).is_open());
    });
}

#[gpui_kit::test]
fn the_crash_report_button_asks_the_opener_for_the_log_directory(cx: &mut TestAppContext) {
    let opener = Arc::new(SpyOpener::recording());
    let log_dir = std::env::temp_dir().join("tterm-gpui-about-test-logs");
    let (dialog, _anchor, visual) = show_with_log_dir(
        cx,
        Arc::clone(&opener) as Arc<dyn AboutOpener>,
        Some(log_dir.clone()),
    );
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|window, _| {
        assert!(
            window
                .find_by_label(&english(keys::about::CRASH_REPORTS))
                .visible(),
            "the footer names the crash report folder"
        );
    });
    visual.update(|window, cx| window.click(CRASH_REPORTS_ID, cx));
    wait_until(visual, |_| !opener.crash_log_dirs().is_empty());

    assert_eq!(
        opener.crash_log_dirs(),
        vec![Some(log_dir)],
        "a click hands the opener the services' log directory"
    );
    visual.update(|window, cx| {
        assert!(dialog.read(cx).error().is_none());
        assert!(window.find(DIALOG_ID).visible(), "the dialog stays open");
    });
}

#[gpui_kit::test]
fn a_failed_crash_report_open_shows_an_inline_error_and_keeps_the_dialog_open(
    cx: &mut TestAppContext,
) {
    let message = "the system file manager refused to open the crash folder";
    let opener = Arc::new(SpyOpener::failing(message));
    let log_dir = std::env::temp_dir().join("tterm-gpui-about-test-logs");
    let (dialog, _anchor, visual) = show_with_log_dir(cx, opener, Some(log_dir));
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|window, cx| window.click(CRASH_REPORTS_ID, cx));
    wait_until(visual, |cx| dialog.read(cx).error().is_some());
    redraw(visual);

    visual.update(|window, cx| {
        assert_eq!(dialog.read(cx).error(), Some(message));
        assert!(window.find(ERROR_ID).visible(), "the failure is visible");
        assert!(window.find_by_label(message).visible());
        assert!(window.find(DIALOG_ID).visible(), "the dialog stays open");
        assert!(dialog.read(cx).is_open());
    });
}

#[gpui_kit::test]
fn the_crash_report_button_creates_and_opens_the_real_crashes_folder(cx: &mut TestAppContext) {
    // The platform opener hands the work to a real blocking thread, whose
    // completion wake is not schedulable by the deterministic test clock.
    cx.executor().allow_parking();
    let log_dir = tempfile::tempdir().expect("a temporary log directory");
    let expected = log_dir.path().join("crashes");
    assert!(!expected.exists(), "no crash wrote a report yet");

    let open = Arc::new(RecordingOpen::recording());
    let opener = Arc::new(PlatformOpener::new(
        Arc::clone(&open) as Arc<dyn OpenTargets>
    ));
    let (dialog, _anchor, visual) =
        show_with_log_dir(cx, opener, Some(log_dir.path().to_path_buf()));
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|window, cx| window.click(CRASH_REPORTS_ID, cx));
    wait_until(visual, |_| !open.folders().is_empty());

    assert_eq!(
        open.folders(),
        vec![expected.clone()],
        "the folder the crash reports live in is the one opened"
    );
    assert!(
        expected.is_dir(),
        "the first click creates the folder before the first crash"
    );
    assert_eq!(
        std::fs::read_dir(&expected).expect("list").count(),
        0,
        "the folder opens empty"
    );
    visual.update(|_, cx| assert!(dialog.read(cx).error().is_none()));
}

#[gpui_kit::test]
fn a_crash_folder_that_cannot_be_made_opens_nothing_and_reports_why(cx: &mut TestAppContext) {
    // The real blocking thread reports back from outside the test scheduler.
    cx.executor().allow_parking();
    let root = tempfile::tempdir().expect("a temporary root");
    let blocked = root.path().join("logs");
    std::fs::write(&blocked, "not a directory").expect("a file where the log folder goes");
    let open = Arc::new(RecordingOpen::recording());
    let opener = Arc::new(PlatformOpener::new(
        Arc::clone(&open) as Arc<dyn OpenTargets>
    ));
    let (dialog, _anchor, visual) = show_with_log_dir(cx, opener, Some(blocked));
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|window, cx| window.click(CRASH_REPORTS_ID, cx));
    wait_until(visual, |cx| dialog.read(cx).error().is_some());
    redraw(visual);

    visual.update(|window, cx| {
        let error = dialog.read(cx).error().expect("the creation failure");
        assert!(error.contains("Failed to create crash log dir"), "{error}");
        assert!(open.folders().is_empty(), "nothing is opened");
        assert!(window.find(ERROR_ID).visible(), "the failure is visible");
        assert!(dialog.read(cx).is_open());
    });
}

#[gpui_kit::test]
fn a_preview_without_services_reports_why_the_crash_folder_cannot_open(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dialog = cx.new(|cx| AboutDialog::new(DARK, Locale::new(Language::En), "0.0.0", None, cx));
    let anchor = cx.new(|cx| Anchor {
        focus: cx.focus_handle(),
    });
    let (_, visual) = cx.add_window_view(|_, cx| Probe::new(dialog.clone(), anchor, cx));
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|window, cx| window.click(CRASH_REPORTS_ID, cx));
    wait_until(visual, |cx| dialog.read(cx).error().is_some());
    redraw(visual);

    visual.update(|window, cx| {
        let error = dialog.read(cx).error().expect("the preview's reason");
        assert!(error.contains("unavailable in this preview"), "{error}");
        assert!(window.find(ERROR_ID).visible(), "the failure stays inside");
        assert!(dialog.read(cx).is_open());
    });
}

#[gpui_kit::test]
fn escape_and_the_close_button_give_the_keyboard_back(cx: &mut TestAppContext) {
    let opener = Arc::new(SpyOpener::recording());
    let (dialog, anchor, visual) = show(cx, opener);
    redraw(visual);
    let return_focus = visual.update(|_, cx| anchor.read(cx).focus.clone());
    let dialog_focus = visual.update(|_, cx| dialog.read(cx).focus_handle());
    open_dialog(visual, &dialog, Some(return_focus.clone()));
    visual.update(|window, _| {
        assert!(
            dialog_focus.is_focused(window),
            "the dialog takes the keyboard when it opens"
        );
    });

    visual.simulate_keystrokes("escape");
    redraw(visual);
    visual.update(|window, cx| {
        assert!(!dialog.read(cx).is_open(), "Escape closes the dialog");
        assert!(
            return_focus.is_focused(window),
            "Escape gives the keyboard back"
        );
    });

    open_dialog(visual, &dialog, Some(return_focus.clone()));
    redraw(visual);
    visual.update(|window, cx| window.click(CLOSE_ID, cx));
    visual.update(|window, cx| {
        assert!(!dialog.read(cx).is_open(), "Close closes the dialog");
        assert!(
            return_focus.is_focused(window),
            "Close gives the keyboard back"
        );
    });
}

#[gpui_kit::test]
fn the_backdrop_closes_the_dialog_and_every_other_key_is_swallowed(cx: &mut TestAppContext) {
    let opener = Arc::new(SpyOpener::recording());
    let (dialog, _anchor, visual) = show(cx, opener);
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.simulate_keystrokes("a");
    redraw(visual);
    visual.update(|_, cx| {
        assert!(
            dialog.read(cx).is_open(),
            "a shortcut must not reach the view underneath"
        )
    });

    visual.update(|window, cx| window.click_at(OVERLAY_ID, Point::new(px(2.0), px(2.0)), cx));
    visual.update(|_, cx| {
        assert!(
            !dialog.read(cx).is_open(),
            "clicking the backdrop closes the dialog"
        )
    });
}

#[gpui_kit::test]
fn a_language_and_a_palette_change_repaint_the_dialog(cx: &mut TestAppContext) {
    let opener = Arc::new(SpyOpener::recording());
    let (dialog, _anchor, visual) = show(cx, opener);
    open_dialog(visual, &dialog, None);
    redraw(visual);

    visual.update(|_, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.set_locale(Locale::new(Language::Zh), cx)
        });
    });
    redraw(visual);
    let chinese = Locale::new(Language::Zh);
    let chinese_subtitle = chinese
        .text(keys::APP_SUBTITLE)
        .expect("the Chinese subtitle");
    let chinese_title = chinese.text(keys::APP_TITLE).expect("the Chinese title");
    visual.update(|window, cx| {
        assert!(window.find_by_label(&chinese_subtitle).visible());
        assert!(
            window
                .find_by_label(&version_line(Language::Zh, "1.2.3"))
                .visible()
        );
        assert!(window.find_by_label(PROJECTS[1].name).visible());
        assert!(dialog.read(cx).is_open());
    });

    visual.update(|_, cx| {
        dialog.update(cx, |dialog, cx| dialog.set_theme(LIGHT, cx));
    });
    redraw(visual);
    visual.update(|window, cx| {
        assert!(window.find(DIALOG_ID).visible());
        assert!(window.find_by_label(&chinese_title).visible());
        assert!(dialog.read(cx).is_open());
    });
}

#[gpui_kit::test]
fn the_dialog_starts_closed_and_the_offline_opener_reports_why(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let dialog = cx.new(|cx| AboutDialog::new(DARK, Locale::new(Language::En), "0.0.0", None, cx));
    let anchor = cx.new(|cx| Anchor {
        focus: cx.focus_handle(),
    });
    let (_, visual) = cx.add_window_view(|_, cx| Probe::new(dialog.clone(), anchor, cx));
    redraw(visual);
    visual.update(|window, cx| {
        assert!(!dialog.read(cx).is_open());
        assert!(
            window.try_find(DIALOG_ID).is_none(),
            "a closed dialog paints nothing"
        );
    });

    open_dialog(visual, &dialog, None);
    redraw(visual);
    visual.update(|window, cx| window.click(GITHUB_ID, cx));
    wait_until(visual, |cx| dialog.read(cx).error().is_some());
    redraw(visual);
    visual.update(|window, _| {
        assert!(
            window
                .try_find(ERROR_ID)
                .is_some_and(|error| error.visible()),
            "a preview without platform services still says why the link failed"
        );
    });
}

/// The names and links the acknowledgements must show, in the dialog's order.
const EXPECTED_PROJECTS: [(&str, &str); 10] = [
    (
        "GPUI",
        "https://github.com/zed-industries/zed/tree/main/crates/gpui",
    ),
    ("gpui-kit", "https://github.com/longbridge/gpui-kit"),
    ("Alacritty", "https://github.com/alacritty/alacritty"),
    ("russh", "https://github.com/Eugeny/russh"),
    (
        "portable-pty",
        "https://github.com/wezterm/wezterm/tree/main/pty",
    ),
    ("Tokio", "https://tokio.rs"),
    ("rustls · ring", "https://github.com/rustls/rustls"),
    ("SQLite", "https://sqlite.org"),
    ("Lucide", "https://lucide.dev"),
    (
        "iTerm2-Color-Schemes",
        "https://github.com/mbadolato/iTerm2-Color-Schemes",
    ),
];

#[test]
fn the_acknowledgements_name_the_gpui_clients_projects_and_their_links() {
    let actual: Vec<(&str, &str)> = PROJECTS
        .iter()
        .map(|project| (project.name, project.url))
        .collect();
    assert_eq!(
        actual, EXPECTED_PROJECTS,
        "the cards name the GPUI client's projects, in order, with their links"
    );
    assert_eq!(PROJECTS.len(), EXPECTED_PROJECTS.len(), "the project count");
    assert_eq!(
        REPOSITORY_URL, "https://github.com/330079598/tTerm",
        "the footer keeps the application's own repository"
    );
}

#[test]
fn the_acknowledgements_no_longer_name_the_tauri_and_react_frontend() {
    for retired in [
        "Tauri",
        "xterm.js",
        "React",
        "CodeMirror",
        "Tailwind CSS",
        "Material Icon Theme",
    ] {
        assert!(
            !PROJECTS.iter().any(|project| project.name == retired),
            "{retired} belongs to the old Tauri frontend, not the GPUI client"
        );
    }
}
