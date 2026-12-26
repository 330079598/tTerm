use gpui_kit::{Hsla, IntoElement, Styled, px, svg};

pub const EYE: &[u8] = include_bytes!("../../assets/icons/eye.svg");
pub const EYE_OFF: &[u8] = include_bytes!("../../assets/icons/eye-off.svg");
pub const ARROW_BIG_UP_DASH: &[u8] = include_bytes!("../../assets/icons/arrow-big-up-dash.svg");
pub const CHEVRON_DOWN: &[u8] = include_bytes!("../../assets/icons/chevron-down.svg");
pub const CHEVRON_UP: &[u8] = include_bytes!("../../assets/icons/chevron-up.svg");
pub const X: &[u8] = include_bytes!("../../assets/icons/x.svg");
pub const SPLIT_RIGHT: &[u8] = include_bytes!("../../assets/icons/split-right.svg");
pub const SPLIT_DOWN: &[u8] = include_bytes!("../../assets/icons/split-down.svg");
pub const GRIP_HORIZONTAL: &[u8] = include_bytes!("../../assets/icons/grip-horizontal.svg");

pub fn icon(data: &'static [u8], color: Hsla, size: f32) -> impl IntoElement {
    svg().data(data).size(px(size)).text_color(color)
}

pub const TRIANGLE_ALERT: &[u8] = include_bytes!("../../assets/icons/triangle-alert.svg");

pub const INFO: &[u8] = include_bytes!("../../assets/icons/info.svg");
pub const PLUS: &[u8] = include_bytes!("../../assets/icons/plus.svg");
pub const ROTATE_CCW: &[u8] = include_bytes!("../../assets/icons/rotate-ccw.svg");
pub const ARROW_DOWN: &[u8] = include_bytes!("../../assets/icons/arrow-down.svg");
pub const ARROW_UP: &[u8] = include_bytes!("../../assets/icons/arrow-up.svg");
pub const ARROW_LEFT: &[u8] = include_bytes!("../../assets/icons/arrow-left.svg");
pub const ARROW_RIGHT: &[u8] = include_bytes!("../../assets/icons/arrow-right.svg");
pub const FILE: &[u8] = include_bytes!("../../assets/icons/file.svg");
pub const FILE_UP: &[u8] = include_bytes!("../../assets/icons/file-up.svg");
pub const FOLDER: &[u8] = include_bytes!("../../assets/icons/folder.svg");
pub const FOLDER_UP: &[u8] = include_bytes!("../../assets/icons/folder-up.svg");
pub const FOLDER_INPUT: &[u8] = include_bytes!("../../assets/icons/folder-input.svg");
pub const LIST_CHECKS: &[u8] = include_bytes!("../../assets/icons/list-checks.svg");
pub const LINK: &[u8] = include_bytes!("../../assets/icons/link.svg");
pub const CHEVRON_RIGHT: &[u8] = include_bytes!("../../assets/icons/chevron-right.svg");
pub const CHEVRON_LEFT: &[u8] = include_bytes!("../../assets/icons/chevron-left.svg");
pub const MAXIMIZE_2: &[u8] = include_bytes!("../../assets/icons/maximize-2.svg");
pub const MINIMIZE_2: &[u8] = include_bytes!("../../assets/icons/minimize-2.svg");
pub const LAPTOP: &[u8] = include_bytes!("../../assets/icons/laptop.svg");
pub const SERVER: &[u8] = include_bytes!("../../assets/icons/server.svg");
pub const MONITOR_COG: &[u8] = include_bytes!("../../assets/icons/monitor-cog.svg");
pub const PANELS_TOP_LEFT: &[u8] = include_bytes!("../../assets/icons/panels-top-left.svg");
pub const TARGET: &[u8] = include_bytes!("../../assets/icons/target.svg");
pub const WAYPOINTS: &[u8] = include_bytes!("../../assets/icons/waypoints.svg");
pub const SETTINGS: &[u8] = include_bytes!("../../assets/icons/settings.svg");
pub const BOOK_MARKED: &[u8] = include_bytes!("../../assets/icons/book-marked.svg");
pub const LIBRARY: &[u8] = include_bytes!("../../assets/icons/library.svg");
pub const LAYOUT_TEMPLATE: &[u8] = include_bytes!("../../assets/icons/layout-template.svg");
pub const SQUARE_TERMINAL: &[u8] = include_bytes!("../../assets/icons/square-terminal.svg");
pub const SEARCH: &[u8] = include_bytes!("../../assets/icons/search.svg");
pub const SEARCH_X: &[u8] = include_bytes!("../../assets/icons/search-x.svg");
pub const CASE_SENSITIVE: &[u8] = include_bytes!("../../assets/icons/case-sensitive.svg");
pub const WHOLE_WORD: &[u8] = include_bytes!("../../assets/icons/whole-word.svg");
pub const REGEX: &[u8] = include_bytes!("../../assets/icons/regex.svg");

