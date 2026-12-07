//! Headless tests for the tab icon picker.
//!
//! Each test drives the real picker in a window and clicks the options by the
//! debug selectors their owners use, so the selection rules of the reference
//! picker are checked through the controls the user presses.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, Entity, IntoElement, Render, TestAppContext, VisualTestContext, Window, div, px, size,
};
use tterm_core::distro::DISTRO_IDS;
use tterm_core::i18n::language::Language;
use tterm_core::workspace::tab_icons::{
    AGENT_LOGO_IDS, ResolvedTabIcon, TAB_ICON_IDS, TabIconStyle,
};
use tterm_ui::tokens::palette::{DARK, LIGHT};
use tterm_ui::tokens::ui_scale::UiTypography;

use super::brand_logos::{BRAND_LOGOS, brand_logo};
use super::*;
use crate::locale::Locale;

/// The inherited icon every test starts from unless it says otherwise: a
/// plain terminal in the text color.
fn plain() -> ResolvedTabIcon {
    resolved("terminal", "")
}

fn resolved(icon: &str, color: &str) -> ResolvedTabIcon {
    ResolvedTabIcon {
        icon: icon.to_string(),
        color: color.to_string(),
    }
}

fn style(icon: Option<&str>, color: Option<&str>) -> TabIconStyle {
    TabIconStyle {
        icon: icon.map(str::to_string),
        color: color.map(str::to_string),
    }
}

/// A view that shows only the picker, so a click finds its selector.
struct Probe {
    picker: Entity<TabIconPicker>,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(12.0)).child(self.picker.clone())
    }
}

/// One picker in a window, with the choices it reported.
struct Harness<'a> {
    picker: Entity<TabIconPicker>,
    changes: Rc<RefCell<Vec<Option<TabIconStyle>>>>,
    visual: &'a mut VisualTestContext,
}

impl<'a> Harness<'a> {
    fn new(
        cx: &'a mut TestAppContext,
        inherited: ResolvedTabIcon,
        value: Option<TabIconStyle>,
    ) -> Self {
        cx.update(gpui_kit::init);
        let changes = Rc::new(RefCell::new(Vec::new()));
        let recorded = changes.clone();
        let built: Rc<RefCell<Option<Entity<TabIconPicker>>>> = Rc::new(RefCell::new(None));
        let slot = built.clone();
        let (_, visual) = cx.add_window_view(move |_, cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            let picker = cx.new(|cx| {
                TabIconPicker::new(
                    TabIconPickerProps {
                        id_prefix: SharedString::from("picker"),
                        value,
                        inherited,
                        reset_label: SharedString::from("Reset"),
                        locale,
                        theme: DARK,
                        typography: UiTypography::for_scale(100),
                        on_change: Rc::new(move |value, _: &mut App| {
                            recorded.borrow_mut().push(value);
                        }),
                    },
                    cx,
                )
            });
            *slot.borrow_mut() = Some(picker.clone());
            Probe { picker }
        });
        visual.simulate_resize(size(px(1200.0), px(900.0)));
        visual.update(|window, cx| window.render_frame(cx));
        Self {
            picker: built
                .borrow_mut()
                .take()
                .expect("the picker is built with the window"),
            changes,
            visual,
        }
    }

    /// Leaks one selector, which `debug_bounds` requires to be `'static`.
    fn selector(id: &str) -> &'static str {
        Box::leak(id.to_owned().into_boxed_str())
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    /// Whether the last rendered frame drew the element `id`.
    fn find(&mut self, id: &str) -> bool {
        self.visual.debug_bounds(Self::selector(id)).is_some()
    }

    fn click(&mut self, id: &str) {
        let id = Self::selector(id);
        self.visual.update(|window, cx| window.click(id, cx));
    }

    fn value(&mut self) -> Option<TabIconStyle> {
        self.visual.read(|cx| self.picker.read(cx).value().cloned())
    }

    fn shown(&mut self) -> ResolvedTabIcon {
        self.visual.read(|cx| self.picker.read(cx).shown())
    }

    /// The color the picker's color row shows.
    fn row_value(&mut self) -> String {
        let row = self.visual.read(|cx| self.picker.read(cx).colors.clone());
        self.visual.read(|cx| row.read(cx).value().to_string())
    }

    fn changes(&self) -> Vec<Option<TabIconStyle>> {
        self.changes.borrow().clone()
    }

    fn set_value(&mut self, value: Option<TabIconStyle>) {
        self.visual.update(|_, cx| {
            self.picker.update(cx, |this, cx| this.set_value(value, cx));
        });
    }

    fn set_inherited(&mut self, inherited: ResolvedTabIcon) {
        self.visual.update(|_, cx| {
            self.picker
                .update(cx, |this, cx| this.set_inherited(inherited, cx));
        });
    }

    fn set_theme(&mut self, theme: Theme, typography: UiTypography) {
        self.visual.update(|_, cx| {
            self.picker
                .update(cx, |this, cx| this.set_theme(theme, typography, cx));
        });
    }
}

