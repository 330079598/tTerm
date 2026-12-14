//! Toasts matching `src/components/ui/toast.tsx` and `ui/toaster.tsx`.
//!
//! The dismiss timer and the newest-first order belong to the owner; this
//! module draws the viewport, reports a dismiss click and offers the stack the
//! reference `use-toast` hook keeps. [`ToastCenter`] adds the two things the
//! window's own stack does not need yet: one toast per tab, and the action
//! button `ToastAction` renders.
//!
//! [`ToastItem`] stays a plain description of one toast. The per-tab and action
//! data live on [`ToastEntry`] so the window that already builds a `ToastItem`
//! keeps working unchanged.

use std::fmt;
use std::rc::Rc;

use crate::components::icons::{CHECK_CIRCLE_2, CIRCLE_ALERT, X};
use crate::components::surface::{css_opacity, shadow_lg};
use crate::tokens::color::Hsl;
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use crate::tokens::ui_scale::UiTypography;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, FontWeight, Hsla, InteractiveElement, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px, svg,
};

const VIEWPORT_ID: &str = "toast-viewport";
/// `max-w-[380px]`, gap-2 and the 12 px inset of the React viewport.
const VIEWPORT_WIDTH: f32 = 380.0;
const VIEWPORT_INSET: f32 = 12.0;
/// The `toast_max_visible` default and the ceiling of its settings range.
const DEFAULT_MAX_VISIBLE: usize = 3;
const MAX_VISIBLE_CEILING: usize = 5;
/// The `h-8`, `px-3`, `rounded-md` and `text-sm` of React's `ToastAction`.
const ACTION_HEIGHT: f32 = 32.0;
const ACTION_PADDING: f32 = 12.0;
const ACTION_RADIUS: f32 = 6.0;
/// Tailwind's `green-700`/`green-800`, which the success variant hard-codes
/// rather than taking from the theme.
const GREEN_700: Hsl = Hsl::new(142.0, 72.0, 29.0);
const GREEN_800: Hsl = Hsl::new(143.0, 64.0, 24.0);
/// `text-green-100`, the success close button's rest colour, and the white it
/// hovers to.
const GREEN_100: Hsl = Hsl::new(141.0, 84.0, 93.0);
const WHITE: Hsl = Hsl::new(0.0, 0.0, 100.0);

/// The `variant` prop of the React toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastVariant {
    Default,
    Destructive,
    Success,
}

/// One toast. The owner assigns `id`, which names the element selectors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastItem {
    pub id: u64,
    pub variant: ToastVariant,
    pub title: String,
    pub description: Option<String>,
}

/// The click handler of a [`ToastAction`].
pub type ToastClickHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The button React's `ToastAction` renders beside a toast's text.
#[derive(Clone)]
pub struct ToastAction {
    /// The visible label, which also names the button for assistive technology.
    pub label: SharedString,
    /// Runs before the toast closes, so the action can move focus away first.
    pub on_click: ToastClickHandler,
}

