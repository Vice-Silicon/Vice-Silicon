#!/bin/sh
# Runs a captured frame again (docs/replay.md) on macOS: builds VIctory for
# Windows and runs `victory replay` under CrossOver Wine with Apple's
# D3DMetal, in a Wine prefix of its own, never the one a title runs in.
#   tools/macos/replay.sh <capture folder> [replay arguments]
# Paths among the arguments (the capture, --shaders, --retranslate, --image)
# are macOS paths; they are handed to Wine as Z: paths.
# WINE defaults to this checkout's Wine, then the shared cache link.
# WINEPREFIX defaults to target/wineprefix-replay. VICTORY_DIAGNOSTICS=1 runs the
# build with the diagnostics feature (the one a recording run uses). The
# VICTORY_* switches of the translator are passed on (for --retranslate).
# The GPU is shared: do not run this while a title runs.
set -e
case "${WINE:-}" in
    ''|/*) ;;
    *) WINE="$PWD/$WINE" ;;
esac
cd "$(dirname "$0")/../.."
ROOT="$PWD"
TARGET=x86_64-pc-windows-gnullvm
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
if [ -z "${WINE:-}" ]; then
    WINE="$ROOT/target/wine-cx/bin/wine"
    [ -x "$WINE" ] || WINE="$HOME/Library/Caches/victory-macos/target/wine-cx/bin/wine"
fi
[ -x "$WINE" ] || { echo "no Wine at $WINE: run tools/macos/build-crossover-wine.sh first" >&2; exit 1; }
[ $# -ge 1 ] || { echo "usage: tools/macos/replay.sh <capture folder> [replay arguments]" >&2; exit 1; }
if [ "${VICTORY_DIAGNOSTICS:-0}" = 1 ]; then
    cargo build --quiet --release -p victory --features diagnostics --target "$TARGET"
else
    cargo build --quiet --release -p victory --target "$TARGET"
fi
# Ask Cargo where it built the executable, just as the main launcher does.
metadata=$(cargo metadata --format-version 1 --no-deps)
target_dir=$(printf '%s\n' "$metadata" | /usr/bin/plutil -extract target_directory raw -o - -)
EXE="$target_dir/$TARGET/release/victory.exe"
export WINEPREFIX="${WINEPREFIX:-$ROOT/target/wineprefix-replay}"
export WINEDEBUG="${WINEDEBUG:--all}"
export WINEDLLOVERRIDES="mscoree,mshtml=;winedbg.exe=d;d3d12,d3d12core,dxgi=b${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"
export ROSETTA_ADVERTISE_AVX=1
# An argument that is an absolute macOS path becomes a Z: path.
set -- replay "$@"
n=$#
while [ "$n" -gt 0 ]; do
    a=$1
    shift
    case "$a" in
        /*) a="Z:$(printf '%s' "$a" | tr / '\\')" ;;
    esac
    set -- "$@" "$a"
    n=$((n - 1))
done
exec "$WINE" "$EXE" "$@"
