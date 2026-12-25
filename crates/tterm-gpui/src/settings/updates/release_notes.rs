//! A small, safe Markdown renderer for update release notes.
//!
//! The reference page renders notes with `react-markdown` and skips raw HTML.
//! This renderer covers the blocks and inline spans release notes use, and it
//! only turns a destination that is `https`, `http` or `mailto` into a
//! clickable link: a `javascript:`, `file:` or `data:` address renders as its
//! label, so a release note can never hand the platform a dangerous URL.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

/// The callback a clickable release-note link runs.
pub type OpenUrl = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// One text run of a release note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Inline {
    /// Plain text, including any Markdown that was not a safe link.
    Text(String),
    /// An inline code span, rendered in the monospace family.
    Code(String),
    /// A link with a destination safe enough to open.
    Link { label: String, href: String },
}

/// One block of a release note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Block {
    /// A heading; the level is 1, 2 or 3.
    Heading { level: u8, text: String },
    /// A paragraph, with the lines joined by a space.
    Paragraph(String),
    /// A bullet list, one entry per item.
    Bullet(Vec<String>),
    /// A numbered list, one entry per item.
    Numbered(Vec<String>),
    /// A block quote, with its lines joined by a space.
    Quote(String),
    /// A fenced code block, with its lines kept as written.
    Code(String),
}

/// Replaces the emoji shortcodes the reference page falls back on.
///
/// `remark-emoji` already renders `:technologist:`, but an offline catalogue
/// cannot, so the one shortcode the release notes use is replaced here.
pub(crate) fn normalize_release_notes(notes: &str) -> String {
    notes.replace(":technologist:", "\u{1F9D1}\u{200D}\u{1F4BB}")
}

/// Whether a Markdown destination may become a clickable link.
///
/// The check trims the destination and ignores its case, the way
/// `isSafeMarkdownHref` does, so `  HTTPS://example.com ` is safe and
/// `javascript:alert(1)` is not.
pub(crate) fn is_safe_markdown_href(href: &str) -> bool {
    let trimmed = href.trim().to_ascii_lowercase();
    trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("mailto:")
}

/// Splits a release note into the blocks it renders.
pub(crate) fn parse_blocks(source: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
            continue;
        }
        if trimmed.starts_with("```") {
            flush_paragraph(&mut paragraph, &mut blocks);
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim().starts_with("```") {
                    break;
                }
                code.push(line);
            }
            blocks.push(Block::Code(code.join("\n")));
            continue;
        }
        if let Some((level, text)) = heading(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(Block::Heading {
                level,
                text: text.to_string(),
            });
            continue;
        }
        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            flush_paragraph(&mut paragraph, &mut blocks);
            push_list_item(&mut blocks, item.trim().to_string(), true);
            continue;
        }
        if let Some(item) = numbered_item(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            push_list_item(&mut blocks, item.trim().to_string(), false);
            continue;
        }
        if let Some(quote) = trimmed.strip_prefix("> ") {
            flush_paragraph(&mut paragraph, &mut blocks);
            push_quote(&mut blocks, quote.trim());
            continue;
        }
        paragraph.push(trimmed);
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    blocks
}

/// Splits one block's text into plain, code and link runs.
pub(crate) fn parse_inline(source: &str) -> Vec<Inline> {
    let mut spans = Vec::new();
    let mut rest = source;
    while !rest.is_empty() {
        if let Some(code) = rest.strip_prefix('`')
            && let Some(end) = code.find('`')
        {
            spans.push(Inline::Code(code[..end].to_string()));
            rest = &code[end + 1..];
            continue;
        }
        if let Some(after_bracket) = rest.strip_prefix('[')
            && let Some(label_end) = after_bracket.find("](")
        {
            let label = &after_bracket[..label_end];
            let after_label = &after_bracket[label_end + 2..];
            if let Some(url_end) = after_label.find(')') {
                push_link(&mut spans, label, &after_label[..url_end]);
                rest = &after_label[url_end + 1..];
                continue;
            }
        }
        // Plain text runs to the next marker; a marker that never closes is
        // kept as text by the branches above.
        let end = rest[1..]
            .find(['`', '['])
            .map_or(rest.len(), |index| index + 1);
        spans.push(Inline::Text(rest[..end].to_string()));
        rest = &rest[end..];
    }
    spans
}

/// Renders a release note as the muted, wrapping block the page shows.
///
/// `on_open_url` runs for a link with a safe destination; every other link
/// renders as its label. The id is the container's debug selector, and each
/// child gets a selector derived from it so a route test can find a single
/// link.
pub fn render_release_notes(
    notes: &str,
    id: &'static str,
    theme: Theme,
    typography: UiTypography,
    on_open_url: OpenUrl,
) -> Stateful<Div> {
    let colors = theme.colors;
    let mut container = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_col()
        .gap(px(6.0))
        .min_w(px(0.0))
        .text_size(typography.px(12.0))
        .line_height(typography.px(20.0))
        .text_color(hsla(colors.muted_foreground, 1.0));
    for (index, block) in parse_blocks(&normalize_release_notes(notes))
        .into_iter()
        .enumerate()
    {
        container = container.child(render_block(
            block,
            format!("{id}-block-{index}"),
            theme,
            typography,
            Rc::clone(&on_open_url),
        ));
    }
    container
}

/// Adds a paragraph's pending lines, if it has any.
fn flush_paragraph(paragraph: &mut Vec<&str>, blocks: &mut Vec<Block>) {
    if !paragraph.is_empty() {
        blocks.push(Block::Paragraph(paragraph.join(" ")));
        paragraph.clear();
    }
}

