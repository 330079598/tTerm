//! Allocator-backed evidence that sustained output and repeated resizes keep
//! one terminal model's live memory bounded.
//!
//! Both checks count every allocation in the process, so the binary has
//! exactly one non-ignored `#[test]` entry point and each part is a helper it
//! calls in turn. Libtest then starts no parallel worker, and no harness
//! bookkeeping can allocate between a measurement's two reads. Adding a second
//! non-ignored test here would let another worker allocate inside a
//! measurement.
//!
//! Measurements are taken at the same stable point every time: the write has
//! returned, the byte buffers have been dropped, the snapshots have been
//! dropped, and the model is back on the main screen with a full scrollback.
//! The difference uses `checked_sub` so a measurement that grew past the
//! baseline is reported instead of overflowing.
//!
//! The soak test is `#[ignore]`d so the default suite stays short. It must run
//! alone (`--ignored --exact`), because libtest would otherwise let the
//! non-ignored test allocate between its samples.

use std::alloc::{GlobalAlloc, Layout, System};
use std::env;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::mode::Modes;
use tterm_terminal::terminal::{Config, Terminal};

/// Counts live bytes allocated through the global allocator.
struct CountingAllocator;

static LIVE_BYTES: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            LIVE_BYTES.fetch_add(layout.size() as isize, Ordering::SeqCst);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as isize, Ordering::SeqCst);
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_pointer = unsafe { System.realloc(pointer, layout, new_size) };
        if !new_pointer.is_null() {
            LIVE_BYTES.fetch_add(new_size as isize - layout.size() as isize, Ordering::SeqCst);
        }
        new_pointer
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const COLUMNS: usize = 80;
const LINES: usize = 24;
const SCROLLBACK: usize = 2_000;
const CELL: CellSize = CellSize::new(8, 16);
const MAIN_GRID: GridSize = GridSize::new(COLUMNS, LINES);
const MEMORY_LIMIT: isize = 512 * 1024;
const MARKER: &str = "memory-marker-main-screen";

const WARMUP_LINES: usize = 10_000;
const ROUNDS: usize = 5;
const LINES_PER_ROUND: usize = 20_000;
const ALT_SWITCH_EVERY: usize = 2_500;

const RESIZE_CYCLES: usize = 50;
const STRESS_GRIDS: [GridSize; 4] = [
    GridSize::new(80, 24),
    GridSize::new(40, 12),
    GridSize::new(120, 36),
    GridSize {
        columns: 1,
        screen_lines: 1,
    }
    .clamped(),
];
const ALT_GRID: GridSize = GridSize::new(100, 30);

const SOAK_ENV: &str = "TTERM_MEMORY_SOAK_SECS";
const SOAK_MIN_SAMPLES: usize = 10;
const SOAK_LINES_PER_BATCH: usize = 500;

fn live_bytes() -> isize {
    LIVE_BYTES.load(Ordering::SeqCst)
}

fn model() -> Terminal {
    Terminal::new(
        Config {
            scrollback: SCROLLBACK,
            ..Config::default()
        },
        MAIN_GRID,
        CELL,
    )
}

/// Appends one line that exercises truecolor, wide characters, and an OSC 8
/// hyperlink, and is long enough to wrap at every stress width.
fn push_line(bytes: &mut Vec<u8>, index: usize) {
    let red = (index * 31) % 256;
    let green = (index * 53) % 256;
    let blue = (index * 97) % 256;
    let line = format!(
        "\x1b[38;2;{red};{green};{blue}m{index:06}\x1b[0m 中文 データ \x1b]8;;https://example.com/{index}\x1b\\link\x1b]8;;\x1b\\ \x1b[1;4mattr\x1b[0m 0123456789abcdefghij0123456789abcdefghij0123456789abcdefghij\r\n"
    );
    bytes.extend_from_slice(line.as_bytes());
}

fn output_lines(start: usize, count: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(count * 128);
    for index in start..start + count {
        push_line(&mut bytes, index);
    }
    bytes
}

