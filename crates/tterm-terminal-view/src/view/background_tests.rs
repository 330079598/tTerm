//! Render real alternate-screen cells against the edge of a card with no padding.

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Context, Entity, TestAppContext, Window, div, point, px};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::palette::Rgba;
use tterm_terminal::terminal::{Config, Terminal};

use super::style::hsla;
use super::{TerminalView, TerminalViewConfig};

struct Card {
    view: Entity<TerminalView>,
    rounded: bool,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .w(px(320.))
            .h(px(160.))
            .children(
                self.rounded
                    .then(|| TerminalView::background_clip(self.view.clone(), px(8.))),
            )
            .child(self.view.clone())
    }
}

#[gpui_kit::test]
fn adjacent_tui_colors_keep_their_alpha_and_only_the_card_rounds(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let model = Arc::new(Terminal::new(
        Config::default(),
        GridSize::new(40, 8),
        CellSize::new(8, 16),
    ));
    let view = cx.update(|cx| {
        cx.new(|cx| {
            let mut config = TerminalViewConfig::default();
            config.palette.background = config.palette.background.with_alpha(128);
            TerminalView::new(cx, model.clone(), config)
        })
    });
    let (card, visual) = cx.add_window_view(|_, _| Card {
        view: view.clone(),
        rounded: true,
    });
    visual.update(|window, cx| {
        window.set_scale_factor(1.25);
        window.render_frame(cx);
        model.write(b"\x1b[?1049h\x1b[?25l\x1b[48;2;40;180;110m \x1b[48;2;90;70;200m ");
        view.update(cx, |view, cx| view.notify_output(cx));
    });
    for rounded in [true, false] {
        visual.update(|window, cx| {
            card.update(cx, |card, cx| {
                card.rounded = rounded;
                cx.notify();
            });
            window.render_frame(cx);
            let scale = window.scale_factor();
            let cell = view.read(cx).geometry.expect("the grid is measured");
            let width = usize::from(cell.model_cell_size().width);
            let quads = window.painted_quads();
            let colors = [Rgba::new(40, 180, 110, 128), Rgba::new(90, 70, 200, 128)];
            for x in 0..width * 2 {
                let sample = point(px((x as f32 + 0.5) / scale), px(0.5 / scale)).scale(scale);
                let mut layers = quads.iter().filter(|q| {
                    q.bounds.contains(&sample)
                        && q.content_mask.bounds.contains(&sample)
                        && !q.background.is_transparent()
                });
                let fill = layers.next().expect("the row has no gaps");
                assert_eq!(fill.background, hsla(colors[x / width]).into());
                assert!(layers.next().is_none(), "two backgrounds cover pixel {x}");
                if x == 0 {
                    let expected = if rounded { 8. * scale } else { 0. };
                    assert_eq!(fill.corner_radii.top_left.as_f32(), expected);
                }
            }
        });
    }
}
