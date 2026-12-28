#!/usr/bin/env bash
# Builds Tray Remote Control inside the RUST_BUILDER container (see docker/) on a remote machine: sources go
# there over ssh, results come back into ./dist. The machine you edit on does not need Rust.
#
#   ./build.sh user@host            build for Windows (dist/tray-remote-control.exe)
#   ./build.sh user@host linux      build for Linux   (dist/tray-remote-control-linux-x86_64)
#   ./build.sh user@host check      cargo clippy
#   ./build.sh user@host test       cargo test
set -euo pipefail
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")"

HOST="${1:?where does the build container run? usage: ./build.sh user@host}"
WHAT="${2:-windows}"
SSH="ssh -o BatchMode=yes -o ConnectTimeout=8 $HOST"
IN="docker exec -i RUST_BUILDER sh -c"

tar -cf - --exclude=./target --exclude=./dist . |
    $SSH "$IN 'mkdir -p /work/src && cd /work/src && find . -mindepth 1 -delete && tar -xf -'"

# cargo never deletes old build results; over 10 GB they are dropped and this build starts from scratch
$SSH "$IN 'size=\$(du -sm /work/target 2>/dev/null | cut -f1); if [ \${size:-0} -gt 10240 ] && ! pgrep -x cargo >/dev/null; then echo \"cleaning old build results: \$size MB\"; rm -rf /work/target; fi'"

case "$WHAT" in
    windows) TARGET=x86_64-pc-windows-gnu;    FILE=tray-remote-control.exe; OUT=tray-remote-control.exe ;;
    linux)   TARGET=x86_64-unknown-linux-gnu; FILE=tray-remote-control;     OUT=tray-remote-control-linux-x86_64 ;;
    test)
        $SSH "$IN 'cd /work/src && cargo test --color never 2>&1'"
        exit 0 ;;
    check)
        $SSH "$IN 'cd /work/src && cargo clippy --target x86_64-pc-windows-gnu --color never 2>&1'"
        exit 0 ;;
    *) echo "unknown target: $WHAT"; exit 2 ;;
esac

$SSH "$IN 'cd /work/src && cargo build --release --target $TARGET --color never 2>&1'"
mkdir -p dist
for pair in "$FILE:$OUT" "${FILE/control/control-settings}:${OUT/control/control-settings}"; do
    $SSH "docker exec RUST_BUILDER cat /work/target/$TARGET/release/${pair%%:*}" > "dist/${pair##*:}"
    ls -l "dist/${pair##*:}"
done

# A mingw build of the settings window loads WebView2Loader.dll at run time (release builds made by
# CI use the MSVC toolchain, which links the loader statically and needs no extra file).
if [ "$WHAT" = "windows" ]; then
    $SSH "docker exec RUST_BUILDER sh -c 'cat /usr/local/cargo/registry/src/*/webview2-com-sys-*/x64/WebView2Loader.dll'" > dist/WebView2Loader.dll
    ls -l dist/WebView2Loader.dll
fi

# kubectl for the Kubernetes clusters: the pinned version, checked by its SHA-256
bash packaging/fetch-kubectl.sh "$([ "$WHAT" = windows ] && echo windows || echo linux)" amd64 dist