/// Enters the alternate screen, draws, clears, and returns to the main screen.
///
/// The switch and the clear are what a full-screen program does to the
/// alternate buffer; they must not touch the primary history or leak storage.
fn alternate_screen_cycle(model: &Terminal, seed: usize) {
    model.write(b"\x1b[?1049h");
    let entered = model.snapshot();
    assert!(
        entered.modes().contains(Modes::ALT_SCREEN),
        "the alternate screen must be active after entering it"
    );
    drop(entered);

    let mut bytes = output_lines(seed, LINES);
    bytes.extend_from_slice(b"\x1b[H\x1b[2J\x1b[3J");
    model.write(&bytes);
    drop(bytes);

    model.write(b"\x1b[?1049l");
    let left = model.snapshot();
    assert!(
        !left.modes().contains(Modes::ALT_SCREEN),
        "the main screen must be restored after leaving the alternate screen"
    );
    drop(left);
}

/// Clears the main history and refills it to capacity, so the next measurement
/// sees the same steady state the warm-up ended in.
fn refill_history(model: &Terminal, start: usize) {
    model.write(b"\x1b[H\x1b[2J\x1b[3J");
    let bytes = output_lines(start, SCROLLBACK + LINES);
    model.write(&bytes);
    drop(bytes);

    let snapshot = model.snapshot();
    assert_eq!(
        snapshot.history_size(),
        SCROLLBACK,
        "the history must be full before a measurement"
    );
    assert!(
        !snapshot.modes().contains(Modes::ALT_SCREEN),
        "a measurement must not run on the alternate screen"
    );
    drop(snapshot);
}

/// Brings a fresh model to the steady state both parts compare against.
fn warm_up(model: &Terminal) -> isize {
    let mut bytes = Vec::with_capacity(64 * 1024);
    for index in 0..WARMUP_LINES {
        if index > 0 && index % ALT_SWITCH_EVERY == 0 {
            model.write(&bytes);
            bytes.clear();
            alternate_screen_cycle(model, index);
        }
        push_line(&mut bytes, index);
    }
    model.write(&bytes);
    drop(bytes);

    alternate_screen_cycle(model, WARMUP_LINES);
    refill_history(model, WARMUP_LINES);
    live_bytes()
}

/// Streams one round of output, with periodic alternate-screen switches and a
/// clear-and-refill, and leaves the model at the measured steady state.
fn stream_round(model: &Terminal, round: usize) {
    let offset = round * LINES_PER_ROUND;
    let mut bytes = Vec::with_capacity(64 * 1024);
    for index in 0..LINES_PER_ROUND {
        if index > 0 && index % ALT_SWITCH_EVERY == 0 {
            model.write(&bytes);
            bytes.clear();
            alternate_screen_cycle(model, offset + index);
        }
        push_line(&mut bytes, offset + index);
    }
    model.write(&bytes);
    drop(bytes);

    alternate_screen_cycle(model, offset + LINES_PER_ROUND);
    refill_history(model, offset + LINES_PER_ROUND);
}

/// Part 1: sustained output must not grow live memory past the warm-up state.
///
/// The warm-up fills the scrollback and runs the alternate-screen path, so the
/// rounds reach the same structures instead of paying for their first use.
fn sustained_output_stays_bounded() {
    let model = model();
    let warmup_bytes = warm_up(&model);

    for round in 1..=ROUNDS {
        stream_round(&model, round);
        let live = live_bytes();
        let delta = live
            .checked_sub(warmup_bytes)
            .expect("live-byte difference must fit in isize");
        println!("sustained-memory: round={round} live_bytes={live} delta_from_warmup={delta}");
        assert!(
            delta <= MEMORY_LIMIT,
            "round {round} grew {delta} bytes above the {warmup_bytes}-byte warm-up baseline, over the {MEMORY_LIMIT}-byte limit"
        );
    }
}

fn screen_contains(model: &Terminal, needle: &str) -> bool {
    let snapshot = model.snapshot();
    let found = snapshot.rows().iter().any(|row| {
        row.cells()
            .iter()
            .map(|cell| cell.ch)
            .collect::<String>()
            .contains(needle)
    });
    drop(snapshot);
    found
}

