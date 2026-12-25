//! Headless tests for the Updates page.
//!
//! Each test drives the real cards over a [`ConfigState`] whose writer records
//! the edit instead of touching the user's config, so the page's saves and the
//! updater states it renders are checked without a window or a network.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::App;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, IntoElement, Render, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::config::updates_file::UpdateSettingsEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::updater::state::{UpdateChannel, UpdateErrorCode, UpdateState, UpdateStatus};
use tterm_ui::tokens::palette::DARK;

use super::release_notes::{
    Block, Inline, is_safe_markdown_href, normalize_release_notes, parse_blocks, parse_inline,
};
use super::*;
use crate::config_state::ConfigState;
use crate::config_state::updates::UpdateSettingsWriter;
use crate::locale::Locale;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

/// A configuration that starts in English whatever locale the host reports.
fn test_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        update_channel: "stable".to_string(),
        auto_download_updates: true,
        update_check_frequency: "daily".to_string(),
        ..AppConfig::default()
    }
}

/// One updater state with the version and notes the cards expect.
fn update_state(status: UpdateStatus) -> UpdateState {
    UpdateState {
        status,
        channel: UpdateChannel::BetaDev,
        current_version: "1.2.3".to_string(),
        latest_version: Some("1.3.0".to_string()),
        notes: Some("## What's new\n\n- Faster\n- Safer".to_string()),
        error: None,
        error_code: None,
        downloaded_bytes: 0,
        total_bytes: None,
        can_retry: false,
    }
}

struct Probe {
    setting: Entity<UpdatesSetting>,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.setting.update(cx, |setting, cx| setting.section(cx))
    }
}

struct Harness<'a> {
    _runtime: tokio::runtime::Runtime,
    visual: &'a mut VisualTestContext,
    config: Entity<ConfigState>,
    setting: Entity<UpdatesSetting>,
    writes: Arc<Mutex<Vec<UpdateSettingsEdit>>>,
    events: Arc<Mutex<Vec<UpdatesSettingEvent>>>,
}

fn harness<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> Harness<'a> {
    harness_with_writer(cx, config, None)
}

/// A harness whose writer refuses every edit, so the page has to show its
/// message.
fn failing_harness<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> Harness<'a> {
    let writer: UpdateSettingsWriter = Arc::new(|_| Err("disk is full".to_string()));
    harness_with_writer(cx, config, Some(writer))
}

fn harness_with_writer<'a>(
    cx: &'a mut TestAppContext,
    config: AppConfig,
    writer: Option<UpdateSettingsWriter>,
) -> Harness<'a> {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let initial = config.clone();
    let writer = writer.unwrap_or_else(move || {
        Arc::new(move |edit: &UpdateSettingsEdit| {
            recorded.lock().expect("update writes").push(edit.clone());
            let mut saved = initial.clone();
            edit.apply_to_config(&mut saved)?;
            Ok(saved)
        })
    });
    let config =
        cx.new(|_| ConfigState::with_update_settings_writer(config, runtime.handle(), writer));
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| UpdatesSetting::new(config.clone(), locale, DARK, cx));
    let events = Arc::new(Mutex::new(Vec::new()));
    let recorded_events = Arc::clone(&events);
    cx.update(|cx| {
        cx.subscribe(&setting, move |_, event: &UpdatesSettingEvent, _| {
            recorded_events
                .lock()
                .expect("update events")
                .push(event.clone());
        })
        .detach();
    });
    let (_, visual) = cx.add_window_view(|_, _| Probe {
        setting: setting.clone(),
    });
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(1800.0)));
    Harness {
        _runtime: runtime,
        visual,
        config,
        setting,
        writes,
        events,
    }
}

