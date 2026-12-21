//! The GPUI terminal element: measurement, layout, painting and scrolling.
//!
//! [`TerminalView`] owns the view-side state: font metrics, the row layout
//! cache, the blink timer, visibility and the wheel accumulator. The model
//! ([`tterm_terminal::terminal::Terminal`]) is shared with the session and is
//! only locked while a snapshot is copied.
//!
//! [`element::TerminalElement`] is the custom [`gpui_kit::Element`]. Its prepaint
//! takes the snapshot and builds the rows; its paint only draws the prepared
//! frame. A frame has three entry points:
//!
//! - output calls [`TerminalView::notify_output`], which asks for one frame;
//! - a blink timer asks for one frame while the cursor blinks;
//! - nothing at all otherwise, so an idle terminal draws no frames.

mod blink;
mod cache;
mod clipboard;
mod composition;
pub mod context_menu;
pub mod cursor_box;
pub mod element;
pub mod font;
mod frame;
pub mod highlight;
mod ime;
mod input_handler;
mod keyboard;
pub mod layout;
pub mod link;
pub mod overview;
mod padding;
mod paint;
pub mod paste;
mod pointer;
mod predictive_echo;
mod prepare;
mod render;
pub mod row;
mod scroll;
pub mod scrollbar;
pub mod search;
mod smooth;
mod style;
mod wheel;

#[cfg(test)]
mod context_menu_tests;
#[cfg(test)]
mod highlight_tests;
#[cfg(test)]
mod ime_tests;
#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod link_tests;
#[cfg(test)]
mod overview_tests;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod predictive_echo_tests;
#[cfg(test)]
mod scrollback_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod self_check_tests;
#[cfg(test)]
mod terminal_font_tests;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{Bounds, Context, FocusHandle, Pixels, Point, SharedString, Task, Window};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::palette::TerminalPalette;
use tterm_terminal::predictive_echo::PredictionView;
use tterm_terminal::search::SearchPosition;
use tterm_terminal::terminal::Terminal;

use crate::input::keyboard::EncoderConfig;

use self::blink::BlinkState;
use self::cache::RowCache;
use self::font::{CellGeometry, FontSet, TerminalFont, grid_for, measure_cell};
use self::frame::FrameData;
use self::scroll::ScrollAccumulator;
use self::search::{SearchOverlay, SearchStaleListener};

/// Where bytes the view produces, such as alternate-screen wheel arrows,
/// are written.
pub type InputSink = Rc<dyn Fn(&[u8])>;

/// Reads the platform's primary selection, used by Linux middle-click paste.
///
pub type PrimarySelection = Rc<dyn Fn(&gpui_kit::App) -> Option<String>>;

/// Platform pointer rules that are not part of the mouse protocol.
///
/// The defaults follow the Tauri client on the running platform. The fields
/// stay explicit so the behaviour can be tested for another platform without
/// changing the build target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerPolicy {
    /// On macOS, Option is the local-selection escape even while a program
    /// reports the mouse, as `macOptionClickForcesSelection` does.
    pub macos_option_forces_selection: bool,
    /// Outside macOS, Alt starts a rectangular (column) selection, as in
    /// xterm. On macOS Option is the force-selection key instead.
    pub alt_selects_block_outside_macos: bool,
    /// Linux middle-click pastes the primary selection.
    pub middle_click_pastes: bool,
    /// The primary link modifier is Command (macOS) instead of Control.
    ///
    /// It is the platform default, but it stays explicit so a test can
    /// exercise the Windows/Linux gesture on any host.
    pub link_modifier_is_cmd: bool,
}

impl Default for PointerPolicy {
    fn default() -> Self {
        Self {
            macos_option_forces_selection: cfg!(target_os = "macos"),
            alt_selects_block_outside_macos: !cfg!(target_os = "macos"),
            middle_click_pastes: cfg!(target_os = "linux"),
            link_modifier_is_cmd: cfg!(target_os = "macos"),
        }
    }
}

/// Reports a grid change to the session so it can resize the PTY.
pub type ResizeSink = Rc<dyn Fn(GridSize, CellSize)>;

/// Decides whether the application keymap consumes a keydown before the
/// terminal encoder turns it into bytes.
pub type KeymapRouter = Rc<dyn Fn(&gpui_kit::KeyDownEvent) -> bool>;

