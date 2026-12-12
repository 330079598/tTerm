# Windows self-test installer (GPUI)

This builds an Inno Setup installer for the GPUI client so the app can be
installed, launched from a shortcut and uninstalled like a shipped product.

It is for local self-testing only. It is **not** the release installer: release
packaging is [P5-02](../../../docs/gpui-migration/p5-release.md), with the
packaging decisions recorded in
[decision 004](../../../docs/gpui-migration/decisions/004-packaging.md).

## Prerequisite

Inno Setup 6:

```powershell
winget install --id JRSoftware.InnoSetup -e
```

Set `ISCC` to the full path of `ISCC.exe` if it is installed somewhere else.

## Usage

From the repository root:

```powershell
pnpm package:windows:inno
```

The script can also be invoked directly with
`pwsh -NoProfile -File scripts/packaging/inno/build-installer.ps1`.

| Option           | Effect                                                                   |
| ---------------- | ------------------------------------------------------------------------ |
| `-SkipBuild`     | Reuse an existing `target/release/tterm-gpui.exe` instead of building it |
| `-Version <ver>` | Override the version read from `crates/tterm-gpui/Cargo.toml`             |

The script runs
`cargo build --workspace --release --bin tterm-gpui`, stages the
executable together with the pinned ConPTY files, and compiles
`tterm-gpui-dev.iss`.

Output: `target/installer/tTerm-GPUI-Dev_<version>_x64-setup.exe`, or
`%CARGO_TARGET_DIR%\installer\...` when that variable is set. The staged payload
stays in `target/installer/stage`.

## What the installer does

- Installs per user into `%LOCALAPPDATA%\Programs\tTerm GPUI Dev`
  without asking for elevation.
- Creates a Start menu shortcut with AppUserModelID
  `com.stone.tTerm.gpui-dev`, which toast notifications need in order
  to be attributed to the app.
- Offers an optional desktop shortcut.
- Installs `conpty.dll`, `OpenConsole.exe` and `conpty-LICENSE.txt` beside the
  executable, because the app uses the bundled ConPTY in its own directory and
  otherwise falls back to the older one shipped with Windows.

## What it deliberately does not do

- No Explorer folder menu, no `tterm` shell command and no `PATH` entry.
  The executable's own system-integration request writes the production
  `com.stone.tTerm` integration and would overwrite the one belonging to the
  installed Tauri tTerm.
- No auto update.
- No code signing.
- Uninstall keeps application data in
  `%APPDATA%\com.stone.tTerm.gpui-dev`.

## Isolation from the Tauri tTerm

The installer uses its own AppId, install directory, shortcuts and data directory,
so the GPUI self-test build and the Tauri tTerm can be installed side by side.

## Silent install and uninstall

For scripted tests:

```powershell
setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
"%LOCALAPPDATA%\Programs\tTerm GPUI Dev\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
```