pub const GLOBE: &[u8] = include_bytes!("../../assets/icons/globe.svg");
pub const PIN: &[u8] = include_bytes!("../../assets/icons/pin.svg");
pub const PIN_OFF: &[u8] = include_bytes!("../../assets/icons/pin-off.svg");
pub const ROUTE: &[u8] = include_bytes!("../../assets/icons/route.svg");
pub const SHIELD: &[u8] = include_bytes!("../../assets/icons/shield.svg");
pub const SHIELD_ALERT: &[u8] = include_bytes!("../../assets/icons/shield-alert.svg");
pub const FOLDER_TREE: &[u8] = include_bytes!("../../assets/icons/folder-tree.svg");
pub const FOLDER_SYNC: &[u8] = include_bytes!("../../assets/icons/folder-sync.svg");
pub const FOLDER_PLUS: &[u8] = include_bytes!("../../assets/icons/folder-plus.svg");
pub const FOLDER_OPEN: &[u8] = include_bytes!("../../assets/icons/folder-open.svg");
pub const ARROW_DOWN_TO_LINE: &[u8] = include_bytes!("../../assets/icons/arrow-down-to-line.svg");
pub const ARROW_UP_FROM_LINE: &[u8] = include_bytes!("../../assets/icons/arrow-up-from-line.svg");
pub const TRASH_2: &[u8] = include_bytes!("../../assets/icons/trash-2.svg");
pub const LIST_X: &[u8] = include_bytes!("../../assets/icons/list-x.svg");
pub const CHECK: &[u8] = include_bytes!("../../assets/icons/check.svg");
pub const SQUARE: &[u8] = include_bytes!("../../assets/icons/square.svg");
pub const FILE_PEN: &[u8] = include_bytes!("../../assets/icons/file-pen.svg");
pub const EXTERNAL_LINK: &[u8] = include_bytes!("../../assets/icons/external-link.svg");
pub const UPLOAD: &[u8] = include_bytes!("../../assets/icons/upload.svg");
pub const APP_WINDOW: &[u8] = include_bytes!("../../assets/icons/app-window.svg");
pub const SAVE: &[u8] = include_bytes!("../../assets/icons/save.svg");
pub const ARCHIVE: &[u8] = include_bytes!("../../assets/icons/archive.svg");
pub const LANGUAGES: &[u8] = include_bytes!("../../assets/icons/languages.svg");
pub const PALETTE: &[u8] = include_bytes!("../../assets/icons/palette.svg");
pub const NETWORK: &[u8] = include_bytes!("../../assets/icons/network.svg");
pub const TERMINAL: &[u8] = include_bytes!("../../assets/icons/terminal.svg");
pub const HARD_DRIVE_DOWNLOAD: &[u8] = include_bytes!("../../assets/icons/hard-drive-download.svg");
pub const GALLERY_HORIZONTAL: &[u8] = include_bytes!("../../assets/icons/gallery-horizontal.svg");
pub const SHAPES: &[u8] = include_bytes!("../../assets/icons/shapes.svg");
pub const ARROW_DOWN_UP: &[u8] = include_bytes!("../../assets/icons/arrow-down-up.svg");
pub const FILE_ARCHIVE: &[u8] = include_bytes!("../../assets/icons/file-archive.svg");
pub const PACKAGE_OPEN: &[u8] = include_bytes!("../../assets/icons/package-open.svg");
/// Lucide's `circle-check` icon, which React callers know as `CheckCircle2`.
pub const CHECK_CIRCLE_2: &[u8] = include_bytes!("../../assets/icons/circle-check.svg");
pub const CLOCK: &[u8] = include_bytes!("../../assets/icons/clock.svg");
/// Lucide's `circle-x` icon, which React callers know as `XCircle`.
pub const X_CIRCLE: &[u8] = include_bytes!("../../assets/icons/circle-x.svg");

