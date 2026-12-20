//! The predictive-echo adapter's view of the model.

use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::predictive_echo::PredictionScreen;
use tterm_terminal::terminal::{Config, Scroll, Terminal};

fn model(columns: usize, lines: usize) -> Terminal {
    Terminal::new(
        Config {
            scrollback: 100,
            ..Config::default()
        },
        GridSize::new(columns, lines),
        CellSize::new(8, 16),
    )
}

#[test]
fn reads_the_cursor_and_the_cells_around_it() {
    let model = model(10, 4);
    model.write(b"abc");
    let screen = model.prediction_screen();
    assert_eq!(screen.cursor_row(), 0);
    assert_eq!(screen.cursor_row_abs(), 0);
    assert_eq!(screen.cursor_col(), 3);
    assert_eq!(screen.cursor_col_pos(), 3);
    assert_eq!(screen.cols(), 10);
    assert_eq!(screen.char_at(0, 0), "a");
    assert_eq!(screen.char_at(0, 2), "c");
    assert_eq!(screen.char_at(0, 3), " ");
    assert_eq!(screen.char_at(0, 99), " ");
    assert_eq!(screen.char_at(7, 0), " ");
    assert!(
        screen.cursor_is_empty(),
        "the cursor sits on the blank cell after the text"
    );
}

#[test]
fn a_cell_holds_its_zero_width_marks() {
    let model = model(10, 4);
    model.write("e\u{0301}".as_bytes());
    let screen = model.prediction_screen();
    assert_eq!(screen.char_at(0, 0), "e\u{0301}");
    assert_eq!(screen.cursor_col(), 1);
}

#[test]
fn rows_count_from_the_oldest_retained_line() {
    let model = model(10, 2);
    for index in 0..4 {
        model.write(format!("line{index}\r\n").as_bytes());
    }
    let history = model.snapshot().history_size() as i64;
    assert_eq!(history, 3, "five lines in a two-row grid");
    let screen = model.prediction_screen();
    assert_eq!(
        screen.cursor_row(),
        history + 1,
        "the cursor is on the second screen row"
    );
    assert_eq!(
        screen.char_at(history, 2),
        "n",
        "the first screen row holds line3"
    );
    assert_eq!(
        screen.char_at(0, 0),
        " ",
        "only the visible rows are copied"
    );
}

#[test]
fn scrolling_does_not_move_the_buffer_rows() {
    let model = model(10, 2);
    for index in 0..4 {
        model.write(format!("line{index}\r\n").as_bytes());
    }
    let before = model.prediction_screen();

    model.scroll(Scroll::Top);
    assert!(model.snapshot().display_offset() > 0);

    let after = model.prediction_screen();
    assert_eq!(after.cursor_row(), before.cursor_row());
    assert_eq!(
        after.char_at(before.cursor_row() - 1, 2),
        before.char_at(before.cursor_row() - 1, 2)
    );
}

#[test]
fn reports_a_hidden_cursor() {
    let model = model(10, 4);
    let shown = model.prediction_screen().state(true);
    assert!(!shown.cursor_hidden);
    assert!(shown.normal_screen);
    assert!(shown.can_predict);

    model.write(b"\x1b[?25l");
    let screen = model.prediction_screen();
    assert!(screen.state(true).cursor_hidden);
    assert!(screen.state(true).can_predict);
    assert!(!screen.state(false).can_predict);
}

#[test]
fn reports_the_alternate_screen() {
    let model = model(10, 4);
    model.write(b"\x1b[?1049h");
    let screen = model.prediction_screen();
    assert!(!screen.state(true).normal_screen);
}

#[test]
fn reports_mouse_tracking() {
    let model = model(10, 4);
    model.write(b"\x1b[?1000h");
    assert!(model.prediction_screen().state(true).mouse_tracking);

    model.write(b"\x1b[?1000l");
    assert!(!model.prediction_screen().state(true).mouse_tracking);
}

#[test]
fn scrolling_before_the_history_is_full_keeps_the_scrollback_epoch() {
    let model = model(10, 2);
    model.write(b"one\r\ntwo\r\n");
    let before = model.prediction_screen().scrollback_epoch();

    model.scroll(Scroll::Top);
    assert!(model.snapshot().display_offset() > 0);

    assert_eq!(
        model.prediction_screen().scrollback_epoch(),
        before,
        "scrolling moves the viewport without dropping a retained row"
    );
}

#[test]
fn evicting_the_oldest_history_rows_advances_the_scrollback_epoch() {
    let model = model(10, 2);
    model.write(b"one\r\ntwo\r\n");
    let before = model.prediction_screen().scrollback_epoch();

    for index in 0..120 {
        model.write(format!("row{index}\r\n").as_bytes());
    }

    assert!(
        model.prediction_screen().scrollback_epoch() > before,
        "a full scrollback drops its oldest rows and moves every line"
    );
}

#[test]
fn clearing_the_history_advances_the_scrollback_epoch() {
    let model = model(10, 4);
    model.write(b"one\r\ntwo\r\n");
    let before = model.prediction_screen().scrollback_epoch();

    model.clear_history();

    assert!(model.prediction_screen().scrollback_epoch() > before);
}

#[test]
fn reports_the_prompt_sequence_shell_integration_leaves_behind() {
    let model = model(10, 4);
    assert_eq!(
        model.prediction_screen().state(true).prompt_seq,
        None,
        "no prompt was marked yet"
    );

    model.write(b"\x1b]133;A\x07$ ls\r\n");
    assert_eq!(
        model.prediction_screen().state(true).prompt_seq,
        None,
        "no finished command has confirmed a prompt yet"
    );

    model.write(b"\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
    assert_eq!(
        model.prediction_screen().state(true).prompt_seq,
        None,
        "the command just finished"
    );

    model.write(b"\x1b]133;A\x07");
    assert_eq!(model.prediction_screen().state(true).prompt_seq, Some(2));

    model.write(b"\x1b]133;C\x07");
    assert_eq!(
        model.prediction_screen().state(true).prompt_seq,
        None,
        "the command is running"
    );

    model.write(b"\x1b]133;D;0\x07\x1b]133;A\x07");
    assert_eq!(model.prediction_screen().state(true).prompt_seq, Some(3));
}

#[test]
fn reports_the_text_version_the_cells_were_copied_at() {
    let model = model(10, 4);
    let before = model.prediction_screen().content_version();

    model.write(b"abc");

    assert!(model.prediction_screen().content_version() > before);
}
