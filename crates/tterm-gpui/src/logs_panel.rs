//! Playback of a recorded terminal log.
//!
//! A raw recording is a sequence of output and resize frames, each stamped
//! with when it happened. [`ReplayPlayer`] turns that into what the logs panel
//! needs: play and pause, a playback rate, a playhead that seeks, a font size,
//! and the screen the recording had drawn at the playhead.
//!
//! The screen is an ordinary [`Terminal`] model configured for replay only,
//! with no scrollback, no clipboard access and no command marks. It has no PTY,
//! no session and no writer behind it, and the player drains and discards
//! terminal intents after applying frames, so recorded title updates, bells,
//! query replies and clipboard stores cannot act on a session or leak memory.
//! Replay can show a recording; it can never act on one.
//!
//! Timing follows `src/hooks/useReplayPlayer.ts`: the timeline comes from
//! core's [`session_log::replay`](tterm_core::session_log::replay), so a
//! recording left open overnight collapses its idle gaps and does not take
//! overnight to watch.

use tterm_core::session_log::replay::{
    ReplayBox, ReplayFontSize, ReplayFrame, ReplaySize, build_replay_timeline,
    clamp_replay_font_size, format_replay_time, frames_played_by, initial_replay_size,
    parse_replay_frames, replay_duration, replay_font_size,
};
use tterm_terminal::cell::{Cell, Underline};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::snapshot::Row;
use tterm_terminal::terminal::{ClipboardPolicy, Config, Terminal};

/// The slowest playback rate the player accepts.
pub const MIN_REPLAY_SPEED: f64 = 0.25;

/// The fastest playback rate the player accepts.
pub const MAX_REPLAY_SPEED: f64 = 4.0;

/// The font size the player starts at.
pub const DEFAULT_REPLAY_FONT_SIZE: f64 = 14.0;

/// The narrowest grid a replay draws.
///
/// This is the model's own floor, repeated so the size the player reports is
/// the grid it actually built.
const MIN_REPLAY_COLUMNS: u16 = 2;

/// The widest grid a replay draws.
///
/// A recording stores both sides as a `u16`, so a corrupt one can ask for
/// 65535 by 65535 cells. The model would allocate a cell for every one of
/// them and exhaust memory; 512 by 256 is far more than a replay needs.
const MAX_REPLAY_COLUMNS: u16 = 512;

/// The fewest rows a replay draws.
///
/// This is the model's own floor, repeated for the same reason as
/// [`MIN_REPLAY_COLUMNS`].
const MIN_REPLAY_ROWS: u16 = 1;

/// The most rows a replay draws.
const MAX_REPLAY_ROWS: u16 = 256;

/// The cell the replay model measures with.
///
/// The panel draws text itself, so the size only has to satisfy the model's
/// window-size queries; it is never used to lay out the panel.
const REPLAY_CELL: CellSize = CellSize::new(8, 16);

/// The panel padding around a replay's text, in pixels on each axis.
const REPLAY_CHROME_PADDING: f64 = 24.0;

/// The width of one monospace cell as a fraction of the font size.
const REPLAY_CELL_WIDTH_RATIO: f64 = 0.62;

/// The height of one replay text line as a fraction of the font size.
const REPLAY_LINE_HEIGHT_RATIO: f64 = 1.35;

/// One contiguous span of styled characters on a replayed terminal row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayRun {
    /// Characters sharing the same visual style.
    pub text: String,
    /// Resolved foreground color.
    pub foreground: Rgba,
    /// Optional non-default background color.
    pub background: Option<Rgba>,
    /// Bold attribute.
    pub bold: bool,
    /// Italic attribute.
    pub italic: bool,
    /// Underline attribute (true when `cell.attributes.underline != Underline::None`).
    pub underline: bool,
    /// Strikeout attribute.
    pub strikeout: bool,
}

/// One visible row of the replayed terminal screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayRow {
    /// Styled spans across the row.
    pub runs: Vec<ReplayRun>,
}

/// Styled rows computed for one screen generation and one palette.
struct StyledRowsCache {
    generation: u64,
    palette: TerminalPalette,
    rows: Vec<ReplayRow>,
}

