//! The colour modes, the state transitions and the painted row and panel.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Context, Focusable as _, IntoElement, MouseButton, ParentElement as _, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, div,
};
use tterm_core::theme::editor_colors::{create_terminal_suggestions, create_theme_suggestions};
use tterm_terminal::theme::{PaletteText, ThemeColors};
use tterm_ui::tokens::palette::DARK;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::*;

/// The row prefix every painted selector starts with in these tests.
const ID: &str = "theme-color-background";

fn labels() -> ColorPickerLabels {
    ColorPickerLabels {
        open: "Open Background color picker".to_string(),
        hue: "Hue".to_string(),
        saturation_lightness: "Saturation and lightness".to_string(),
        theme_colors: "Theme colors".to_string(),
        text_on_color: "Text on this color:".to_string(),
        done: "Done".to_string(),
        cancel: "Cancel".to_string(),
    }
}

fn props(mode: ColorValueMode) -> ColorPickerProps {
    ColorPickerProps {
        id: ID.to_string(),
        label: "Background".to_string(),
        token: Some("--background".to_string()),
        description: Some("The page behind every surface.".to_string()),
        placeholder: "0 0% 0%".to_string(),
        mode,
        labels: labels(),
        suggestions: vec![
            "#79d8ff".to_string(),
            "#ff0000".to_string(),
            "#00ff00".to_string(),
        ],
        theme: DARK,
        typography: UiTypography::for_scale(100),
        disabled: false,
    }
}

struct Host {
    picker: Entity<ColorPicker>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.picker.clone())
    }
}

fn open_window<'a>(
    cx: &'a mut TestAppContext,
    mode: ColorValueMode,
    value: &str,
) -> (Entity<ColorPicker>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let mut built = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let picker = cx.new(|cx| ColorPicker::new(props(mode), value, window, cx));
        built = Some(picker.clone());
        Host { picker }
    });
    (built.expect("the picker is built with the window"), visual)
}

fn bounds(visual: &mut VisualTestContext, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
    let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.debug_bounds(selector)
}

fn click(visual: &mut VisualTestContext, id: &str) -> bool {
    let Some(target) = bounds(visual, id) else {
        return false;
    };
    let center = target.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
    true
}

#[test]
fn the_modes_spell_and_validate_a_colour_the_way_the_editor_stores_it() {
    assert_eq!(
        ColorValueMode::UiHsl.format_hex("#79d8ff").as_deref(),
        Some("197 100% 74%")
    );
    assert_eq!(
        ColorValueMode::TininalHex.format_hex("#79D8FF").as_deref(),
        Some("#79d8ff")
    );
    assert_eq!(
        ColorValueMode::UiHsl.normalize("220 13% 12%").as_deref(),
        Some("220 13% 12%")
    );
    assert_eq!(ColorValueMode::UiHsl.normalize("#79d8ff"), None);
    assert_eq!(
        ColorValueMode::TininalHex.normalize("#ABC").as_deref(),
        Some("#aabbcc")
    );
    assert_eq!(ColorValueMode::TininalHex.normalize("220 13% 12%"), None);
    assert_eq!(ColorValueMode::TininalHex.normalize("not a colour"), None);
}

#[test]
fn the_hsl_token_formats_from_the_slider_position() {
    let parts = HslParts {
        h: 120.0,
        s: 50.0,
        l: 50.0,
    };
    assert_eq!(ColorValueMode::UiHsl.format_hsl(parts), "120 50% 50%");
    assert_eq!(ColorValueMode::TininalHex.format_hsl(parts), "#40bf40");
}

#[test]
fn the_suggestion_lists_come_from_the_shared_colour_helpers() {
    let colors = ThemeColors::dark_default();
    let terminal = PaletteText {
        background: "220 13% 12%".to_string(),
        foreground: "#d7dde8".to_string(),
        blue: "#6aaeff".to_string(),
        ..PaletteText::default()
    };

    assert_eq!(
        suggestions_for(ColorValueMode::UiHsl, &colors, &terminal),
        create_theme_suggestions(&colors)
    );
    assert_eq!(
        suggestions_for(ColorValueMode::TininalHex, &colors, &terminal),
        create_terminal_suggestions(&colors, &terminal)
    );
    assert!(SUGGESTION_LIMIT >= create_terminal_suggestions(&colors, &terminal).len());
}

#[test]
fn hex_values_need_three_or_six_digits() {
    for value in ["#abc", "abcdef", "#AABBCC", " abc "] {
        assert!(is_hex_color(value), "{value:?}");
    }
    for value in ["", "#ab", "#abcdef0", "#gggggg", "rgb(1, 2, 3)"] {
        assert!(!is_hex_color(value), "{value:?}");
    }
}

