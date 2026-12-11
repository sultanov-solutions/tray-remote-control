#!/usr/bin/env bash
# Puts the pinned kubectl (packaging/kubectl.sha256) into a folder, checking its SHA-256.
#
#   packaging/fetch-kubectl.sh windows amd64 dist      → dist/kubectl.exe
#   packaging/fetch-kubectl.sh linux   amd64 dist      → dist/kubectl
#   packaging/fetch-kubectl.sh darwin  arm64 bundle/   → bundle/kubectl
#
# A file that is already there and has the right checksum is not downloaded again.
set -euo pipefail
cd "$(dirname "$0")/.."

OS="${1:?os: windows, linux or darwin}"
ARCH="${2:?arch: amd64 or arm64}"
DEST="${3:?destination folder}"
LIST=packaging/kubectl.sha256

EXT=""; [ "$OS" = windows ] && EXT=.exe
REL="$OS/$ARCH/kubectl$EXT"
VERSION=$(awk '$1 == "version" { print $2 }' "$LIST")
WANT=$(awk -v r="$REL" '$2 == r { print $1 }' "$LIST")
[ -n "$VERSION" ] && [ -n "$WANT" ] || { echo "no pinned kubectl for $REL in $LIST" >&2; exit 2; }

sum() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

mkdir -p "$DEST"
OUT="$DEST/kubectl$EXT"
if [ -f "$OUT" ] && [ "$(sum "$OUT")" = "$WANT" ]; then
    echo "kubectl $VERSION ($REL) is already in $DEST"
    exit 0
fi
TMP="$OUT.download"
curl -sSfL --retry 3 -m 600 -o "$TMP" "https://dl.k8s.io/release/$VERSION/bin/$REL"
GOT=$(sum "$TMP")
if [ "$GOT" != "$WANT" ]; then
    rm -f "$TMP"
    echo "kubectl $REL: checksum mismatch (got $GOT, expected $WANT)" >&2
    exit 3
fi
chmod +x "$TMP"
mv -f "$TMP" "$OUT"
echo "kubectl $VERSION ($REL) → $OUT"
