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
    cx.update(gpui_kit::init);
    let toolbar = Toolbar::default();
    let (_, visual) = cx.add_window_view(|_, _| toolbar.clone());
    visual.run_until_parked();
    let first = visual.debug_bounds("sweep-0").unwrap();
    for i in 0..12 {
        let center = first.center() + point(first.size.width * i as f32, px(0.));
        visual.simulate_mouse_move(center, None, Modifiers::default());
        advance(visual, 4);
    }
    // Exclude pointer events themselves and count renders with all animations active.
    let before = toolbar.0.get();
    for _ in 0..60 {
        advance(visual, 2);
    }
    let frames = toolbar.0.get() - before;
    eprintln!("toolbar renders in 120 ms: {frames}");
    assert!((1..=8).contains(&frames), "{frames} renders in 120 ms");
    advance(visual, 400);
    let idle = toolbar.0.get();
    advance(visual, 500);
    assert_eq!(toolbar.0.get(), idle);
}