/// Keeps Tab and Shift+Tab out of the window root's focus traversal while a
/// terminal view is focused, so they reach the terminal encoder.
///
/// The base `Root` binds both keys to focus actions. A no-action binding in
/// the deeper terminal context outranks those actions and lets the raw key
/// handler run. Application keymap routing still happens before encoding.
pub fn bind_keys(cx: &mut gpui_kit::App) {
    cx.bind_keys([
        gpui_kit::KeyBinding::new("tab", gpui_kit::NoAction, Some("Terminal")),
        gpui_kit::KeyBinding::new("shift-tab", gpui_kit::NoAction, Some("Terminal")),
    ]);
}

/// The settings one terminal view starts with.
#[derive(Clone, Default)]
pub struct TerminalViewConfig {
    /// Font family chain, size, line height and letter spacing.
    pub font: TerminalFont,
    /// The theme palette.
    pub palette: TerminalPalette,
    /// Keyword highlight rules. The default has none, so an untouched view
    /// pays nothing for the overlay.
    pub keyword_highlight: highlight::KeywordHighlightPolicy,
    /// Ordered byte sink shared by keyboard, clipboard and text input.
    pub input: Option<InputSink>,
    /// Alt/Option policy passed to the existing keyboard encoder.
    pub keyboard: EncoderConfig,
    /// Application keymap consulted before the terminal encoder.
    pub keymap: Option<KeymapRouter>,
    /// Clipboard policy for text arriving from the clipboard, primary
    /// selection, right-click paste and file drops.
    pub paste_gate: Option<paste::PasteGate>,
    /// Copy a non-empty selection when its mouse button is released.
    pub copy_on_select: bool,
    /// Paste on a local right-click, as Windows Terminal does.
    pub right_click_paste: bool,
    /// Opens the host's Copy/Paste menu from a right-click gesture.
    pub context_menu: Option<context_menu::ContextMenuHandler>,
    /// Opens a link the user pressed with the platform's primary modifier.
    /// `None` still underlines and tooltips a hovered link but opens nothing.
    pub link_open: Option<link::LinkOpenHandler>,
    /// Overrides the tooltip's "⌘+Click to open" hint, so the host can
    /// translate it. `None` uses the platform default.
    pub link_open_hint: Option<SharedString>,
    /// Formats dropped paths for the local tab's shell. `None` ignores drops,
    /// which keeps remote sessions from receiving local paths.
    pub drop_text: Option<paste::DropText>,
    /// Reports a grid change to the session so it can resize the PTY.
    pub resize: Option<ResizeSink>,
    /// Platform rules for forcing a local selection and middle-click paste.
    pub pointer: PointerPolicy,
    /// Overrides how primary-selection text is read. `None` uses the platform
    /// clipboard on Linux and disables middle-click paste elsewhere.
    pub primary: Option<PrimarySelection>,
    /// Space between the element edges and the cell grid.
    ///
    /// The window fills this from the committed page settings. A zero value
    /// is the view's own default so a bare view has no hidden padding.
    pub padding: layout::TerminalPadding,
}

/// Counters the element keeps for tests and the drawing benchmark.
#[derive(Clone, Copy, Debug, Default)]
pub struct ViewStats {
    /// Frames prepared, including blink-only frames.
    pub frames: u64,
    /// Model snapshots copied on visible frames.
    pub snapshots: u64,
    /// Rows that were planned and shaped.
    pub rows_laid_out: u64,
    /// Row cache hits.
    pub cache_hits: u64,
    /// Row cache misses.
    pub cache_misses: u64,
    /// Rows reused because Alacritty did not damage them.
    pub damage_reuses: u64,
    /// Output notifications received.
    pub output_notifications: u64,
    /// Notifications dropped because the view is not visible.
    pub suppressed_notifications: u64,
    /// Requests for a frame that were actually made.
    pub redraw_requests: u64,
    /// Cursor blink phase changes.
    pub blink_toggles: u64,
    /// Resizes sent to the model.
    pub resizes: u64,
    /// Blink-only repaints that reused the previous snapshot and rows.
    pub blink_reuses: u64,
    /// Candidate geometry changes that requested an IME coordinate update.
    pub ime_geometry_updates: u64,
    /// Font chain resolutions and cell measurements.
    ///
    /// A view measures once per font and scale-factor change, never per frame;
    /// this counter is how the tests hold that down.
    pub font_measurements: u64,
    /// Overview ruler rectangles painted in the last prepared frame.
    pub overview_marks: u64,
    /// Search match spans painted in the last prepared frame.
    pub search_spans: u64,
    /// Search spans of the active match painted in the last prepared frame.
    pub search_active_spans: u64,
    /// Matches that intersected the visible rows in the last prepared frame.
    ///
    /// This stays proportional to the viewport, not to the result size.
    pub search_matches_visited: u64,
    /// Overlays dropped because their content version no longer matched.
    pub search_stale_clears: u64,
}

