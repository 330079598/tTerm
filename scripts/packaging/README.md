# GPUI packaging

These scripts build the GPUI application as `app` and `dmg` on macOS, NSIS on
Windows, and AppImage, deb and RPM on Linux. Stable and beta-dev releases
also include an Arch Linux package and its standalone `PKGBUILD`.

## Pinned tool

AppImage, deb, macOS and Windows packaging use cargo-packager 0.11.8. Install
the pinned release, not a newer one:

```sh
cargo install --locked --version 0.11.8 cargo-packager
```

The Linux RPM is built with the system `rpmbuild` from the `rpm` package,
because cargo-packager 0.11.8 has no RPM backend. Ubuntu 24.04's `rpm` package
provides `rpmbuild` and is already installed by the release workflow and the
Linux dependency command below.

The scripts also need Node (for `packager-config.mjs`, `rpm.mjs`, the notice
generator and `sign-artifact.mjs`). The packaging helpers have zero Node
dependencies, so no install step is needed.

## Build locally

Every script resolves the channel identity and the expected artifact name
from `packager-config.mjs`; the product name, the channel table and the
updater file names are not duplicated in the shell and PowerShell code.

macOS:

```sh
./scripts/packaging/build-macos.sh \
  --arch aarch64 --version 0.8.3 --channel production
```

Windows (PowerShell):

```powershell
./scripts/packaging/build-windows.ps1 `
  -Version 0.8.3 -Channel production -Arch x86_64
```

Linux:

```sh
./scripts/packaging/build-linux.sh --version 0.8.3 --channel production
```

Common options are `--stage-dir` / `-StageDir`, `--out-dir` / `-OutDir`,
`--packager-bin` / `-PackagerBin`, and `--skip-build` / `-SkipBuild`, which
packages the binary that is already built or staged. The Linux script also
takes `--skip-rpm`, `--rpmbuild-bin` and `--rpm-release`. The default version
is the one in `crates/tterm-gpui/Cargo.toml`; the default channel is `production`.

Every build script builds the `dist` profile, which is `release` with
incremental compilation, and injects `TTERM_APP_VERSION` and
`TTERM_APP_CHANNEL` into the `cargo build` environment at compile
time, so the binary embeds the exact release version and channel identity.

Linux writes AppImage and deb with cargo-packager, then generates the RPM with
`rpm.mjs` and system `rpmbuild`. `rpm` is never passed to cargo-packager.
Because RPM cannot carry the `-` of a SemVer prerelease in its version,
`packager-config.mjs` splits `0.8.3-beta.1` into version `0.8.3` and release
`beta.1`; a stable version uses release `1`, and every RPM carries Epoch `1`.
The generated spec installs the main executable at `/usr/bin/<main binary>`,
the notices at `/usr/lib/<package name>/THIRD-PARTY-NOTICES.txt`, the desktop
entry at `/usr/share/applications/<package name>.desktop` and the PNG icons
under `/usr/share/icons/hicolor/`, and declares the `LINUX_RPM_DEPENDS`
runtime requirements from `packager-config.mjs`.

The output names are the updater contract:

| Target | Artifact |
| --- | --- |
| macOS arm64 | `tTerm_aarch64.app.tar.gz` |
| macOS x64 | `tTerm_x64.app.tar.gz` |
| Windows x64 | `tTerm_<version>_x64-setup.exe` |
| Linux AppImage | `tTerm_<version>_amd64.AppImage` |
| Linux deb | `tTerm_<version>_amd64.deb` |
| Linux RPM | `tTerm-<base>-<release>.x86_64.rpm` |

cargo-packager names Linux files after the binary's architecture (`x86_64`),
so `build-linux.sh` renames the single artifact of each format to the `amd64`
name the updater manifest matches. The RPM helper moves the single `rpmbuild`
result to the updater name (`<product>-<base>-<release>.x86_64.rpm`) as well.
Clean the out directory between runs when you change versions, otherwise the
AppImage/deb rename sees more than one candidate.

### RPM dry-run and preflight

`rpm.mjs` can validate the RPM plan without running `rpmbuild`, including on
macOS and Windows:

```sh
node scripts/packaging/rpm.mjs \
  --version 0.8.3-beta.1 --channel production --arch x86_64 \
  --stage-dir target/gpui-packaging/linux-x86_64/stage \
  --out-dir target/gpui-packaging/linux-x86_64/out \
  --work-dir target/gpui-packaging/linux-x86_64/rpmbuild \
  --dry-run
