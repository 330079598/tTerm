//! Keyword highlight spans for the visible rows, matched and cached per line.
//!
//! The overlay mirrors `keywordHighlighter.ts` without ever touching the
//! model. It groups the visible rows into wrapped logical lines, matches the
//! compiled rules against their text and converts the accepted spans to cell
//! columns. The frame paints the result behind the text and below the
//! selection and search layers, so copying, logging and searching still see
//! the bytes the program wrote.
//!
//! Cost follows what changed, not the frame rate. A snapshot cache answers a
//! repeated frame (a blink, or a frame the view reused) in constant time, and
//! a per-line-group cache keyed on the cells' content hash means scrolling
//! over unchanged rows never runs a regex again. A view whose config carries
//! no highlight set returns the shared empty result without walking a cell.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui_kit::Context;
use tterm_terminal::keyword_highlight::{
    CompiledHighlightRule, HighlightPalette, HighlightSet, MAX_HIGHLIGHT_TEXT,
    compile_highlight_set, highlight_segments, match_highlights, read_cell_text,
};
use tterm_terminal::mode::Modes;
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::snapshot::Snapshot;

use super::TerminalView;

/// The most line groups the overlay keeps between frames.
///
/// A group is one wrapped logical line, so this holds several screens of
/// history: enough for scrolling, bounded so a long-lived session cannot grow
/// the cache without limit.
pub(crate) const MAX_CACHED_LINES: usize = 256;

/// The highlight rules a view draws with.
///
/// The default is disabled, which is what keeps a view without keyword
/// highlights at its previous per-frame cost: the overlay returns the shared
/// empty result before it reads a row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeywordHighlightPolicy {
    /// The set to match, or `None` to disable the overlay.
    pub set: Option<HighlightSet>,
    /// Whether full-screen programs on the alternate screen are colored too.
    pub alternate_screen: bool,
}

/// One highlighted run of cells in a visible row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleHighlightSpan {
    /// The first column.
    pub start: usize,
    /// The number of columns.
    pub len: usize,
    /// The text color, when the rule sets one.
    pub foreground: Option<Rgba>,
    /// The cell background, when the rule sets one.
    pub background: Option<Rgba>,
}

/// The highlight spans of one frame, one list per visible row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VisibleHighlights {
    rows: Vec<Vec<VisibleHighlightSpan>>,
}

impl VisibleHighlights {
    /// The spans of one visible row, empty for a row without a match.
    pub fn row(&self, row_index: usize) -> &[VisibleHighlightSpan] {
        self.rows.get(row_index).map_or(&[], Vec::as_slice)
    }

    /// Whether no visible row carries a highlight or a highlight background.
    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(Vec::is_empty)
    }

    /// The number of spans painted in all rows.
    pub fn span_count(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }
}

/// Maps the theme's sixteen ANSI colors to the names the rules use.
///
/// The compiled rules resolve those names to `#rrggbb`, so a theme switch has
/// to reach them through this map instead of through the cell colors.
pub fn palette_to_highlight_palette(palette: &TerminalPalette) -> HighlightPalette {
    [
        ("black", palette.black),
        ("red", palette.red),
        ("green", palette.green),
        ("yellow", palette.yellow),
        ("blue", palette.blue),
        ("magenta", palette.magenta),
        ("cyan", palette.cyan),
        ("white", palette.white),
        ("brightBlack", palette.bright_black),
        ("brightRed", palette.bright_red),
        ("brightGreen", palette.bright_green),
        ("brightYellow", palette.bright_yellow),
        ("brightBlue", palette.bright_blue),
        ("brightMagenta", palette.bright_magenta),
        ("brightCyan", palette.bright_cyan),
        ("brightWhite", palette.bright_white),
    ]
    .into_iter()
    .map(|(name, color)| (name.to_string(), color.to_hex()))
    .collect()
}

