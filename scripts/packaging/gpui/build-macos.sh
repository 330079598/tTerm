#!/usr/bin/env bash
#
# Builds the macOS GPUI application, its DMG and the updater archive.
#
#   ./scripts/packaging/gpui/build-macos.sh --arch aarch64 --version 0.8.3
#
# The product identity, the cargo-packager configuration and the artifact
# names come from packager-config.mjs, so the files this script produces are
# the files .github/scripts/build-updater-manifest.mjs looks for.
set -euo pipefail

REPOSITORY_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPOSITORY_ROOT"

PLATFORM="macos"

# AppKit keeps the older, smaller window controls and window corners for a
# binary linked against an SDK before macOS 26, so a release must link against
# SDK 26 or later even though it still runs on older systems.
MIN_MACOS_SDK_MAJOR=26

fail() {
  printf '[build-macos] %s\n' "$*" >&2
  exit 1
}

# Fails unless the selected Xcode links against a new enough macOS SDK.
require_selected_sdk() {
  local sdk
  sdk="$(xcrun --sdk macosx --show-sdk-version 2>/dev/null)" ||
    fail 'Could not read the macOS SDK version with xcrun. Install Xcode 26 or later and select it with xcode-select.'
  if (( ${sdk%%.*} < MIN_MACOS_SDK_MAJOR )); then
    fail "The selected macOS SDK is $sdk, but releases need SDK $MIN_MACOS_SDK_MAJOR or later. Select Xcode 26 or later with xcode-select or DEVELOPER_DIR."
  fi
  printf '[build-macos] Using macOS SDK %s.\n' "$sdk"
}

# Fails unless the binary at $1 was linked against a new enough macOS SDK.
require_binary_sdk() {
  local sdk
  sdk="$(xcrun vtool -show-build "$1" 2>/dev/null | awk '$1 == "sdk" { print $2; exit }')"
  [[ -n "$sdk" ]] || fail "Could not read the macOS SDK version linked into $1."
  if (( ${sdk%%.*} < MIN_MACOS_SDK_MAJOR )); then
    fail "$1 was linked against macOS SDK $sdk, but releases need SDK $MIN_MACOS_SDK_MAJOR or later. Rebuild it with Xcode 26 or later."
  fi
}

usage() {
  cat <<'USAGE'
Usage: scripts/packaging/gpui/build-macos.sh [options]

Options:
  --arch aarch64|x86_64   Target architecture (default: the host architecture).
  --version <ver>         Package version (default: crates/tterm-gpui/Cargo.toml).
  --channel <name>        production or gpui-dev (default: production).
  --stage-dir <dir>       Where the binary and the notices are staged.
  --out-dir <dir>         Where the .app, .dmg and .app.tar.gz are written.
  --packager-bin <path>   cargo-packager binary (default: cargo-packager).
  --dry-run               Validate the release contract and config without building.
  --preflight             Validate the release contract, config and packager tool.
  --require-signing       Fail when no updater signing key is configured.
  --skip-build            Package the binary that is already built or staged.
  --help                  Print this help and exit.

Updater signing uses TAURI_SIGNING_PRIVATE_KEY or TAURI_SIGNING_PRIVATE_KEY_PATH
and TAURI_SIGNING_PRIVATE_KEY_PASSWORD and never prints their values.
Notarization runs only when the Apple credentials listed in README.md are set.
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
    --help|-h)
      usage
      exit 0
      ;;
    *)
      fail "Unknown option: $1"
      ;;
  esac
done

if [[ -z "${ARCH:-}" ]]; then
  case "$(uname -m)" in
    arm64|aarch64) ARCH="aarch64" ;;
    x86_64|amd64) ARCH="x86_64" ;;
    *) fail "Unsupported host architecture $(uname -m); pass --arch." ;;
  esac
fi
case "$ARCH" in
  aarch64|x86_64) ;;
  *) fail "--arch must be aarch64 or x86_64, got $ARCH." ;;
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
DRY_RUN="${DRY_RUN:-0}"
PREFLIGHT="${PREFLIGHT:-0}"
REQUIRE_SIGNING="${REQUIRE_SIGNING:-0}"
SKIP_BUILD="${SKIP_BUILD:-0}"