/// Writes the marker on its own line at the bottom of the main screen.
fn write_marker(model: &Terminal) {
    let mut bytes = Vec::with_capacity(MARKER.len() + 16);
    bytes.extend_from_slice(b"\r\n\x1b[0m\x1b[2K");
    bytes.extend_from_slice(MARKER.as_bytes());
    bytes.extend_from_slice(b"\r\n");
    model.write(&bytes);
}

fn populate_resize_fixture(model: &Terminal) {
    let bytes = output_lines(0, SCROLLBACK + LINES);
    model.write(&bytes);
    drop(bytes);

    write_marker(model);
    assert!(
        screen_contains(model, MARKER),
        "the marker must be on the main screen before the resize cycles"
    );
    let snapshot = model.snapshot();
    assert_eq!(
        snapshot.history_size(),
        SCROLLBACK,
        "the resize fixture must fill the scrollback"
    );
    drop(snapshot);
}

/// Resizes and checks, from a fresh snapshot, that the cursor is still inside
/// the grid the model reports.
fn resize_and_check(model: &Terminal, grid: GridSize) {
    model.resize(grid, CELL);

    let snapshot = model.snapshot();
    let point = snapshot.cursor().point;
    let actual = snapshot.grid();
    assert!(
        point.column < actual.columns,
        "cursor column {} is outside the {} columns after resizing to {}x{}",
        point.column,
        actual.columns,
        actual.columns,
        actual.screen_lines
    );
    assert!(
        point.line >= 0 && (point.line as usize) < actual.screen_lines,
        "cursor line {} is outside the {} screen lines after resizing to {}x{}",
        point.line,
        actual.screen_lines,
        actual.columns,
        actual.screen_lines
    );
    drop(snapshot);
}

/// Enters the alternate screen at the main size, resizes and draws there, then
/// returns and checks that the main screen and its marker survived.
fn alternate_screen_resize_cycle(model: &Terminal, seed: usize) {
    model.write(b"\x1b[?1049h");
    let entered = model.snapshot();
    assert!(
        entered.modes().contains(Modes::ALT_SCREEN),
        "the alternate screen must be active before its resize"
    );
    drop(entered);

    resize_and_check(model, ALT_GRID);
    let mut bytes = output_lines(seed, ALT_GRID.screen_lines);
    bytes.extend_from_slice(b"\x1b[H\x1b[2J\x1b[3J");
    model.write(&bytes);
    drop(bytes);

    model.write(b"\x1b[?1049l");
    let left = model.snapshot();
    assert!(
        !left.modes().contains(Modes::ALT_SCREEN),
        "the main screen must be restored after the alternate-screen resize"
    );
    drop(left);

    resize_and_check(model, MAIN_GRID);
    assert!(
        screen_contains(model, MARKER),
        "the main screen marker must survive the alternate-screen resize"
    );
}

/// Part 2: repeated split-drag resizes and reflow must not hang, lose the main
/// screen, or grow live memory past the populated baseline.
fn sustained_resize_reflow_stays_bounded() {
    let model = model();
    populate_resize_fixture(&model);
    let before_resize = live_bytes();
    let started = Instant::now();

    for cycle in 0..RESIZE_CYCLES {
        for grid in STRESS_GRIDS {
            resize_and_check(&model, grid);
        }
        resize_and_check(&model, MAIN_GRID);
        write_marker(&model);
        assert!(
            screen_contains(&model, MARKER),
            "the marker must be visible before resize cycle {cycle}"
        );
        alternate_screen_resize_cycle(&model, cycle * 64);
    }

    let elapsed = started.elapsed();
    let live_after = live_bytes();
    let delta = live_after
        .checked_sub(before_resize)
        .expect("live-byte difference must fit in isize");
    println!(
        "sustained-resize: cycles={RESIZE_CYCLES} live_before={before_resize} live_after={live_after} delta={delta}"
    );
    assert!(
        elapsed < Duration::from_secs(300),
        "the {RESIZE_CYCLES} resize cycles took {elapsed:?}, which means the model hung"
    );
    assert!(
        delta < MEMORY_LIMIT,
        "the resize cycles grew live memory by {delta} bytes, over the {MEMORY_LIMIT}-byte limit"
    );
}

