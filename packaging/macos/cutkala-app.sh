#!/usr/bin/env bash
# Build Cutkala for Apple Silicon and pack it as dist/Cutkala.dmg.
#
# The app is signed for local use only (no Apple developer account), so macOS asks once before it
# opens a downloaded copy. The README says how to allow it.
set -euo pipefail
# shellcheck source=../env.sh
. "$(dirname "${BASH_SOURCE[0]}")/../env.sh"
cd "$ROOT"

# Keep in sync with LSMinimumSystemVersion in Info.plist.in.
export MACOSX_DEPLOYMENT_TARGET=11.0
# Named, so that an Intel Mac builds the Apple Silicon app too.
TARGET=aarch64-apple-darwin
cargo build --release --locked --target "$TARGET" -p filmcraft

STAGE="$ROOT/dist/dmg"
APP="$STAGE/Cutkala.app"
rm -rf "$ROOT/dist"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$CARGO_TARGET_DIR/$TARGET/release/cutkala" "$APP/Contents/MacOS/Cutkala"
cp assets/app-icon/cutkala.icns "$APP/Contents/Resources/Cutkala.icns"
cp NOTICE LICENSE-MIT LICENSE-APACHE "$APP/Contents/Resources/"
sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/${VERSION%%-*}/g" -e "s/@BUILD_SHA@/$FILMCRAFT_BUILD_SHA/g" \
  packaging/macos/Info.plist.in > "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist"

codesign --force --sign - --timestamp=none "$APP"
codesign --verify --strict --verbose=2 "$APP"
lipo -archs "$APP/Contents/MacOS/Cutkala"

ln -s /Applications "$STAGE/Applications"
hdiutil create -volname Cutkala -srcfolder "$STAGE" -ov -format UDZO "$ROOT/dist/Cutkala.dmg"
