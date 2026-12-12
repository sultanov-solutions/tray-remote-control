#!/bin/sh
# Packs the two macOS executables into "Tray Remote Control.app".
#
#   packaging/macos/bundle.sh <dir with the built executables> <version> <output dir>
#   packaging/macos/bundle.sh target/release 0.1.0 dist
#
# Run it on a Mac: the icon is made with sips and iconutil. The bundle gets an ad-hoc signature
# (no Apple account involved), so on other Macs the first launch still needs a manual "Open".
set -eu

BIN=${1:?directory with the built executables}
VERSION=${2:?version, e.g. 0.1.0}
OUT=${3:?output directory}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
APP="$OUT/Tray Remote Control.app"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN/tray-remote-control" "$BIN/tray-remote-control-settings" "$APP/Contents/MacOS/"
# kubectl for the Kubernetes clusters lives next to the program (packaging/fetch-kubectl.sh)
if [ -f "$BIN/kubectl" ]; then cp "$BIN/kubectl" "$APP/Contents/MacOS/"; fi
chmod 755 "$APP/Contents/MacOS/"*
# texts of the interface: the program reads Resources/lang next to its executables
cp -r "$ROOT/lang" "$APP/Contents/Resources/lang"
sed "s/@VERSION@/$VERSION/g" "$HERE/Info.plist" > "$APP/Contents/Info.plist"

# icon: every size macOS asks for, from the 256 px original
SET=$(mktemp -d)/icon.iconset
mkdir -p "$SET"
for size in 16 32 128 256; do
    sips -z $size $size "$ROOT/assets/icon.png" --out "$SET/icon_${size}x${size}.png" > /dev/null
done
sips -z 32 32 "$ROOT/assets/icon.png" --out "$SET/icon_16x16@2x.png" > /dev/null
sips -z 64 64 "$ROOT/assets/icon.png" --out "$SET/icon_32x32@2x.png" > /dev/null
sips -z 256 256 "$ROOT/assets/icon.png" --out "$SET/icon_128x128@2x.png" > /dev/null
iconutil -c icns "$SET" -o "$APP/Contents/Resources/icon.icns"

codesign --force --deep --sign - "$APP"
echo "$APP"