/// Parses the `#rgb`, `#rrggbb` or `#rrggbbaa` form a compiled rule carries.
///
/// The matcher resolves a rule's color through the theme parser, which emits
/// six lowercase hex digits; the other lengths are accepted so a hand-written
/// palette value still parses.
pub(crate) fn parse_hex_rgba(value: &str) -> Option<Rgba> {
    let hex = value.trim().strip_prefix('#')?;
    let pair = |index: usize| u8::from_str_radix(hex.get(index..index + 2)?, 16).ok();
    match hex.len() {
        3 => {
            let single = |index: usize| {
                let digit = u8::from_str_radix(hex.get(index..index + 1)?, 16).ok()?;
                Some(digit * 17)
            };
            Some(Rgba::rgb(single(0)?, single(1)?, single(2)?))
        }
        6 => Some(Rgba::rgb(pair(0)?, pair(2)?, pair(4)?)),
        8 => Some(Rgba::new(pair(0)?, pair(2)?, pair(4)?, pair(6)?)),
        _ => None,
    }
}

/// The ink a keyword highlight gives one column.
///
/// A span without a foreground colors only the background, so the cell keeps
/// its own color there. Spans from [`highlight_segments`] are already limited
/// to cells the program left plain.
pub(crate) fn highlight_ink(spans: &[VisibleHighlightSpan], column: usize, default: Rgba) -> Rgba {
    let mut ink = default;
    for span in spans {
        if span.start <= column
            && column < span.start.saturating_add(span.len)
            && let Some(foreground) = span.foreground
        {
            ink = foreground;
        }
    }
    ink
}

/// The spans of the rows inside one wrapped line group.
type LineSpans = Vec<Vec<VisibleHighlightSpan>>;

/// The result one snapshot version produced, so a repeated frame is free.
struct SnapshotCache {
    key: HighlightSnapshotKey,
    epoch: u64,
    highlights: Arc<VisibleHighlights>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HighlightSnapshotKey {
    content_version: u64,
    generation: u64,
    columns: usize,
    screen_lines: usize,
    display_offset: usize,
    modes: Modes,
}

/// Counters for the overlay's cache work, so a test can tell a hit from a
/// re-match without timing anything.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KeywordHighlightStats {
    /// Frames answered from the snapshot cache without reading a row.
    pub snapshot_hits: u64,
    /// Line groups answered from the per-group cache without a regex match.
    pub line_hits: u64,
    /// Line groups that were read, matched and converted.
    pub line_misses: u64,
}

/// The view's keyword highlight state: the policy, its compiled rules and the
/// caches that keep unchanged rows out of the matcher.
pub(crate) struct KeywordHighlightOverlay {
    policy: KeywordHighlightPolicy,
    compiled: Vec<CompiledHighlightRule>,
    /// Whether the user paused the overlay. The compiled rules and both
    /// caches stay untouched, so resuming costs one frame and no work.
    paused: bool,
    epoch: u64,
    empty: Arc<VisibleHighlights>,
    snapshot: Option<SnapshotCache>,
    lines: HashMap<u64, LineSpans>,
    order: VecDeque<u64>,
    stats: KeywordHighlightStats,
}

impl KeywordHighlightOverlay {
    /// Compiles `policy` against `palette`, which is empty for the default.
    pub(crate) fn new(policy: KeywordHighlightPolicy, palette: &TerminalPalette) -> Self {
        let compiled = compile(&policy, palette);
        Self {
            policy,
            compiled,
            paused: false,
            epoch: 0,
            empty: Arc::new(VisibleHighlights::default()),
            snapshot: None,
            lines: HashMap::new(),
            order: VecDeque::new(),
            stats: KeywordHighlightStats::default(),
        }
    }

    /// Pauses or resumes the overlay; returns whether the state changed.
    ///
    /// A paused overlay draws nothing, which is O(1): the compiled rules and
    /// both caches are kept, so resuming shows the same spans again without
    /// recompiling a rule or matching a line.
    pub(crate) fn set_paused(&mut self, paused: bool) -> bool {
        if self.paused == paused {
            return false;
        }
        self.paused = paused;
        true
    }

    /// Whether the user paused the overlay.
    pub(crate) fn is_paused(&self) -> bool {
        self.paused
    }

    /// Whether keyword highlighting is configured for this view at all.
    ///
    /// A pane without a rule set has nothing to pause, so the context menu
    /// hides its pause entry.
    pub(crate) fn has_rules(&self) -> bool {
        self.policy.set.is_some()
    }

    /// Installs a new policy and recompiles it; returns whether it changed.
    pub(crate) fn set_policy(
        &mut self,
        policy: KeywordHighlightPolicy,
        palette: &TerminalPalette,
    ) -> bool {
        if self.policy == policy {
            return false;
        }
        self.policy = policy;
        self.recompile(palette);
        true
    }

