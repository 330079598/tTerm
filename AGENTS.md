# AGENTS.md

Rules for anyone changing this repository: people, Claude Code, Codex,
opencode, or any other coding agent. Where an instruction conflicts with a
habit or default of yours, this file wins.

## Project

tTerm is a native desktop SSH terminal written in Rust and drawn with GPUI.

- `crates/`: the workspace the application is built from.
- `crates/tterm-gpui/`: the application itself: windows, panes, settings and everything the user sees and clicks.
- `crates/tterm-core/`: the backend, which handles PTY, SSH, SFTP, tunnels, backup, sync and the database.
- `crates/tterm-ui/`: the widgets the interface draws with, and the design tokens it draws from.
- `crates/tterm-terminal/` and `crates/tterm-terminal-view/`: the framework-free terminal model and its GPUI input encoders.
- `crates/tterm-platform/`: native platform capabilities behind traits the interface injects.
- The repository scripts use plain Node (no package manager or npm dependencies).
  Run every `cargo` command from the repository root;
  the workspace holds `crates/*`, so pass `--workspace` to commands that take a
  package selection.

## Before you finish

Run these checks and make them pass. CI runs them in
`.github/workflows/check.yml`, with clippy and the tests on Linux,
Windows and macOS.

```sh
node scripts/tokens/generate.mjs --check && node scripts/check-file-size.mjs && node --test scripts/perf/*.test.mjs scripts/packaging/gpui/*.test.mjs scripts/app-icon/*.test.mjs .github/scripts/*.test.mjs
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

- Don't silence a failing check to get it green. That means no `--no-verify`,
  no blanket `#[allow]`, and no raising a limit or a baseline entry. Fix the
  cause.
- If you can't fix it, stop and say so.

### Manual performance measurement (on demand)

Do not run this on every commit. Run it manually on an idle machine only when
changing terminal parsing, rendering or pipeline hot paths (or trigger
`.github/workflows/rust-frame-budget.yml` manually in GitHub Actions):

```sh
node scripts/perf/gpui-release-frame-budget.mjs
```

- It runs two independent release measurements through the same entry point:
  the 30-session foreground frame budget and the 30-session background
  throughput. Both fixtures are `#[ignore]`d so `cargo test --workspace` keeps
  its default parallelism and never runs them; the script builds the release
  lib test binary once, checks that libtest lists each ignored test by its full
  name, and runs each alone with `--exact --ignored --nocapture --test-threads=1`.
- Neither `check.yml` nor the release workflows run it automatically;
  `.github/workflows/rust-frame-budget.yml` is `workflow_dispatch`-only on
  `macos-15-intel`.
- The frame fixture keeps 30 active parsers, the 2 ms pacing, 100 ms warm-up,
  120 baseline and 120 loaded frames, and the 16.667 ms p95 budget. It requires
  all 30 sessions to advance in warm-up and the sampled frame window to show
  real background progress. The throughput fixture uses 30 fresh parsers, sends
  exactly 1 MiB through each (30 MiB total) in 16 KiB printable blocks at a
  2 ms cadence, starts its timer before any input, and requires every session's
  applied and acknowledged counters to reach 1 MiB within a fixed 500 ms
  deadline (at least 60 MiB/s). Neither measurement reads the other's data.
- The script exits non-zero when either test is renamed, when a filter matches
  zero or several tests, when the harness runs in the wrong mode, when one
  measurement is missing or its evidence line is absent or malformed, when the
  500 ms deadline is missed, or when an assertion fails.
- A pass only says the terminal pipeline keeps up under that load; it does not
  replace using the app on a real desktop.
  When running it, reach green by fixing the cause, not by touching the load,
  the pacing, the sampling window, the 16.667 ms p95 budget, the 500 ms
  deadline or the 30 MiB total. If the numbers miss, stop and report the
  measured values.

## Size limits

Big files are the main maintenance problem in this codebase. The limits are
enforced. Test files and generated files are exempt.

| What | Limit | Enforced by |
| --- | --- | --- |
| `.rs` file | 800 lines | `node scripts/check-file-size.mjs` |
| Rust function | 150 lines | clippy `too_many_lines` (threshold in `clippy.toml` at the repository root) |
| Rust function arguments | 7 | clippy `too_many_arguments` |

### Files that are already too big