#[gpui_kit::test]
fn every_icon_and_logo_the_picker_offers_is_rendered(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx, plain(), None);
    harness.render();
    for id in TAB_ICON_IDS {
        assert!(harness.find(&format!("picker-icon-{id}")), "glyph {id}");
    }
    for distro in DISTRO_IDS {
        let id = format!("picker-icon-distro:{}", distro.as_str());
        assert!(harness.find(&id), "{id}");
    }
    for id in AGENT_LOGO_IDS {
        assert!(harness.find(&format!("picker-icon-agent:{id}")), "{id}");
    }
    for logo in BRAND_LOGOS {
        assert!(
            harness.find(&format!("picker-icon-logo:{}", logo.id)),
            "{}",
            logo.id
        );
    }
    assert_eq!(TAB_ICON_IDS.len(), 68);
    assert_eq!(DISTRO_IDS.len(), 35);
    assert_eq!(AGENT_LOGO_IDS.len(), 4);
    assert_eq!(BRAND_LOGOS.len(), 25);
}

#[gpui_kit::test]
fn every_option_is_a_radio_named_for_assistive_technology(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx, plain(), None);
    harness.render();
    let radios = harness
        .visual
        .update(|window, _| window.find_all_by_role(Role::RadioButton).len());
    // 68 glyphs, 35 distributions, 4 agents and 25 brands, plus the empty,
    // preset and custom swatches of the color row.
    assert_eq!(radios, 68 + 35 + 4 + 25 + 12);

    let rocket = harness
        .visual
        .update(|window, _| window.find_by_label("Rocket"));
    assert_eq!(rocket.selected(), Some(false));

    harness.click("picker-icon-rocket");
    harness.render();
    let rocket = harness
        .visual
        .update(|window, _| window.find_by_label("Rocket"));
    assert_eq!(rocket.selected(), Some(true));

    // The catalogue does not name the USB glyph, and the picker still does.
    let usb = harness
        .visual
        .update(|window, _| window.find_by_label("USB"));
    assert_eq!(usb.selected(), Some(false));
}

