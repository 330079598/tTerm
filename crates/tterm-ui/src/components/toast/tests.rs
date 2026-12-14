//! The stack, the colours and the drawn slots of the toast viewport.

use super::*;
use crate::tokens::palette::{DARK, LIGHT};
use gpui_kit::{
    Context, IntoElement, Modifiers, Render, TestAppContext, VisualTestContext, Window,
};
use std::cell::Cell;

/// Every variant, so a new one cannot slip past the colour tests.
const VARIANTS: [ToastVariant; 3] = [
    ToastVariant::Default,
    ToastVariant::Destructive,
    ToastVariant::Success,
];

/// Both themes a toast is drawn in.
const THEMES: [Theme; 2] = [DARK, LIGHT];

fn titles(center: &ToastCenter) -> Vec<&str> {
    center
        .entries()
        .iter()
        .map(|entry| entry.item.title.as_str())
        .collect()
}

#[test]
fn an_empty_stack_draws_nothing() {
    let viewport = toast_viewport(
        &[],
        DARK,
        UiTypography::default(),
        "Close".into(),
        |_, _, _| {},
    );
    assert!(viewport.is_none());
    let entries = toast_entries_viewport(
        &[],
        DARK,
        UiTypography::default(),
        "Close".into(),
        |_, _, _| {},
    );
    assert!(entries.is_none());
}

#[test]
fn variants_use_the_stylesheet_colours() {
    let destructive = colors_for(ToastVariant::Destructive, DARK);
    assert_eq!(destructive.fill, DARK.colors.destructive);
    assert_eq!(destructive.border, DARK.colors.destructive);
    assert_eq!(destructive.foreground, DARK.colors.destructive_foreground);
    assert_eq!(
        destructive.close,
        hsla(DARK.colors.destructive_foreground, 0.85)
    );
    assert_eq!(
        destructive.close_hover,
        hsla(DARK.colors.destructive_foreground, 1.0)
    );
    // The library and custom themes declare their own destructive foreground,
    // so the X follows it instead of a fixed red.
    let destructive_light = colors_for(ToastVariant::Destructive, LIGHT);
    assert_eq!(destructive_light.fill, LIGHT.colors.destructive);
    assert_eq!(
        destructive_light.close,
        hsla(LIGHT.colors.destructive_foreground, 0.85)
    );

    let default = colors_for(ToastVariant::Default, DARK);
    assert_eq!(default.fill, DARK.colors.popover);
    assert_eq!(default.border, DARK.colors.border);
    assert_eq!(default.foreground, DARK.colors.popover_foreground);
    assert_eq!(default.close, hsla(DARK.colors.popover_foreground, 0.7));
    assert_eq!(
        default.close_hover,
        hsla(DARK.colors.popover_foreground, 1.0)
    );

    let success = colors_for(ToastVariant::Success, DARK);
    assert_eq!(success.fill, GREEN_800);
    assert_eq!(success.border, GREEN_800);
    assert_eq!(success.foreground, WHITE);
    assert_eq!(success.close, hsla(GREEN_100, 1.0));
    assert_eq!(success.close_hover, hsla(WHITE, 1.0));
    let light = colors_for(ToastVariant::Success, LIGHT);
    assert_eq!(light.fill, GREEN_700);
    assert_eq!(light.border, GREEN_700);
}

#[test]
fn every_variant_draws_a_visible_close_icon() {
    for theme in THEMES {
        for variant in VARIANTS {
            let colors = colors_for(variant, theme);
            let mut icon = close_icon(
                1,
                colors.close,
                colors.close_hover,
                SharedString::from("toast-dismiss-1"),
            );
            // GPUI paints an SVG only when the SVG itself carries a text
            // colour, so the X must set one for every variant.
            let painted = icon.style().text.color;
            assert_eq!(
                painted,
                Some(colors.close),
                "{variant:?} on {} starts the X at its close colour",
                theme.id
            );
            let color = painted.expect("the X has a colour");
            assert!(
                color.a > 0.0,
                "{variant:?} on {} does not draw the X fully transparent",
                theme.id
            );
            assert!(
                colors.close_hover.a > 0.0,
                "{variant:?} on {} does not hover the X to transparent",
                theme.id
            );
        }
    }
}

