#!/bin/sh
# Cargo runner on macOS (see .cargo/config.toml). Runs a development
# build of the GPUI app from inside an app bundle: macOS only shows
# notifications from a bundle, and only leads a click on one back to it. Run
# as a bare binary, it can only post them through AppleScript, and clicking
# those opens Script Editor. Anything else Cargo runs (tests) runs as is.
set -e

binary=$1
case $binary in
*/deps/* | */build/*) exec "$@" ;;
esac

# The GPUI app gets its own bundle and identity, separate from the Tauri dev
# app at com.stone.tTerm.dev, because that data directory holds the user's
# real connections and a development build must never touch it. tterm-gpui
# also ignores TAURI_CONFIG, which belongs to `tauri dev`; its identifier and
# name are fixed here.
case $(basename "$binary") in
tterm-gpui)
  shift
  app_dir=bundle/dev-gpui
  executable=tterm-gpui
  identifier=com.stone.tTerm.gpui-dev
  name="tTerm GPUI Dev"
  ;;
*)
  exec "$@"
  ;;
esac

resources=$(cd "$(dirname "$0")/../crates/tterm-gpui/resources" && pwd)

app="$(dirname "$binary")/$app_dir/$name.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"

plist="$contents/Info.plist"
cp "$resources/Info.plist" "$plist"
set_key() {
  /usr/bin/plutil -replace "$1" "-$2" "$3" "$plist"
}
set_key CFBundleIdentifier string "$identifier"
set_key CFBundleName string "$name"
set_key CFBundleDisplayName string "$name"
set_key CFBundleExecutable string "$executable"
set_key CFBundlePackageType string APPL
set_key CFBundleIconFile string icon
set_key NSHighResolutionCapable bool YES
# Icon Services caches a bundle's icon until the bundle itself changes, and
# copying into Contents leaves the bundle's own date alone, so a new icon only
# reaches the Dock and Finder once the bundle is touched.
if ! cmp -s "$resources/icons/icon.icns" "$contents/Resources/icon.icns"; then
  cp "$resources/icons/icon.icns" "$contents/Resources/icon.icns"
  touch "$app"
fi

# A clone, so the copy costs nothing. Signing it ad hoc names the signature
# after the bundle identifier: the linker's signature is named after the
# binary, and the notification daemon refuses that.
rm -f "$contents/MacOS/$executable"
cp -c "$binary" "$contents/MacOS/$executable"
/usr/bin/codesign --force --sign - "$app" 2>/dev/null
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"

exec "$contents/MacOS/$executable" "$@"