fn open(harness: &mut Harness<'_>) {
    let setting = harness.setting.clone();
    harness
        .visual
        .update(|_, cx| setting.update(cx, |setting, cx| setting.open_page(cx)));
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn render(harness: &mut Harness<'_>) {
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn set_state(harness: &mut Harness<'_>, state: UpdateState) {
    let setting = harness.setting.clone();
    harness
        .visual
        .update(|_, cx| setting.update(cx, |setting, cx| setting.set_update_state(state, cx)));
    render(harness);
}

fn click(visual: &mut VisualTestContext, id: &str) {
    // The debug-selector lookup requires a `'static` id; leaking one test
    // string per click keeps the helper usable with generated row ids.
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.update(|window, cx| window.click(id, cx));
}

/// Sends a parsed key or chord to the focused control.
fn press(visual: &mut VisualTestContext, chord: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes(chord);
    visual.update(|window, cx| window.render_frame(cx));
}

/// Whether an element with `id` was laid out.
fn laid_out(visual: &mut VisualTestContext, id: &str) -> bool {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.debug_bounds(id).is_some()
}

/// Waits for a condition that a save publishes.
fn wait_for(harness: &mut Harness<'_>, what: &str, mut done: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if harness.visual.update(|_, cx| done(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits for the configuration snapshot to hold a value once nothing is pending.
fn wait_config(harness: &mut Harness<'_>, what: &str, mut done: impl FnMut(&AppConfig) -> bool) {
    let config = harness.config.clone();
    wait_for(harness, what, move |cx| {
        let state = config.read(cx);
        !state.is_save_pending() && done(state.config())
    });
}

fn page_text(harness: &mut Harness<'_>, key: TranslationKey) -> String {
    let setting = harness.setting.clone();
    harness
        .visual
        .update(|_, cx| setting.read(cx).text(cx, key))
}

fn status_text(harness: &mut Harness<'_>) -> String {
    let setting = harness.setting.clone();
    harness
        .visual
        .update(|_, cx| setting.read(cx).status_text(cx))
}

#[test]
fn bytes_and_progress_match_the_reference_page() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1024), "1.0 KB");
    assert_eq!(format_bytes(1536), "1.5 KB");
    assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MB");
    assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.0 GB");

    assert_eq!(progress_percent(1, Some(4)), 25);
    assert_eq!(progress_percent(3, Some(4)), 75);
    assert_eq!(progress_percent(9, Some(4)), 100);
    assert_eq!(progress_percent(10, None), 0);
    assert_eq!(progress_percent(10, Some(0)), 0);

    assert_eq!(progress_text(768, Some(1536)), "768 B / 1.5 KB (50%)");
    assert_eq!(progress_text(1536, None), "1.5 KB");
}

#[test]
fn timestamps_use_the_local_date_and_time() {
    let milliseconds = 1_700_000_000_000;
    let expected = chrono::DateTime::from_timestamp_millis(milliseconds)
        .expect("a valid timestamp")
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string();

    assert_eq!(format_timestamp(milliseconds), expected);
    assert!(!format_timestamp(milliseconds).is_empty());
    assert_eq!(format_timestamp(i64::MAX), "");
}

#[test]
fn release_notes_parse_every_block_kind() {
    let notes = "# Title\n\nIntro paragraph\nacross two lines.\n\n- one\n- two\n\n\
        1. first\n2. second\n\n> quoted\n> more\n\n```\ncode here\n```";
    let blocks = parse_blocks(notes);

    assert_eq!(
        blocks[0],
        Block::Heading {
            level: 1,
            text: "Title".to_string()
        }
    );
    assert_eq!(
        blocks[1],
        Block::Paragraph("Intro paragraph across two lines.".to_string())
    );
    assert_eq!(
        blocks[2],
        Block::Bullet(vec!["one".to_string(), "two".to_string()])
    );
    assert_eq!(
        blocks[3],
        Block::Numbered(vec!["first".to_string(), "second".to_string()])
    );
    assert_eq!(blocks[4], Block::Quote("quoted more".to_string()));
    assert_eq!(blocks[5], Block::Code("code here".to_string()));
}