#[test]
fn the_status_icons_draw_in_the_variants_foreground() {
    for theme in THEMES {
        for (variant, data) in [
            (ToastVariant::Success, CHECK_CIRCLE_2),
            (ToastVariant::Destructive, CIRCLE_ALERT),
        ] {
            let colors = colors_for(variant, theme);
            let expected = hsla(colors.foreground, 1.0);
            let mut icon = status_icon(1, data, expected);
            let painted = icon.style().text.color;
            assert_eq!(
                painted,
                Some(expected),
                "{variant:?} on {} draws its status icon in the foreground",
                theme.id
            );
            let color = painted.expect("the status icon has a colour");
            assert!(
                color.a > 0.0,
                "{variant:?} on {} does not draw the icon fully transparent",
                theme.id
            );
        }
    }
}

#[test]
fn pushing_for_a_tab_replaces_that_tabs_earlier_toast() {
    let mut center = ToastCenter::new();
    let other = center.push(ToastVariant::Success, "elsewhere", None);
    let first = center.push_for_tab(
        "tab-a",
        ToastVariant::Default,
        "first",
        Some("details".into()),
        None,
    );
    let second = center.push_for_tab("tab-a", ToastVariant::Destructive, "second", None, None);

    assert!(second > first);
    assert_eq!(titles(&center), ["second", "elsewhere"]);
    assert_eq!(center.entries()[0].item.id, second);
    assert_eq!(center.entries()[0].tab_id.as_deref(), Some("tab-a"));
    assert_eq!(center.entries()[1].item.id, other);
    assert!(center.entries().iter().all(|entry| entry.item.id != first));
}

#[test]
fn the_limit_drops_the_oldest_toasts_as_the_window_does() {
    let mut center = ToastCenter::with_max_visible(2);
    center.push_for_tab("tab-a", ToastVariant::Default, "one", None, None);
    center.push_for_tab("tab-b", ToastVariant::Default, "two", None, None);
    center.push_for_tab("tab-c", ToastVariant::Default, "three", None, None);
    assert_eq!(titles(&center), ["three", "two"]);

    center.set_max_visible(99);
    assert_eq!(center.max_visible(), MAX_VISIBLE_CEILING);
    assert_eq!(center.entries().len(), 2);
}

#[test]
fn dismissing_a_tab_leaves_the_other_toasts_alone() {
    let mut center = ToastCenter::new();
    let plain = center.push(ToastVariant::Default, "plain", None);
    center.push_for_tab("tab-a", ToastVariant::Default, "a", None, None);
    center.push_for_tab("tab-b", ToastVariant::Default, "b", None, None);

    assert!(center.dismiss_for_tab("tab-a"));
    assert_eq!(titles(&center), ["b", "plain"]);
    assert_eq!(center.entries()[1].item.id, plain);
    // A tab without a toast, and a toast that belongs to no tab, stay put.
    assert!(!center.dismiss_for_tab("tab-a"));
    assert_eq!(center.entries().len(), 2);
}

struct Probe {
    center: ToastCenter,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let probe = cx.entity().downgrade();
        div()
            .size_full()
            .relative()
            .children(toast_entries_viewport(
                self.center.entries(),
                DARK,
                UiTypography::default(),
                "Close".to_string(),
                move |id, _window, cx| {
                    let _ = probe.update(cx, |probe, cx| {
                        if probe.center.dismiss(id) {
                            cx.notify();
                        }
                    });
                },
            ))
    }
}

