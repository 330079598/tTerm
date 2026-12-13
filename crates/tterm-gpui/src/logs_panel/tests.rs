//! Regression tests for the replay player.
//!
//! A recording is untrusted input: a corrupt file can store a grid larger
//! than memory. These tests cover normal playback and prove that an initial
//! or resized grid is bounded before it reaches the model.

use super::*;

const FRAME_OUTPUT: u8 = 0;
const FRAME_RESIZE: u8 = 1;

/// One output frame in the format `load_terminal_log_recording` writes.
fn output(at_ms: f64, data: &str) -> Vec<u8> {
    let mut bytes = vec![FRAME_OUTPUT];
    bytes.extend(micros(at_ms).to_le_bytes());
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data.as_bytes());
    bytes
}

/// One size frame in the same format.
fn resize(at_ms: f64, cols: u16, rows: u16) -> Vec<u8> {
    let mut bytes = vec![FRAME_RESIZE];
    bytes.extend(micros(at_ms).to_le_bytes());
    bytes.extend(cols.to_le_bytes());
    bytes.extend(rows.to_le_bytes());
    bytes
}

fn micros(at_ms: f64) -> u64 {
    (at_ms * 1000.0).round() as u64
}

fn recording(frames: &[Vec<u8>]) -> Vec<u8> {
    frames.concat()
}

/// Asserts that the reported size is the grid the model actually built.
fn assert_size_matches_grid(player: &ReplayPlayer) {
    let size = player.size();
    assert_eq!(
        player.terminal.grid_size(),
        GridSize::new(usize::from(size.cols), usize::from(size.rows))
    );
}

#[test]
fn a_recording_starts_paused_at_its_first_frame() {
    let bytes = recording(&[resize(0.0, 20, 4), output(0.0, "hello")]);
    let mut player = ReplayPlayer::from_recording(&bytes, None);

    assert_eq!(player.frame_count(), 2);
    assert!(!player.is_playing());
    assert_eq!(player.position_ms(), 0.0);
    assert_eq!(player.size(), ReplaySize { cols: 20, rows: 4 });
    assert_size_matches_grid(&player);
    assert_eq!(player.screen_text(), "hello");
}

#[test]
fn playback_covers_the_recorded_time_at_the_chosen_rate() {
    let bytes = recording(&[output(0.0, "a"), output(1000.0, "b")]);
    let mut player = ReplayPlayer::from_recording(&bytes, None);
    assert_eq!(player.duration_ms(), 1000.0);

    player.play();
    assert!(player.advance(400.0));
    assert_eq!(player.position_ms(), 400.0);
    assert_eq!(player.screen_text(), "a");

    player.set_speed(2.0);
    assert!(player.advance(300.0));
    assert_eq!(player.position_ms(), 1000.0);
    assert_eq!(player.screen_text(), "ab");
    assert!(!player.is_playing());
    assert!(player.is_finished());
    assert_eq!(player.position_label(), "0:01");
}

#[test]
fn playing_after_the_end_starts_the_recording_over() {
    let bytes = recording(&[output(0.0, "a"), output(1000.0, "b")]);
    let mut player = ReplayPlayer::from_recording(&bytes, None);
    player.play();
    player.advance(5000.0);
    assert!(player.is_finished());

    player.play();
    assert_eq!(player.position_ms(), 0.0);
    assert!(player.is_playing());
    assert_eq!(player.screen_text(), "a");
}

#[test]
fn pausing_and_seeking_back_forget_what_later_frames_changed() {
    let bytes = recording(&[
        resize(0.0, 20, 3),
        output(0.0, "first"),
        output(500.0, " second"),
        output(1000.0, "\r\nthird"),
    ]);
    let mut player = ReplayPlayer::from_recording(&bytes, None);

    player.play();
    assert!(player.advance(1500.0));
    assert_eq!(player.screen_text(), "first second\nthird");

    player.pause();
    assert!(!player.advance(100.0));
    assert_eq!(player.position_ms(), 1000.0);

    player.seek(0.0);
    assert_eq!(player.screen_text(), "first");
    player.seek_fraction(0.5);
    assert_eq!(player.position_ms(), 500.0);
    assert_eq!(player.screen_text(), "first second");
}

#[test]
fn resize_frames_change_the_grid_the_playhead_sees() {
    let bytes = recording(&[resize(0.0, 20, 4), output(0.0, "x"), resize(1000.0, 30, 5)]);
    let mut player = ReplayPlayer::from_recording(&bytes, None);
    assert_eq!(player.size(), ReplaySize { cols: 20, rows: 4 });
    assert_size_matches_grid(&player);

    player.seek(1000.0);
    assert_eq!(player.size(), ReplaySize { cols: 30, rows: 5 });
    assert_size_matches_grid(&player);

    player.seek(0.0);
    assert_eq!(player.size(), ReplaySize { cols: 20, rows: 4 });
    assert_size_matches_grid(&player);
    assert_eq!(player.screen_text(), "x");
}