#[test]
fn release_notes_stop_generic_headings_at_level_three() {
    let blocks = parse_blocks("### Three\n#### ignored\n");

    assert_eq!(
        blocks[0],
        Block::Heading {
            level: 3,
            text: "Three".to_string()
        }
    );
    assert_eq!(blocks[1], Block::Paragraph("#### ignored".to_string()));
}

#[test]
fn only_web_and_mailto_links_are_safe() {
    for safe in [
        "https://example.com",
        "HTTP://example.com",
        "  https://example.com  ",
        "mailto:hello@example.com",
    ] {
        assert!(is_safe_markdown_href(safe), "{safe} should be safe");
    }
    for unsafe_href in [
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,hello",
        "ftp://example.com",
        "",
    ] {
        assert!(
            !is_safe_markdown_href(unsafe_href),
            "{unsafe_href} must not be clickable"
        );
    }
}

#[test]
fn release_notes_render_safe_links_and_keep_unsafe_ones_as_text() {
    let spans = parse_inline("A [docs](https://example.com) and `code`.");

    assert_eq!(
        spans,
        vec![
            Inline::Text("A ".to_string()),
            Inline::Link {
                label: "docs".to_string(),
                href: "https://example.com".to_string(),
            },
            Inline::Text(" and ".to_string()),
            Inline::Code("code".to_string()),
            Inline::Text(".".to_string()),
        ]
    );

    let unsafe_spans = parse_inline("click [me](javascript:alert(1))");
    assert!(
        !unsafe_spans
            .iter()
            .any(|span| matches!(span, Inline::Link { .. })),
        "an unsafe destination must never become a link: {unsafe_spans:?}"
    );
    assert!(unsafe_spans.contains(&Inline::Text("me".to_string())));
}

#[test]
fn the_technologist_shortcode_becomes_the_emoji() {
    assert_eq!(
        normalize_release_notes("built by a :technologist: today"),
        "built by a \u{1F9D1}\u{200D}\u{1F4BB} today"
    );
    assert_eq!(
        normalize_release_notes("an unknown :shortcode: stays"),
        "an unknown :shortcode: stays"
    );
}

