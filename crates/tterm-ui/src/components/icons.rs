use gpui_kit::{Hsla, Styled, Svg, px, svg};

pub const ARROW_BIG_UP_DASH: &[u8] = include_bytes!("../../assets/icons/arrow-big-up-dash.svg");
pub const CHEVRON_DOWN: &[u8] = include_bytes!("../../assets/icons/chevron-down.svg");
pub const CHEVRON_UP: &[u8] = include_bytes!("../../assets/icons/chevron-up.svg");
pub const X: &[u8] = include_bytes!("../../assets/icons/x.svg");
pub const GRIP_HORIZONTAL: &[u8] = include_bytes!("../../assets/icons/grip-horizontal.svg");

/// Returns a sized glyph so a button can add its own hover colour or motion.
pub fn icon(data: &'static [u8], color: Hsla, size: f32) -> Svg {
    svg().data(data).size(px(size)).text_color(color)
}

pub const TRIANGLE_ALERT: &[u8] = include_bytes!("../../assets/icons/triangle-alert.svg");

pub const INFO: &[u8] = include_bytes!("../../assets/icons/info.svg");
pub const ROTATE_CCW: &[u8] = include_bytes!("../../assets/icons/rotate-ccw.svg");
pub const ARROW_DOWN: &[u8] = include_bytes!("../../assets/icons/arrow-down.svg");
pub const ARROW_UP: &[u8] = include_bytes!("../../assets/icons/arrow-up.svg");
pub const ARROW_LEFT: &[u8] = include_bytes!("../../assets/icons/arrow-left.svg");
pub const ARROW_RIGHT: &[u8] = include_bytes!("../../assets/icons/arrow-right.svg");
pub const FILE: &[u8] = include_bytes!("../../assets/icons/file.svg");
pub const FOLDER: &[u8] = include_bytes!("../../assets/icons/folder.svg");
pub const FOLDER_INPUT: &[u8] = include_bytes!("../../assets/icons/folder-input.svg");
pub const LINK: &[u8] = include_bytes!("../../assets/icons/link.svg");
pub const CHEVRON_RIGHT: &[u8] = include_bytes!("../../assets/icons/chevron-right.svg");
pub const CHEVRON_LEFT: &[u8] = include_bytes!("../../assets/icons/chevron-left.svg");
pub const MAXIMIZE_2: &[u8] = include_bytes!("../../assets/icons/maximize-2.svg");
pub const MINIMIZE_2: &[u8] = include_bytes!("../../assets/icons/minimize-2.svg");
pub const LAPTOP: &[u8] = include_bytes!("../../assets/icons/laptop.svg");
pub const MONITOR_COG: &[u8] = include_bytes!("../../assets/icons/monitor-cog.svg");
pub const PANELS_TOP_LEFT: &[u8] = include_bytes!("../../assets/icons/panels-top-left.svg");
pub const TARGET: &[u8] = include_bytes!("../../assets/icons/target.svg");
pub const SETTINGS: &[u8] = include_bytes!("../../assets/icons/settings.svg");
pub const BOOK_MARKED: &[u8] = include_bytes!("../../assets/icons/book-marked.svg");
pub const LIBRARY: &[u8] = include_bytes!("../../assets/icons/library.svg");
pub const SEARCH_X: &[u8] = include_bytes!("../../assets/icons/search-x.svg");
pub const CASE_SENSITIVE: &[u8] = include_bytes!("../../assets/icons/case-sensitive.svg");
pub const WHOLE_WORD: &[u8] = include_bytes!("../../assets/icons/whole-word.svg");
pub const REGEX: &[u8] = include_bytes!("../../assets/icons/regex.svg");