if (( REQUIRE_SIGNING )) && [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" && -z "${TAURI_SIGNING_PRIVATE_KEY_PATH:-}" ]]; then
  fail 'Updater signing is required, but TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are both empty.'
fi

# The macOS target triple follows the architecture; the product identity and
# artifact names still come from packager-config.mjs.
case "$ARCH" in
  aarch64) TARGET_TRIPLE="aarch64-apple-darwin" ;;
  x86_64) TARGET_TRIPLE="x86_64-apple-darwin" ;;
esac

node_identity() {
  GPUI_CHANNEL="$CHANNEL" node --input-type=module -e '
    import { CHANNELS } from "./scripts/packaging/gpui/packager-config.mjs"
    const identity = CHANNELS[process.env.GPUI_CHANNEL]
    process.stdout.write([identity.mainBinary, identity.productName].join("\n"))
  '
}

expected_artifact() {
  GPUI_PRODUCT_NAME="$PRODUCT_NAME" GPUI_PACKAGE_VERSION="$VERSION" GPUI_ARCH="$ARCH" \
    GPUI_FORMAT="$1" node --input-type=module -e '
      import { expectedUpdaterArtifactName } from "./scripts/packaging/gpui/packager-config.mjs"
      process.stdout.write(expectedUpdaterArtifactName({
        productName: process.env.GPUI_PRODUCT_NAME,
        version: process.env.GPUI_PACKAGE_VERSION,
        platform: "macos",
        arch: process.env.GPUI_ARCH,
        format: process.env.GPUI_FORMAT,
      }))
    '
}

IDENTITY="$(node_identity)" || fail 'Could not read the packaging identity from packager-config.mjs.'
MAIN_BINARY="$(printf '%s\n' "$IDENTITY" | sed -n '1p')"
PRODUCT_NAME="$(printf '%s\n' "$IDENTITY" | sed -n '2p')"

BUILD_ROOT="$REPOSITORY_ROOT/target/gpui-packaging/$PLATFORM-$ARCH"
STAGE_DIR="${STAGE_DIR:-$BUILD_ROOT/stage}"
OUT_DIR="${OUT_DIR:-$BUILD_ROOT/out}"
CONFIG_PATH="$BUILD_ROOT/packager-$CHANNEL.json"
TARGET_ROOT="${CARGO_TARGET_DIR:-$REPOSITORY_ROOT/target}"
BUILT_BINARY="$TARGET_ROOT/$TARGET_TRIPLE/dist/tterm-gpui"
STAGED_BINARY="$STAGE_DIR/$MAIN_BINARY"

printf '[build-macos] %s %s, channel %s, target %s.\n' "$PRODUCT_NAME" "$VERSION" "$CHANNEL" "$TARGET_TRIPLE"

mkdir -p "$STAGE_DIR" "$OUT_DIR" "$(dirname "$CONFIG_PATH")"

write_config() {
  node scripts/packaging/gpui/preflight.mjs --version "$VERSION" --channel "$CHANNEL"
  printf '[build-macos] Writing the cargo-packager configuration.\n'
  node scripts/packaging/gpui/packager-config.mjs \
    --platform "$PLATFORM" \
    --arch "$ARCH" \
    --version "$VERSION" \
    --stage-dir "$STAGE_DIR" \
    --out-dir "$OUT_DIR" \
    --channel "$CHANNEL" \
    --out "$CONFIG_PATH"
}

DMG_NAME="$(expected_artifact dmg)" || fail 'Could not compute the DMG name.'
UPDATER_ARCHIVE="$(expected_artifact app.tar.gz)" || fail 'Could not compute the updater archive name.'

if (( DRY_RUN || PREFLIGHT )); then
  write_config
  printf '[build-macos] Planned packages: %s.app, %s, %s.\n' "$PRODUCT_NAME" "$DMG_NAME" "$UPDATER_ARCHIVE"
  if (( PREFLIGHT )) && ! command -v "$PACKAGER_BIN" >/dev/null 2>&1; then
    fail "cargo-packager was not found at $PACKAGER_BIN."
  fi
  if (( PREFLIGHT )); then
    require_selected_sdk
  fi
  if (( DRY_RUN )); then
    printf '[build-macos] Dry run complete; no build, packaging or signing was performed.\n'
  else
    printf '[build-macos] Preflight complete; no build, packaging or signing was performed.\n'
  fi
  exit 0
