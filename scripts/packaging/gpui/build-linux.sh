#!/usr/bin/env bash
#
# Builds the Linux GPUI packages: AppImage and deb through cargo-packager, and
# the RPM through the system rpmbuild because cargo-packager 0.11.8 has no RPM
# backend. RPM rejects the "-" of a SemVer prerelease, so the RPM spec splits
# 0.8.3-beta.1 into version 0.8.3 plus release beta.1.
#
#   ./scripts/packaging/gpui/build-linux.sh --version 0.8.3
#
# The product identity, the cargo-packager configuration and the artifact
# names come from packager-config.mjs, so the files this script produces are
# the files .github/scripts/build-updater-manifest.mjs looks for.
set -euo pipefail

REPOSITORY_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPOSITORY_ROOT"

PLATFORM="linux"

fail() {
  printf '[build-linux] %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'USAGE'
Usage: scripts/packaging/gpui/build-linux.sh [options]

Options:
  --arch x86_64           Target architecture (only x86_64 for now).
  --version <ver>         Package version (default: crates/tterm-gpui/Cargo.toml).
  --channel <name>        production or gpui-dev (default: production).
  --stage-dir <dir>       Where the binary and the notices are staged.
  --out-dir <dir>         Where the packages are written.
  --packager-bin <path>   cargo-packager binary (default: cargo-packager).
  --rpmbuild-bin <path>   rpmbuild binary for the RPM (default: rpmbuild).
  --rpm-release <rel>     Override the RPM release tag (default: prerelease or 1).
  --dry-run               Validate the release contract and RPM plan without building.
  --preflight             Check the release contract, RPM inputs and rpmbuild.
  --require-signing       Fail when no updater signing key is configured.
  --skip-build            Package the binary that is already built or staged.
  --skip-rpm              Skip the RPM build.
  --help                  Print this help and exit.

Updater signing uses TAURI_SIGNING_PRIVATE_KEY or TAURI_SIGNING_PRIVATE_KEY_PATH
and TAURI_SIGNING_PRIVATE_KEY_PASSWORD and never prints their values.
USAGE
}

while (( $# > 0 )); do
  case "$1" in
    --arch)
      (( $# >= 2 )) || fail '--arch needs a value'
      ARCH="$2"
      shift 2
      ;;
    --arch=*)
      ARCH="${1#*=}"
      shift
      ;;
    --version)
      (( $# >= 2 )) || fail '--version needs a value'
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#*=}"
      shift
      ;;
    --channel)
      (( $# >= 2 )) || fail '--channel needs a value'
      CHANNEL="$2"
      shift 2
      ;;
    --channel=*)
      CHANNEL="${1#*=}"
      shift
      ;;
    --stage-dir)
      (( $# >= 2 )) || fail '--stage-dir needs a value'
      STAGE_DIR="$2"
      shift 2
      ;;
    --stage-dir=*)
      STAGE_DIR="${1#*=}"
      shift
      ;;
    --out-dir)
      (( $# >= 2 )) || fail '--out-dir needs a value'
      OUT_DIR="$2"
      shift 2
      ;;
    --out-dir=*)
      OUT_DIR="${1#*=}"
      shift
      ;;
    --packager-bin)
      (( $# >= 2 )) || fail '--packager-bin needs a value'
      PACKAGER_BIN="$2"
      shift 2
      ;;
    --packager-bin=*)
      PACKAGER_BIN="${1#*=}"
      shift
      ;;
    --rpmbuild-bin)
      (( $# >= 2 )) || fail '--rpmbuild-bin needs a value'
      RPMBUILD_BIN="$2"
      shift 2
      ;;
    --rpmbuild-bin=*)
      RPMBUILD_BIN="${1#*=}"
      shift
      ;;
    --rpm-release)
      (( $# >= 2 )) || fail '--rpm-release needs a value'
      RPM_RELEASE="$2"
      shift 2
      ;;
    --rpm-release=*)
      RPM_RELEASE="${1#*=}"
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --preflight)
      PREFLIGHT=1
      shift
      ;;
    --require-signing)
      REQUIRE_SIGNING=1
      shift
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --skip-rpm)
      SKIP_RPM=1
      shift
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    *)
      fail "Unknown option: $1"
      ;;
  esac