```

`--dry-run` writes the spec and desktop entry into the work directory and
prints the `rpmbuild` command and arguments as JSON without requiring
`rpmbuild` or staged inputs. `--preflight` additionally checks that the staged
binary, notices, icons and `rpmbuild` are available, and fails with all
problems listed. `build-linux.sh --dry-run` and `build-linux.sh --preflight`
forward to the same helper.

## Third-party notices

`gen-third-party-notices.mjs` collects the licenses of the normal (non-dev,
non-build) Cargo dependencies of `tterm-gpui` for all four release
targets, plus the bundled notices (ConPTY, the Rust standard library and SQLite,
Alacritty, Lucide, xterm.js addons, iTerm2-Color-Schemes, the Bash and Git logos).
The packaging scripts run it into the staging directory:

```sh
node scripts/packaging/gen-third-party-notices.mjs --out staging/THIRD-PARTY-NOTICES.txt
```

`--json <path>` writes the structured data instead, and `--targets` narrows the
target list. The macOS and Linux packages carry the file as a resource; the
Windows package stages it next to the executable and NSIS installs it there.

## Signing

Updater signatures use the existing Tauri minisign key. Set one of these, plus
the password when the key has one:

- `TAURI_SIGNING_PRIVATE_KEY`: the key as a string.
- `TAURI_SIGNING_PRIVATE_KEY_PATH`: a path to the key file.
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: the key password.

The scripts call `node scripts/packaging/sign-artifact.mjs --app-version
<version> <artifact>` and write `<artifact>.sig` next to every updater
artifact: the macOS
`.app.tar.gz`, the Windows NSIS installer, and the Linux AppImage, deb and RPM.
Neither the key nor the password is ever printed. When neither key variable is
set, signing is skipped with a log line so a local build can finish without
release credentials.

macOS code signing reads `APPLE_SIGNING_IDENTITY`; without it cargo-packager
uses the ad-hoc identity `-`. Notarization is optional and runs only when one
complete credential set is present:

- Apple ID: `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`.
- App Store Connect API key: `APPLE_API_KEY`, `APPLE_API_ISSUER`,
  `APPLE_API_KEY_PATH`.

The DMG and the `.app` are submitted with `xcrun notarytool submit --wait`
(the `.app` is zipped for the submission) and the artifacts are stapled with
`xcrun stapler staple` before the updater archive is created. A partial
credential set fails the build instead of silently shipping an unnotarized
package.

## Linux dependencies

Build on Ubuntu 24.04 with the same libraries the GPUI checks use:

```sh
sudo apt-get install -y \
  libfontconfig-dev libfreetype-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libx11-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libvulkan-dev libgl1-mesa-dev libegl1-mesa-dev libdbus-1-dev patchelf rpm