fi

write_config

if (( SKIP_BUILD )); then
  printf '[build-macos] Skipping cargo build (--skip-build).\n'
else
  require_selected_sdk
  printf '[build-macos] Building tterm-gpui.\n'
  TTERM_APP_VERSION="$VERSION" TTERM_APP_CHANNEL="$CHANNEL" \
    cargo build --locked --workspace --profile dist --target "$TARGET_TRIPLE" --bin tterm-gpui
fi

if [[ -f "$BUILT_BINARY" ]]; then
  install -m 0755 "$BUILT_BINARY" "$STAGED_BINARY"
elif (( SKIP_BUILD )) && [[ -f "$STAGED_BINARY" ]]; then
  printf '[build-macos] Reusing the staged binary at %s.\n' "$STAGED_BINARY"
else
  fail "No built binary at $BUILT_BINARY. Build it first or stage one for --skip-build."
fi
chmod +x "$STAGED_BINARY"
require_binary_sdk "$STAGED_BINARY"

printf '[build-macos] Writing THIRD-PARTY-NOTICES.txt.\n'
node scripts/packaging/gpui/gen-third-party-notices.mjs --out "$STAGE_DIR/THIRD-PARTY-NOTICES.txt"

node scripts/packaging/gpui/preflight.mjs \
  --version "$VERSION" \
  --channel "$CHANNEL" \
  --platform "$PLATFORM" \
  --arch "$ARCH" \
  --stage-dir "$STAGE_DIR" \
  --out-dir "$OUT_DIR"