/// The playback state of one recorded log.
///
/// The player owns the parsed frames, the timeline they play on and the model
/// that holds the screen. Every method is local: it changes the playhead, the
/// rate or the font, and returns data the panel draws. Nothing is sent to a
/// session, and nothing outside the recording is executed.
pub struct ReplayPlayer {
    frames: Vec<ReplayFrame>,
    timeline: Vec<f64>,
    idle_limit_ms: Option<f64>,
    duration_ms: f64,
    position_ms: f64,
    playing: bool,
    speed: f64,
    font_size: f64,
    terminal: Terminal,
    size: ReplaySize,
    applied: usize,
    screen_generation: u64,
    styled_cache: Option<StyledRowsCache>,
}

impl ReplayPlayer {
    /// Parses a raw recording and starts paused at its first frame.
    ///
    /// `idle_limit_ms` caps how long a pause between two frames plays, which
    /// keeps a recording with a long idle stretch watchable. `None` keeps the
    /// recorded gaps as they are.
    pub fn from_recording(bytes: &[u8], idle_limit_ms: Option<f64>) -> Self {
        Self::new(parse_replay_frames(bytes), idle_limit_ms)
    }

    /// Builds a player over frames that were already decoded.
    ///
    /// Every recorded size is bounded before it reaches the model, so a
    /// corrupt recording cannot make the player allocate an enormous grid.
    pub fn new(frames: Vec<ReplayFrame>, idle_limit_ms: Option<f64>) -> Self {
        let size = initial_size(&frames);
        let timeline = build_replay_timeline(&frames, idle_limit_ms);
        let duration_ms = replay_duration(&timeline);
        Self {
            frames,
            timeline,
            idle_limit_ms,
            duration_ms,
            position_ms: 0.0,
            playing: false,
            speed: 1.0,
            font_size: DEFAULT_REPLAY_FONT_SIZE,
            terminal: model(size),
            size,
            applied: 0,
            screen_generation: 0,
            styled_cache: None,
        }
    }

    /// How many frames the recording has.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// How long the recording plays, in ms.
    pub fn duration_ms(&self) -> f64 {
        self.duration_ms
    }

    /// Whether long pauses between frames play shortened.
    pub fn skip_idle(&self) -> bool {
        self.idle_limit_ms.is_some()
    }