impl fmt::Debug for ToastAction {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ToastAction")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// One toast plus the per-tab bookkeeping and the action the owner supplies.
#[derive(Clone, Debug)]
pub struct ToastEntry {
    pub item: ToastItem,
    /// The tab the toast speaks for. A newer toast for the same tab replaces
    /// this one instead of stacking on top of it.
    pub tab_id: Option<String>,
    /// The optional button the toast offers beside its text.
    pub action: Option<ToastAction>,
}

impl ToastEntry {
    /// A toast that belongs to no tab and offers no action.
    fn plain(item: ToastItem) -> Self {
        Self {
            item,
            tab_id: None,
            action: None,
        }
    }
}

/// The stack the owner keeps when toasts belong to tabs or offer an action.
///
/// The window's stack in `tterm-gpui` owns its auto-dismiss timers; this one stays
/// synchronous so that both the drawing code and the tests drive it, and the
/// owner schedules any dismissal itself.
#[derive(Debug)]
pub struct ToastCenter {
    /// Newest first, as the viewport draws them.
    entries: Vec<ToastEntry>,
    next_id: u64,
    /// The saved limit before it is clamped to the stack's range.
    max_visible: usize,
}

impl Default for ToastCenter {
    fn default() -> Self {
        Self::new()
    }
}

impl ToastCenter {
    /// An empty stack that shows three toasts, the reference default.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_id: 0,
            max_visible: DEFAULT_MAX_VISIBLE,
        }
    }

    /// An empty stack with a saved `toast_max_visible`, clamped on use.
    pub fn with_max_visible(max_visible: usize) -> Self {
        let mut center = Self::new();
        center.set_max_visible(max_visible);
        center
    }

    /// The toasts to draw, newest first.
    pub fn entries(&self) -> &[ToastEntry] {
        &self.entries
    }

    /// Whether the stack has nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The limit the stack actually applies, clamped to the settings range.
    pub fn max_visible(&self) -> usize {
        self.max_visible.clamp(1, MAX_VISIBLE_CEILING)
    }

    /// Applies the saved visible limit, trimming the stack when it shrank.
    pub fn set_max_visible(&mut self, max_visible: usize) {
        self.max_visible = max_visible;
        self.trim();
    }

    /// Adds a toast that belongs to no tab and offers no action.
    pub fn push(
        &mut self,
        variant: ToastVariant,
        title: impl Into<String>,
        description: Option<String>,
    ) -> u64 {
        self.insert(ToastEntry::plain(ToastItem {
            id: 0,
            variant,
            title: title.into(),
            description,
        }))
    }

    /// Adds a toast for one tab, taking down that tab's earlier toast first,
    /// as `useTerminalNotifications` does: a tab's latest news replaces its
    /// previous news instead of flooding the stack.
    pub fn push_for_tab(
        &mut self,
        tab_id: impl Into<String>,
        variant: ToastVariant,
        title: impl Into<String>,
        description: Option<String>,
        action: Option<ToastAction>,
    ) -> u64 {
        let tab_id = tab_id.into();
        self.entries
            .retain(|entry| entry.tab_id.as_deref() != Some(tab_id.as_str()));
        self.insert(ToastEntry {
            item: ToastItem {
                id: 0,
                variant,
                title: title.into(),
                description,
            },
            tab_id: Some(tab_id),
            action,
        })
    }

    /// Removes one toast and reports whether it was still visible.
    pub fn dismiss(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.item.id != id);
        self.entries.len() != before
    }

    /// Removes the toast that `tab_id` raised, if it is still up. The window
    /// calls this when the user activates or focuses that tab.
    pub fn dismiss_for_tab(&mut self, tab_id: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|entry| entry.tab_id.as_deref() != Some(tab_id));
        self.entries.len() != before
    }

    /// Numbers, stacks and trims one entry, returning its id.
    fn insert(&mut self, mut entry: ToastEntry) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        entry.item.id = id;
        self.entries.insert(0, entry);
        self.trim();
        id
    }

    /// Drops the oldest toasts past the limit; the newest stay.
    fn trim(&mut self) {
        self.entries.truncate(self.max_visible());
    }
}

/// The stack at the top right, or `None` when there is nothing to show.
///
/// `on_dismiss` is called with the item's id when its close button is pressed.
pub fn toast_viewport(
    items: &[ToastItem],
    theme: Theme,
    typography: UiTypography,
    close_label: String,
    on_dismiss: impl Fn(u64, &mut Window, &mut App) + Clone + 'static,
) -> Option<Stateful<Div>> {
    let parts = items.iter().map(ToastParts::from_item).collect();
    stack(parts, theme, typography, close_label, on_dismiss)
}

/// The stack of a [`ToastCenter`], with each toast's action button.
///
/// `on_dismiss` is called with the item's id whenever the toast's close button
/// or its action button is pressed.
pub fn toast_entries_viewport(
    entries: &[ToastEntry],
    theme: Theme,
    typography: UiTypography,
    close_label: String,
    on_dismiss: impl Fn(u64, &mut Window, &mut App) + Clone + 'static,
) -> Option<Stateful<Div>> {
    let parts = entries.iter().map(ToastParts::from_entry).collect();
    stack(parts, theme, typography, close_label, on_dismiss)
}