ensure_dmg() {
  local expected="$1"
  local target="$OUT_DIR/$expected"
  if [[ -f "$target" ]]; then
    return 0
  fi
  local matches=()
  local candidate
  for candidate in "$OUT_DIR"/*.dmg; do
    if [[ -f "$candidate" ]]; then
      matches+=("$candidate")
    fi
  done
  if (( ${#matches[@]} != 1 )); then
    fail "cargo-packager did not produce the expected DMG $target (found ${#matches[@]} .dmg file(s))."
  fi
  mv "${matches[0]}" "$target"
  printf '[build-macos] Renamed %s to %s.\n' "$(basename "${matches[0]}")" "$expected"
}

# hdiutil on hosted macOS runners sometimes fails with "Resource busy" while
# XProtect or Spotlight still holds the freshly written bundle, so packaging is
# retried a few times before the build gives up.
PACKAGER_ATTEMPTS=3

run_packager() {
  # GitHub Actions exports unset secrets as empty strings, and cargo-packager
  # 0.11.8 treats any defined APPLE_ID/APPLE_API_KEY env var (even empty) as a
  # notarization request. Strip notarization env vars here; this script runs
  # notarytool and stapler explicitly below when a complete credential set exists.
  env \
    -u APPLE_ID \
    -u APPLE_PASSWORD \
    -u APPLE_TEAM_ID \
    -u APPLE_API_KEY \
    -u APPLE_API_ISSUER \
    -u APPLE_API_KEY_PATH \
    "$PACKAGER_BIN" --config "$CONFIG_PATH" --verbose
}

packager_attempt=1
printf '[build-macos] Running %s.\n' "$PACKAGER_BIN"
until run_packager; do
  if (( packager_attempt >= PACKAGER_ATTEMPTS )); then
    fail "$PACKAGER_BIN failed $PACKAGER_ATTEMPTS times; see its output above."
  fi
  # A failed create-dmg leaves its read-write image behind, and ensure_dmg
  # expects exactly one DMG in the output directory.
  rm -f "$OUT_DIR"/*.dmg
  printf '[build-macos] %s failed (attempt %d of %d); retrying in %d seconds.\n' \
    "$PACKAGER_BIN" "$packager_attempt" "$PACKAGER_ATTEMPTS" "$(( packager_attempt * 15 ))"
  sleep "$(( packager_attempt * 15 ))"
  packager_attempt=$(( packager_attempt + 1 ))
done

APP_BUNDLE="$OUT_DIR/$PRODUCT_NAME.app"
[[ -d "$APP_BUNDLE" ]] || fail "cargo-packager did not produce $APP_BUNDLE."
ensure_dmg "$DMG_NAME"

# Notarization needs a complete credential set. A partial set is a
# configuration mistake rather than a request to skip, so it fails loudly.
apple_id_ready=0
api_key_ready=0
credentials_partial=0
if [[ -n "${APPLE_ID:-}" && -n "${APPLE_PASSWORD:-}" && -n "${APPLE_TEAM_ID:-}" ]]; then
  apple_id_ready=1
fi
if [[ -n "${APPLE_API_KEY:-}" && -n "${APPLE_API_ISSUER:-}" && -n "${APPLE_API_KEY_PATH:-}" ]]; then
  api_key_ready=1
fi
if [[ -n "${APPLE_ID:-}${APPLE_PASSWORD:-}${APPLE_TEAM_ID:-}${APPLE_API_KEY:-}${APPLE_API_ISSUER:-}${APPLE_API_KEY_PATH:-}" ]]; then
  credentials_partial=1
fi

if (( apple_id_ready || api_key_ready )); then
  NOTARY_ARGS=()
  if (( apple_id_ready )); then
    NOTARY_ARGS=(--apple-id "$APPLE_ID" --password "$APPLE_PASSWORD" --team-id "$APPLE_TEAM_ID")
  else
    NOTARY_ARGS=(--key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER")
  fi
  for artifact in "$OUT_DIR/$DMG_NAME" "$APP_BUNDLE"; do
    printf '[build-macos] Submitting %s for notarization.\n' "$(basename "$artifact")"
    if [[ -d "$artifact" ]]; then
      # notarytool takes an archive, so bundle the .app for the submission and
      # staple the .app itself afterwards.
      NOTARY_STAGING="$(mktemp -d "${TMPDIR:-/tmp}/gpui-notarize.XXXXXX")"
      ditto -c -k --keepParent "$artifact" "$NOTARY_STAGING/$(basename "$artifact").zip"
      xcrun notarytool submit "$NOTARY_STAGING/$(basename "$artifact").zip" "${NOTARY_ARGS[@]}" --wait
      rm -rf "$NOTARY_STAGING"
      xcrun stapler staple "$artifact"
    else
      xcrun notarytool submit "$artifact" "${NOTARY_ARGS[@]}" --wait
      xcrun stapler staple "$artifact"
    fi
  done
elif (( credentials_partial )); then
  fail 'Incomplete Apple notarization credentials: set APPLE_ID, APPLE_PASSWORD and APPLE_TEAM_ID, or APPLE_API_KEY, APPLE_API_ISSUER and APPLE_API_KEY_PATH.'
else
  printf '[build-macos] Apple notarization credentials are not set; skipping notarization.\n'
fi

# Build the updater archive after notarization so the stapled .app is what the
# updater downloads, not a copy that predates the staple.
printf '[build-macos] Writing %s.\n' "$UPDATER_ARCHIVE"
tar -czf "$OUT_DIR/$UPDATER_ARCHIVE" -C "$(dirname "$APP_BUNDLE")" "$(basename "$APP_BUNDLE")"
[[ -s "$OUT_DIR/$UPDATER_ARCHIVE" ]] || fail "The updater archive $OUT_DIR/$UPDATER_ARCHIVE is empty."

sign_artifact() {
  local artifact="$1"
  [[ -f "$artifact" ]] || fail "Cannot sign the missing artifact $artifact."
  printf '[build-macos] Signing %s with the updater key.\n' "$(basename "$artifact")"
  # The key and its password come from the environment; never echo them.
  node scripts/packaging/gpui/sign-artifact.mjs --app-version "$VERSION" "$artifact"
}

if [[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" || -n "${TAURI_SIGNING_PRIVATE_KEY_PATH:-}" ]]; then
  sign_artifact "$OUT_DIR/$UPDATER_ARCHIVE"
  [[ -f "$OUT_DIR/$UPDATER_ARCHIVE.sig" ]] || fail "The updater signature $OUT_DIR/$UPDATER_ARCHIVE.sig was not written."
elif (( REQUIRE_SIGNING )); then
  fail 'Updater signing is required, but TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are both empty.'
else
  printf '[build-macos] TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are not set; skipping updater signing.\n'
fi

printf '[build-macos] Packages are in %s.\n' "$OUT_DIR"
