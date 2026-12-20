//! Behaviour tests for the predicted echo overlay.
//!
//! The row mapping is tested against the production model, so the retained
//! history coordinate the predictor reports and the visible row the view
//! paints are checked against each other. The frame tests prepare a real
//! frame with GPUI's deterministic test window, so they see exactly what the
//! element paints: the prediction, the cursor it replaces and the opaque
//! cover that hides the cells the remote has not echoed yet.

use gpui_kit::{Bounds, Pixels, TestAppContext, px, size};
use tterm_terminal::grid::GridPoint;
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::predictive_echo::{PredictedCell, PredictionView};
use tterm_terminal::terminal::{Config, Scroll, Terminal};

use super::frame::PreparedFrame;
use super::input_tests::Harness;
use super::paint::CursorPaint;
use super::predictive_echo::{VisiblePrediction, cover_background, visible_row};

fn model() -> Terminal {
    Terminal::new(
        Config {
            scrollback: 20,
            ..Config::default()
        },
        GridSize::new(20, 4),
        CellSize::new(8, 16),
    )
}

fn echo(cells: Vec<PredictedCell>, cursor_col: usize) -> PredictionView {
    PredictionView {
        row: 0,
        cells,
        cursor_col,
    }
}

fn cell(col: usize, character: &str, stalled: bool) -> PredictedCell {
    PredictedCell {
        col,
        char: character.to_string(),
        stalled,
    }
}

/// Prepares a frame with `view` installed and returns it as the element sees it.
fn prepare(h: &Harness, cx: &mut TestAppContext, view: Option<PredictionView>) -> PreparedFrame {
    h.update(cx, |state, window, cx| {
        state.set_predictive_echo(view, cx);
        let bounds = state
            .content_bounds()
            .expect("the harness laid out the first frame");
        state.prepare(bounds, window, cx)
    })
}

/// Prepares a frame at `bounds` without touching the installed prediction.
fn prepare_at(h: &Harness, cx: &mut TestAppContext, bounds: Bounds<Pixels>) -> PreparedFrame {
    h.update(cx, |state, window, cx| state.prepare(bounds, window, cx))
}

/// The prediction a frame paints, or a failure explaining that it paints none.
fn painted(frame: PreparedFrame) -> VisiblePrediction {
    match frame {
        PreparedFrame::Full { prediction, .. } => prediction
            .map(|prediction| *prediction)
            .expect("the frame paints the prediction"),
        PreparedFrame::Empty { .. } => panic!("a visible view prepares a full frame"),
    }
}

#[test]
fn a_prediction_row_maps_the_retained_history_onto_screen_rows() {
    let model = model();
    for index in 0..12 {
        model.write(format!("line-{index}\r\n").as_bytes());
    }
    let snapshot = model.snapshot();
    let history = i64::try_from(snapshot.history_size()).expect("a history size");
    assert!(history > 0, "the test needs scrolled-off history");
    let lines = i64::try_from(snapshot.grid().screen_lines).expect("a screen height");

    // At the bottom of the output the viewport's first row is the newest
    // retained line, so the prediction row and the screen row differ by the
    // whole history.
    for row in 0..lines {
        let retained = history + row;
        assert_eq!(visible_row(&snapshot, retained, false), Some(row as usize));
        assert_eq!(
            visible_row(&snapshot, retained, false),
            snapshot.screen_row(i32::try_from(retained - history).expect("a grid line"))
        );
    }
    assert_eq!(visible_row(&snapshot, history - 1, false), None);
    assert_eq!(visible_row(&snapshot, history + lines, false), None);

    // Scrolled back by two lines, the same screen rows belong to two older
    // retained rows.
    model.scroll(Scroll::Delta(2));
    let scrolled = model.snapshot();
    assert_eq!(scrolled.display_offset(), 2);
    assert_eq!(visible_row(&scrolled, history - 2, false), Some(0));
    assert_eq!(visible_row(&scrolled, history, false), Some(2));
    assert_eq!(visible_row(&scrolled, history - 3, false), None);
    assert_eq!(visible_row(&scrolled, history + lines - 2, false), None);
}