impl ViewStats {
    /// The fraction of row lookups that hit the cache.
    pub fn cache_hit_rate(&self) -> f32 {
        let total = self.cache_hits + self.cache_misses;
        if total == 0 {
            0.0
        } else {
            self.cache_hits as f32 / total as f32
        }
    }
}

/// The terminal view, a GPUI entity that renders one [`element::TerminalElement`].
pub struct TerminalView {
    terminal: Arc<Terminal>,
    font: TerminalFont,
    fonts: FontSet,
    palette: TerminalPalette,
    keyword_highlight: highlight::KeywordHighlightOverlay,
    predictive_echo: Option<PredictionView>,
    focus_handle: FocusHandle,
    input: Option<InputSink>,
    keyboard: EncoderConfig,
    keymap: Option<KeymapRouter>,
    paste_gate: Option<paste::PasteGate>,
    copy_on_select: bool,
    right_click_paste: bool,
    context_menu: Option<context_menu::ContextMenuHandler>,
    drop_text: Option<paste::DropText>,
    consumed_keys: HashSet<String>,
    input_focused: bool,
    /// Whether this view owned keyboard focus when its window lost activation.
    focus_before_window_deactivation: bool,
    input_observed: bool,
    input_origin: Option<Point<Pixels>>,
    pointer: pointer::PointerState,
    pointer_policy: PointerPolicy,
    link: link::LinkState,
    link_open: Option<link::LinkOpenHandler>,
    link_open_hint: Option<SharedString>,
    primary: Option<PrimarySelection>,
    padding: layout::TerminalPadding,
    /// Space reserved at the top for a transparent pinned header.
    ///
    /// The terminal surface and scrollbar still reach the top edge; only the
    /// grid and the overlays that clamp to [`TerminalView::bounds`] start
    /// below this band.
    top_inset: f32,
    composition: composition::Composition,
    ime_confirm: bool,
    preedit: Option<composition::PreeditPaint>,
    ime_geometry: Option<ime::CandidateGeometry>,
    ime_hide_task: Option<Task<()>>,
    resize: Option<ResizeSink>,
    visible: bool,
    /// Whether output arrived since the last visible frame was prepared.
    output_pending: bool,
    geometry: Option<CellGeometry>,
    geometry_scale: f32,
    last_grid: Option<GridSize>,
    cache: RowCache,
    cache_frame: u64,
    style_epoch: u64,
    last_frame: Option<Arc<FrameData>>,
    last_bounds: Option<Bounds<Pixels>>,
    blink: BlinkState,
    blink_task: Option<Task<()>>,
    blink_only: bool,
    scroll: ScrollAccumulator,
    smooth: smooth::SmoothScroll,
    search_marks: Arc<[overview::OverviewSearchMark]>,
    overview_key: Option<overview::OverviewKey>,
    overview_layout: overview::OverviewLayout,
    search_overlay: SearchOverlay,
    search_stale: Option<SearchStaleListener>,
    stats: ViewStats,
}

impl TerminalView {
    /// Creates the view around an existing model.
    pub fn new(
        cx: &mut Context<Self>,
        terminal: Arc<Terminal>,
        config: TerminalViewConfig,
    ) -> Self {
        let fonts = FontSet::new(&config.font);
        let keyword_highlight =
            highlight::KeywordHighlightOverlay::new(config.keyword_highlight, &config.palette);
        let focus_handle = cx.focus_handle();
        let primary = config
            .primary
            .or_else(|| clipboard::platform_primary_selection());
        Self {
            terminal,
            font: config.font,
            fonts,
            palette: config.palette,
            keyword_highlight,
            predictive_echo: None,
            focus_handle,
            input: config.input,
            keyboard: config.keyboard,
            keymap: config.keymap,
            paste_gate: config.paste_gate,
            copy_on_select: config.copy_on_select,
            right_click_paste: config.right_click_paste,
            context_menu: config.context_menu,
            drop_text: config.drop_text,
            consumed_keys: HashSet::new(),
            input_focused: false,
            focus_before_window_deactivation: false,
            input_observed: false,
            input_origin: None,
            pointer: pointer::PointerState::default(),
            pointer_policy: config.pointer,
            link: link::LinkState::default(),
            link_open: config.link_open,
            link_open_hint: config.link_open_hint,
            primary,
            padding: config.padding,
            top_inset: 0.0,
            composition: composition::Composition::default(),
            ime_confirm: false,
            preedit: None,
            ime_geometry: None,
            ime_hide_task: None,
            resize: config.resize,
            visible: true,
            output_pending: false,
            geometry: None,
            geometry_scale: 0.0,
            last_grid: None,
            cache: RowCache::new(1024),
            cache_frame: 0,
            style_epoch: 0,
            last_frame: None,
            last_bounds: None,
            blink: BlinkState::default(),
            blink_task: None,
            blink_only: false,
            scroll: ScrollAccumulator::default(),
            smooth: smooth::SmoothScroll::default(),
            search_marks: Arc::from(Vec::new()),
            overview_key: None,
            overview_layout: overview::OverviewLayout::default(),
            search_overlay: SearchOverlay::default(),
            search_stale: None,
            stats: ViewStats::default(),
        }
    }

