//! The icon-only actions at the right end of the title bar.
//!
//! React draws these with `tab-action` and `settings-button`; `layout.css`
//! gives them a 28 by 28 hit area, the `--radius` corners, a muted 16 px
//! icon and a muted background under the pointer. The localized label
//! stays in the accessible name and the hover tooltip, so no action widens
//! with its translation.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Div, Hsla, InteractiveElement, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, div, px,
};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::icon;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

/// The hit area React gives one title-bar action in `layout.css`.
pub(crate) const ACTION_SIZE: f32 = 28.0;
/// The logical size of a title-bar glyph.
pub(crate) const ACTION_ICON_SIZE: f32 = 16.0;
/// React's `--radius`, shared by `.tab-action` and `.settings-button`.
const ACTION_RADIUS: f32 = 4.0;

/// Builds one title-bar action. The caller attaches its click handler, and
/// the localized `label` becomes the accessible name, its description and
/// the hover tooltip.
pub(crate) fn action_button(
    id: &'static str,
    label: impl Into<SharedString>,
    icon_data: &'static [u8],
    theme: Theme,
) -> Stateful<Div> {
    action_button_with_state(id, label, icon_data, theme, ActionButtonState::default())
}

/// The visual state of a title-bar action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ActionButtonState {
    /// Whether the surface the action controls is currently showing.
    pub(crate) active: bool,
    /// Whether the action cannot run in the current state.
    pub(crate) disabled: bool,
}

/// Builds one title-bar action in an active or disabled state.
///
/// An active button keeps a tinted background and the foreground icon colour.
/// A disabled button dims its icon and draws no hover background or pointer
/// cursor; the caller attaches no click handler.
pub(crate) fn action_button_with_state(
    id: &'static str,
    label: impl Into<SharedString>,
    icon_data: &'static [u8],
    theme: Theme,
    state: ActionButtonState,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let tooltip_label = label.clone();
    let muted: Hsla = hsla(theme.colors.muted_foreground, 1.0);
    let foreground: Hsla = hsla(theme.colors.foreground, 1.0);
    let icon_color = if state.active && !state.disabled {
        foreground
    } else {
        muted
    };
    let group = SharedString::from(id);
    let mut button = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .group(group.clone())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(ACTION_SIZE))
        .rounded(px(ACTION_RADIUS))
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_description(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx));
    let glyph = icon(icon_data, icon_color, ACTION_ICON_SIZE);
    if state.disabled {
        button = button.opacity(0.4).child(glyph);
        return button;
    }
    if state.active {
        button = button.bg(hsla(theme.colors.muted, 1.0));
    } else {
        button = button.hover(move |style| style.bg(hsla(theme.colors.muted, 1.0)));
    }
    let glyph = glyph.group_hover(group, move |style| style.text_color(foreground));
    button.cursor_pointer().action_glyph(glyph, icon_data)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Context, IntoElement, ParentElement, Pixels, Render, Size, Styled, TestAppContext,
        VisualTestContext, Window, div, px,
    };
    use tterm_ui::components::icons::{COMMAND_CARDS, SERVER, SETTINGS, WAYPOINTS};

    use super::{ACTION_SIZE, ActionButtonState, action_button, action_button_with_state};
    use crate::app_window::config::MIN_WIDTH;
    use crate::app_window::theme::default_theme;

    /// Title-bar actions with different durations and hit areas.
    const ACTIONS: [(&str, &[u8]); 4] = [
        ("titlebar-action-tunnels", WAYPOINTS),
        ("titlebar-action-settings", SETTINGS),
        ("saved-connections-open", SERVER),
        ("command-library-open", COMMAND_CARDS),
    ];
    /// The gap `Prototype::render` puts between the title-bar tools.
    const GAP: f32 = 4.0;

    #[derive(Default)]
    struct Row {
        renders: Rc<Cell<usize>>,
    }

    impl Render for Row {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            let theme = default_theme().ui;
            div()
                .w_full()
                .flex()
                .items_center()
                .child(action_button_with_state(
                    "unavailable",
                    "Unavailable",
                    WAYPOINTS,
                    theme,
                    ActionButtonState {
                        active: false,
                        disabled: true,
                    },
                ))
                .child(div().flex_1())
                .child(
                    div().flex().items_center().gap(px(GAP)).children(
                        ACTIONS.map(|(id, icon)| action_button(id, "action", icon, theme)),
                    ),
                )
        }
    }

    fn layout_at(visual: &mut VisualTestContext, width: Pixels) {
        visual.simulate_resize(Size::new(width, px(240.0)));
        visual.update(|window, cx| window.render_frame(cx));
        let mut previous_right = None;
        for (id, _) in ACTIONS {
            let bounds = visual
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("{id} should be laid out"));
            assert_eq!(bounds.size.width, px(ACTION_SIZE), "{id} width");
            assert_eq!(bounds.size.height, px(ACTION_SIZE), "{id} height");
            if let Some(right) = previous_right {
                assert_eq!(bounds.left(), right + px(GAP), "{id} follows the row");
            }
            previous_right = Some(bounds.right());
        }
        let last = visual
            .debug_bounds(ACTIONS[ACTIONS.len() - 1].0)
            .expect("the last action is laid out");
        assert!(
            (last.right() - width).abs() <= px(0.5),
            "the row ends at the window edge: width {width:?}, right {:?}",
            last.right()
        );
    }

    #[gpui_kit::test]
    fn the_actions_keep_the_layout_css_hit_size_at_the_minimum_width(cx: &mut TestAppContext) {
        let (_, visual) = cx.add_window_view(|_, _| Row::default());
        visual.update(|window, cx| window.render_frame(cx));
        let window_width = visual.update(|window, _| window.bounds().size.width);
        layout_at(visual, window_width);
        layout_at(visual, px(MIN_WIDTH));
    }

    #[gpui_kit::test]
    fn only_enabled_actions_start_their_own_hover_animation(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let row = Row::default();
        let renders = row.renders.clone();
        let (_, visual) = cx.add_window_view(|_, _| row);
        visual.run_until_parked();
        let hover = |visual: &mut VisualTestContext, id: &'static str| {
            let center = visual.debug_bounds(id).unwrap().center();
            visual.simulate_mouse_move(center, None, Default::default());
        };
        let repaints = |visual: &mut VisualTestContext, ms| {
            let before = renders.get();
            visual.executor().advance_clock(Duration::from_millis(ms));
            // The test window has no display link to deliver the pending refresh.
            visual.update(|window, cx| window.simulate_next_frame(cx));
            visual.run_until_parked();
            renders.get() > before
        };
        hover(visual, "unavailable");
        assert!(!repaints(visual, 40));
        hover(visual, ACTIONS[0].0);
        assert!(repaints(visual, 30));
        hover(visual, ACTIONS[1].0);
        // The gear must still be turning after the first button settles.
        assert!(repaints(visual, 295));
        assert!(repaints(visual, 30));
        hover(visual, ACTIONS[0].0);
        hover(visual, ACTIONS[1].0);
        hover(visual, "unavailable");
        repaints(visual, 400);
        assert!(!repaints(visual, 50));
        for id in ["saved-connections-open", "command-library-open"] {
            let bounds = visual.debug_bounds(id).unwrap();
            hover(visual, id);
            assert!(repaints(visual, 40));
            assert_eq!(visual.debug_bounds(id).unwrap(), bounds);
            hover(visual, "unavailable");
            repaints(visual, 340);
            assert!(!repaints(visual, 50));
        }
    }
}