/// What one toast needs to draw, whichever stack it came from.
struct ToastParts<'a> {
    id: u64,
    variant: ToastVariant,
    title: &'a str,
    description: Option<&'a str>,
    action: Option<&'a ToastAction>,
}

impl<'a> ToastParts<'a> {
    fn from_item(item: &'a ToastItem) -> Self {
        Self {
            id: item.id,
            variant: item.variant,
            title: &item.title,
            description: item.description.as_deref(),
            action: None,
        }
    }

    fn from_entry(entry: &'a ToastEntry) -> Self {
        Self {
            action: entry.action.as_ref(),
            ..Self::from_item(&entry.item)
        }
    }
}

/// The viewport around a list of toasts, or `None` when the list is empty.
fn stack(
    parts: Vec<ToastParts<'_>>,
    theme: Theme,
    typography: UiTypography,
    close_label: String,
    on_dismiss: impl Fn(u64, &mut Window, &mut App) + Clone + 'static,
) -> Option<Stateful<Div>> {
    if parts.is_empty() {
        return None;
    }
    let mut viewport = div()
        .id(VIEWPORT_ID)
        .debug_selector(|| VIEWPORT_ID.to_string())
        // The owner places the viewport; it anchors to that container's top
        // right corner the way the React `fixed` viewport anchors to the window.
        .absolute()
        .top(px(VIEWPORT_INSET))
        .right(px(VIEWPORT_INSET))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .w(px(VIEWPORT_WIDTH));
    for part in parts {
        viewport = viewport.child(toast_item(
            part,
            theme,
            typography,
            &close_label,
            on_dismiss.clone(),
        ));
    }
    Some(viewport)
}

/// The fill, border, text and close-button colours of one variant.
struct ToastColors {
    /// The card's background.
    fill: Hsl,
    /// The card's border, which matches the fill on the coloured variants.
    border: Hsl,
    /// The card's text, and the status icon at full alpha.
    foreground: Hsl,
    /// The close button's X at rest.
    close: Hsla,
    /// The close button's X under the pointer.
    close_hover: Hsla,
    /// The subtle tint the close button paints under the pointer.
    close_hover_background: Hsla,
}

/// The colours of a variant.
///
/// The X takes its own colours instead of the card's text colour: GPUI paints
/// an SVG only from the colour on the SVG itself, and the close button is the
/// one control each variant draws over its own saturated fill, so it needs a
/// value that keeps its contrast there.
fn colors_for(variant: ToastVariant, theme: Theme) -> ToastColors {
    let colors = theme.colors;
    match variant {
        ToastVariant::Default => ToastColors {
            fill: colors.popover,
            border: colors.border,
            foreground: colors.popover_foreground,
            close: hsla(colors.popover_foreground, 0.7),
            close_hover: hsla(colors.popover_foreground, 1.0),
            close_hover_background: hsla(colors.popover_foreground, 0.08),
        },
        // `destructive-foreground` is near white on every shipped and library
        // theme, so it stays legible on the bright red fill where `red-300`
        // did not.
        ToastVariant::Destructive => ToastColors {
            fill: colors.destructive,
            border: colors.destructive,
            foreground: colors.destructive_foreground,
            close: hsla(colors.destructive_foreground, 0.85),
            close_hover: hsla(colors.destructive_foreground, 1.0),
            close_hover_background: hsla(colors.destructive_foreground, 0.14),
        },
        ToastVariant::Success => {
            let fill = if theme.uses_dark_variant() {
                GREEN_800
            } else {
                GREEN_700
            };
            ToastColors {
                fill,
                border: fill,
                foreground: WHITE,
                close: hsla(GREEN_100, 1.0),
                close_hover: hsla(WHITE, 1.0),
                close_hover_background: hsla(WHITE, 0.14),
            }
        }
    }
}