pub const GLOBE: &[u8] = include_bytes!("../../assets/icons/globe.svg");
pub const PIN: &[u8] = include_bytes!("../../assets/icons/pin.svg");
pub const PIN_OFF: &[u8] = include_bytes!("../../assets/icons/pin-off.svg");
pub const ROUTE: &[u8] = include_bytes!("../../assets/icons/route.svg");
pub const SHIELD_ALERT: &[u8] = include_bytes!("../../assets/icons/shield-alert.svg");
pub const FOLDER_OPEN: &[u8] = include_bytes!("../../assets/icons/folder-open.svg");
pub const ARROW_UP_FROM_LINE: &[u8] = include_bytes!("../../assets/icons/arrow-up-from-line.svg");
pub const LIST_X: &[u8] = include_bytes!("../../assets/icons/list-x.svg");
pub const CHECK: &[u8] = include_bytes!("../../assets/icons/check.svg");
pub const SQUARE: &[u8] = include_bytes!("../../assets/icons/square.svg");
pub const APP_WINDOW: &[u8] = include_bytes!("../../assets/icons/app-window.svg");
pub const ARCHIVE: &[u8] = include_bytes!("../../assets/icons/archive.svg");
pub const LANGUAGES: &[u8] = include_bytes!("../../assets/icons/languages.svg");
pub const GALLERY_HORIZONTAL: &[u8] = include_bytes!("../../assets/icons/gallery-horizontal.svg");
pub const SHAPES: &[u8] = include_bytes!("../../assets/icons/shapes.svg");
pub const FILE_ARCHIVE: &[u8] = include_bytes!("../../assets/icons/file-archive.svg");
pub const PACKAGE_OPEN: &[u8] = include_bytes!("../../assets/icons/package-open.svg");
/// Lucide's `circle-check` icon, which React callers know as `CheckCircle2`.
pub const CHECK_CIRCLE_2: &[u8] = include_bytes!("../../assets/icons/circle-check.svg");
pub const CLOCK: &[u8] = include_bytes!("../../assets/icons/clock.svg");
/// Lucide's `circle-x` icon, which React callers know as `XCircle`.
pub const X_CIRCLE: &[u8] = include_bytes!("../../assets/icons/circle-x.svg");

pub const POWER: &[u8] = include_bytes!("../../assets/icons/power.svg");
pub const MONITOR: &[u8] = include_bytes!("../../assets/icons/monitor.svg");
pub const CLIPBOARD_PASTE: &[u8] = include_bytes!("../../assets/icons/clipboard-paste.svg");
pub const PENCIL: &[u8] = include_bytes!("../../assets/icons/pencil.svg");
pub const BAN: &[u8] = include_bytes!("../../assets/icons/ban.svg");

pub const SEND: &[u8] = include_bytes!("../../assets/icons/send.svg");

// The notifications settings page draws these; each name is the Lucide icon
// the React page imports.
pub const BELL_RING: &[u8] = include_bytes!("../../assets/icons/bell-ring.svg");
pub const CIRCLE_ALERT: &[u8] = include_bytes!("../../assets/icons/circle-alert.svg");
pub const MESSAGE_SQUARE_TEXT: &[u8] = include_bytes!("../../assets/icons/message-square-text.svg");
pub const TIMER: &[u8] = include_bytes!("../../assets/icons/timer.svg");
pub const VOLUME_2: &[u8] = include_bytes!("../../assets/icons/volume-2.svg");
// The agent integration rows report each CLI's install state with these.
pub const HOURGLASS: &[u8] = include_bytes!("../../assets/icons/hourglass.svg");
pub const PLAY: &[u8] = include_bytes!("../../assets/icons/play.svg");
pub const PAUSE: &[u8] = include_bytes!("../../assets/icons/pause.svg");
pub const TAGS: &[u8] = include_bytes!("../../assets/icons/tags.svg");
pub const BRACES: &[u8] = include_bytes!("../../assets/icons/braces.svg");
/// Lucide's `file-code-2`, whose geometry still ships as `file-code-corner`.
pub const FILE_CODE_2: &[u8] = include_bytes!("../../assets/icons/file-code-2.svg");
pub const STAR: &[u8] = include_bytes!("../../assets/icons/star.svg");
// The Appearance page's follow-system slots name the two system appearances
// with the same sun and moon the reference page uses.
pub const SUN: &[u8] = include_bytes!("../../assets/icons/sun.svg");
pub const MOON: &[u8] = include_bytes!("../../assets/icons/moon.svg");

