use super::*;

#[derive(Clone, Default)]
struct Toolbar(Rc<Cell<usize>>);

impl Render for Toolbar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.set(self.0.get() + 1);
        div().p(px(8.)).flex().children((0..12usize).map(|i| {
            div()
                .id(("sweep", i))
                .debug_selector(move || format!("sweep-{i}"))
                .size(px(28.))
                .action_icon(COMMAND_CARDS, black(), 16.)
        }))
    }
}

#[gpui_kit::test]
fn sweeping_across_a_toolbar_shares_frame_requests(cx: &mut TestAppContext) {
    check_sweep(cx, 60, 7);
}

#[gpui_kit::test]
fn a_120_hz_display_advances_all_icons_once_per_refresh(cx: &mut TestAppContext) {
    check_sweep(cx, 120, 14);
}

fn check_sweep(cx: &mut TestAppContext, hz: u32, frames: usize) {
    cx.update(gpui_kit::init);
    let toolbar = Toolbar::default();
    let (_, visual) = cx.add_window_view(|_, _| toolbar.clone());
    visual.run_until_parked();
    let first = visual.debug_bounds("sweep-0").unwrap();
    for i in 0..12 {
        let center = first.center() + point(first.size.width * i as f32, px(0.));
        visual.simulate_mouse_move(center, None, Modifiers::default());
        visual.executor().advance_clock(Duration::from_millis(4));
    }
    // All twelve plays overlap during the first 120 ms at either refresh rate.
    let before = toolbar.0.get();
    let interval = Duration::from_secs(1) / hz;
    for i in 1..=frames {
        assert_eq!(refresh_after(visual, interval), 1, "one shared callback");
        assert_eq!(toolbar.0.get(), before + i, "one render per refresh");
    }
    advance(visual, 400);
    let idle = toolbar.0.get();
    assert_eq!(refresh_after(visual, Duration::from_millis(500)), 0);
    assert_eq!(toolbar.0.get(), idle);
}