#[test]
fn an_active_composition_hides_the_prediction() {
    let model = model();
    let snapshot = model.snapshot();
    let history = i64::try_from(snapshot.history_size()).expect("a history size");
    assert_eq!(visible_row(&snapshot, history, false), Some(0));
    assert_eq!(visible_row(&snapshot, history, true), None);
}

#[test]
fn the_cover_is_opaque_on_a_translucent_theme() {
    let mut palette = TerminalPalette::default();
    palette.background = palette.background.with_alpha(0);
    let cover = cover_background(&palette);
    assert_eq!(cover.a, 255);
    assert_eq!(
        cover,
        Rgba {
            a: 255,
            ..palette.background
        }
    );
}

#[gpui_kit::test]
fn installing_a_prediction_requests_one_frame(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let view = echo(vec![cell(2, "x", false)], 3);
    h.update(cx, |view_state, _, cx| {
        let before = view_state.stats().redraw_requests;
        view_state.set_predictive_echo(Some(view.clone()), cx);
        assert_eq!(view_state.stats().redraw_requests, before + 1);
        assert_eq!(view_state.predictive_echo(), Some(&view));
        // The predictor reports the same view on every keystroke and every
        // parsed output, so an unchanged one must cost nothing.
        view_state.set_predictive_echo(Some(view), cx);
        assert_eq!(view_state.stats().redraw_requests, before + 1);
        view_state.set_predictive_echo(None, cx);
        assert_eq!(view_state.stats().redraw_requests, before + 2);
        assert!(view_state.predictive_echo().is_none());
    });
}

#[gpui_kit::test]
fn clearing_the_view_drops_the_prediction(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let view = echo(vec![cell(0, "a", false)], 1);
    h.update(cx, |view_state, _, cx| {
        view_state.set_predictive_echo(Some(view), cx);
        assert!(view_state.predictive_echo().is_some());
        view_state.clear(cx);
        assert!(view_state.predictive_echo().is_none());
    });
}

#[gpui_kit::test]
fn a_grid_resize_drops_the_prediction_on_the_same_frame(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    // The harness already drew a frame, but preparing once more at the
    // current rectangle pins down the grid the later frames compare against.
    let bounds = h.update(cx, |state, window, cx| {
        let bounds = state
            .content_bounds()
            .expect("the harness laid out the first frame");
        state.prepare(bounds, window, cx);
        bounds
    });
    let prediction = echo(vec![cell(2, "x", false)], 3);
    h.update(cx, |state, _, cx| {
        state.set_predictive_echo(Some(prediction.clone()), cx);
    });

    // The same rectangle keeps the grid, so the guess still belongs to the
    // columns it was placed on and is drawn as stored.
    let same = prepare_at(&h, cx, bounds);
    let same_grid = h.view.read_with(cx, |state, _| {
        assert_eq!(state.predictive_echo(), Some(&prediction));
        state.grid_size()
    });
    assert_eq!(
        painted(same).cursor.map(|cursor| cursor.column),
        Some(3),
        "an unchanged grid keeps painting the predicted cursor"
    );

    // Half the width is fewer columns than the guess was placed on, so it
    // has to disappear with the resize instead of painting stale columns.
    let narrower = Bounds::new(
        bounds.origin,
        size(px(bounds.size.width.as_f32() / 2.0), bounds.size.height),
    );
    let (frame, narrow_grid) = h.update(cx, |state, window, cx| {
        let frame = state.prepare(narrower, window, cx);
        (frame, state.grid_size())
    });
    assert_ne!(
        narrow_grid, same_grid,
        "the narrower view has fewer columns"
    );
    assert!(
        h.view
            .read_with(cx, |state, _| state.predictive_echo().is_none()),
        "the resize clears the stored guess on the same frame"
    );
    assert!(
        paint_details(frame).prediction.is_none(),
        "the resized frame paints no prediction"
    );
}

#[gpui_kit::test]
fn a_visible_prediction_replaces_the_model_cursor(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let bare = paint_details(prepare(&h, cx, None));
    let cursor = bare.cursor.expect("the model cursor is drawn");
    assert_eq!((cursor.row, cursor.column), (0, 0));

    let prediction = painted(prepare(&h, cx, Some(echo(vec![cell(3, "x", false)], 4))));
    // The echo paints its own cursor where the keys will leave it, so the
    // model's cursor at the old column is not drawn at all.
    assert_eq!(prediction.row, 0);
    let cursor = prediction.cursor.expect("the echo paints a cursor");
    assert_eq!(cursor.column, 4);
    assert!(prediction.cursor_glyph.is_empty(), "the cell is empty");
}

