//! Headless tests for the About dialog.
//!
//! Every case renders the real dialog in a test window over a spy opener, so a
//! click records the URL it asks for and never opens a browser. The tests also
//! pin the two decisions this port makes: no license list, and a failure that
//! stays visible inside the card.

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
use tterm_ui::tokens::palette::{DARK, LIGHT};

use super::projects::{PROJECTS, REPOSITORY_URL};
use super::*;
use crate::locale::Locale;

/// The focus stop the dialog gives the keyboard back to.
const ANCHOR_ID: &str = "about-dialog-test-anchor";

/// The opener a test controls: it records every URL and answers with the
/// failure it was built with.
#[derive(Default)]
struct SpyOpener {
    urls: Mutex<Vec<String>>,
    failure: Mutex<Option<String>>,
}

impl SpyOpener {
    fn recording() -> Self {
        Self::default()
    }

    fn failing(message: &str) -> Self {
        Self {
            urls: Mutex::new(Vec::new()),
            failure: Mutex::new(Some(message.to_string())),
        }
    }

    fn urls(&self) -> Vec<String> {
        self.urls
            .lock()
            .map(|urls| urls.clone())
            .unwrap_or_default()
    }
}

impl AboutUrlOpener for SpyOpener {
    fn open_url(&self, url: String) -> AboutUrlFuture<'_> {
        self.urls
            .lock()
            .expect("the opener's urls")
            .push(url.clone());
        let failure = self.failure.lock().expect("the opener's failure").clone();
        Box::pin(async move {
            match failure {
                Some(message) => Err(message),
                None => Ok(()),
            }
        })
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
    opener: Arc<dyn AboutUrlOpener>,
) -> (Entity<AboutDialog>, Entity<Anchor>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let dialog = cx.new(|cx| {
        AboutDialog::with_url_opener(DARK, Locale::new(Language::En), "1.2.3", opener, cx)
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
            "there is no fourteenth project"
        );

        // The port shows no license list: the footer holds the repository link
        // and nothing else, so the only buttons are the close button, the
        // thirteen cards and GitHub.
        let buttons = window.find_all_by_role(Role::Button);
        assert_eq!(
            buttons.len(),
            PROJECTS.len() + 2,
            "the close button, the cards and GitHub are the only buttons"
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
    let (dialog, _anchor, visual) = show(cx, Arc::clone(&opener) as Arc<dyn AboutUrlOpener>);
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
    let (dialog, _anchor, visual) = show(cx, Arc::clone(&opener) as Arc<dyn AboutUrlOpener>);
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