#[test]
fn the_brand_table_matches_the_core_logos() {
    for logo in BRAND_LOGOS {
        assert!(!logo.name.is_empty(), "{} has a display name", logo.id);
        let choice = serde_json::json!({ "icon": format!("logo:{}", logo.id) });
        assert!(
            normalize_tab_icon_style(&choice).is_some(),
            "the core knows logo:{}",
            logo.id
        );
        assert_eq!(
            picked_logo_color(&format!("logo:{}", logo.id)).as_deref(),
            Some(logo.color),
            "{} carries the core color",
            logo.id
        );
        assert_eq!(brand_logo(logo.id).map(|found| found.name), Some(logo.name));
    }
    assert_eq!(
        BRAND_LOGOS.iter().map(|logo| logo.id).collect::<Vec<_>>(),
        vec![
            "bash",
            "zsh",
            "nushell",
            "git",
            "github",
            "gitlab",
            "linux",
            "apple",
            "raspberry-pi",
            "docker",
            "kubernetes",
            "python",
            "nodejs",
            "go",
            "vim",
            "tmux",
            "redis",
            "postgresql",
            "mysql",
            "mongodb",
            "nginx",
            "ansible",
            "terraform",
            "google-cloud",
            "cloudflare",
        ]
    );
    assert_eq!(brand_logo("github").map(|logo| logo.name), Some("GitHub"));
    assert!(brand_logo("future-shell").is_none());
}

#[test]
fn a_glyph_the_catalogue_does_not_name_falls_back_to_its_id() {
    assert_eq!(tab_icon_glyph_key("usb"), None);
    assert_eq!(glyph_name("usb", None), "USB");
    assert_eq!(glyph_name("rocket", None), "rocket");
    assert_eq!(glyph_name("rocket", Some("Rocket".to_string())), "Rocket");
    assert!(tab_icon_glyph_key("rocket").is_some());
}

#[gpui_kit::test]
fn picking_a_glyph_records_the_choice(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx, plain(), None);
    harness.click("picker-icon-rocket");
    let expected = style(Some("rocket"), None);
    assert_eq!(harness.value(), Some(expected.clone()));
    assert_eq!(harness.shown().icon, "rocket");
    assert_eq!(harness.changes(), vec![Some(expected)]);
    assert!(harness.find("picker-reset"));
}

#[gpui_kit::test]
fn picking_the_inherited_glyph_drops_only_the_icon_override(cx: &mut TestAppContext) {
    let mut harness = Harness::new(
        cx,
        resolved("server", ""),
        Some(style(Some("rocket"), Some("#e5534b"))),
    );
    harness.click("picker-icon-server");
    // The icon part is inherited again, the color choice is kept.
    assert_eq!(harness.value(), Some(style(None, Some("#e5534b"))));
    assert_eq!(harness.shown().icon, "server");
    assert_eq!(harness.shown().color, "#e5534b");
    assert_eq!(harness.changes(), vec![Some(style(None, Some("#e5534b")))]);
}

#[gpui_kit::test]
fn picking_a_logo_brings_its_own_color(cx: &mut TestAppContext) {
    // A color other than the inherited one, so a logo color of "" is recorded
    // as the empty choice rather than dropped.
    let mut harness = Harness::new(cx, resolved("terminal", "#4caf7a"), None);
    harness.click("picker-icon-logo:bash");
    assert_eq!(
        harness.value(),
        Some(style(Some("logo:bash"), Some("#4eaa25")))
    );

    harness.click("picker-icon-agent:claude");
    assert_eq!(
        harness.value(),
        Some(style(Some("agent:claude"), Some("#d97757")))
    );

    harness.click("picker-icon-logo:github");
    assert_eq!(harness.value(), Some(style(Some("logo:github"), Some(""))));
    assert_eq!(harness.shown().color, "");

    assert_eq!(
        harness.changes(),
        vec![
            Some(style(Some("logo:bash"), Some("#4eaa25"))),
            Some(style(Some("agent:claude"), Some("#d97757"))),
            Some(style(Some("logo:github"), Some(""))),
        ]
    );
}

#[gpui_kit::test]
fn picking_the_inherited_logo_drops_both_parts(cx: &mut TestAppContext) {
    let mut harness = Harness::new(
        cx,
        resolved("logo:bash", "#4eaa25"),
        Some(style(Some("rocket"), Some("#e5534b"))),
    );
    harness.click("picker-icon-logo:bash");
    assert_eq!(harness.value(), None);
    assert_eq!(harness.shown(), resolved("logo:bash", "#4eaa25"));
    assert_eq!(harness.changes(), vec![None]);
    assert!(!harness.find("picker-reset"));
}