    /// The focus handle the terminal element tracks.
    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    /// The view's counters.
    pub fn stats(&self) -> ViewStats {
        self.stats
    }

    /// The model this view renders.
    pub fn model(&self) -> Arc<Terminal> {
        Arc::clone(&self.terminal)
    }

    /// The grid size from the last prepared frame.
    pub fn grid_size(&self) -> Option<GridSize> {
        self.last_grid
    }

    /// The current palette.
    pub fn palette(&self) -> &TerminalPalette {
        &self.palette
    }

    /// The search marks the overview ruler currently reads.
    pub fn search_marks(&self) -> &[overview::OverviewSearchMark] {
        &self.search_marks
    }

    /// The accepted search overlay, empty until a result is installed.
    pub fn search_overlay(&self) -> &SearchOverlay {
        &self.search_overlay
    }

    /// Installs a scan result and its active match.
    ///
    /// The overlay carries the content version, scrollback generation and row
    /// count it scanned. The next frame drops it when they no longer match,
    /// so callers do not have to clear it on output, eviction or reflow. The
    /// overview ruler is rebuilt from the same matches.
    pub fn set_search_overlay(&mut self, overlay: SearchOverlay, cx: &mut Context<Self>) {
        self.search_marks = overlay.marks().into();
        self.search_overlay = overlay;
        self.overview_key = None;
        self.invalidate(cx);
    }

    /// Replaces only the overview ruler's search marks.
    ///
    /// Lines use the same retained-history coordinate as command marks. This
    /// is the low-level ruler input retained for diagnostics and the P2-06
    /// regression; production installs matches through
    /// [`Self::set_search_overlay`] so the ruler and the cell highlights
    /// cannot disagree.
    pub fn set_search_marks(
        &mut self,
        marks: Vec<overview::OverviewSearchMark>,
        cx: &mut Context<Self>,
    ) {
        let marks: Arc<[overview::OverviewSearchMark]> = marks.into();
        if self.search_marks == marks {
            return;
        }
        self.search_marks = marks;
        self.overview_key = None;
        self.invalidate(cx);
    }

    /// Drops every match and ruler mark.
    pub fn clear_search_overlay(&mut self, cx: &mut Context<Self>) {
        if self.search_overlay.is_empty() && self.search_marks.is_empty() {
            return;
        }
        self.search_overlay = SearchOverlay::default();
        self.search_marks = Arc::from(Vec::new());
        self.overview_key = None;
        self.invalidate(cx);
    }

    /// Installs the callback the view calls when it drops a stale overlay.
    pub fn set_search_stale_listener(
        &mut self,
        listener: Option<SearchStaleListener>,
        cx: &mut Context<Self>,
    ) {
        self.search_stale = listener;
        if !self.visible {
            return;
        }
        cx.notify();
    }

    /// The retained-history line at the top of the last prepared frame.
    ///
    /// A new search starts from what the user can see. Before the first frame
    /// the fallback is the oldest retained line.
    pub fn search_origin(&self) -> SearchPosition {
        let Some(frame) = &self.last_frame else {
            return SearchPosition::default();
        };
        let offset = i64::try_from(frame.snapshot.display_offset()).unwrap_or_default();
        SearchPosition {
            line: frame.snapshot.history_size() as i64 - offset,
            column: 0,
        }
    }

    /// Scrolls a retained-history line into view and reports whether it moved.
    pub fn reveal_search_line(&mut self, line: i64, cx: &mut Context<Self>) -> bool {
        let moved = self.terminal.scroll_to_retained_line(line);
        if moved {
            self.invalidate(cx);
        }
        moved
    }