- `scripts/file-size-baseline.json` lists the files that were already over the
  limit when it came in. A listed file may shrink but must never grow.
- After you shrink one, run `node scripts/check-file-size.mjs --update` to
  lower its entry. That command never raises an entry or adds a new one.
- If a listed file must grow, split it first.
- Rust functions that were already too long carry
  `#[expect(clippy::too_many_lines, reason = ...)]`. The `expect` turns into
  an error once the function is short enough, so delete the attribute then.
- Never add new `expect` or `allow` attributes for length.

### Splitting files

When you touch a big file, leave it smaller than you found it. Don't add a
feature to a file that is already over its limit; split the file first, in a
separate commit.

- **Rust modules.** `mod.rs` holds the module's types, constants and its public
  entry points. The logic goes in submodules, one per responsibility.
  `crates/tterm-core/src/backup/` is the model: `archive`, `export`, `apply`,
  `snapshot`, `diff`, `automatic`, and `tests.rs`.
- **Rust tests.** When a module's inline `mod tests` grows past about 200
  lines, move it to a sibling `tests.rs` file and declare it with
  `#[cfg(test)] mod tests;`.

## Where code goes

- `crates/tterm-gpui/` holds the application: one module per window area,
  setting page or panel, with its submodules and tests in the same folder.
- `crates/tterm-core/` holds the domain, one module per domain: `ssh`, `sftp`,
  `tunnel`, `backup`, `sync`, `profiles`, `terminal`, and so on.
- `crates/tterm-ui/` holds the shared widgets. `src/tokens/palette.rs` and
  `src/tokens/type_scale.rs` are generated from `tokens.json` by
  `node scripts/tokens/generate.mjs`; change the JSON, never the Rust.
- `crates/tterm-platform/` holds the native capabilities behind traits, so a
  caller can inject a test double.
- Logic that has nothing to do with drawing belongs in `tterm-core`, so it can be
  tested without a window.
- Each crate's `lib.rs` wires its modules together and must not hold domain
  logic.

## Dependencies and third-party code

- GPUI comes only through the `gpui-kit` version pinned in the root
  `Cargo.toml`, and terminal state only from the official `alacritty_terminal`
  crate. Both come from crates.io: no git dependency, no fork, no personal
  branch, and no `gpui-fast` feature, which is an unofficial GPUI variant.
  Individually maintained forks tend to go unmaintained, which is why.
- If GPUI needs a fix, replace the same version's source through
  `[patch.crates-io]` instead of forking Zed.
- Zed's terminal crates are GPL-3.0-or-later and tTerm is MIT. You may read
  them for ideas, but never copy their code, comments, tests or private
  identifiers, and don't translate them function by function. Never add a GPL
  dependency.
- Code copied from Alacritty or another permissively licensed project keeps
  its license header and is listed in `docs/third-party.md`.

## Rust conventions

- **Too many arguments.** When a function needs more than 7 arguments, group
  them in a struct. Examples are `ConnectContext` and `SshTarget` in
  `ssh/jump/connect.rs`, and `DeleteBatch` in `sftp/internal/api/delete/batch.rs`.
- **Blocking work.** A file, database, keychain or crypto call that runs on the
  UI thread freezes the window. Start it from `cx.spawn` and move the blocking
  part into `core::blocking::run_blocking`, then deliver the result back through
  an event or a state update.
- **Errors.** Functions return `Result<T, String>`, which matches the rest of
  the codebase. Write messages the user can act on, and don't add a new error
  style in only one module.
- **No panics in new production code.** Use `?` or a handled error instead
  of `unwrap()` and `expect()` outside tests.
- **Imports.** Import each item from the module that defines it. Avoid
  `pub use` re-exports, which give one item two paths.

## Comments

- Comments explain why. The code already says what it does.
- Write them as full sentences.
- Write doc comments on public items and on any item whose purpose isn't
  obvious from its name.

## Commits

- Start the summary with a gitmoji code that fits the change: `:sparkles:`,
  `:bug:`, `:zap:`, `:recycle:`, `:white_check_mark:` and so on. Follow it with
  what changed and why.
- Make one logical change per commit. A refactor that moves code goes in its
  own commit, apart from any behavior change.
- Don't add `Co-Authored-By` trailers or any other AI-attribution lines to
  commits or pull requests.