#[gpui_kit::test]
fn the_page_renders_its_four_cards(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);

    for id in [
        CHANNEL_CARD_ID,
        AUTO_DOWNLOAD_CARD_ID,
        FREQUENCY_CARD_ID,
        MANUAL_CARD_ID,
    ] {
        assert!(laid_out(harness.visual, id), "{id} should render");
    }
    for id in [
        CHANNEL_BADGE_ID,
        CHANNEL_STABLE_ID,
        CHANNEL_BETA_ID,
        AUTO_DOWNLOAD_SWITCH_ID,
        FREQUENCY_SELECT_ID,
        CURRENT_VERSION_ID,
    ] {
        assert!(laid_out(harness.visual, id), "{id} should render");
    }
    let setting = harness.setting.clone();
    assert!(
        harness
            .visual
            .update(|_, cx| setting.read(cx).frequency_select().is_some()),
        "the frequency dropdown is created on the first render"
    );
    assert!(harness.events.lock().expect("update events").is_empty());

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_last_check_line_only_shows_once_a_check_finished(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);
    assert!(!laid_out(harness.visual, LAST_CHECKED_ID));

    let setting = harness.setting.clone();
    harness.visual.update(|_, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_last_update_check_at(Some(1_700_000_000_000), cx)
        });
    });
    render(&mut harness);

    assert!(laid_out(harness.visual, LAST_CHECKED_ID));
    let expected_time = format_timestamp(1_700_000_000_000);
    let line = {
        let setting = harness.setting.clone();
        harness.visual.update(|_, cx| {
            setting
                .read(cx)
                .time_text(cx, keys::updates::LAST_CHECKED, &expected_time)
        })
    };
    assert!(
        line.contains(&expected_time),
        "the last check line names {expected_time}: {line}"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn every_status_shows_its_description_and_actions(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);

    let idle = update_state(UpdateStatus::Idle);
    set_state(&mut harness, idle);
    assert_eq!(
        status_text(&mut harness),
        page_text(&mut harness, keys::updates::MANUAL_CHECK_DESC)
    );
    assert!(laid_out(harness.visual, CHECK_NOW_ID));
    assert!(!laid_out(harness.visual, DOWNLOAD_INSTALL_ID));
    assert!(!laid_out(harness.visual, INSTALL_ID));
    assert!(!laid_out(harness.visual, RESTART_ID));
    assert!(!laid_out(harness.visual, RETRY_ID));
    assert!(!laid_out(harness.visual, LATEST_ID));
    assert!(!laid_out(harness.visual, PROGRESS_ID));
    assert!(!laid_out(harness.visual, RELEASE_NOTES_ID));

    let checking = update_state(UpdateStatus::Checking);
    set_state(&mut harness, checking);
    assert!(laid_out(harness.visual, CHECK_NOW_ID));
    assert_eq!(
        status_text(&mut harness),
        page_text(&mut harness, keys::updates::MANUAL_CHECK_DESC)
    );

    let available = update_state(UpdateStatus::Available);
    set_state(&mut harness, available);
    assert_eq!(
        status_text(&mut harness),
        version_text(&mut harness, keys::updates::AVAILABLE_DESC)
    );
    assert!(laid_out(harness.visual, DOWNLOAD_INSTALL_ID));
    assert!(laid_out(harness.visual, RELEASE_NOTES_ID));

    let mut downloading = update_state(UpdateStatus::Downloading);
    downloading.downloaded_bytes = 1536;
    downloading.total_bytes = Some(3072);
    set_state(&mut harness, downloading);
    assert!(laid_out(harness.visual, PROGRESS_ID));
    assert!(laid_out(harness.visual, PROGRESS_TEXT_ID));
    assert!(laid_out(harness.visual, RELEASE_NOTES_ID));
    assert!(!laid_out(harness.visual, DOWNLOAD_INSTALL_ID));

    let downloaded = update_state(UpdateStatus::Downloaded);
    set_state(&mut harness, downloaded);
    assert_eq!(
        status_text(&mut harness),
        version_text(&mut harness, keys::updates::DOWNLOADED_DESC)
    );
    assert!(laid_out(harness.visual, INSTALL_ID));
    assert!(laid_out(harness.visual, RELEASE_NOTES_ID));

    let installing = update_state(UpdateStatus::Installing);
    set_state(&mut harness, installing);
    assert_eq!(
        status_text(&mut harness),
        version_text(&mut harness, keys::updates::INSTALLING_DESC)
    );
    assert!(laid_out(harness.visual, INSTALLING_ID));
    assert!(laid_out(harness.visual, RELEASE_NOTES_ID));

    let ready = update_state(UpdateStatus::Ready);
    set_state(&mut harness, ready);
    assert_eq!(
        status_text(&mut harness),
        version_text(&mut harness, keys::updates::READY_DESC)
    );
    assert!(laid_out(harness.visual, RESTART_ID));
    assert!(laid_out(harness.visual, RELEASE_NOTES_ID));

    let latest = update_state(UpdateStatus::NotAvailable);
    set_state(&mut harness, latest);
    assert_eq!(
        status_text(&mut harness),
        page_text(&mut harness, keys::updates::NO_UPDATE)
    );
    assert!(laid_out(harness.visual, LATEST_ID));

    // The hint follows the saved channel, which is still the stable one.
    assert!(!laid_out(harness.visual, BETA_HINT_ID));

    let mut failed = update_state(UpdateStatus::Error);
    failed.error = Some("the server refused the release".to_string());
    set_state(&mut harness, failed);
    assert_eq!(status_text(&mut harness), "the server refused the release");
    assert!(!laid_out(harness.visual, RETRY_ID));

    let mut retryable = update_state(UpdateStatus::Error);
    retryable.error = Some("the server refused the release".to_string());
    retryable.can_retry = true;
    set_state(&mut harness, retryable);
    assert!(laid_out(harness.visual, RETRY_ID));

    let mut unavailable = update_state(UpdateStatus::Error);
    unavailable.error = Some("gone".to_string());
    unavailable.error_code = Some(UpdateErrorCode::DownloadedUpdateUnavailable);
    set_state(&mut harness, unavailable);
    assert_eq!(
        status_text(&mut harness),
        page_text(&mut harness, keys::updates::DOWNLOADED_UNAVAILABLE)
    );

    harness.visual.update(|window, _| window.remove_window());
}

