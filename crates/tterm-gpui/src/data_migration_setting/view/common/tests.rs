use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClickEvent, MouseButton, ParentElement, Render, TestAppContext, div};
use tterm_ui::tokens::palette::THEMES;

use super::*;

const ENABLED_ID: &str = "settings-data-migration-action-enabled";
const DISABLED_ID: &str = "settings-data-migration-action-disabled";

fn node_of(element: impl IntoElement) -> accesskit::Node {
    let element = element.into_element();
    let mut node = accesskit::Node::new(element.a11y_role().unwrap_or(Role::Unknown));
    element.write_a11y_info(&mut node);
    node
}

#[test]
fn action_buttons_expose_button_semantics_and_disabled_state() {
    for disabled in [false, true] {
        let element = action_button_element(
            THEMES[0],
            DISABLED_ID,
            "Save".to_string(),
            Variant::Default,
            disabled,
        );
        let node = node_of(DisabledSemantics::new(element, disabled));

        assert_eq!(node.role(), Role::Button);
        assert_eq!(node.label(), Some("Save"));
        assert_eq!(node.is_disabled(), disabled);
    }
}

struct Probe {
    enabled_clicks: Rc<Cell<usize>>,
    disabled_clicks: Rc<Cell<usize>>,
    enabled_listener_created: Rc<Cell<bool>>,
    disabled_listener_created: Rc<Cell<bool>>,
}

impl Probe {
    fn button(
        &self,
        id: &'static str,
        disabled: bool,
        clicks: Rc<Cell<usize>>,
        listener_created: Rc<Cell<bool>>,
    ) -> impl IntoElement {
        let button = action_button_element(
            THEMES[0],
            id,
            "Action".to_string(),
            Variant::Default,
            disabled,
        );
        let button = attach_enabled_click(button, disabled, move || {
            listener_created.set(true);
            move |_: &ClickEvent, _: &mut gpui_kit::Window, _: &mut gpui_kit::App| {
                clicks.set(clicks.get() + 1);
            }
        });
        DisabledSemantics::new(button, disabled)
    }
}

impl Render for Probe {
    fn render(&mut self, _: &mut gpui_kit::Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .child(self.button(
                ENABLED_ID,
                false,
                self.enabled_clicks.clone(),
                self.enabled_listener_created.clone(),
            ))
            .child(self.button(
                DISABLED_ID,
                true,
                self.disabled_clicks.clone(),
                self.disabled_listener_created.clone(),
            ))
    }
}

fn click(visual: &mut gpui_kit::VisualTestContext, id: &'static str) {
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn disabled_action_button_skips_the_click_handler_while_enabled_actions_still_run(
    cx: &mut TestAppContext,
) {
    let enabled_clicks = Rc::new(Cell::new(0));
    let disabled_clicks = Rc::new(Cell::new(0));
    let enabled_listener_created = Rc::new(Cell::new(false));
    let disabled_listener_created = Rc::new(Cell::new(false));
    let (_, visual) = cx.add_window_view(|_, _| Probe {
        enabled_clicks: enabled_clicks.clone(),
        disabled_clicks: disabled_clicks.clone(),
        enabled_listener_created: enabled_listener_created.clone(),
        disabled_listener_created: disabled_listener_created.clone(),
    });

    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.debug_bounds(ENABLED_ID).is_some());
    assert!(visual.debug_bounds(DISABLED_ID).is_some());
    assert!(enabled_listener_created.get());
    assert!(!disabled_listener_created.get());

    click(visual, ENABLED_ID);
    assert_eq!(enabled_clicks.get(), 1);

    click(visual, DISABLED_ID);
    assert_eq!(disabled_clicks.get(), 0);
}