// The connection header and the server monitor bar read these: a reconnect
// turns counter-clockwise, so it is a different icon from `REFRESH_CW`.
pub const REFRESH_CCW: &[u8] = include_bytes!("../../assets/icons/refresh-ccw.svg");
pub const ACTIVITY: &[u8] = include_bytes!("../../assets/icons/activity.svg");
pub const CPU: &[u8] = include_bytes!("../../assets/icons/cpu.svg");
pub const MEMORY_STICK: &[u8] = include_bytes!("../../assets/icons/memory-stick.svg");
pub const GAUGE: &[u8] = include_bytes!("../../assets/icons/gauge.svg");
pub const HARD_DRIVE: &[u8] = include_bytes!("../../assets/icons/hard-drive.svg");
pub const DATABASE: &[u8] = include_bytes!("../../assets/icons/database.svg");
/// Lucide's `clock-3`, whose hands point right; React callers know it as `Clock3`.
pub const CLOCK_3: &[u8] = include_bytes!("../../assets/icons/clock-3.svg");
pub const GRIP_VERTICAL: &[u8] = include_bytes!("../../assets/icons/grip-vertical.svg");
/// Lucide's `key-round`, the icon of the saved-password prompts.
pub const KEY_ROUND: &[u8] = include_bytes!("../../assets/icons/key-round.svg");

// The connection list and the About dialog read these: the serial badge, the
// tunnel-backed profile badge, the About dialog's external links and its
// project credits.
pub const ARROW_UP_RIGHT: &[u8] = include_bytes!("../../assets/icons/arrow-up-right.svg");
pub const CHECK_CHECK: &[u8] = include_bytes!("../../assets/icons/check-check.svg");
pub const PLUG_ZAP: &[u8] = include_bytes!("../../assets/icons/plug-zap.svg");
pub const USB: &[u8] = include_bytes!("../../assets/icons/usb.svg");
pub const WRENCH: &[u8] = include_bytes!("../../assets/icons/wrench.svg");
pub const GITHUB: &[u8] = include_bytes!("../../assets/icons/github.svg");
/// OneTab-style funnel icon (`funnel` in lucide-react), used for collapsed tabs.
pub const FUNNEL: &[u8] = include_bytes!("../../assets/icons/funnel.svg");
/// The padlock used by the title bar button settings to mark required buttons.
pub const LOCK: &[u8] = include_bytes!("../../assets/icons/lock.svg");
/// The rocket used by the title bar's update action.
pub const ROCKET: &[u8] = include_bytes!("../../assets/icons/rocket.svg");

// These glyphs share the 16 px grid and stroke weight used in the toolbars.
macro_rules! drawings {
    ($($name:ident: $($shape:literal),+;)+) => {
        $(
            #[doc = concat!("The ", stringify!($name), " glyph.")]
            pub const $name: &[u8] = concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" stroke-linecap="round">"#,
                $($shape,)+
                "</svg>"
            ).as_bytes();
        )+

        #[cfg(test)]
        const DRAWINGS: &[&[u8]] = &[$($name),+];
    }
}