/// The heading a line names, with the number of `#` characters as its level.
fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let text = line[hashes..].strip_prefix(' ')?;
    Some((hashes as u8, text.trim()))
}

/// The item a numbered line names.
fn numbered_item(line: &str) -> Option<&str> {
    let digits = line
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let item = line[digits..].strip_prefix(". ")?;
    Some(item.trim())
}

/// Appends an item to the list above it, or starts a new list.
fn push_list_item(blocks: &mut Vec<Block>, item: String, bullet: bool) {
    match (blocks.last_mut(), bullet) {
        (Some(Block::Bullet(items)), true) => items.push(item),
        (Some(Block::Numbered(items)), false) => items.push(item),
        _ if bullet => blocks.push(Block::Bullet(vec![item])),
        _ => blocks.push(Block::Numbered(vec![item])),
    }
}

/// Continues the quote above it, or starts a new one.
fn push_quote(blocks: &mut Vec<Block>, line: &str) {
    match blocks.last_mut() {
        Some(Block::Quote(quote)) => {
            quote.push(' ');
            quote.push_str(line);
        }
        _ => blocks.push(Block::Quote(line.to_string())),
    }
}

/// Keeps a link when its destination is safe and its label as text otherwise.
fn push_link(spans: &mut Vec<Inline>, label: &str, url: &str) {
    if is_safe_markdown_href(url) {
        spans.push(Inline::Link {
            label: label.to_string(),
            href: url.trim().to_string(),
        });
    } else {
        spans.push(Inline::Text(label.to_string()));
    }
}

/// The container of one block, with its id and debug selector set.
fn block_container(prefix: &str) -> Stateful<Div> {
    let selector = prefix.to_string();
    div()
        .id(prefix.to_string())
        .debug_selector(move || selector.clone())
}

/// Renders one block with the style its kind uses.
fn render_block(
    block: Block,
    prefix: String,
    theme: Theme,
    typography: UiTypography,
    on_open_url: OpenUrl,
) -> Stateful<Div> {
    let colors = theme.colors;
    match block {
        Block::Heading { level, text } => block_container(&prefix)
            .mb(px(2.0))
            .text_size(typography.px(if level >= 3 { 13.0 } else { 14.0 }))
            .font_weight(FontWeight(if level >= 3 { 500.0 } else { 600.0 }))
            .text_color(hsla(colors.foreground, 1.0))
            .child(render_inline(
                &text,
                &prefix,
                theme,
                typography,
                &on_open_url,
            )),
        Block::Paragraph(text) => block_container(&prefix).child(render_inline(
            &text,
            &prefix,
            theme,
            typography,
            &on_open_url,
        )),
        Block::Bullet(items) => render_list(items, false, &prefix, theme, typography, &on_open_url),
        Block::Numbered(items) => {
            render_list(items, true, &prefix, theme, typography, &on_open_url)
        }
        Block::Quote(text) => block_container(&prefix)
            .border_l(px(2.0))
            .border_color(hsla(colors.border, 1.0))
            .pl(px(12.0))
            .child(render_inline(
                &text,
                &prefix,
                theme,
                typography,
                &on_open_url,
            )),
        Block::Code(text) => block_container(&prefix)
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .p(px(8.0))
            .font_family("monospace")
            .overflow_x_scroll()
            .child(text),
    }
}

/// Renders a bullet or numbered list, with a marker before each item.
fn render_list(
    items: Vec<String>,
    numbered: bool,
    prefix: &str,
    theme: Theme,
    typography: UiTypography,
    on_open_url: &OpenUrl,
) -> Stateful<Div> {
    let mut list = block_container(prefix)
        .flex()
        .flex_col()
        .gap(px(2.0))
        .pl(px(12.0));
    for (index, item) in items.into_iter().enumerate() {
        let marker = if numbered {
            format!("{}.", index + 1)
        } else {
            "\u{2022}".to_string()
        };
        list = list.child(
            div()
                .flex()
                .items_start()
                .gap(px(6.0))
                .child(div().flex_none().child(marker))
                .child(div().min_w(px(0.0)).flex_1().child(render_inline(
                    &item,
                    &format!("{prefix}-item-{index}"),
                    theme,
                    typography,
                    on_open_url,
                ))),
        );
    }
    list
}

/// Renders one text's runs, wrapping between them like inline text.
fn render_inline(
    source: &str,
    prefix: &str,
    theme: Theme,
    typography: UiTypography,
    on_open_url: &OpenUrl,
) -> Div {
    let colors = theme.colors;
    let mut row = div().flex().flex_wrap().items_center().min_w(px(0.0));
    for (index, span) in parse_inline(source).into_iter().enumerate() {
        row = match span {
            Inline::Text(text) => row.child(div().whitespace_normal().child(text)),
            Inline::Code(code) => row.child(
                div()
                    .rounded(px(3.0))
                    .bg(hsla(colors.muted, 1.0))
                    .px(px(3.0))
                    .py(px(1.0))
                    .font_family("monospace")
                    .text_size(typography.px(11.0))
                    .child(code),
            ),
            Inline::Link { label, href } => {
                let open = Rc::clone(on_open_url);
                let id = format!("{prefix}-link-{index}");
                row.child(
                    div()
                        .id(id.clone())
                        .debug_selector(move || id.clone())
                        .cursor_pointer()
                        .role(Role::Link)
                        .underline()
                        .text_color(hsla(colors.primary, 1.0))
                        .hover(|style| style.text_color(hsla(colors.foreground, 1.0)))
                        .on_click(move |_, window, cx| open(&href, window, cx))
                        .child(label)
                        .test_support(),
                )
            }
        };
    }
    row
}