pub const KEYBOARD: &[u8] = include_bytes!("../../assets/icons/keyboard.svg");
pub const HIGHLIGHTER: &[u8] = include_bytes!("../../assets/icons/highlighter.svg");
pub const POWER: &[u8] = include_bytes!("../../assets/icons/power.svg");
pub const MONITOR: &[u8] = include_bytes!("../../assets/icons/monitor.svg");
pub const COPY: &[u8] = include_bytes!("../../assets/icons/copy.svg");
pub const CLIPBOARD_PASTE: &[u8] = include_bytes!("../../assets/icons/clipboard-paste.svg");
pub const FILE_DOWN: &[u8] = include_bytes!("../../assets/icons/file-down.svg");
pub const PENCIL: &[u8] = include_bytes!("../../assets/icons/pencil.svg");
pub const BAN: &[u8] = include_bytes!("../../assets/icons/ban.svg");

pub const RADIO_TOWER: &[u8] = include_bytes!("../../assets/icons/radio-tower.svg");
pub const SEND: &[u8] = include_bytes!("../../assets/icons/send.svg");

// The notifications settings page draws these; each name is the Lucide icon
// the React page imports.
pub const BELL: &[u8] = include_bytes!("../../assets/icons/bell.svg");
pub const BELL_RING: &[u8] = include_bytes!("../../assets/icons/bell-ring.svg");
pub const CIRCLE_ALERT: &[u8] = include_bytes!("../../assets/icons/circle-alert.svg");
pub const LAYERS: &[u8] = include_bytes!("../../assets/icons/layers.svg");
pub const MESSAGE_SQUARE_TEXT: &[u8] = include_bytes!("../../assets/icons/message-square-text.svg");
pub const TIMER: &[u8] = include_bytes!("../../assets/icons/timer.svg");
pub const VOLUME_2: &[u8] = include_bytes!("../../assets/icons/volume-2.svg");
// The agent integration rows report each CLI's install state with these.
pub const BOT: &[u8] = include_bytes!("../../assets/icons/bot.svg");
pub const HOURGLASS: &[u8] = include_bytes!("../../assets/icons/hourglass.svg");
pub const PLAY: &[u8] = include_bytes!("../../assets/icons/play.svg");
pub const PAUSE: &[u8] = include_bytes!("../../assets/icons/pause.svg");
pub const TAGS: &[u8] = include_bytes!("../../assets/icons/tags.svg");
pub const BRACES: &[u8] = include_bytes!("../../assets/icons/braces.svg");
/// Lucide's `file-code-2`, whose geometry still ships as `file-code-corner`.
pub const FILE_CODE_2: &[u8] = include_bytes!("../../assets/icons/file-code-2.svg");
pub const STAR: &[u8] = include_bytes!("../../assets/icons/star.svg");
pub const REFRESH_CW: &[u8] = include_bytes!("../../assets/icons/refresh-cw.svg");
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
pub const DOWNLOAD: &[u8] = include_bytes!("../../assets/icons/download.svg");
/// Lucide's `clock-3`, whose hands point right; React callers know it as `Clock3`.
pub const CLOCK_3: &[u8] = include_bytes!("../../assets/icons/clock-3.svg");
pub const GRIP_VERTICAL: &[u8] = include_bytes!("../../assets/icons/grip-vertical.svg");
/// Lucide's `key-round`, the icon of the saved-password prompts.
pub const KEY_ROUND: &[u8] = include_bytes!("../../assets/icons/key-round.svg");
pub const PLUG: &[u8] = include_bytes!("../../assets/icons/plug.svg");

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
/// The code brackets used by the command composer and code-related actions.
pub const CODE: &[u8] = include_bytes!("../../assets/icons/code.svg");
/// The rocket used by the title bar's update action.
pub const ROCKET: &[u8] = include_bytes!("../../assets/icons/rocket.svg");
/// The circular fading arrow used by the title bar's update action.
pub const CIRCLE_FADING_ARROW_UP: &[u8] =
    include_bytes!("../../assets/icons/circle-fading-arrow-up.svg");