```

The deb and RPM declare their runtime dependencies from
`packager-config.mjs`: fontconfig and freetype for text, Wayland and X11 with
xcb and xkbcommon for windows and input, Vulkan plus the GL/EGL fallbacks for
wgpu, and dbus.

## Arch Linux (x86_64)

### Building tterm from the local checkout

The [source PKGBUILD](arch/source/PKGBUILD) uses the workspace lockfile and
the same `dist` profile as the Linux release. Keep the recipe in the checkout.
With `base-devel` installed, start at the repository root as a regular user.

```sh
cd scripts/packaging/arch/source
makepkg -si
```

The package conflicts with `tterm-bin` because both install the same commands
and desktop entry. The release workflows and AUR use only the binary recipe.

### Building tterm-bin for a release

After `build-linux.sh` produces the production RPM, run the following commands
as a regular user on Ubuntu 24.04. Use the same version for both steps.

```sh
sudo apt-get install -y makepkg pacman-package-manager libarchive-tools fakeroot zstd
node scripts/packaging/arch.mjs build 0.8.3 target/gpui-packaging/linux-x86_64/out
node scripts/packaging/arch.mjs verify 0.8.3 target/gpui-packaging/linux-x86_64/out
```

The build pins the production RPM and tagged MIT license by SHA-256 in a copy
of [arch/PKGBUILD](arch/PKGBUILD). Both files are supplied locally so the
release can be built before the tag is public. The recipe extracts the binary,
desktop entry, icons and notices with `bsdtar`. The resulting package includes
`/usr/bin/tTerm` and a lowercase `tterm` symlink. Pacman manages upgrades, so
the Arch assets stay outside the in-app updater manifest.

The two release workflows publish `PKGBUILD` and
`tterm-bin-<pkgver>-1-x86_64.pkg.tar.zst`. For example, `0.8.3-beta.12`
becomes `0.8.3beta12`, which pacman orders before `0.8.3`. The checked-in
recipe remains usable independently of CI. To refresh it, copy the generated
recipe from a published release.

### Publishing tterm-bin to the AUR

The [stable workflow](../../.github/workflows/release-main.yml) can publish
`tterm-bin` to the [AUR](https://wiki.archlinux.org/title/AUR_submission_guidelines).
It is disabled by default. Only runs on the matching `vX.Y.Z` tag in
`330079598/tTerm` qualify. Dry runs, dispatches on branches and prereleases
skip AUR publication. The first eligible run can populate an empty AUR repository.

1. Register an AUR account, confirm the package name is available or you
   maintain it, and add a dedicated SSH public key to the account. Keep the
   private key out of the checkout. The unattended job needs a key it can use
   without a passphrase.
2. In GitHub Settings, create an environment named `aur`. Restrict deployments
   to trusted release tags and protect who can create those tags. For a manual
   review before each push, add a required reviewer to this environment.
3. Configure the following values. Set the repository switch last.

| Scope | Name | Value |
| --- | --- | --- |
| `aur` environment secret | `AUR_SSH_PRIVATE_KEY` | Full OpenSSH private key, including its header and footer |
| `aur` environment variable | `AUR_KNOWN_HOSTS` | A complete `aur.archlinux.org ssh-ed25519 …` known_hosts line whose fingerprint you verified against the [AUR homepage](https://aur.archlinux.org/) |
| `aur` environment variable | `AUR_GIT_NAME` | Public Git author name |
| `aur` environment variable | `AUR_GIT_EMAIL` | Public Git author email |
| Repository variable | `AUR_ENABLED` | `true` |

After the GitHub release is public, `prepare-aur` checks its `PKGBUILD`
against the SHA-256 recorded before upload. It verifies the public RPM and
license downloads and regenerates `.SRCINFO`. Before approving the first
push, inspect the `aur-tterm-bin` workflow artifact. Only the final step of
`publish-aur` receives the SSH key, after the stable updater manifest succeeds.
It sends `PKGBUILD`, `.SRCINFO` and `LICENSE` to the AUR's `master` branch.

To retry a failed upload, fix the configuration and re-run the failed jobs
on the same tag. Older versions and identical metadata are skipped. If an
already published version has different metadata, review the source hashes
and package release number before proceeding. Set `AUR_ENABLED` to `false`
to stop future submissions.

## Windows installer

### `hooks.nsh` parameterization

`windows/hooks.nsh` is the GPUI counterpart of `src-tauri/windows/hooks.nsh`.
Nothing is baked in: `PRODUCT_NAME`, `APP_IDENTIFIER`, `MAIN_BINARY_NAME`,
`MANUFACTURER`, `CLI_COMMAND_NAME`, `MENU_VERB_KEY` and
`ENABLE_SYSTEM_INTEGRATION` all have `!ifndef` defaults that describe the
production build, and the installer template is expected to set the ones that
differ before including the file. `MAIN_BINARY_NAME` follows cargo-packager's
`MAINBINARYNAME` when that is defined. A `gpui-dev` build is expected to set
`ENABLE_SYSTEM_INTEGRATION` to `0`, so a development install never touches the
production `PATH` entry or Explorer context menu.

The macros keep the Tauri behavior: a postinstall that collapses the two Start
Menu layouts into the single root shortcut, repairs the AppUserModelID, and
restores the user's system integration choice without failing the install; and a
preuninstall that skips all of this when `$UpdateMode` is `1`, removes both
shortcut locations, and deletes only the app's own install-location registry
key.

On Windows the production uninstaller calls `--uninstall-mcp` after the
running-app check and before deleting the executable. Interactive version
changes pass `/UPDATE` to the outgoing uninstaller too. Same-version
reinstallation bypasses uninstall, while choosing Uninstall runs cleanup.

### cargo-packager 0.11.8 NSIS wiring

cargo-packager 0.11.8 has no `installerHooks` setting: its NSIS configuration
accepts `preinstallSection`, `template`, `installerIcon`, `installMode`,
`languages`, `appdataPaths` and related fields, and rejects
`nsis.installerHooks` as an unknown key. The generated configuration therefore
never emits `installerHooks`. Instead it points `nsis.template` at
`windows/installer.nsi`, which includes `hooks.nsh` and calls
`NSIS_HOOK_POSTINSTALL` and `NSIS_HOOK_PREUNINSTALL`, and fills
`nsis.preinstallSection` with the GPUI identity defines and `!addincludedir`.
`build-windows.ps1` and `preflight.mjs` reject a configuration or template that
drops any of these pieces, so the hooks are wired for cargo-packager 0.11.8.

The same pinned release documents `app`, `dmg`, `nsis`, `wix`, `deb`,
`appimage` and `pacman`; it has no RPM backend. The Linux RPM is therefore
built by `rpm.mjs` with system `rpmbuild`, not by cargo-packager. AppImage and
deb remain on cargo-packager. The non-Linux tests verify the generated RPM
spec and `rpmbuild` arguments; the real `rpmbuild` run and package install
check happen on Ubuntu 24.04.

### Overwrite and uninstall checklist

Run this on a clean Windows profile after installing the Tauri build and then
the GPUI installer over it:

- The Start Menu has exactly one shortcut, at the root location the Tauri
  installer used; the nested product folder is gone.
- The shortcut's AppUserModelID matches the Tauri one (`ApplicationID::Set`
  with `${APP_IDENTIFIER}`), so a taskbar pin still resolves.
- The app starts its PTY from the install directory: `conpty.dll` and
  `OpenConsole.exe` are loaded from the installation folder, not the source
  tree or a build directory.
- Uninstalling removes both Start Menu locations, the install-location key
  under `HKCU\Software\<manufacturer>\<product>`, and nothing else; the
  system-integration cleanup runs while the executable still exists.
- User data under `%APPDATA%\<identifier>` survives the uninstall and a
  reinstall finds it again.
- An update (the uninstaller running with `$UpdateMode = 1`) keeps the
  shortcuts, system integration and registry key.

## Release workflows

`.github/workflows/release-gpui.yml` is the isolated manual workflow. It builds
the four release targets, uploads each platform's packages as workflow
artifacts, and, when `dry_run` is `false`, publishes them to an isolated
prerelease. The `gpui-beta` channel also publishes `update/gpui-beta/latest.json`
on the `github-pages` branch from the release assets. The Tauri `stable` and
`beta-dev` channels are not written by this workflow.

`.github/workflows/release-main.yml` is the formal `stable` GPUI release. It
runs on stable `v*` tags (excluding `v*-*` prerelease tags) or by manual
dispatch, reads the stable version from `crates/tterm-gpui/Cargo.toml`,
generates release notes, publishes the non-prerelease GitHub Release and writes
`update/stable/latest.json` on `github-pages`.

`.github/workflows/release-dev-beta.yml` is the formal `beta-dev` GPUI
prerelease workflow. Pushes to `dev-beta` or manual dispatch compute the next
`v<base>-beta.<n>` tag from `crates/tterm-gpui/Cargo.toml`, generate
release notes, publish a prerelease and write both
`update/beta-dev/latest.json` and `beta-dev/latest.json` on `github-pages`.