fn soak_seconds() -> u64 {
    match env::var(SOAK_ENV) {
        Ok(value) if !value.trim().is_empty() => value
            .trim()
            .parse()
            .expect("TTERM_MEMORY_SOAK_SECS must be a whole number of seconds"),
        _ => 1_800,
    }
}

/// Aims for about 60 samples so a short local run still has a first and a
/// second half, while a 30-minute run samples every few seconds at most.
fn sample_interval(duration: Duration) -> Duration {
    (duration / 60).clamp(Duration::from_millis(50), Duration::from_secs(3))
}

/// Streams batches until the duration passes and collects live-byte samples.
///
/// The batch buffer is dropped before each sample, and the sample itself only
/// keeps the `isize`, so every sample is taken at the same point.
fn run_soak(model: &Terminal, duration: Duration, interval: Duration) -> (Duration, Vec<isize>) {
    let expected = (duration.as_millis() / interval.as_millis().max(1)) as usize;
    let mut samples: Vec<isize> = Vec::with_capacity(expected + 16);
    let pause = (interval / 4).clamp(Duration::from_millis(5), Duration::from_millis(250));

    let started = Instant::now();
    let mut next_sample = interval;
    let mut index = 0usize;
    while started.elapsed() < duration {
        let bytes = output_lines(index, SOAK_LINES_PER_BATCH);
        index += SOAK_LINES_PER_BATCH;
        model.write(&bytes);
        drop(bytes);
        thread::sleep(pause);

        if started.elapsed() >= next_sample {
            let snapshot = model.snapshot();
            let history = snapshot.history_size();
            drop(snapshot);
            assert_eq!(
                history, SCROLLBACK,
                "the soak must keep the scrollback full so every sample is steady state"
            );
            samples.push(live_bytes());
            next_sample += interval;
        }
    }
    (started.elapsed(), samples)
}

fn report_soak(elapsed: Duration, samples: &[isize]) {
    assert!(
        samples.len() >= SOAK_MIN_SAMPLES,
        "the soak collected {} samples, fewer than the required {SOAK_MIN_SAMPLES}",
        samples.len()
    );

    let middle = samples.len() / 2;
    let first_half_max = samples[..middle]
        .iter()
        .copied()
        .max()
        .expect("the first half has a sample because enough samples were collected");
    let second_half_max = samples[middle..]
        .iter()
        .copied()
        .max()
        .expect("the second half has a sample because enough samples were collected");
    let delta = second_half_max
        .checked_sub(first_half_max)
        .expect("live-byte difference must fit in isize");
    let monotonic = samples[middle..].windows(2).all(|pair| pair[1] > pair[0]);

    println!(
        "sustained-soak: elapsed_secs={} samples={} first_half_max={first_half_max} second_half_max={second_half_max} delta={delta}",
        elapsed.as_secs(),
        samples.len()
    );
    assert!(
        delta < MEMORY_LIMIT,
        "the second half of the soak is {delta} bytes above the first half, over the {MEMORY_LIMIT}-byte limit"
    );
    assert!(
        !monotonic,
        "the second half of the soak rose on every sample, which is a monotonic leak"
    );
}

/// A day-long run is not needed to prove boundedness, so the default is 30
/// minutes and `TTERM_MEMORY_SOAK_SECS` shortens it for local runs.
#[ignore]
#[test]
fn sustained_30min_memory_soak() {
    let duration = Duration::from_secs(soak_seconds());
    let interval = sample_interval(duration);
    let model = model();
    warm_up(&model);
    let (elapsed, samples) = run_soak(&model, duration, interval);
    report_soak(elapsed, &samples);
}

/// The only non-ignored test in the binary, so libtest runs no parallel worker
/// while a measurement reads the process-wide allocator counter.
#[test]
fn sustained_output_and_resize_self_check() {
    sustained_output_stays_bounded();
    sustained_resize_reflow_stays_bounded();
}