#[gpui_kit::test]
fn the_area_rebuilds_the_token_and_the_hex_side_by_side(cx: &mut TestAppContext) {
    let (picker, _visual) = open_window(cx, ColorValueMode::TininalHex, "#ff0000");

    cx.update(|cx| {
        picker.update(cx, |picker, cx| {
            picker.set_hsl([120, 100, 50], cx);
            assert_eq!(picker.value(), "#00ff00");
            assert_eq!(picker.hsl().h, 120.0);

            picker.set_hsl([120, 50, 50], cx);
            assert_eq!(picker.value(), "#40bf40");

            picker.set_hsl([120, 50, -10], cx);
            assert_eq!(picker.value(), "#000000", "the position is clamped");
        });
    });
}

#[gpui_kit::test]
fn dragging_the_plane_previews_live_and_cancel_restores(cx: &mut TestAppContext) {
    let (picker, visual) = open_window(cx, ColorValueMode::UiHsl, "0 100% 50%");
    visual.update(|window, cx| window.render_frame(cx));
    let changes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = changes.clone();
    visual.update(|_, cx| {
        cx.subscribe(&picker, move |_, event: &ColorChanged, _| {
            seen.borrow_mut().push(event.0.clone());
        })
        .detach();
    });

    assert!(click(visual, &format!("{ID}-swatch")));
    let plane = bounds(visual, &format!("{ID}-plane")).expect("the plane is laid out");
    let bottom_left = gpui_kit::point(plane.left(), plane.bottom());
    visual.simulate_mouse_down(plane.center(), MouseButton::Left, Default::default());
    visual.simulate_mouse_move(bottom_left, Some(MouseButton::Left), Default::default());
    visual.simulate_mouse_up(bottom_left, MouseButton::Left, Default::default());
    visual.run_until_parked();

    let value = visual.update(|_, cx| picker.read(cx).value().to_string());
    assert_eq!(value, "0 0% 0%", "the drag ends at the plane's bottom-left");
    assert!(
        changes.borrow().len() >= 2,
        "every drag step previews: {:?}",
        changes.borrow()
    );

    assert!(click(visual, &format!("{ID}-cancel")));
    let value = visual.update(|_, cx| picker.read(cx).value().to_string());
    assert_eq!(value, "0 100% 50%");
}

#[gpui_kit::test]
fn a_suggestion_swatch_selects_its_own_colour(cx: &mut TestAppContext) {
    let (picker, _visual) = open_window(cx, ColorValueMode::UiHsl, "220 13% 12%");

    cx.update(|cx| {
        picker.update(cx, |picker, cx| {
            picker.open_picker(cx);
            picker.select_hex("#00ff00", cx);
            assert_eq!(picker.value(), "120 100% 50%");
            assert_eq!(picker.hex().as_deref(), Some("#00ff00"));
            assert_eq!(picker.hsl().h, 120.0);
            assert_eq!(picker.hsl().s, 100.0);
            assert_eq!(picker.hsl().l, 50.0);
            assert!(picker.is_open(), "a swatch keeps the panel open");
        });
    });
}

#[gpui_kit::test]
fn the_hex_field_waits_for_a_complete_colour(cx: &mut TestAppContext) {
    let (picker, _visual) = open_window(cx, ColorValueMode::UiHsl, "220 13% 12%");

    cx.update(|cx| {
        picker.update(cx, |picker, cx| {
            picker.accept_hex("#ff", cx);
            assert_eq!(picker.value(), "220 13% 12%", "partial hex is ignored");

            picker.accept_hex("#ff0000", cx);
            assert_eq!(picker.value(), "0 100% 50%");
            assert_eq!(picker.hsl().h, 0.0);
            assert_eq!(picker.hsl().s, 100.0);
        });
    });
}

#[gpui_kit::test]
fn an_invalid_token_keeps_the_last_colour(cx: &mut TestAppContext) {
    let (picker, _visual) = open_window(cx, ColorValueMode::UiHsl, "220 13% 12%");

    cx.update(|cx| {
        picker.update(cx, |picker, cx| {
            picker.accept_token("not a colour", cx);
            assert_eq!(picker.value(), "220 13% 12%");
            assert_eq!(picker.draft(), "not a colour");
            assert!(picker.is_invalid());

            picker.accept_token("210 40% 50%", cx);
            assert_eq!(picker.value(), "210 40% 50%");
            assert!(!picker.is_invalid());
        });
    });
}

#[gpui_kit::test]
fn cancel_restores_the_value_the_picker_opened_on(cx: &mut TestAppContext) {
    let (picker, _visual) = open_window(cx, ColorValueMode::UiHsl, "220 13% 12%");

    cx.update(|cx| {
        picker.update(cx, |picker, cx| {
            picker.open_picker(cx);
            picker.select_hex("#ff0000", cx);
            assert_eq!(picker.value(), "0 100% 50%");

            picker.cancel(cx);
            assert_eq!(picker.value(), "220 13% 12%");
            assert!(!picker.is_open());
            assert!(!picker.is_invalid());
        });
    });
}