    /// Recompiles the current policy against `palette` and drops both caches.
    ///
    /// A theme switch changes what a rule's palette name resolves to, so the
    /// strings inside the compiled rules and every span resolved from them
    /// are stale together.
    pub(crate) fn recompile(&mut self, palette: &TerminalPalette) {
        self.compiled = compile(&self.policy, palette);
        self.epoch = self.epoch.wrapping_add(1);
        self.snapshot = None;
        self.lines.clear();
        self.order.clear();
    }

    /// Standalone overlay tests do not have a frame's row cache.
    #[cfg(test)]
    pub(crate) fn visible(&mut self, snapshot: &Snapshot) -> Arc<VisibleHighlights> {
        let keys: Vec<_> = snapshot
            .rows()
            .iter()
            .map(|row| super::row::row_hash(row.cells(), 0))
            .collect();
        self.visible_rows(snapshot, &keys)
    }

    /// The spans of the snapshot's visible rows.
    ///
    /// Fast paths return before any work: a paused overlay, no compiled
    /// rules, or an alternate screen the policy leaves alone. All three hand
    /// back the shared empty result, so a paused or disabled overlay
    /// allocates nothing.
    pub(super) fn visible_rows(
        &mut self,
        snapshot: &Snapshot,
        row_keys: &[u64],
    ) -> Arc<VisibleHighlights> {
        if self.paused || self.draws_nothing(snapshot) {
            return Arc::clone(&self.empty);
        }
        let key = HighlightSnapshotKey {
            content_version: snapshot.content_version(),
            generation: snapshot.scrollback_generation(),
            columns: snapshot.grid().columns,
            screen_lines: snapshot.grid().screen_lines,
            display_offset: snapshot.display_offset(),
            modes: snapshot.modes(),
        };
        if let Some(cached) = &self.snapshot
            && cached.key == key
            && cached.epoch == self.epoch
        {
            self.stats.snapshot_hits = self.stats.snapshot_hits.saturating_add(1);
            return Arc::clone(&cached.highlights);
        }
        let highlights = Arc::new(self.compute(snapshot, row_keys));
        self.snapshot = Some(SnapshotCache {
            key,
            epoch: self.epoch,
            highlights: Arc::clone(&highlights),
        });
        highlights
    }

    /// The counters the cache tests read; production only updates them.
    #[cfg(test)]
    pub(crate) fn stats(&self) -> KeywordHighlightStats {
        self.stats
    }

    /// How many line groups the cache holds, for the bound test.
    #[cfg(test)]
    pub(crate) fn cached_lines(&self) -> usize {
        self.lines.len()
    }

    /// Whether the overlay draws nothing for this snapshot.
    fn draws_nothing(&self, snapshot: &Snapshot) -> bool {
        self.compiled.is_empty()
            || (snapshot.modes().contains(Modes::ALT_SCREEN) && !self.policy.alternate_screen)
    }

    /// Matches every wrapped line group of the snapshot.
    fn compute(&mut self, snapshot: &Snapshot, row_keys: &[u64]) -> VisibleHighlights {
        debug_assert_eq!(row_keys.len(), snapshot.line_count());
        let lines = snapshot.line_count();
        let columns = snapshot.grid().columns.max(1);
        // A group is cut where its text would pass what the matcher reads,
        // exactly as the frontend caps a line at `MAX_HIGHLIGHT_TEXT`.
        let max_rows = (MAX_HIGHLIGHT_TEXT / columns).max(1);
        let mut rows = vec![Vec::new(); lines];
        let mut start = 0;
        while start < lines {
            let end = line_end(snapshot, start, lines, max_rows);
            for (offset, spans) in self
                .line_spans(snapshot, start, end, &row_keys[start..end])
                .into_iter()
                .enumerate()
            {
                if let Some(target) = rows.get_mut(start + offset) {
                    *target = spans;
                }
            }
            start = end;
        }
        VisibleHighlights { rows }
    }