#[test]
fn an_oversized_initial_size_is_clamped_before_the_model_is_built() {
    // Without the bound the model would try to allocate 65535 by 65535 cells.
    let bytes = recording(&[resize(0.0, u16::MAX, u16::MAX), output(0.0, "kept")]);
    let mut player = ReplayPlayer::from_recording(&bytes, None);

    assert_eq!(
        player.size(),
        ReplaySize {
            cols: MAX_REPLAY_COLUMNS,
            rows: MAX_REPLAY_ROWS,
        }
    );
    assert_size_matches_grid(&player);
    assert_eq!(player.screen_text(), "kept");
}

#[test]
fn every_resize_is_clamped_and_keeps_the_reported_size_on_the_grid() {
    let bytes = recording(&[
        resize(0.0, 20, 4),
        output(0.0, "x"),
        resize(500.0, 0, 0),
        resize(1000.0, u16::MAX, 7),
        resize(1500.0, 7, u16::MAX),
        resize(2000.0, MAX_REPLAY_COLUMNS + 1, MAX_REPLAY_ROWS + 1),
    ]);
    let mut player = ReplayPlayer::from_recording(&bytes, None);
    assert_eq!(player.size(), ReplaySize { cols: 20, rows: 4 });
    assert_size_matches_grid(&player);

    player.seek(500.0);
    assert_eq!(
        player.size(),
        ReplaySize {
            cols: MIN_REPLAY_COLUMNS,
            rows: MIN_REPLAY_ROWS,
        }
    );
    assert_size_matches_grid(&player);

    player.seek(1000.0);
    assert_eq!(
        player.size(),
        ReplaySize {
            cols: MAX_REPLAY_COLUMNS,
            rows: 7,
        }
    );
    assert_size_matches_grid(&player);

    player.seek(1500.0);
    assert_eq!(
        player.size(),
        ReplaySize {
            cols: 7,
            rows: MAX_REPLAY_ROWS,
        }
    );
    assert_size_matches_grid(&player);

    player.seek(2000.0);
    assert_eq!(
        player.size(),
        ReplaySize {
            cols: MAX_REPLAY_COLUMNS,
            rows: MAX_REPLAY_ROWS,
        }
    );
    assert_size_matches_grid(&player);

    // Seeking back rebuilds from the first size, which must be bounded too.
    player.seek(0.0);
    assert_eq!(player.size(), ReplaySize { cols: 20, rows: 4 });
    assert_size_matches_grid(&player);
}

#[test]
fn an_idle_limit_shortens_the_playable_timeline() {
    let bytes = recording(&[output(0.0, "a"), output(60_000.0, "b")]);
    let mut player = ReplayPlayer::from_recording(&bytes, Some(1000.0));
    assert_eq!(player.duration_ms(), 1000.0);

    player.seek(999.0);
    assert_eq!(player.screen_text(), "a");
    player.seek(1000.0);
    assert_eq!(player.screen_text(), "ab");
}

#[test]
fn a_truncated_recording_keeps_the_frames_before_the_cut() {
    let mut bytes = output(0.0, "kept");
    bytes.extend([FRAME_OUTPUT, 1, 2, 3]);

    let mut player = ReplayPlayer::from_recording(&bytes, None);
    assert_eq!(player.frame_count(), 1);
    assert_eq!(player.duration_ms(), 0.0);
    assert_eq!(player.screen_text(), "kept");
}

#[test]
fn wide_characters_keep_one_column_and_lose_their_spacer() {
    let bytes = recording(&[output(0.0, "\u{4f60} a")]);
    let mut player = ReplayPlayer::from_recording(&bytes, None);

    assert_eq!(player.screen_rows(), vec!["\u{4f60} a".to_string()]);
}

#[test]
fn the_font_size_stays_inside_the_range_a_replay_accepts() {
    let mut player = ReplayPlayer::default();
    assert_eq!(player.font_size(), DEFAULT_REPLAY_FONT_SIZE);

    player.set_font_size(1.0);
    assert_eq!(player.font_size(), 6.0);
    player.set_font_size(1000.0);
    assert_eq!(player.font_size(), 48.0);
    player.set_font_size(f64::NAN);
    assert_eq!(player.font_size(), 48.0);
}

#[test]
fn a_bad_playback_rate_is_ignored() {
    let mut player = ReplayPlayer::default();

    player.set_speed(2.0);
    assert_eq!(player.speed(), 2.0);
    player.set_speed(0.0);
    assert_eq!(player.speed(), 2.0);
    player.set_speed(-1.0);
    assert_eq!(player.speed(), 2.0);
    player.set_speed(f64::INFINITY);
    assert_eq!(player.speed(), 2.0);
    player.set_speed(100.0);
    assert_eq!(player.speed(), MAX_REPLAY_SPEED);
}

#[test]
fn an_empty_player_has_nothing_to_show() {
    let mut player = ReplayPlayer::default();
    assert_eq!(player.frame_count(), 0);
    assert_eq!(player.duration_ms(), 0.0);
    assert_eq!(player.progress(), 0.0);
    assert_eq!(player.size(), ReplaySize { cols: 80, rows: 24 });
    assert_size_matches_grid(&player);
    assert!(player.screen_text().is_empty());

    player.toggle_playing();
    assert!(player.is_playing());
    assert!(!player.advance(16.0));
    assert!(!player.is_playing());
}