drawings! {
    SERVER: r#"<rect x="1.25" y="1.75" width="13.5" height="4.75" rx="1.5"/><rect x="1.25" y="9.5" width="13.5" height="4.75" rx="1.5"/>"#,
        r#"<circle cx="4.25" cy="4.125" r=".95" fill="currentColor" stroke="none"/>"#,
        r#"<circle cx="4.25" cy="11.875" r=".95" fill="currentColor" stroke="none"/>"#;
    COMMAND_CARDS: r#"<path d="M1 5.8v6.7a2 2 0 0 0 2 2h8.15" opacity=".78"/><rect x="3.75" y="1.5" width="11.25" height="10.25" rx="1.9"/>"#,
        r#"<path d="M6.25 4.5 8.4 6.6 6.25 8.7"/>"#,
        r#"<path d="M10.2 8.7h2.1"/>"#;

    // Settings navigation.
    FOLDER_TREE: r#"<path d="M1.5 2v8.5a1.65 1.65 0 0 0 1.65 1.65h1.9M1.5 4.2H5"/>"#,
        r#"<path d="M7.3 5.6V2.15a.7.7 0 0 1 .7-.7h1.95l1.2 1.2h2.65a.7.7 0 0 1 .7.7V5.6a.7.7 0 0 1-.7.7H8a.7.7 0 0 1-.7-.7Z"/>"#,
        r#"<path d="M7.3 13.6v-3.45a.7.7 0 0 1 .7-.7h1.95l1.2 1.2h2.65a.7.7 0 0 1 .7.7v2.25a.7.7 0 0 1-.7.7H8a.7.7 0 0 1-.7-.7Z"/>"#;
    PLUG: r#"<path d="M3.75 5.8h8.5v2A4.25 4.25 0 0 1 8 12.05 4.25 4.25 0 0 1 3.75 7.8ZM8 12.05v2.6"/>"#,
        r#"<path d="M5.7 1.45V5.8m4.6-4.35V5.8"/>"#;
    NETWORK: r#"<rect x="5.8" y="1.4" width="4.4" height="4.4" rx="1"/><path d="M8 5.8v2.4M3.5 10.4V9a.8.8 0 0 1 .8-.8h7.4a.8.8 0 0 1 .8.8v1.4"/>"#,
        r#"<rect x="1.4" y="10.4" width="4.2" height="4.2" rx="1"/>"#,
        r#"<rect x="10.4" y="10.4" width="4.2" height="4.2" rx="1"/>"#;
    PALETTE: r#"<path d="M8 14.6a6.6 6.6 0 1 1 0-13.2c3.62 0 6.65 2.5 6.65 5.88A3.57 3.57 0 0 1 11 10.8H9.25c-1.2 0-1.52.9-1.05 1.65.67 1.04.75 2.15-.2 2.15Z"/>"#,
        r#"<circle cx="4.35" cy="8.35" r=".95" fill="currentColor" stroke="none"/>"#,
        r#"<circle cx="6.3" cy="4.95" r=".95" fill="currentColor" stroke="none"/>"#,
        r#"<circle cx="10.4" cy="5.35" r=".95" fill="currentColor" stroke="none"/>"#;
    SQUARE_TERMINAL: r#"<rect x="1.4" y="2" width="13.2" height="12" rx="2"/>"#,
        r#"<path d="m4.65 5.5 2.6 2.5-2.6 2.5"/>"#,
        r#"<path d="M9.1 10.5h2.3"/>"#;
    TERMINAL: r#"<path d="m2.3 3.7 4.35 4.3-4.35 4.3"/>"#,
        r#"<path d="M8.7 12.3h5"/>"#;
    HIGHLIGHTER: r#"<path d="m9.7 1.6-4.2 4.2a1.3 1.3 0 0 0 0 1.84l2.8 2.8a1.3 1.3 0 0 0 1.84 0l4.2-4.2M6 8.2 2.4 11.75H6.6l1.5-1.5"/>"#,
        r#"<path d="M1.55 14.4h10.9"/>"#;
    BELL: r#"<path d="M6.5 13.55a1.9 1.9 0 0 0 3 0"/>"#,
        r#"<path d="M8 1.45a4.36 4.36 0 0 1 4.4 4.4c0 2.72.62 3.18 1.43 4.3a.8.8 0 0 1-.65 1.25H2.82a.8.8 0 0 1-.65-1.25C2.98 9.03 3.6 8.57 3.6 5.85a4.36 4.36 0 0 1 4.4-4.4Z"/>"#;
    KEYBOARD: r#"<rect x="1.15" y="2.65" width="13.7" height="10.7" rx="1.8"/><path d="M4 5.55h.02m2.6 0h.02m2.6 0h.02m2.6 0h.02"/>"#,
        r#"<path d="M5.3 8.15h.02m2.6 0h.02m2.6 0h.02"/>"#,
        r#"<path d="M5.65 10.7h4.7"/>"#;
    LOG_LINES: r#"<path d="M3 1.45h6.25l4.15 4.1v7.35a1.65 1.65 0 0 1-1.65 1.65h-7.5A1.65 1.65 0 0 1 2.6 12.9V1.85A.4.4 0 0 1 3 1.45ZM9.25 1.6v3a1 1 0 0 0 1 1h3"/>"#,
        r#"<path d="M5.45 8.55h5.05"/>"#,
        r#"<path d="M5.45 11.25h3.3"/>"#;
    HARD_DRIVE_DOWNLOAD: r#"<rect x="1.45" y="9.5" width="13.1" height="5" rx="1.35"/><path d="M4.15 12h.01m2.3 0h.01"/>"#,
        r#"<path d="M8 1.2v5.45M5.35 4 8 6.65 10.65 4"/>"#;
    SHIELD: r#"<path d="M8 1.2c1.75 1.35 3.6 2 5.45 2.25v4.1c0 3.65-2.12 5.7-5.45 7.17C4.67 13.25 2.55 11.2 2.55 7.55v-4.1C4.4 3.2 6.25 2.55 8 1.2Z"/>"#,
        r#"<circle cx="8" cy="7" r="1.18" fill="currentColor" stroke="none"/><path d="M8 7.8v1.85"/>"#;
    BOT: r#"<rect x="2.55" y="4.85" width="10.9" height="8.6" rx="2"/><path d="M1 9h1.55M13.45 9H15M8 4.85V2H5.65"/>"#,
        r#"<path d="M5.9 8.15v2.1m4.2-2.1v2.1"/>"#;
    SLIDERS: r#"<path d="M1.5 4.5H4m4.2 0h6.3M1.5 11.5h6.3m4.2 0h2.5"/>"#,
        r#"<circle cx="6.1" cy="4.5" r="2.1"/>"#,
        r#"<circle cx="9.9" cy="11.5" r="2.1"/>"#;
    REFRESH_CW: r#"<path d="M1.8 7.1a6.2 6.2 0 0 1 10.52-3.54l1.72 1.8M14.2 8.9a6.2 6.2 0 0 1-10.52 3.54l-1.72-1.8"/>"#,
        r#"<path d="M14.1 2v3.5h-3.5"/>"#,
        r#"<path d="M1.9 14v-3.5h3.5"/>"#;

    // Window and pane tools.
    PLUS: r#"<path d="M2.55 8h10.9"/>"#,
        r#"<path d="M8 2.55v10.9"/>"#;
    WAYPOINTS: r#"<path d="m4.45 6.85 2.35-2.4M4.9 8h6.2m.45 1.15-2.35 2.4"/><circle cx="3.1" cy="8" r="1.8"/><circle cx="12.9" cy="8" r="1.8"/>"#,
        r#"<circle cx="8" cy="3.1" r="1.8"/>"#,
        r#"<circle cx="8" cy="12.9" r="1.8"/>"#;
    RADIO_TOWER: r#"<circle cx="8" cy="6.3" r="1.4"/><path d="m5.4 14.5 2.6-6.8 2.6 6.8m-4.15-2.15h3.1"/>"#,
        r#"<path d="M5.05 3.5a4.2 4.2 0 0 0-.4 5.1m6.3-5.1a4.2 4.2 0 0 1 .4 5.1"/>"#,
        r#"<path d="M3.3 1.7a6.55 6.55 0 0 0-.52 8.58M12.7 1.7a6.55 6.55 0 0 1 .52 8.58"/>"#;
    SPLIT_RIGHT: r#"<rect x="1.55" y="2.1" width="12.9" height="11.8" rx="1.75"/>"#,
        r#"<path d="M8 2.1v11.8"/>"#;
    SPLIT_DOWN: r#"<rect x="1.55" y="2.1" width="12.9" height="11.8" rx="1.75"/>"#,
        r#"<path d="M1.55 8h12.9"/>"#;
    CODE: r#"<path d="M5.4 4.1 1.7 8l3.7 3.9"/>"#,
        r#"<path d="M10.6 4.1 14.3 8l-3.7 3.9"/>"#;
    SEARCH: r#"<path d="m10.6 10.6 3.85 3.85"/>"#,
        r#"<circle cx="6.9" cy="6.9" r="5.2"/>"#;
    LAYOUT_TEMPLATE: r#"<rect x="1.45" y="1.95" width="13.1" height="4.55" rx="1.05"/>"#,
        r#"<rect x="1.45" y="9.5" width="7.1" height="4.55" rx="1.05"/>"#,
        r#"<rect x="11.35" y="9.5" width="3.2" height="4.55" rx="1.05"/>"#;
    LAYERS: r#"<path d="m1.55 4.65 6.45-3 6.45 3-6.45 3Z"/>"#,
        r#"<path d="M1.55 8 8 11l6.45-3"/>"#,
        r#"<path d="M1.55 11.35 8 14.35l6.45-3"/>"#;
    CIRCLE_FADING_ARROW_UP: r#"<path d="M8 1.4A6.6 6.6 0 0 1 12.1 13.15M9.7 14.38a6.6 6.6 0 0 1-3.45 0M3.95 13.21l-.94-.95M1.72 9.92l-.28-1.3M1.95 5.4l.53-1M4.5 2.4l.5-.25"/>"#,
        r#"<path d="M8 10.95V5.2M5.4 7.8 8 5.2l2.6 2.6"/>"#;

    // Files, transfers and editing.
    FOLDER_PLUS: r#"<path d="M2.9 2.45h2.7l2.1 2h5.4c1 0 1.65.75 1.65 1.65v5.8a1.65 1.65 0 0 1-1.65 1.65H2.9a1.65 1.65 0 0 1-1.65-1.65V4.1A1.65 1.65 0 0 1 2.9 2.45Z"/>"#,
        r#"<path d="M8 6.85v4.35M5.825 9.025h4.35"/>"#;
    FOLDER_UP: r#"<path d="M2.9 2.45h2.7l2.1 2h5.4c1 0 1.65.75 1.65 1.65v5.8a1.65 1.65 0 0 1-1.65 1.65H2.9a1.65 1.65 0 0 1-1.65-1.65V4.1A1.65 1.65 0 0 1 2.9 2.45Z"/>"#,
        r#"<path d="M8 11.35v-4.1M5.85 9.4 8 7.25l2.15 2.15"/>"#;
    FOLDER_SYNC: r#"<path d="M5.4 13.5H2.9a1.65 1.65 0 0 1-1.65-1.65v-7.8a1.65 1.65 0 0 1 1.65-1.65h2.7l2.1 2h5.35a1.6 1.6 0 0 1 1.6 1.6"/>"#,
        r#"<path d="M7.75 7.65v2.5h2.5m-2.5 0c1.6-3.1 5-3.1 6.5-.7m.25 5v-2.5H12m2.5 0c-1.6 3.1-5 3.1-6.5.7"/>"#;
    FILE_UP: r#"<path d="M4.3 1.45h5l4.1 4.1v7.4a1.6 1.6 0 0 1-1.6 1.6H4.3a1.6 1.6 0 0 1-1.6-1.6v-9.9a1.6 1.6 0 0 1 1.6-1.6ZM9.3 1.6v3a1 1 0 0 0 1 1h3"/>"#,
        r#"<path d="M8 12.15V8.2m-2 2 2-2 2 2"/>"#;
    FILE_DOWN: r#"<path d="M4.3 1.45h5l4.1 4.1v7.4a1.6 1.6 0 0 1-1.6 1.6H4.3a1.6 1.6 0 0 1-1.6-1.6v-9.9a1.6 1.6 0 0 1 1.6-1.6ZM9.3 1.6v3a1 1 0 0 0 1 1h3"/>"#,
        r#"<path d="M8 7.5v4.15m-2-2 2 2 2-2"/>"#;
    FILE_PEN: r#"<path d="M2.55 8.8V3a1.6 1.6 0 0 1 1.6-1.6h5.1l4.2 4.1v7.45a1.6 1.6 0 0 1-1.6 1.6h-3M9.25 1.6v3a1 1 0 0 0 1 1h3"/>"#,
        r#"<path d="m2 14.2.65-2.45 4.1-4.1a1.28 1.28 0 0 1 1.8 1.8l-4.1 4.1Z"/>"#;
    DOWNLOAD: r#"<path d="M1.75 10.75v2.1a1.55 1.55 0 0 0 1.55 1.55h9.4a1.55 1.55 0 0 0 1.55-1.55v-2.1"/>"#,
        r#"<path d="M8 1.5v8.7M4.8 7 8 10.2 11.2 7"/>"#;
    UPLOAD: r#"<path d="M1.75 10.75v2.1a1.55 1.55 0 0 0 1.55 1.55h9.4a1.55 1.55 0 0 0 1.55-1.55v-2.1"/>"#,
        r#"<path d="M8 10.8V2.1M4.8 5.3 8 2.1l3.2 3.2"/>"#;
    ARROW_DOWN_TO_LINE: r#"<path d="M3.25 14.4h9.5"/>"#,
        r#"<path d="M8 1.65v8.95M4.1 6.7 8 10.6l3.9-3.9"/>"#;
    ARROW_DOWN_UP: r#"<path d="M4.55 2.6v10.8M1.8 10.65l2.75 2.75 2.75-2.75"/>"#,
        r#"<path d="M11.45 13.4V2.6M8.7 5.35l2.75-2.75 2.75 2.75"/>"#;
    EYE: r#"<path d="M1 8c3.35-6.4 10.65-6.4 14 0-3.35 6.4-10.65 6.4-14 0Z"/>"#,
        r#"<circle cx="8" cy="8" r="2.1"/>"#;
    EYE_OFF: r#"<path d="M1 8c.47-.95 1.2-1.88 2-2.56M6.2 3.5c3.55-.9 6.96.95 8.8 4.5a9 9 0 0 1-1.9 2.6M1 8c1.95 3.7 5.5 5.48 9 4.48M6 7.7a2 2 0 0 0 2.3 2.3"/>"#,
        r#"<path d="m2 2 12 12"/>"#;
    LIST_CHECKS: r#"<path d="M8 4h6.5M8 8h6.5M8 12h6.5"/>"#,
        r#"<path d="m1.45 4 1.45 1.45 2.4-2.85"/>"#,
        r#"<path d="m1.45 11.6 1.45 1.45 2.4-2.85"/>"#;
    COPY: r#"<path d="M3.2 10.4c-1.15 0-1.8-.7-1.8-1.8V3.2c0-1.1.7-1.8 1.8-1.8h5.4c1.1 0 1.8.65 1.8 1.8"/>"#,
        r#"<rect x="5.6" y="5.6" width="8.8" height="8.8" rx="1.55"/>"#;
    SAVE: r#"<path d="M3.3 1.6h7.15l3.95 4v7.1a1.7 1.7 0 0 1-1.7 1.7H3.3a1.7 1.7 0 0 1-1.7-1.7V3.3a1.7 1.7 0 0 1 1.7-1.7ZM4.5 1.75V5h5V1.75"/>"#,
        r#"<path d="M4.85 14.25v-5.3h6.3v5.3"/>"#;
    EXTERNAL_LINK: r#"<path d="M6.45 2.5H3.1a1.6 1.6 0 0 0-1.6 1.6v8.8a1.6 1.6 0 0 0 1.6 1.6h8.8a1.6 1.6 0 0 0 1.6-1.6V9.55"/>"#,
        r#"<path d="M7 9 13.7 2.3m-4.7 0h4.7V7"/>"#;
    TRASH_2: r#"<path d="m3.25 4.35.8 8.8c.08.83.6 1.35 1.5 1.35h4.9c.9 0 1.42-.52 1.5-1.35l.8-8.8M6.45 7.1l.3 4.4m2.8-4.4-.3 4.4"/>"#,
        r#"<path d="M2 3.85h12M5.6 3.8V2.5a1 1 0 0 1 1-1h2.8a1 1 0 0 1 1 1v1.3"/>"#;
}

#[cfg(test)]
mod tests;