fn redraw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui_kit::test]
fn the_action_button_runs_its_callback_and_dismisses_the_toast(cx: &mut TestAppContext) {
    let clicks = Rc::new(Cell::new(0));
    let mut center = ToastCenter::new();
    let counter = clicks.clone();
    let id = center.push_for_tab(
        "tab-a",
        ToastVariant::Default,
        "Build finished",
        Some("The build succeeded.".into()),
        Some(ToastAction {
            label: "Show tab".into(),
            on_click: Rc::new(move |_, _| counter.set(counter.get() + 1)),
        }),
    );
    let (probe, visual) = cx.add_window_view(move |_window, _cx| Probe { center });
    visual.update(|window, _| window.activate_window());
    redraw(visual);

    // `debug_bounds` only looks selectors up by a static name, so the
    // test interns the one this toast's action button was given.
    let selector: &'static str = Box::leak(format!("toast-action-{id}").into_boxed_str());
    let bounds = visual
        .debug_bounds(selector)
        .expect("the action button is drawn");
    visual.simulate_click(bounds.center(), Modifiers::default());
    redraw(visual);

    visual.read(|cx| {
        assert_eq!(clicks.get(), 1, "the action callback ran once");
        assert!(probe.read(cx).center.is_empty(), "the toast went away");
    });
}

#[gpui_kit::test]
fn only_success_and_destructive_toasts_draw_a_status_icon(cx: &mut TestAppContext) {
    let mut center = ToastCenter::new();
    let plain = center.push(ToastVariant::Default, "Note", None);
    let success = center.push(
        ToastVariant::Success,
        "Saved",
        Some("Wrote settings.".into()),
    );
    let destructive = center.push(
        ToastVariant::Destructive,
        "Startup warning",
        Some("The first line.\nAnd the second.".into()),
    );
    let (_, visual) = cx.add_window_view(move |_window, _cx| Probe { center });
    visual.update(|window, _| window.activate_window());
    redraw(visual);

    for (id, drawn) in [(success, true), (destructive, true), (plain, false)] {
        let selector: &'static str = Box::leak(format!("toast-icon-{id}").into_boxed_str());
        assert_eq!(
            visual.debug_bounds(selector).is_some(),
            drawn,
            "toast-icon-{id} is drawn: {drawn}"
        );
    }
}

#[gpui_kit::test]
fn a_toast_without_an_action_draws_no_button(cx: &mut TestAppContext) {
    let mut center = ToastCenter::new();
    let id = center.push(ToastVariant::Success, "Saved", None);
    let (_, visual) = cx.add_window_view(move |_window, _cx| Probe { center });
    visual.update(|window, _| window.activate_window());
    redraw(visual);
    let selector: &'static str = Box::leak(format!("toast-action-{id}").into_boxed_str());
    assert!(visual.debug_bounds(selector).is_none());
    let close: &'static str = Box::leak(format!("toast-dismiss-{id}").into_boxed_str());
    assert!(visual.debug_bounds(close).is_some());
}

#[gpui_kit::test]
fn every_variant_dismisses_from_its_close_button(cx: &mut TestAppContext) {
    let mut center = ToastCenter::new();
    let plain = center.push(ToastVariant::Default, "Note", None);
    let success = center.push(
        ToastVariant::Success,
        "Saved",
        Some("Wrote settings.".into()),
    );
    let destructive = center.push(
        ToastVariant::Destructive,
        "Startup warning",
        Some("The first line.\nAnd the second.".into()),
    );
    let (probe, visual) = cx.add_window_view(move |_window, _cx| Probe { center });
    visual.update(|window, _| window.activate_window());
    redraw(visual);

    // Newest first, the order the viewport draws them in, so each click leaves
    // the cards above the one it closes where they were.
    for (variant, id) in [
        (ToastVariant::Destructive, destructive),
        (ToastVariant::Success, success),
        (ToastVariant::Default, plain),
    ] {
        let selector: &'static str = Box::leak(format!("toast-dismiss-{id}").into_boxed_str());
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the {variant:?} toast draws its close button"));
        visual.simulate_click(bounds.center(), Modifiers::default());
        redraw(visual);
        visual.read(|cx| {
            assert!(
                probe
                    .read(cx)
                    .center
                    .entries()
                    .iter()
                    .all(|entry| entry.item.id != id),
                "the {variant:?} toast is gone after its close button is clicked"
            );
        });
    }
    visual.read(|cx| {
        assert!(
            probe.read(cx).center.is_empty(),
            "every close button took its toast down"
        );
    });
}