#[gpui_kit::test]
fn a_stalled_cell_keeps_its_underline_and_the_block_cursor_shows_a_glyph(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"ab\r");
    let prediction = painted(prepare(
        &h,
        cx,
        Some(echo(vec![cell(0, "c", true), cell(1, "d", false)], 2)),
    ));

    assert_eq!(prediction.stalled, [0]);
    assert_eq!(prediction.columns, [0, 1]);
    assert_eq!(prediction.glyphs.len(), 2, "both characters were shaped");
    let palette = h.view.read_with(cx, |view, _| view.palette().clone());
    assert_eq!(prediction.foreground, palette.foreground);
    assert!(
        prediction.cursor_glyph.is_empty(),
        "the cursor sits on an empty cell and has nothing to show"
    );

    // A predicted cell at the cursor column is what the echo leaves there, so
    // the block shows it instead of the model's cell.
    let on_predicted = painted(prepare(
        &h,
        cx,
        Some(echo(vec![cell(1, "d", false), cell(2, "e", false)], 2)),
    ));
    assert!(
        !on_predicted.cursor_glyph.is_empty(),
        "the predicted character is drawn inside the block"
    );

    // Without a predicted cell the block shows the cell the model holds, and
    // an erase cell at the cursor leaves the block empty.
    let on_model = painted(prepare(&h, cx, Some(echo(vec![cell(2, "e", false)], 0))));
    assert!(
        !on_model.cursor_glyph.is_empty(),
        "the model's cell is drawn inside the block"
    );
    let on_erase = painted(prepare(&h, cx, Some(echo(vec![cell(0, " ", false)], 0))));
    assert!(
        on_erase.cursor_glyph.is_empty(),
        "an erase leaves a blank cell inside the block"
    );
}

#[gpui_kit::test]
fn the_prediction_covers_the_cell_the_model_cursor_sits_in(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    // The cursor returns to the first column, which still holds the glyph it
    // was drawn over.
    h.output(cx, b"ab\r");
    let prediction = painted(prepare(&h, cx, Some(echo(vec![cell(3, "x", false)], 4))));

    let covered = prediction
        .covered
        .as_ref()
        .expect("the model cursor's cell is covered");
    assert_eq!(covered.column, 0);
    assert_eq!(
        covered.glyphs.len(),
        1,
        "the glyph under the hidden cursor stays visible"
    );

    // A cursor on the predicted row but with no glyph in its cell needs no
    // cover, because the prediction never paints that cursor.
    h.output(cx, b"   ");
    let blank = painted(prepare(&h, cx, Some(echo(vec![cell(0, "x", false)], 1))));
    assert!(blank.covered.is_none());
}

#[gpui_kit::test]
fn an_active_composition_takes_the_prediction_away(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let view = echo(vec![cell(2, "x", false)], 3);
    let shown = prepared_prediction(&h, cx, Some(view.clone()));
    assert!(shown.is_some());

    h.update(cx, |view_state, _, _| {
        view_state.composition.anchor = Some(GridPoint::new(0, 0));
    });
    assert!(
        prepared_prediction(&h, cx, Some(view)).is_none(),
        "the preedit owns the cursor, so no prediction is drawn"
    );
}

/// Whether a frame paints the prediction, and the frame's details.
fn paint_details(frame: PreparedFrame) -> PaintedFrame {
    match frame {
        PreparedFrame::Full {
            cursor, prediction, ..
        } => PaintedFrame {
            cursor,
            prediction: prediction.map(|prediction| *prediction),
        },
        PreparedFrame::Empty { .. } => panic!("a visible view prepares a full frame"),
    }
}

/// The cursor and prediction one prepared frame carries.
struct PaintedFrame {
    cursor: Option<CursorPaint>,
    prediction: Option<VisiblePrediction>,
}

fn prepared_prediction(
    h: &Harness,
    cx: &mut TestAppContext,
    view: Option<PredictionView>,
) -> Option<VisiblePrediction> {
    paint_details(prepare(h, cx, view)).prediction
}