    /// Changes how long a pause between two frames plays.
    ///
    /// The timeline is rebuilt and the playhead is moved onto the last frame
    /// that already played, so the screen keeps the content it had before the
    /// limit changed.
    pub fn set_idle_limit(&mut self, idle_limit_ms: Option<f64>) {
        self.idle_limit_ms = idle_limit_ms;
        self.timeline = build_replay_timeline(&self.frames, idle_limit_ms);
        self.duration_ms = replay_duration(&self.timeline);
        self.applied = self.applied.min(self.timeline.len());
        let position_ms = if self.applied > 0 {
            self.timeline.get(self.applied - 1).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        self.position_ms = position_ms.clamp(0.0, self.duration_ms);
    }

    /// Where the playhead is, in ms.
    pub fn position_ms(&self) -> f64 {
        self.position_ms
    }

    /// How much of the recording has played, from 0 to 1.
    pub fn progress(&self) -> f64 {
        if self.duration_ms <= 0.0 {
            return 0.0;
        }
        (self.position_ms / self.duration_ms).clamp(0.0, 1.0)
    }

    /// The playhead as the panel shows it, such as `1:05`.
    pub fn position_label(&self) -> String {
        format_replay_time(self.position_ms)
    }

    /// The whole recording as the panel shows it, such as `4:20`.
    pub fn duration_label(&self) -> String {
        format_replay_time(self.duration_ms)
    }

    /// Whether the playhead moves on its own.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Whether the recording has played to its end and stopped.
    pub fn is_finished(&self) -> bool {
        !self.playing && self.position_ms >= self.duration_ms
    }

    /// The playback rate, where 1 is the recorded timing.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Changes the playback rate, keeping it inside the accepted range.
    ///
    /// A rate that is not a positive, finite number is ignored, so a bad
    /// control value cannot stop the clock or make it run backwards.
    pub fn set_speed(&mut self, speed: f64) {
        if speed.is_finite() && speed > 0.0 {
            self.speed = speed.clamp(MIN_REPLAY_SPEED, MAX_REPLAY_SPEED);
        }
    }

    /// The font size the panel draws the recording at.
    pub fn font_size(&self) -> f64 {
        self.font_size
    }

    /// Changes the font size, keeping it inside the range a replay accepts.
    ///
    /// A size that is not finite is ignored, since it could not be drawn.
    pub fn set_font_size(&mut self, font_size: f64) {
        if font_size.is_finite() {
            self.font_size = clamp_replay_font_size(font_size);
        }
    }

    /// The font size the panel should draw the replay at for the box it has.
    ///
    /// `fit_panel` asks for the largest size that fills `available`; otherwise
    /// the player's preferred size is kept unless the panel is too small for
    /// it. A box that cannot hold the panel chrome falls back to the preferred
    /// size instead of collapsing to the minimum during initial layout.
    pub fn effective_font_size(&self, fit_panel: bool, available: ReplayBox) -> ReplayFontSize {
        self.effective_font_size_with_line_height(fit_panel, available, REPLAY_LINE_HEIGHT_RATIO)
    }

    /// The font size the panel should draw the replay at for the box it has,
    /// using `line_height` as the line-height multiplier for the text block.
    pub fn effective_font_size_with_line_height(
        &self,
        fit_panel: bool,
        available: ReplayBox,
        line_height: f64,
    ) -> ReplayFontSize {
        let line_height = if line_height.is_finite() {
            line_height
        } else {
            REPLAY_LINE_HEIGHT_RATIO
        };
        let chrome = ReplayBox {
            width: REPLAY_CHROME_PADDING,
            height: REPLAY_CHROME_PADDING,
        };
        if available.width <= chrome.width || available.height <= chrome.height {
            return ReplayFontSize {
                font_size: self.font_size,
                capped: false,
            };
        }
        let text = ReplayBox {
            width: f64::from(self.size.cols) * self.font_size * REPLAY_CELL_WIDTH_RATIO,
            height: f64::from(self.size.rows) * (self.font_size * line_height),
        };
        replay_font_size(
            self.font_size,
            self.font_size,
            fit_panel,
            text,
            chrome,
            available,
        )
    }

    /// The grid the recorded terminal had at the playhead.
    ///
    /// It is always the grid the model is drawing on: a recorded size outside
    /// the range the panel accepts is clamped when the player is built and
    /// whenever a resize frame plays.
    pub fn size(&self) -> ReplaySize {
        self.size
    }

    /// Starts playing, from the beginning when the recording has finished.
    pub fn play(&mut self) {
        if self.is_finished() {
            self.seek(0.0);
        }
        self.playing = true;
    }

    /// Stops the playhead where it is.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Starts playing, or stops if it already was.
    pub fn toggle_playing(&mut self) {
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    /// Moves the playhead to `position_ms`, clamped to the recording.
    pub fn seek(&mut self, position_ms: f64) {
        if !position_ms.is_finite() {
            return;
        }
        let position_ms = position_ms.clamp(0.0, self.duration_ms);
        if position_ms == self.position_ms {
            return;
        }
        self.position_ms = position_ms;
        self.sync_to_playhead();
    }

    /// Moves the playhead by `delta_ms` relative to where it is.
    ///
    /// A delta that is not finite is ignored, and the result is clamped to
    /// the recording.
    pub fn seek_relative(&mut self, delta_ms: f64) {
        if delta_ms.is_finite() {
            self.seek(self.position_ms + delta_ms);
        }
    }

    /// Moves the playhead by a fraction of the recording.
    pub fn seek_fraction(&mut self, fraction: f64) {
        if fraction.is_finite() {
            self.seek(fraction.clamp(0.0, 1.0) * self.duration_ms);
        }
    }

    /// Advances the playhead by `delta_ms` of wall time while playing.
    ///
    /// The playback rate decides how much of the recording that covers.
    /// Returns whether anything moved, which lets the panel skip a redraw.
    pub fn advance(&mut self, delta_ms: f64) -> bool {
        if !self.playing || !delta_ms.is_finite() || delta_ms <= 0.0 {
            return false;
        }
        if self.position_ms >= self.duration_ms {
            self.playing = false;
            return false;
        }
        self.position_ms = (self.position_ms + delta_ms * self.speed).min(self.duration_ms);
        if self.position_ms >= self.duration_ms {
            self.playing = false;
        }
        self.sync_to_playhead();
        true
    }

    /// The visible rows of the screen at the playhead.
    ///
    /// Trailing blank rows are dropped, so a short recording is a short
    /// screen. Wide characters keep their own column and lose their spacer.
    pub fn screen_rows(&mut self) -> Vec<String> {
        self.sync_to_playhead();
        let snapshot = self.terminal.snapshot();
        let mut rows: Vec<String> = snapshot.rows().iter().map(row_text).collect();
        while rows.last().is_some_and(|row| row.is_empty()) {
            rows.pop();
        }
        rows
    }

    /// The visible screen at the playhead as plain text, one line per row.
    pub fn screen_text(&mut self) -> String {
        self.screen_rows().join("\n")
    }

    /// The visible rows of the screen at the playhead, with their styles.
    ///
    /// Each row is split into runs that share one visual style, so the panel
    /// paints the recording the way the session drew it. Trailing blank rows
    /// and trailing blanks on the default background are dropped, exactly as
    /// [`ReplayPlayer::screen_rows`] drops them.
    pub fn styled_rows(&mut self, palette: &TerminalPalette) -> Vec<ReplayRow> {
        self.styled_rows_cached(palette).to_vec()
    }

    /// The visible styled rows at the playhead, reusing the previous result.
    ///
    /// The cache is keyed by the screen generation and the palette, so repeated
    /// renders without new applied frames skip snapshotting the model and
    /// merging cell runs, while any new frame, reset or palette change
    /// recomputes the rows.
    pub fn styled_rows_cached(&mut self, palette: &TerminalPalette) -> &[ReplayRow] {
        self.sync_to_playhead();
        let fresh = self.styled_cache.as_ref().is_some_and(|cache| {
            cache.generation == self.screen_generation && cache.palette == *palette
        });
        if !fresh {
            let rows = styled_rows(&self.terminal, palette);
            self.styled_cache = Some(StyledRowsCache {
                generation: self.screen_generation,
                palette: palette.clone(),
                rows,
            });
        }
        match &self.styled_cache {
            Some(cache) => &cache.rows,
            None => &[],
        }
    }

    /// Brings the model up to the playhead.
    ///
    /// Output only moves forward, so a frame that already played stays
    /// applied. Seeking back rebuilds the model from the recording's first
    /// size and replays it, which is the only way to forget output that a
    /// later frame rewrote or cleared.
    fn sync_to_playhead(&mut self) {
        let target = frames_played_by(&self.timeline, self.position_ms);
        let mut changed = false;
        if target < self.applied {
            self.size = initial_size(&self.frames);
            self.terminal = model(self.size);
            self.applied = 0;
            changed = true;
        }
        let Self {
            frames,
            terminal,
            size,
            applied,
            ..
        } = self;
        // Consecutive output frames are coalesced into one write so a busy
        // recording does not lock the model's parser once per tiny frame.
        let mut batch: Vec<u8> = Vec::new();
        while *applied < target {
            match &frames[*applied] {
                ReplayFrame::Output { data, .. } => {
                    let start = *applied;
                    let mut end = start + 1;
                    while end < target && matches!(&frames[end], ReplayFrame::Output { .. }) {
                        end += 1;
                    }
                    if end == start + 1 {
                        terminal.write(data);
                    } else {
                        batch.clear();
                        for frame in &frames[start..end] {
                            if let ReplayFrame::Output { data, .. } = frame {
                                batch.extend_from_slice(data);
                            }
                        }
                        terminal.write(&batch);
                    }
                    *applied = end;
                }
                ReplayFrame::Resize { cols, rows, .. } => {
                    *size = clamp_replay_size(ReplaySize {
                        cols: *cols,
                        rows: *rows,
                    });
                    terminal.resize(grid(*size), REPLAY_CELL);
                    *applied += 1;
                }
            }
            changed = true;
        }
        if changed {
            let _ = terminal.drain_intents();
            self.screen_generation = self.screen_generation.wrapping_add(1);
        }
    }
}

impl Default for ReplayPlayer {
    fn default() -> Self {
        Self::new(Vec::new(), None)
    }
}

/// Keeps one recorded size inside the grid a replay can draw.
fn clamp_replay_size(size: ReplaySize) -> ReplaySize {
    ReplaySize {
        cols: size.cols.clamp(MIN_REPLAY_COLUMNS, MAX_REPLAY_COLUMNS),
        rows: size.rows.clamp(MIN_REPLAY_ROWS, MAX_REPLAY_ROWS),
    }
}

/// The size a replay starts on, kept inside the grid it can draw.
fn initial_size(frames: &[ReplayFrame]) -> ReplaySize {
    clamp_replay_size(initial_replay_size(frames))
}

/// A replay-only model with no scrollback, clipboard or command marks.
fn model(size: ReplaySize) -> Terminal {
    Terminal::new(
        Config {
            scrollback: 0,
            clipboard: ClipboardPolicy::Disabled,
            command_marks: false,
            ..Config::default()
        },
        grid(size),
        REPLAY_CELL,
    )
}

/// Builds the visible styled rows from the model's current snapshot.
fn styled_rows(terminal: &Terminal, palette: &TerminalPalette) -> Vec<ReplayRow> {
    let snapshot = terminal.snapshot();
    let mut rows: Vec<ReplayRow> = snapshot
        .rows()
        .iter()
        .map(|row| styled_row(row, palette))
        .collect();
    while rows.last().is_some_and(|row| row.runs.is_empty()) {
        rows.pop();
    }
    rows
}

/// The model's grid from a recording size.
fn grid(size: ReplaySize) -> GridSize {
    GridSize::new(usize::from(size.cols), usize::from(size.rows))
}

/// One row as styled runs, without its trailing blanks.
fn styled_row(row: &Row, palette: &TerminalPalette) -> ReplayRow {
    let mut runs = Vec::new();
    for cell in row.cells() {
        if cell.attributes.wide_spacer || cell.attributes.leading_wide_spacer {
            continue;
        }
        append_run(&mut runs, cell_run(cell, palette));
    }
    trim_trailing_blanks(&mut runs);
    ReplayRow { runs }
}

/// One cell as a run of its own, before neighbouring runs are merged.
fn cell_run(cell: &Cell, palette: &TerminalPalette) -> ReplayRun {
    let (foreground, background) = resolved_colors(cell, palette);
    let mut text = String::new();
    if cell.attributes.hidden {
        // Hidden text still occupies its columns, so the row keeps its shape.
        text.push(' ');
    } else {
        text.push(cell.ch);
        if let Some(zerowidth) = &cell.zerowidth {
            text.extend(zerowidth);
        }
    }
    ReplayRun {
        text,
        foreground,
        background: (background != palette.background && background.a > 0).then_some(background),
        bold: cell.attributes.bold,
        italic: cell.attributes.italic,
        underline: cell.attributes.underline != Underline::None,
        strikeout: cell.attributes.strikeout,
    }
}

/// Resolves a cell's foreground and background, as the view's
/// `ResolvedStyle::for_cell` does for a live session.
///
/// The order matches xterm.js: bold uses the bright variant of the eight
/// standard colors, dim blends toward the background, then inverse swaps the
/// two.
fn resolved_colors(cell: &Cell, palette: &TerminalPalette) -> (Rgba, Rgba) {
    let mut foreground = palette.resolve(cell.foreground, cell.attributes.bold);
    let mut background = palette.resolve(cell.background, false);
    if cell.attributes.dim {
        foreground = foreground.mix(background, 0.5);
    }
    if cell.attributes.inverse {
        std::mem::swap(&mut foreground, &mut background);
    }
    (foreground, background)
}

/// Adds a run to the row, merging it into the previous run when their styles
/// match.
fn append_run(runs: &mut Vec<ReplayRun>, run: ReplayRun) {
    match runs.last_mut() {
        Some(last) if same_style(last, &run) => last.text.push_str(&run.text),
        _ => runs.push(run),
    }
}

/// Whether two runs share every attribute that a single run would need.
fn same_style(left: &ReplayRun, right: &ReplayRun) -> bool {
    left.foreground == right.foreground
        && left.background == right.background
        && left.bold == right.bold
        && left.italic == right.italic
        && left.underline == right.underline
        && left.strikeout == right.strikeout
}

/// Drops a row's trailing blanks where nothing is drawn behind them.
///
/// A blank on a painted background or with a decoration under it is part of
/// what the recording shows, so it stays.
fn trim_trailing_blanks(runs: &mut Vec<ReplayRun>) {
    while let Some(run) = runs.last_mut() {
        if run.background.is_some() || run.underline || run.strikeout {
            break;
        }
        while run.text.ends_with(' ') {
            run.text.pop();
        }
        if !run.text.is_empty() {
            break;
        }
        runs.pop();
    }
}

/// One row as text, without its trailing blanks.
fn row_text(row: &Row) -> String {
    let mut text = String::new();
    for cell in row.cells() {
        if cell.attributes.wide_spacer || cell.attributes.leading_wide_spacer {
            continue;
        }
        text.push(cell.ch);
        if let Some(zerowidth) = &cell.zerowidth {
            text.extend(zerowidth);
        }
    }
    text.trim_end().to_string()
}

#[cfg(test)]
mod tests;
