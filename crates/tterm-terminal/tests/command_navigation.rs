//! Command-mark navigation, prompt state and the last command's output.
//!
//! Every test drives the production model with synthetic OSC 133 marks. The
//! expected lines come from the marks the model recorded, so a test that walks
//! from prompt to prompt also checks that scrolling never moves a mark.

use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::terminal::{Config, Terminal};

const COLUMNS: usize = 20;

fn model(lines: usize) -> Terminal {
    Terminal::new(
        Config {
            scrollback: 100,
            ..Config::default()
        },
        GridSize::new(COLUMNS, lines),
        CellSize::new(8, 16),
    )
}

/// A command the shell marked completely: prompt, output and status.
fn command(model: &Terminal, index: usize) {
    model.write(b"\x1b]133;A\x07");
    model.write(format!("$ cmd{index}\r\n").as_bytes());
    model.write(b"\x1b]133;C\x07");
    model.write(format!("out{index}\r\n").as_bytes());
    model.write(format!("\x1b]133;D;{}\x07", index % 2).as_bytes());
}

fn prompt_lines(model: &Terminal) -> Vec<i64> {
    model
        .snapshot()
        .command_marks()
        .iter()
        .map(|mark| mark.prompt_line)
        .collect()
}

/// The retained-history line shown at the top of the viewport.
fn visible_top_line(model: &Terminal) -> i64 {
    let snapshot = model.snapshot();
    snapshot.history_size() as i64 - snapshot.display_offset() as i64
}

#[test]
fn enter_starts_a_command_for_a_shell_without_output_marks() {
    let model = model(6);
    model.write(b"\x1b]133;A\x07");
    model.write(b"$ echo hi");
    assert!(model.note_command_enter(), "Enter starts the command");
    assert!(!model.note_command_enter(), "the command already started");
    model.write(b"\r\nhi\r\n\x1b]133;D;0\x07");

    assert!(model.has_last_command_output());
    assert_eq!(model.last_command_output_text().as_deref(), Some("hi"));
}

#[test]
fn prompt_state_needs_a_finished_command() {
    let model = model(6);
    assert!(!model.is_at_prompt());
    model.write(b"\x1b]133;A\x07");
    assert!(!model.is_at_prompt(), "no D mark has announced a shell yet");
    model.write(b"$ echo hi\r\n\x1b]133;C\x07hi\r\n\x1b]133;D;0\x07");
    assert!(!model.is_at_prompt(), "the command just finished");

    model.write(b"\x1b]133;A\x07");
    assert!(model.is_at_prompt());
    assert!(
        !model.note_command_enter(),
        "the shell sends output marks, so Enter adds none"
    );
    assert!(model.is_at_prompt());
    model.write(b"$ next\r\n\x1b]133;C\x07");
    assert!(!model.is_at_prompt(), "the command is running");
}

#[test]
fn prompt_state_is_unknown_while_marks_are_off() {
    let model = model(6);
    command(&model, 0);
    model.write(b"\x1b]133;A\x07");
    assert!(model.is_at_prompt());

    model.set_command_marks_enabled(false);
    assert!(!model.is_at_prompt());
    assert!(!model.note_command_enter());
    assert!(!model.scroll_to_previous_prompt());
    assert!(!model.scroll_to_next_prompt());
    assert!(!model.has_last_command_output());
}

#[test]
fn prompt_navigation_walks_prompts_and_returns_to_the_bottom() {
    let model = model(3);
    for index in 0..5 {
        command(&model, index);
    }
    let prompts = prompt_lines(&model);
    assert_eq!(prompts.len(), 5);
    let history = model.snapshot().history_size() as i64;
    assert!(
        prompts[3] < history,
        "the earlier prompts are in the history"
    );

    assert!(model.scroll_to_previous_prompt());
    assert_eq!(
        visible_top_line(&model),
        prompts[3],
        "the latest prompt is in view, so skip it"
    );
    assert!(model.scroll_to_previous_prompt());
    assert_eq!(visible_top_line(&model), prompts[2]);

    assert!(model.scroll_to_next_prompt());
    assert_eq!(visible_top_line(&model), prompts[3]);
    assert!(model.scroll_to_next_prompt());
    assert!(
        model.snapshot().is_scrolled_to_bottom(),
        "past the last prompt the view goes to the bottom"
    );

    assert!(model.scroll_to_previous_prompt());
    assert_eq!(visible_top_line(&model), prompts[3]);
}

#[test]
fn previous_prompt_stays_on_a_command_that_is_still_running() {
    let model = model(3);
    for index in 0..5 {
        command(&model, index);
    }
    model.write(b"\x1b]133;A\x07$ sleep 5\r\n\x1b]133;C\x07");
    for _ in 0..10 {
        model.write(b"waiting\r\n");
    }

    let prompts = prompt_lines(&model);
    assert_eq!(prompts.len(), 6);
    assert!(model.scroll_to_previous_prompt());
    assert_eq!(
        visible_top_line(&model),
        prompts[5],
        "the running command's prompt, not the one before it"
    );
}

#[test]
fn prompt_navigation_without_marks_finds_nothing() {
    let model = model(4);
    assert!(!model.scroll_to_previous_prompt());
    assert!(!model.scroll_to_next_prompt());
    assert!(!model.has_last_command_output());
}

#[test]
fn last_output_text_reads_one_row() {
    let model = model(4);
    command(&model, 0);
    assert!(model.has_last_command_output());
    assert_eq!(model.last_command_output_text().as_deref(), Some("out0"));
}

#[test]
fn last_output_text_joins_wrapped_rows() {
    let model = model(4);
    model.write(b"\x1b]133;A\x07$ cmd\r\n\x1b]133;C\x07");
    model.write(b"0123456789012345678901234\r\n");
    model.write(b"\x1b]133;D;0\x07");
    assert_eq!(
        model.last_command_output_text().as_deref(),
        Some("0123456789012345678901234")
    );
}

#[test]
fn last_output_text_is_empty_when_the_command_printed_nothing() {
    let model = model(4);
    model.write(b"\x1b]133;A\x07$ true\r\n\x1b]133;C\x07\x1b]133;D;0\x07");
    assert!(model.has_last_command_output());
    assert_eq!(model.last_command_output_text().as_deref(), Some(""));
}

#[test]
fn last_output_text_is_none_until_a_command_finishes() {
    let model = model(4);
    assert!(model.last_command_output_text().is_none());
    model.write(b"\x1b]133;A\x07$ sleep 1\r\n\x1b]133;C\x07");
    assert!(!model.has_last_command_output());
    assert!(model.last_command_output_text().is_none());
}

#[test]
fn select_last_command_output_selects_the_output_lines() {
    let model = model(4);
    command(&model, 0);
    assert!(model.select_last_command_output());
    assert_eq!(model.selection_text().as_deref(), Some("out0"));
}

#[test]
fn select_last_command_output_spans_several_rows() {
    let model = model(4);
    model.write(b"\x1b]133;A\x07$ cmd\r\n\x1b]133;C\x07one\r\ntwo\r\n\x1b]133;D;0\x07");
    assert!(model.select_last_command_output());
    assert_eq!(model.selection_text().as_deref(), Some("one\ntwo"));
}

#[test]
fn select_last_command_output_needs_a_finished_command() {
    let model = model(4);
    assert!(!model.select_last_command_output());
    model.write(b"\x1b]133;A\x07$ cmd\r\n\x1b]133;C\x07");
    assert!(!model.select_last_command_output());
    assert!(!model.has_selection());
}