    /// Drops the overlay and tells its owner to rescan.
    pub(crate) fn search_became_stale(&mut self, cx: &mut Context<Self>) {
        if self.search_overlay.is_empty() {
            return;
        }
        self.search_overlay = SearchOverlay::default();
        self.search_marks = Arc::from(Vec::new());
        self.stats.search_stale_clears = self.stats.search_stale_clears.saturating_add(1);
        if let Some(listener) = self.search_stale.take() {
            listener(cx);
            self.search_stale = Some(listener);
        }
    }

    /// Updates the pointer clipboard rules without touching the session or a
    /// paste that is already waiting for confirmation.
    pub fn set_clipboard_options(&mut self, copy_on_select: bool, right_click_paste: bool) {
        self.copy_on_select = copy_on_select;
        self.right_click_paste = right_click_paste;
    }

    /// Whether releasing a local selection copies it.
    pub fn copy_on_select(&self) -> bool {
        self.copy_on_select
    }

    /// Whether a local right-click pastes instead of starting a selection.
    pub fn right_click_paste(&self) -> bool {
        self.right_click_paste
    }

    /// Replaces the palette, every cached row and the highlight rule colors.
    pub fn set_palette(&mut self, palette: TerminalPalette, cx: &mut Context<Self>) {
        if self.palette == palette {
            return;
        }
        self.palette = palette;
        self.keyword_highlight.recompile(&self.palette);
        self.style_epoch = self.style_epoch.wrapping_add(1);
        self.cache.clear();
        self.invalidate(cx);
    }

    /// Replaces the keyword highlight rules and redraws when they changed.
    pub fn set_keyword_highlight(
        &mut self,
        policy: highlight::KeywordHighlightPolicy,
        cx: &mut Context<Self>,
    ) {
        if !self.keyword_highlight.set_policy(policy, &self.palette) {
            return;
        }
        self.request_redraw(cx);
    }

    /// The font the view draws with.
    pub fn font(&self) -> &TerminalFont {
        &self.font
    }

    /// The measured cell from the last re-measurement.
    ///
    /// It is `None` before the first frame and after a font change on a hidden
    /// tab, which measures when it is shown.
    pub fn cell_geometry(&self) -> Option<CellGeometry> {
        self.geometry
    }

    /// Replaces the font, measures the grid again and drops every cached row.
    ///
    /// A visible view that has already been laid out measures at the last
    /// frame's scale factor and asks the session to resize its PTY before the
    /// next frame. A hidden tab keeps the new font and measures when it is
    /// shown, as the Tauri client refits only the active tab. The model, its
    /// scrollback and the session are untouched either way.
    pub fn set_font(&mut self, font: TerminalFont, cx: &mut Context<Self>) {
        if !self.replace_font(font) {
            return;
        }
        self.remeasure(cx);
        self.invalidate(cx);
    }

    /// Applies the shared config's family chain and size, if they changed.
    ///
    /// This is the entry point for a committed font setting: the chain is read
    /// as a CSS `font-family` list and the installed family is resolved when
    /// the grid is measured, so a missing font falls back down the chain. The
    /// line height and letter spacing stay with the theme. Returns whether the
    /// font changed; an unchanged pair neither re-measures nor resizes the PTY.
    pub fn set_shared_font(&mut self, family: &str, size: u16, cx: &mut Context<Self>) -> bool {
        let mut font = self.font.clone();
        if !font.apply_shared(family, size) {
            return false;
        }
        self.set_font(font, cx);
        true
    }

    /// Stores `font` and invalidates everything drawn with the old one.
    ///
    /// Returns whether the font changed.
    fn replace_font(&mut self, font: TerminalFont) -> bool {
        if self.font == font {
            return false;
        }
        // The measured primary family is replaced by the next measurement,
        // which resolves the installed family once per font change.
        self.fonts = FontSet::new(&font);
        self.font = font;
        self.geometry = None;
        self.style_epoch = self.style_epoch.wrapping_add(1);
        self.cache.clear();
        self.last_frame = None;
        true
    }