#[gpui_kit::test]
fn done_keeps_the_live_edits_in_the_canonical_spelling(cx: &mut TestAppContext) {
    let (picker, _visual) = open_window(cx, ColorValueMode::TininalHex, "#ff0000");

    cx.update(|cx| {
        picker.update(cx, |picker, cx| {
            picker.open_picker(cx);
            picker.accept_token("#ABC", cx);
            assert_eq!(picker.value(), "#aabbcc");

            picker.done(cx);
            assert_eq!(picker.value(), "#aabbcc");
            assert!(!picker.is_open());
        });
    });
}

#[gpui_kit::test]
fn the_row_paints_and_the_swatch_opens_a_panel_that_escape_closes(cx: &mut TestAppContext) {
    let (picker, visual) = open_window(cx, ColorValueMode::UiHsl, "220 13% 12%");
    visual.update(|window, cx| window.render_frame(cx));

    assert!(bounds(visual, ID).is_some(), "the row is laid out");
    assert!(bounds(visual, &format!("{ID}-swatch")).is_some());
    assert!(bounds(visual, &format!("{ID}-token-input")).is_some());
    assert!(
        bounds(visual, &format!("{ID}-picker")).is_none(),
        "the panel starts closed"
    );

    assert!(click(visual, &format!("{ID}-swatch")), "the swatch is hit");
    assert!(bounds(visual, &format!("{ID}-picker")).is_some());
    assert!(bounds(visual, &format!("{ID}-hex-input")).is_some());
    assert!(bounds(visual, &format!("{ID}-suggestion-79d8ff")).is_some());
    assert!(bounds(visual, &format!("{ID}-plane")).is_some());
    assert!(bounds(visual, &format!("{ID}-hue")).is_some());

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        bounds(visual, &format!("{ID}-picker")).is_none(),
        "Escape closes the panel"
    );
    let open = visual.update(|_, cx| picker.read(cx).is_open());
    assert!(!open);
}

#[gpui_kit::test]
fn the_done_button_closes_the_panel_and_keeps_the_value(cx: &mut TestAppContext) {
    let (picker, visual) = open_window(cx, ColorValueMode::TininalHex, "#ff0000");
    visual.update(|window, cx| window.render_frame(cx));

    assert!(click(visual, &format!("{ID}-swatch")));
    assert!(click(visual, &format!("{ID}-suggestion-79d8ff")));
    let value = visual.update(|_, cx| picker.read(cx).value().to_string());
    assert_eq!(value, "#79d8ff");

    assert!(click(visual, &format!("{ID}-done")));
    assert!(bounds(visual, &format!("{ID}-picker")).is_none());
    let value = visual.update(|_, cx| picker.read(cx).value().to_string());
    assert_eq!(value, "#79d8ff");
}

/// Two rows stacked the way the editor lays them out.
struct Stack {
    first: Entity<ColorPicker>,
    second: Entity<ColorPicker>,
}

impl Render for Stack {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.first.clone())
            .child(self.second.clone())
    }
}

#[gpui_kit::test]
fn the_open_panel_takes_clicks_above_the_rows_below(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut built = None;
    let (_root, visual) = cx.add_window_view(|window, cx| {
        let first =
            cx.new(|cx| ColorPicker::new(props(ColorValueMode::TininalHex), "#ff0000", window, cx));
        let mut below = props(ColorValueMode::TininalHex);
        below.id = "theme-color-foreground".to_string();
        let second = cx.new(|cx| ColorPicker::new(below, "#00ff00", window, cx));
        built = Some((first.clone(), second.clone()));
        Stack { first, second }
    });
    let (first, second) = built.expect("both rows are built with the window");
    visual.update(|window, cx| window.render_frame(cx));

    assert!(click(visual, &format!("{ID}-swatch")));
    let plane = bounds(visual, &format!("{ID}-plane")).expect("the plane is laid out");
    let field_below = bounds(visual, "theme-color-foreground-token-input")
        .expect("the next row's field is laid out");
    let overlap = plane.intersect(&field_below);
    assert!(
        overlap.size.width > gpui_kit::px(4.0) && overlap.size.height > gpui_kit::px(4.0),
        "the next row's field sits under the plane, which is what this test covers: \
         plane {plane:?}, field {field_below:?}"
    );
    let target = overlap.center();

    visual.simulate_mouse_down(target, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(target, MouseButton::Left, Default::default());
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
    let (value, below, below_focused) = visual.update(|window, cx| {
        let field = second.read(cx).token_input.read(cx).focus_handle(cx);
        (
            first.read(cx).value().to_string(),
            second.read(cx).value().to_string(),
            field.is_focused(window),
        )
    });
    assert_ne!(value, "#ff0000", "the click moves the plane's handle");
    assert_eq!(below, "#00ff00");
    assert!(
        !below_focused,
        "the field under the panel never sees the click"
    );
}