/// The page's translation of a version-carrying description.
fn version_text(harness: &mut Harness<'_>, key: TranslationKey) -> String {
    let setting = harness.setting.clone();
    harness
        .visual
        .update(|_, cx| setting.read(cx).version_text(cx, key, Some("1.3.0")))
}

#[gpui_kit::test]
fn a_status_without_notes_renders_no_release_notes_box(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);

    let mut available = update_state(UpdateStatus::Available);
    available.notes = Some("   \n\t ".to_string());
    set_state(&mut harness, available);

    assert!(!laid_out(harness.visual, RELEASE_NOTES_ID));

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_release_note_link_asks_for_its_safe_url(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);

    let mut available = update_state(UpdateStatus::Available);
    available.notes = Some("See [the changelog](https://example.com/changes) for details.".into());
    set_state(&mut harness, available);

    let link_id = format!("{RELEASE_NOTES_BODY_ID}-block-0-link-1");
    click(harness.visual, &link_id);

    let events = harness.events.lock().expect("update events").clone();
    assert!(
        events.contains(&UpdatesSettingEvent::OpenUrl(
            "https://example.com/changes".to_string()
        )),
        "the safe link asks the window to open its URL: {events:?}"
    );

    let mut unsafe_notes = update_state(UpdateStatus::Available);
    unsafe_notes.notes = Some("[bad](javascript:alert(1))".into());
    set_state(&mut harness, unsafe_notes);
    assert!(
        !laid_out(
            harness.visual,
            &format!("{RELEASE_NOTES_BODY_ID}-block-0-link-0")
        ),
        "an unsafe destination must not become a link"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn choosing_the_beta_channel_saves_it_and_reports_the_change(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);

    click(harness.visual, CHANNEL_BETA_ID);
    wait_config(&mut harness, "the saved update channel", |config| {
        config.update_channel == "beta-dev"
    });

    let events = harness.events.lock().expect("update events").clone();
    assert!(
        events.contains(&UpdatesSettingEvent::ChannelChanged("beta-dev".to_string())),
        "the page reports the accepted channel: {events:?}"
    );
    assert_eq!(
        harness.writes.lock().expect("update writes")[0].update_channel,
        Some("beta-dev".to_string())
    );
    assert!(laid_out(harness.visual, BETA_HINT_ID));

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_auto_download_switch_saves_through_the_live_page(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);

    click(harness.visual, AUTO_DOWNLOAD_SWITCH_ID);
    wait_config(&mut harness, "the saved auto-download switch", |config| {
        !config.auto_download_updates
    });

    assert_eq!(
        harness.writes.lock().expect("update writes")[0].auto_download_updates,
        Some(false)
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn choosing_an_interval_from_the_menu_saves_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);
    let setting = harness.setting.clone();
    let select = harness.visual.update(|_, cx| {
        setting
            .read(cx)
            .frequency_select()
            .expect("the frequency dropdown exists")
            .clone()
    });

    // The menu starts on the stored Daily interval, so the keyboard walks to
    // Weekly before confirming.
    harness.visual.update(|window, cx| {
        select.read(cx).focus_handle().clone().focus(window, cx);
    });
    render(&mut harness);
    press(harness.visual, "down");
    press(harness.visual, "down");
    press(harness.visual, "down");
    press(harness.visual, "enter");

    wait_config(&mut harness, "the saved check frequency", |config| {
        config.update_check_frequency == "weekly"
    });
    assert_eq!(
        harness.writes.lock().expect("update writes")[0].update_check_frequency,
        Some("weekly".to_string())
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_busy_updater_disables_the_settings(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);

    set_state(&mut harness, update_state(UpdateStatus::Checking));
    click(harness.visual, CHANNEL_BETA_ID);
    click(harness.visual, AUTO_DOWNLOAD_SWITCH_ID);
    std::thread::sleep(Duration::from_millis(100));
    harness.visual.run_until_parked();

    assert!(
        harness.writes.lock().expect("update writes").is_empty(),
        "a busy updater must not save a channel or switch change"
    );

    set_state(&mut harness, update_state(UpdateStatus::Idle));
    click(harness.visual, CHANNEL_BETA_ID);
    wait_config(&mut harness, "the saved update channel", |config| {
        config.update_channel == "beta-dev"
    });
    assert_eq!(harness.writes.lock().expect("update writes").len(), 1);

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_failed_write_shows_the_message_and_keeps_the_channel(cx: &mut TestAppContext) {
    let mut harness = failing_harness(cx, test_config());
    open(&mut harness);

    click(harness.visual, CHANNEL_BETA_ID);
    let setting = harness.setting.clone();
    wait_for(&mut harness, "the writer's message", move |cx| {
        setting.read(cx).error().is_some()
    });

    let reported = {
        let setting = harness.setting.clone();
        harness
            .visual
            .update(|_, cx| setting.read(cx).error().map(str::to_string))
    };
    assert_eq!(reported, Some("disk is full".to_string()));
    assert!(
        !harness
            .visual
            .update(|_, cx| harness.setting.read(cx).is_saving())
    );
    let channel = {
        let config = harness.config.clone();
        harness
            .visual
            .update(|_, cx| config.read(cx).config().update_channel.clone())
    };
    assert_eq!(channel, "stable");
    assert!(laid_out(harness.visual, ERROR_ID));
    assert!(
        !harness
            .events
            .lock()
            .expect("update events")
            .iter()
            .any(|event| matches!(event, UpdatesSettingEvent::ChannelChanged(_))),
        "a failed write must not report a channel change"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_results_focus_the_named_controls(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);
    let setting = harness.setting.clone();

    for key in [
        keys::updates::CHANNEL,
        keys::updates::AUTO_DOWNLOAD,
        keys::updates::CHECK_FREQUENCY,
        keys::updates::MANUAL_CHECK,
    ] {
        let title = harness
            .visual
            .update(|_, cx| setting.read(cx).text(cx, key));
        let focused = harness.visual.update(|window, cx| {
            setting.update(cx, |setting, cx| {
                setting.focus_search_result(&title, window, cx)
            })
        });
        assert!(focused, "{title} should land on a control");
    }

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_page_opens_and_closes_for_one_visit(cx: &mut TestAppContext) {
    let harness = harness(cx, test_config());
    let setting = harness.setting.clone();

    assert!(harness.visual.update(|_, cx| setting.read(cx).can_close()));
    harness
        .visual
        .update(|_, cx| setting.update(cx, |setting, cx| setting.open_page(cx)));
    assert!(harness.visual.update(|_, cx| setting.read(cx).is_open()));
    assert!(
        harness
            .visual
            .update(|_, cx| { setting.update(cx, |setting, cx| setting.close_page(cx)) })
    );
    assert!(!harness.visual.update(|_, cx| setting.read(cx).is_open()));

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_page_adopts_a_new_palette(cx: &mut TestAppContext) {
    let mut harness = harness(cx, test_config());
    open(&mut harness);
    let setting = harness.setting.clone();

    harness.visual.update(|_, cx| {
        setting.update(cx, |setting, cx| {
            setting.set_theme(tterm_ui::tokens::palette::LIGHT, cx)
        });
    });
    render(&mut harness);

    let theme = harness.visual.update(|_, cx| setting.read(cx).theme);
    assert_eq!(theme, tterm_ui::tokens::palette::LIGHT);

    harness.visual.update(|window, _| window.remove_window());
}