/// The colours React's `ToastAction` takes from its variant's group.
#[derive(Clone, Copy)]
struct ActionStyle {
    border: Hsla,
    background: Option<Hsla>,
    text: Hsla,
    hover_background: Option<Hsla>,
    weight: f32,
}

fn action_style(variant: ToastVariant, theme: Theme) -> ActionStyle {
    let colors = theme.colors;
    match variant {
        ToastVariant::Default => ActionStyle {
            border: hsla(colors.border, 1.0),
            background: None,
            text: hsla(colors.foreground, 1.0),
            hover_background: Some(hsla(colors.secondary, 1.0)),
            weight: 500.0,
        },
        ToastVariant::Destructive => ActionStyle {
            // `group-[.destructive]:border-muted/40` keeps the outline subtle
            // on the saturated fill the destructive toast uses.
            border: hsla(colors.muted, 0.4),
            background: None,
            text: hsla(colors.destructive_foreground, 1.0),
            hover_background: Some(hsla(colors.destructive_foreground, 0.12)),
            weight: 500.0,
        },
        ToastVariant::Success => ActionStyle {
            // `group-[.success]:border-transparent group-[.success]:bg-white`:
            // the white plate carries the button on the green fill.
            border: hsla(WHITE, 0.0),
            background: Some(hsla(WHITE, 1.0)),
            text: hsla(GREEN_700, 1.0),
            hover_background: Some(hsla(WHITE, 0.9)),
            weight: 600.0,
        },
    }
}

/// The `mt-0.5 size-4 shrink-0` status icon the React toaster shows for a
/// variant. The selector names the toast it belongs to.
///
/// The colour goes on the SVG itself, because GPUI paints it only from its own
/// `text.color` and never inherits one from an ancestor.
fn status_icon(id: u64, data: &'static [u8], color: Hsla) -> gpui_kit::Svg {
    let selector = format!("toast-icon-{id}");
    svg()
        .data(data)
        .size(px(16.0))
        .text_color(color)
        .mt(px(2.0))
        .flex_shrink_0()
        .debug_selector(move || selector.clone())
}

/// The X of a toast's dismiss button, `size-4` as React's `XIcon`.
///
/// Both colours belong to the SVG for the same reason as [`status_icon`]: the
/// icon cannot inherit either, and the hover rule therefore joins the button's
/// group instead of restyling a parent.
fn close_icon(id: u64, color: Hsla, hover_color: Hsla, group: SharedString) -> gpui_kit::Svg {
    let selector = format!("toast-dismiss-icon-{id}");
    svg()
        .data(X)
        .size(px(16.0))
        .text_color(color)
        .group_hover(group, move |style| style.text_color(hover_color))
        .debug_selector(move || selector.clone())
}

/// The title and description column, React's `grid gap-1`.
fn toast_text(title: &str, description: Option<&str>, typography: UiTypography) -> Div {
    let (title_size, title_line) = typography.sm();
    let mut column = div()
        .flex()
        .flex_1()
        .min_w(px(0.0))
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(title_size)
                .line_height(title_line)
                .font_weight(FontWeight(600.0))
                .child(title.to_string()),
        );
    if let Some(description) = description {
        column = column.child(description_lines(description, typography));
    }
    column
}

/// A description body. React's text layout starts a new line at every `\n`;
/// each one becomes its own row here so a startup warning keeps its shape
/// instead of collapsing into one paragraph.
fn description_lines(description: &str, typography: UiTypography) -> Div {
    let (body_size, body_line) = typography.xs();
    let lines = description.split('\n').map(|line| {
        div()
            .whitespace_normal()
            .text_size(body_size)
            .line_height(body_line)
            .opacity(css_opacity(0.9))
            .child(line.to_string())
    });
    div().flex().flex_col().gap(px(2.0)).children(lines)
}