#[gpui_kit::test]
fn a_distribution_logo_hides_the_color_row_until_another_icon_is_picked(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx, plain(), None);
    assert!(harness.find("picker-color-section"));

    harness.click("picker-icon-distro:ubuntu");
    assert!(!harness.find("picker-color-section"));
    assert_eq!(harness.value(), Some(style(Some("distro:ubuntu"), None)));
    assert_eq!(harness.shown().icon, "distro:ubuntu");

    harness.click("picker-icon-rocket");
    assert!(harness.find("picker-color-section"));
    assert_eq!(harness.shown().icon, "rocket");
}

#[gpui_kit::test]
fn picking_a_color_records_it_and_the_inherited_color_drops_it(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx, resolved("rocket", "#3b9ae1"), None);
    harness.click("picker-color-#4caf7a");
    assert_eq!(harness.value(), Some(style(None, Some("#4caf7a"))));
    assert_eq!(harness.shown().color, "#4caf7a");
    assert_eq!(harness.row_value(), "#4caf7a");

    // The inherited color is no choice of its own.
    harness.click("picker-color-#3b9ae1");
    assert_eq!(harness.value(), None);
    assert_eq!(harness.row_value(), "#3b9ae1");

    // The empty swatch means the text color, which is a choice while the
    // inherited color is a real one.
    harness.click("picker-color-empty");
    assert_eq!(harness.value(), Some(style(None, Some(""))));
    assert_eq!(harness.row_value(), "");

    assert_eq!(
        harness.changes(),
        vec![
            Some(style(None, Some("#4caf7a"))),
            None,
            Some(style(None, Some(""))),
        ]
    );
}

#[gpui_kit::test]
fn reset_drops_the_choice_and_hides_the_button(cx: &mut TestAppContext) {
    let mut harness = Harness::new(
        cx,
        resolved("terminal", "#4caf7a"),
        Some(style(Some("rocket"), Some("#e5534b"))),
    );
    assert!(harness.find("picker-reset"));
    harness.click("picker-reset");
    assert_eq!(harness.value(), None);
    assert_eq!(harness.shown(), resolved("terminal", "#4caf7a"));
    assert_eq!(harness.row_value(), "#4caf7a");
    assert_eq!(harness.changes(), vec![None]);
    assert!(!harness.find("picker-reset"));
}

#[gpui_kit::test]
fn set_value_and_set_inherited_keep_the_color_row_in_step(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx, plain(), None);

    let chosen = style(None, Some("#a371f7"));
    harness.set_value(Some(chosen.clone()));
    assert_eq!(harness.value(), Some(chosen));
    assert_eq!(harness.row_value(), "#a371f7");

    harness.set_value(None);
    assert_eq!(harness.row_value(), "");

    harness.set_inherited(resolved("server", "#8b949e"));
    assert_eq!(harness.shown().icon, "server");
    assert_eq!(harness.shown().color, "#8b949e");
    assert_eq!(harness.row_value(), "#8b949e");
}

#[gpui_kit::test]
fn set_theme_keeps_the_shown_color(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx, plain(), Some(style(Some("rocket"), Some("#db61a2"))));
    let before = harness.visual.read(|cx| {
        let picker = harness.picker.read(cx);
        (picker.theme, picker.typography)
    });
    assert_eq!(before.0, DARK);

    harness.set_theme(LIGHT, UiTypography::for_scale(125));
    let after = harness.visual.read(|cx| {
        let picker = harness.picker.read(cx);
        (picker.theme, picker.typography)
    });
    assert_eq!(after.0, LIGHT);
    assert_eq!(after.1, UiTypography::for_scale(125));
    assert_eq!(harness.row_value(), "#db61a2");
    assert_eq!(
        harness.value(),
        Some(style(Some("rocket"), Some("#db61a2")))
    );
}
