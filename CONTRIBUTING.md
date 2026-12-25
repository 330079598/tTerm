# Contributing to tTerm

Thanks for helping out. Issues and pull requests are both welcome.

The rules for changing the code (size limits, where code goes, Rust conventions,
commit messages) live in [AGENTS.md](./AGENTS.md). They apply to people and
coding agents alike, so read it before your first pull request.

## Prerequisites

- Use the current Node.js LTS (as in CI). The repository scripts use plain
  Node, with no package manager or npm dependencies.
- Rust via rustup. `rust-toolchain.toml` pins the compiler, rustfmt and Clippy.
- **Windows**: Microsoft C++ Build Tools.
- **macOS**: Xcode Command Line Tools.
- **Linux**: the GPUI build libraries listed in
  `crates/tterm-gpui/README.md`; CI installs the same packages in
  `.github/workflows/check.yml`.

The scripts have zero Node dependencies, so there is no install step. Updater
signatures use the existing minisign key through
`node scripts/packaging/gpui/sign-artifact.mjs`; see
[the packaging README](./scripts/packaging/gpui/README.md) for the variables.

## Build and run

```bash
cargo run -p tterm-gpui
```

On macOS, `.cargo/config.toml` runs the app through
`scripts/macos-dev-bundle.sh`, which creates the isolated
`tTerm GPUI Dev.app` bundle with the `com.stone.tTerm.gpui-dev`
identity. Linux and Windows run the binary from `target/debug` directly.

To build the release binary:

```bash
cargo build --release -p tterm-gpui
```

The installers are built by the platform scripts in `scripts/packaging/gpui/`;
see [their README](./scripts/packaging/gpui/README.md) for the pinned
`cargo-packager` version and the macOS signing and notarization variables.

## Checks

Every change must pass these. CI runs the first two in
`.github/workflows/check.yml`, with clippy and the Rust tests on Linux, Windows
and macOS. The release measurements run from the release workflows.

```bash
node scripts/tokens/generate.mjs --check && node scripts/check-file-size.mjs && node --test scripts/migration/*.test.mjs scripts/perf/*.test.mjs scripts/packaging/gpui/*.test.mjs scripts/app-icon/*.test.mjs .github/scripts/*.test.mjs
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
node scripts/perf/gpui-release-frame-budget.mjs
```

The last command runs two independent release measurements through one entry
point: the 30-session foreground frame budget and the 30-session background
throughput. Both are `#[ignore]`d release fixtures that run alone on an idle
machine, so CI runs them from the release workflows on a dedicated
`macos-15-intel` job instead of the parallel Check matrix. A push to `dev` or
`main` does not run them. The frame fixture keeps the 16.667 ms p95 budget and must
show background progress during the sampled frames; the throughput fixture
requires exactly 1 MiB applied and acknowledged per session (30 MiB total)
within a fixed 500 ms deadline (at least 60 MiB/s). The script fails closed when
a fixture is renamed or missing, an evidence line is absent or malformed, only
one measurement runs, the deadline is missed, or an assertion fails. See
[decision 020](./docs/gpui-migration/decisions/020-independent-frame-and-throughput-measurements.md).

Don't silence a failing check to get it green: no `--no-verify`, no blanket
`#[allow]`, and no raising a size limit or a baseline entry.
[AGENTS.md](./AGENTS.md) explains the file and function size limits and how to
split a file that is already too big.

## Scripts

```bash
node --test scripts/migration/*.test.mjs scripts/perf/*.test.mjs scripts/packaging/gpui/*.test.mjs scripts/app-icon/*.test.mjs .github/scripts/*.test.mjs  # Script, migration, performance and release tooling tests
node scripts/check-file-size.mjs       # File size limits
node scripts/tokens/generate.mjs --check  # tterm-ui constants match tokens.json
node scripts/tokens/generate.mjs       # Regenerate them from crates/tterm-ui/tokens.json
node scripts/update-themes.mjs         # Refresh the theme library from iTerm2-Color-Schemes
node scripts/app-icon/build.mjs        # Regenerate the app, mascot and bundle icons
pwsh -NoProfile -File scripts/packaging/inno/build-installer.ps1  # Build the local Windows self-test installer
```

## How tTerm is built

The application is the GPUI client in `crates/tterm-gpui/`, drawn with
`gpui-kit`. The terminal model is built on `alacritty_terminal`; local terminals use
`portable-pty`, and SSH and SFTP use `russh` and `russh-sftp`.

Settings stay in `config.json`. Everything else (connections, tunnels, known
hosts, commands, custom themes, the restored session, backup and sync settings,
and encrypted secrets) lives in a local SQLite database, `tterm.db`. Saved
passwords use envelope encryption: each secret is encrypted with a data key,
and only that key is protected by the system credential store or a master
password.

### Tech stack

- **UI**: Rust, GPUI through `gpui-kit`, `alacritty_terminal`, `tterm-terminal-view`
- **Backend**: Rust, Tokio, `portable-pty`, `russh`, `russh-sftp`, SQLite
  (`rusqlite`), keyring, `aes-gcm`, `argon2`, `zeroize`
- **Tooling**: Node.js LTS for scripts, `cargo-packager` 0.11.8 for release
  packaging

### Project structure

```text
.
├── crates/
│   ├── tterm-gpui/           # GPUI application: windows, panes, settings
│   ├── tterm-core/           # Domain, PTY, SSH, SFTP, tunnels, backup, sync, database
│   ├── tterm-ui/             # Shared GPUI widgets and design tokens
│   ├── tterm-terminal/       # Framework-free Terminal model
│   ├── tterm-terminal-view/  # GPUI terminal rendering and input
│   └── tterm-platform/       # Native platform capabilities behind traits
├── docs/                     # Documentation and screenshots
├── scripts/                  # Size, token, theme, packaging and performance tooling
└── .github/workflows/        # CI and release workflows
```

### Things to watch

- Interactions in the GPUI client should hold up with many tabs, split panes and
  transfers running at once.
- Rust functions should return errors the user can act on, since the UI shows
  them as they are.
- File transfers should expose progress, cancellation and failure states.
- Password, key and host-fingerprint flows must stay local, safe and explicit.
- New persisted data needs a database migration
  (`crates/tterm-core/src/db/migrations.rs`) and must be covered by backup and import.
- User-facing text uses the shared catalogue; every key must exist in both
  `crates/tterm-core/assets/locales/en.json` and
  `crates/tterm-core/assets/locales/zh.json`.
- Blocking file, database, keychain or crypto work must not run on the UI
  thread; see [AGENTS.md](./AGENTS.md).

For how ZMODEM works and how to run its integration tests against real
`lrzsz`, see [docs/zmodem.md](./docs/zmodem.md#implementation).

## Releases

GitHub Actions builds and publishes releases:

- **release-gpui.yml** is started by hand. It builds macOS (Apple Silicon and
  Intel), Windows x64 and Linux x64, verifies the package set and updater
  signatures, and publishes an isolated GPUI prerelease. It never touches the
  Tauri release channels.
- **sync-release-notes.yml** runs on release edits or by hand and copies
  release notes into a channel's updater manifest.
- **check.yml** runs the checks above; **sudo-mode.yml** runs the real-host sudo
  and SFTP tests. The release workflows call **rust-frame-budget.yml** and
  publish only after that measurement passes.

The packaging contract, signing variables and updater manifest names are in
`scripts/packaging/gpui/README.md` and `.github/workflows/release-gpui.yml`.