    /// Measures the stored font again and tells the session the new cell size.
    ///
    /// It needs the scale factor and bounds of a laid-out frame, so the first
    /// frame and a hidden tab let [`Self::prepare`] do the measurement instead.
    fn remeasure(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.geometry_scale <= 0.0 {
            return;
        }
        let Some(bounds) = self.last_bounds else {
            return;
        };
        let text_system = cx.text_system();
        self.fonts = FontSet::resolve(&self.font, text_system);
        let geometry = measure_cell(text_system, &self.fonts, &self.font, self.geometry_scale);
        self.stats.font_measurements = self.stats.font_measurements.saturating_add(1);
        self.geometry = Some(geometry);
        let content = self.content_bounds_for(bounds);
        self.last_grid = Some(grid_for(
            content.size.width,
            content.size.height,
            &geometry,
            self.terminal.scrollback() > 0,
        ));
        self.resend_resize();
    }

    /// Shows or hides the view, as a tab switch does.
    ///
    /// A hidden view keeps parsing through the model but never asks for a
    /// frame; showing it asks for exactly one frame.
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.blink_only = false;
            self.request_redraw(cx);
        } else {
            if !self.search_overlay.is_empty() {
                self.search_overlay = SearchOverlay::default();
                self.search_marks = Arc::from(Vec::new());
            }
            self.ime_confirm = false;
            self.composition.clear();
            self.preedit = None;
            self.consumed_keys.clear();
            self.ime_hide_task.take();
            self.link.clear();
            self.stop_blink();
            self.blink_only = false;
            self.smooth.cancel();
        }
    }

    /// Whether the view is visible.
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Whether the cursor blink timer is running.
    pub fn is_blinking(&self) -> bool {
        self.blink.running
    }

    /// Whether the cursor is in its visible blink phase.
    pub fn blink_on(&self) -> bool {
        self.blink.on
    }

    /// Tells the view that the model received output.
    ///
    /// This is the only output-side call: the session writes bytes into the
    /// model and then notifies the view. A hidden view drops the notification
    /// instead of asking for a frame. Consecutive notifications share the frame
    /// requested by the first one until that frame is prepared.
    pub fn notify_output(&mut self, cx: &mut Context<Self>) {
        self.stats.output_notifications = self.stats.output_notifications.saturating_add(1);
        self.blink.reset();
        if !self.visible {
            self.stats.suppressed_notifications =
                self.stats.suppressed_notifications.saturating_add(1);
            return;
        }
        self.blink_only = false;
        if !self.output_pending {
            self.output_pending = true;
            self.request_redraw(cx);
        }
    }

    /// Invalidates the screen and cancels view-local input during a session reset.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.search_became_stale(cx);
        self.predictive_echo = None;
        self.ime_confirm = false;
        self.composition.clear();
        self.preedit = None;
        self.consumed_keys.clear();
        self.link.clear();
        self.invalidate(cx);
    }

    /// Enters the view: shows it, focuses it and reports its current grid.
    ///
    /// The tab may have been hidden in another layout, so the session gets the
    /// last measured size again even when the view itself did not resize.
    pub fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_visible(true, cx);
        window.focus(&self.focus_handle, cx);
        self.resend_resize();
        self.request_redraw(cx);
    }

    /// Leaves the view: hides it, which stops blinking and drops IME state.
    pub fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.set_visible(false, cx);
    }

    fn resend_resize(&mut self) {
        let (Some(grid), Some(geometry)) = (self.last_grid, self.geometry) else {
            return;
        };
        let cell = geometry.model_cell_size();
        self.terminal.resize(grid, cell);
        if let Some(resize) = &self.resize {
            resize(grid, cell);
        }
        self.stats.resizes = self.stats.resizes.saturating_add(1);
        if self
            .last_frame
            .as_ref()
            .is_some_and(|frame| frame.grid() != grid || frame.metrics != geometry)
        {
            self.last_frame = None;
        }
    }

    fn request_redraw(&mut self, cx: &mut Context<Self>) {
        self.stats.redraw_requests = self.stats.redraw_requests.saturating_add(1);
        cx.notify();
    }

    fn invalidate(&mut self, cx: &mut Context<Self>) {
        self.blink_only = false;
        self.smooth.cancel();
        if self.visible {
            self.request_redraw(cx);
        } else {
            self.stats.suppressed_notifications =
                self.stats.suppressed_notifications.saturating_add(1);
        }
    }

    /// Redraws the view for an action that changed the model's view state.
    ///
    /// Window-level actions such as scrolling to a prompt, selecting the last
    /// command's output or a soft reset change what the next frame shows
    /// without notifying the view themselves, so they end with this.
    pub fn refresh_view(&mut self, cx: &mut Context<Self>) {
        self.invalidate(cx);
    }

    fn stop_blink(&mut self) {
        self.blink_task.take();
        self.blink.set_running(false);
    }
}
