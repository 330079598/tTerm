//! A bounded line diff and its rendering for the MCP approval dialog.

use gpui_kit::AnyElement;
use tterm_ui::tokens::theme::Theme;

use super::dialog::{code_section, notice};
use super::escape::visible_text;

/// How one line appears in the diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiffKind {
    /// An unchanged line shown for context.
    Context,
    /// A line present only in the new text.
    Added,
    /// A line present only in the previous text.
    Removed,
}

/// One rendered line of a line diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiffLine {
    /// Whether the line is context, added or removed.
    pub kind: DiffKind,
    /// The raw line text without its line terminator.
    pub text: String,
}

/// The bounded result of comparing two texts line by line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LineDiff {
    /// The diff lines in display order.
    pub lines: Vec<DiffLine>,
    /// Whether more lines exist beyond the display bound.
    pub truncated: bool,
}

/// Unchanged lines kept around each change.
const CONTEXT_LINES: usize = 3;
/// Largest number of diff lines returned.
const MAX_DIFF_LINES: usize = 2000;
/// Largest LCS table before falling back to a remove-all/add-all diff.
const LCS_CELL_LIMIT: usize = 250_000;

struct DiffBuilder {
    lines: Vec<DiffLine>,
    truncated: bool,
}

impl DiffBuilder {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            truncated: false,
        }
    }

    fn push(&mut self, kind: DiffKind, text: &str) {
        if self.truncated {
            return;
        }
        if self.lines.len() >= MAX_DIFF_LINES {
            self.truncated = true;
            return;
        }
        self.lines.push(DiffLine {
            kind,
            text: text.to_string(),
        });
    }

    fn finish(self) -> LineDiff {
        LineDiff {
            lines: self.lines,
            truncated: self.truncated,
        }
    }
}

fn lcs_diff(old: &[&str], new: &[&str], builder: &mut DiffBuilder) {
    let cols = new.len() + 1;
    let mut table = vec![0u32; (old.len() + 1) * cols];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i * cols + j] = if old[i] == new[j] {
                table[(i + 1) * cols + (j + 1)] + 1
            } else {
                table[(i + 1) * cols + j].max(table[i * cols + (j + 1)])
            };
        }
    }
    let mut i = 0;
    let mut j = 0;
    while i < old.len() && j < new.len() && !builder.truncated {
        if old[i] == new[j] {
            builder.push(DiffKind::Context, old[i]);
            i += 1;
            j += 1;
        } else if table[(i + 1) * cols + j] >= table[i * cols + (j + 1)] {
            builder.push(DiffKind::Removed, old[i]);
            i += 1;
        } else {
            builder.push(DiffKind::Added, new[j]);
            j += 1;
        }
    }
    while i < old.len() && !builder.truncated {
        builder.push(DiffKind::Removed, old[i]);
        i += 1;
    }
    while j < new.len() && !builder.truncated {
        builder.push(DiffKind::Added, new[j]);
        j += 1;
    }
}

/// Computes a line diff between two texts with bounded context and output size.
pub(crate) fn line_diff(previous: &str, next: &str) -> LineDiff {
    let old: Vec<&str> = previous.lines().collect();
    let new: Vec<&str> = next.lines().collect();
    if old == new {
        return LineDiff::default();
    }
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.len().saturating_sub(prefix)
        && suffix < new.len().saturating_sub(prefix)
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_mid = &old[prefix..old.len() - suffix];
    let new_mid = &new[prefix..new.len() - suffix];
    let mut builder = DiffBuilder::new();
    let context_start = prefix.saturating_sub(CONTEXT_LINES);
    for line in &old[context_start..prefix] {
        builder.push(DiffKind::Context, line);
    }
    if old_mid.len().saturating_mul(new_mid.len()) <= LCS_CELL_LIMIT {
        lcs_diff(old_mid, new_mid, &mut builder);
    } else {
        for line in old_mid {
            builder.push(DiffKind::Removed, line);
        }
        for line in new_mid {
            builder.push(DiffKind::Added, line);
        }
    }
    let suffix_start = old.len() - suffix;
    let suffix_end = suffix_start + suffix.min(CONTEXT_LINES);
    for line in &old[suffix_start..suffix_end] {
        builder.push(DiffKind::Context, line);
    }
    builder.finish()
}

/// Renders the expandable diff body with control characters shown visibly.
pub(crate) fn diff_section(
    theme: Theme,
    label: &str,
    no_changes: &str,
    truncated_label: &str,
    previous: &str,
    next: &str,
) -> AnyElement {
    let diff = line_diff(previous, next);
    if diff.lines.is_empty() {
        return notice(theme, "mcp-approval-no-diff", no_changes);
    }
    let mut rendered = String::new();
    for line in &diff.lines {
        let prefix = match line.kind {
            DiffKind::Context => " ",
            DiffKind::Added => "+",
            DiffKind::Removed => "-",
        };
        rendered.push_str(prefix);
        rendered.push_str(&visible_text(&line.text));
        rendered.push('\n');
    }
    if diff.truncated {
        rendered.push_str(truncated_label);
        rendered.push('\n');
    }
    code_section(
        theme,
        "mcp-approval-diff",
        label,
        rendered.trim_end_matches('\n'),
    )
}