fn toast_item(
    parts: ToastParts<'_>,
    theme: Theme,
    typography: UiTypography,
    close_label: &str,
    on_dismiss: impl Fn(u64, &mut Window, &mut App) + Clone + 'static,
) -> Stateful<Div> {
    let ToastParts {
        id,
        variant,
        title,
        description,
        action,
    } = parts;
    let colors = colors_for(variant, theme);
    let item_selector = format!("toast-item-{id}");
    let dismiss_selector = format!("toast-dismiss-{id}");
    let dismiss_group = SharedString::from(format!("toast-dismiss-{id}"));
    let close_hover_background = colors.close_hover_background;
    let close_label = close_label.to_string();
    let tooltip_label = close_label.clone();
    // The body yields to the action button, so a long description wraps
    // instead of pushing the action outside the card. The status icon sits
    // beside the text, aligned to its first line as React's `items-start`.
    let mut body = div()
        .flex()
        .flex_1()
        .min_w(px(0.0))
        .items_start()
        .gap(px(12.0));
    let status = hsla(colors.foreground, 1.0);
    body = match variant {
        ToastVariant::Success => body.child(status_icon(id, CHECK_CIRCLE_2, status)),
        ToastVariant::Destructive => body.child(status_icon(id, CIRCLE_ALERT, status)),
        ToastVariant::Default => body,
    };
    let content = body.child(toast_text(title, description, typography));
    let mut row = div()
        .id(format!("toast-item-{id}"))
        .debug_selector(move || item_selector.clone())
        .relative()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .overflow_hidden()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .p(px(16.0))
        // The close button is 24 px wide, 8 px from the right edge, so the text
        // and the action stop short of it instead of running underneath.
        .pr(px(36.0))
        .bg(hsla(colors.fill, 1.0))
        .text_color(hsla(colors.foreground, 1.0))
        .shadow(shadow_lg())
        .role(Role::Status)
        .aria_label(title.to_string())
        .child(content);
    if let Some(action) = action {
        row = row.child(action_button(
            id,
            action,
            variant,
            theme,
            typography,
            on_dismiss.clone(),
        ));
    }
    row.child(
        div()
            .id(format!("toast-dismiss-{id}"))
            .debug_selector(move || dismiss_selector.clone())
            // The button names the hover group the X joins, so a pointer over
            // the button recolours the icon even though the icon paints
            // itself.
            .group(dismiss_group.clone())
            .absolute()
            .top(px(8.0))
            .right(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .p(px(4.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(move |style| style.bg(close_hover_background))
            .role(Role::Button)
            .aria_label(close_label)
            .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
            .on_click(move |_, window, cx| on_dismiss(id, window, cx))
            .child(close_icon(
                id,
                colors.close,
                colors.close_hover,
                dismiss_group,
            )),
    )
}

/// The action button of one toast. Pressing it runs the action and takes the
/// toast down, so an action that opens another tab does not leave stale news
/// on screen.
fn action_button(
    id: u64,
    action: &ToastAction,
    variant: ToastVariant,
    theme: Theme,
    typography: UiTypography,
    on_dismiss: impl Fn(u64, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let style = action_style(variant, theme);
    let (label_size, label_line) = typography.sm();
    let selector = format!("toast-action-{id}");
    let callback = action.on_click.clone();
    let label = action.label.clone();
    div()
        .id(format!("toast-action-{id}"))
        .debug_selector(move || selector.clone())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .h(px(ACTION_HEIGHT))
        .px(px(ACTION_PADDING))
        .rounded(px(ACTION_RADIUS))
        .border(px(1.0))
        .border_color(style.border)
        .text_color(style.text)
        .text_size(label_size)
        .line_height(label_line)
        .font_weight(FontWeight(style.weight))
        .cursor_pointer()
        .when_some(style.background, |button, background| button.bg(background))
        .hover(move |button| match style.hover_background {
            Some(background) => button.bg(background),
            None => button,
        })
        .role(Role::Button)
        .aria_label(action.label.clone())
        .on_click(move |_, window, cx| {
            (callback)(window, cx);
            on_dismiss(id, window, cx);
        })
        .child(label)
}

#[cfg(test)]
mod tests;