    /// The spans of one wrapped line group, matched or taken from the cache.
    fn line_spans(
        &mut self,
        snapshot: &Snapshot,
        start: usize,
        end: usize,
        keys: &[u64],
    ) -> LineSpans {
        let key = group_key(keys, self.epoch);
        if let Some(cached) = self.lines.get(&key) {
            self.stats.line_hits = self.stats.line_hits.saturating_add(1);
            return cached.clone();
        }
        self.stats.line_misses = self.stats.line_misses.saturating_add(1);
        let spans = match_line_spans(snapshot, start, end, &self.compiled);
        self.remember(key, spans.clone());
        spans
    }

    /// Stores one group result, evicting the oldest entry past the bound.
    fn remember(&mut self, key: u64, spans: LineSpans) {
        if self.lines.len() >= MAX_CACHED_LINES
            && let Some(oldest) = self.order.pop_front()
        {
            self.lines.remove(&oldest);
        }
        self.order.push_back(key);
        self.lines.insert(key, spans);
    }
}

impl TerminalView {
    /// Pauses or resumes keyword highlighting for this view.
    ///
    /// Only a visible change asks for a frame, so a menu that re-sends the
    /// same state does not repaint. The compiled rules and their caches stay,
    /// so resuming redraws with the same spans in one frame.
    pub fn set_keyword_highlight_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        if !self.keyword_highlight.set_paused(paused) {
            return;
        }
        self.invalidate(cx);
    }

    /// Whether the user paused keyword highlighting in this view.
    pub fn is_keyword_highlight_paused(&self) -> bool {
        self.keyword_highlight.is_paused()
    }

    /// Whether this view has keyword highlighting configured.
    pub fn has_keyword_highlight(&self) -> bool {
        self.keyword_highlight.has_rules()
    }
}

/// Compiles the policy's set against the theme colors, or nothing.
fn compile(
    policy: &KeywordHighlightPolicy,
    palette: &TerminalPalette,
) -> Vec<CompiledHighlightRule> {
    policy
        .set
        .as_ref()
        .map_or_else(Vec::new, |set: &HighlightSet| {
            compile_highlight_set(set, &palette_to_highlight_palette(palette))
        })
}

/// The row after the one starting at `start`.
///
/// A row continues the previous one while the previous row's last cell is
/// flagged as wrapped; the group stops at the row cap so one long line cannot
/// read past what the matcher accepts.
fn line_end(snapshot: &Snapshot, start: usize, lines: usize, max_rows: usize) -> usize {
    let mut end = start + 1;
    while end < lines && end - start < max_rows && continues(snapshot, end - 1) {
        end += 1;
    }
    end
}

/// Whether the row's last cell continues on the next row.
fn continues(snapshot: &Snapshot, row: usize) -> bool {
    snapshot
        .row(row)
        .and_then(|row| row.cells().last())
        .is_some_and(|cell| cell.attributes.wrapline)
}

/// A content hash of the group's cells plus the overlay epoch.
///
/// The snapshot version changes on every copy, so it cannot key a group; the
/// cells' content is what decides whether the cached spans still apply. The
/// epoch changes with the compiled rules, so a palette switch cannot reuse
/// spans resolved against the old colors.
fn group_key(row_keys: &[u64], epoch: u64) -> u64 {
    let mut hasher = DefaultHasher::new();
    epoch.hash(&mut hasher);
    row_keys.hash(&mut hasher);
    hasher.finish()
}

/// Reads, matches and converts one line group.
///
/// The conversion keeps only cells the program left with the default colors,
/// so a highlighted word never covers colors the program chose itself, and
/// the resulting spans are indexed by row relative to `start`.
fn match_line_spans(
    snapshot: &Snapshot,
    start: usize,
    end: usize,
    compiled: &[CompiledHighlightRule],
) -> LineSpans {
    let cells = read_cell_text(snapshot, start, end, MAX_HIGHLIGHT_TEXT);
    let spans = match_highlights(&cells.text, compiled);
    let segments = highlight_segments(&cells, &spans);
    let mut rows = vec![Vec::new(); end.saturating_sub(start)];
    for segment in segments {
        let Some(row) = segment
            .row
            .checked_sub(start)
            .and_then(|row| rows.get_mut(row))
        else {
            continue;
        };
        row.push(VisibleHighlightSpan {
            start: segment.x,
            len: segment.width,
            foreground: segment.foreground.as_deref().and_then(parse_hex_rgba),
            background: segment.background.as_deref().and_then(parse_hex_rgba),
        });
    }
    rows
}