done

ARCH="${ARCH:-x86_64}"
case "$ARCH" in
  x86_64) ;;
  *) fail "--arch must be x86_64, got $ARCH." ;;
esac

CHANNEL="${CHANNEL:-production}"
case "$CHANNEL" in
  production|gpui-dev) ;;
  *) fail "--channel must be production or gpui-dev, got $CHANNEL." ;;
esac

if [[ -z "${VERSION:-}" ]]; then
  VERSION="$(node scripts/packaging/gpui/app-version.mjs)" || fail 'Could not read the version from crates/tterm-gpui/Cargo.toml.'
fi

PACKAGER_BIN="${PACKAGER_BIN:-cargo-packager}"
RPMBUILD_BIN="${RPMBUILD_BIN:-rpmbuild}"
RPM_RELEASE="${RPM_RELEASE:-}"
DRY_RUN="${DRY_RUN:-0}"
PREFLIGHT="${PREFLIGHT:-0}"
REQUIRE_SIGNING="${REQUIRE_SIGNING:-0}"
SKIP_BUILD="${SKIP_BUILD:-0}"
SKIP_RPM="${SKIP_RPM:-0}"

if (( REQUIRE_SIGNING )) && [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" && -z "${TAURI_SIGNING_PRIVATE_KEY_PATH:-}" ]]; then
  fail 'Updater signing is required, but TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are both empty.'
fi

# The identity and artifact helpers below ask packager-config.mjs instead of
# repeating the channel table or the naming rules here.
# Only x86_64 is packaged today; the product identity and artifact names
# still come from packager-config.mjs.
TARGET_TRIPLE="x86_64-unknown-linux-gnu"

node_identity() {
  GPUI_CHANNEL="$CHANNEL" node --input-type=module -e '
    import { CHANNELS } from "./scripts/packaging/gpui/packager-config.mjs"
    const identity = CHANNELS[process.env.GPUI_CHANNEL]
    process.stdout.write([identity.mainBinary, identity.productName].join("\n"))
  '
}

expected_artifact() {
  GPUI_PRODUCT_NAME="$PRODUCT_NAME" GPUI_PACKAGE_VERSION="$VERSION" GPUI_ARCH="$ARCH" \
    GPUI_FORMAT="$1" GPUI_RPM_RELEASE="${RPM_RELEASE:-}" node --input-type=module -e '
      import { expectedUpdaterArtifactName } from "./scripts/packaging/gpui/packager-config.mjs"
      process.stdout.write(expectedUpdaterArtifactName({
        productName: process.env.GPUI_PRODUCT_NAME,
        version: process.env.GPUI_PACKAGE_VERSION,
        platform: "linux",
        arch: process.env.GPUI_ARCH,
        format: process.env.GPUI_FORMAT,
        rpmRelease: process.env.GPUI_RPM_RELEASE || null,
      }))
    '
}

IDENTITY="$(node_identity)" || fail 'Could not read the packaging identity from packager-config.mjs.'
MAIN_BINARY="$(printf '%s\n' "$IDENTITY" | sed -n '1p')"
PRODUCT_NAME="$(printf '%s\n' "$IDENTITY" | sed -n '2p')"

BUILD_ROOT="$REPOSITORY_ROOT/target/gpui-packaging/$PLATFORM-$ARCH"
STAGE_DIR="${STAGE_DIR:-$BUILD_ROOT/stage}"
OUT_DIR="${OUT_DIR:-$BUILD_ROOT/out}"
APPIMAGE_DEB_CONFIG="$BUILD_ROOT/packager-$CHANNEL-appimage-deb.json"
RPMBUILD_ROOT="$BUILD_ROOT/rpmbuild"
TARGET_ROOT="${CARGO_TARGET_DIR:-$REPOSITORY_ROOT/target}"
BUILT_BINARY="$TARGET_ROOT/$TARGET_TRIPLE/dist/tterm-gpui"
STAGED_BINARY="$STAGE_DIR/$MAIN_BINARY"

if (( DRY_RUN || PREFLIGHT )); then
  node scripts/packaging/gpui/preflight.mjs --version "$VERSION" --channel "$CHANNEL" >&2
  RPM_ARGS=(
    --arch "$ARCH"
    --version "$VERSION"
    --channel "$CHANNEL"
    --stage-dir "$STAGE_DIR"
    --out-dir "$OUT_DIR"
    --work-dir "$RPMBUILD_ROOT"
    --rpmbuild-bin "$RPMBUILD_BIN"
  )
  if [[ -n "$RPM_RELEASE" ]]; then
    RPM_ARGS+=(--rpm-release "$RPM_RELEASE")
  fi
  if (( DRY_RUN )); then
    RPM_ARGS+=(--dry-run)
  fi
  if (( PREFLIGHT )); then
    RPM_ARGS+=(--preflight)
  fi
  node scripts/packaging/gpui/rpm.mjs "${RPM_ARGS[@]}"
  exit 0
fi

printf '[build-linux] %s %s, channel %s, target %s.\n' "$PRODUCT_NAME" "$VERSION" "$CHANNEL" "$TARGET_TRIPLE"

node scripts/packaging/gpui/preflight.mjs --version "$VERSION" --channel "$CHANNEL"
mkdir -p "$STAGE_DIR" "$OUT_DIR" "$BUILD_ROOT"

if (( SKIP_BUILD )); then
  printf '[build-linux] Skipping cargo build (--skip-build).\n'
else
  printf '[build-linux] Building tterm-gpui.\n'
  if command -v mold >/dev/null 2>&1; then
    export RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-fuse-ld=mold"
    printf '[build-linux] Linking with mold.\n'
  fi
  TTERM_APP_VERSION="$VERSION" TTERM_APP_CHANNEL="$CHANNEL" \
    cargo build --locked --workspace --profile dist --target "$TARGET_TRIPLE" --bin tterm-gpui
fi

if [[ -f "$BUILT_BINARY" ]]; then
  install -m 0755 "$BUILT_BINARY" "$STAGED_BINARY"
elif (( SKIP_BUILD )) && [[ -f "$STAGED_BINARY" ]]; then
  printf '[build-linux] Reusing the staged binary at %s.\n' "$STAGED_BINARY"
else
  fail "No built binary at $BUILT_BINARY. Build it first or stage one for --skip-build."
fi
chmod +x "$STAGED_BINARY"

printf '[build-linux] Writing THIRD-PARTY-NOTICES.txt.\n'
node scripts/packaging/gpui/gen-third-party-notices.mjs --out "$STAGE_DIR/THIRD-PARTY-NOTICES.txt"

node scripts/packaging/gpui/preflight.mjs \
  --version "$VERSION" \
  --channel "$CHANNEL" \
  --platform "$PLATFORM" \
  --arch "$ARCH" \
  --stage-dir "$STAGE_DIR" \
  --out-dir "$OUT_DIR"

# cargo-packager names its Linux artifacts after the binary, so the AppImage
# and deb can come out as _x86_64 while the updater manifest looks for _amd64.
# Rename the single artifact of each format to the expected name.
ensure_artifact() {
  local expected="$1"
  local extension="$2"
  local target="$OUT_DIR/$expected"
  if [[ -f "$target" ]]; then
    printf '%s\n' "$target"
    return 0
  fi
  local matches=()
  local candidate
  for candidate in "$OUT_DIR"/*."$extension"; do
    if [[ -f "$candidate" ]]; then
      matches+=("$candidate")
    fi
  done
  if (( ${#matches[@]} != 1 )); then
    fail "Expected exactly one .$extension in $OUT_DIR, found ${#matches[@]}; cannot produce $expected."
  fi
  mv "${matches[0]}" "$target"
  printf '[build-linux] Renamed %s to %s.\n' "$(basename "${matches[0]}")" "$expected" >&2
  printf '%s\n' "$target"
}

printf '[build-linux] Writing the AppImage and deb configuration.\n'
node scripts/packaging/gpui/packager-config.mjs \
  --platform "$PLATFORM" \
  --arch "$ARCH" \
  --version "$VERSION" \
  --stage-dir "$STAGE_DIR" \
  --out-dir "$OUT_DIR" \
  --channel "$CHANNEL" \
  --formats appimage,deb \
  --out "$APPIMAGE_DEB_CONFIG"

# cargo-packager 0.11.8 caches AppRun with mode 0764, which becomes 0744 in
# AppDir under a 0022 umask and is rejected by newer appimagetool builds
# requiring 0755. Fix any cached AppRun before packaging, and if a cold cache
# just downloaded it with the wrong mode, fix it and retry once.
APPRUN_CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/.cargo-packager/AppImage/AppRun-$ARCH"
if [[ -f "$APPRUN_CACHE" ]]; then
  chmod 0755 "$APPRUN_CACHE"
fi

printf '[build-linux] Running %s for the AppImage and deb.\n' "$PACKAGER_BIN"
if ! "$PACKAGER_BIN" --config "$APPIMAGE_DEB_CONFIG" --verbose; then
  if [[ -f "$APPRUN_CACHE" && "$(stat -c '%a' "$APPRUN_CACHE" 2>/dev/null || true)" != "755" ]]; then
    printf '[build-linux] Fixing cached AppRun permissions to 0755 and retrying %s.\n' "$PACKAGER_BIN"
    chmod 0755 "$APPRUN_CACHE"
    rm -rf "$OUT_DIR/.cargo-packager/appimage"
    "$PACKAGER_BIN" --config "$APPIMAGE_DEB_CONFIG" --verbose
  else
    exit 1
  fi
fi

APPIMAGE="$(ensure_artifact "$(expected_artifact appimage)" 'AppImage')" || exit 1
DEB="$(ensure_artifact "$(expected_artifact deb)" 'deb')" || exit 1

RPM=""
if (( SKIP_RPM )); then
  printf '[build-linux] Skipping the RPM build (--skip-rpm).\n'
else
  # cargo-packager 0.11.8 has no RPM backend. rpm.mjs renders the spec from
  # packager-config.mjs and builds it with the system rpmbuild instead.
  printf '[build-linux] Writing the RPM spec and running %s.\n' "$RPMBUILD_BIN"
  RPM_ARGS=(
    --arch "$ARCH"
    --version "$VERSION"
    --channel "$CHANNEL"
    --stage-dir "$STAGE_DIR"
    --out-dir "$OUT_DIR"
    --work-dir "$RPMBUILD_ROOT"
    --rpmbuild-bin "$RPMBUILD_BIN"
  )
  if [[ -n "$RPM_RELEASE" ]]; then
    RPM_ARGS+=(--rpm-release "$RPM_RELEASE")
  fi
  node scripts/packaging/gpui/rpm.mjs "${RPM_ARGS[@]}"

  RPM="$OUT_DIR/$(expected_artifact rpm)"
  [[ -f "$RPM" ]] || fail "rpmbuild did not produce the expected RPM $RPM."
fi

sign_artifact() {
  local artifact="$1"
  [[ -f "$artifact" ]] || fail "Cannot sign the missing artifact $artifact."
  printf '[build-linux] Signing %s with the updater key.\n' "$(basename "$artifact")"
  # The key and its password come from the environment; never echo them.
  node scripts/packaging/gpui/sign-artifact.mjs --app-version "$VERSION" "$artifact"
}

if [[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" || -n "${TAURI_SIGNING_PRIVATE_KEY_PATH:-}" ]]; then
  sign_artifact "$APPIMAGE"
  sign_artifact "$DEB"
  if [[ -n "$RPM" ]]; then
    sign_artifact "$RPM"
  fi
  for artifact in "$APPIMAGE" "$DEB" "$RPM"; do
    if [[ -n "$artifact" && ! -f "$artifact.sig" ]]; then
      fail "The updater signature $artifact.sig was not written."
    fi
  done
elif (( REQUIRE_SIGNING )); then
  fail 'Updater signing is required, but TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are both empty.'
else
  printf '[build-linux] TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are not set; skipping updater signing.\n'
fi

printf '[build-linux] Packages are in %s.\n' "$OUT_DIR"
