#!/bin/zsh
# Builds victoryfx, the Wine builtin DLL and unix library through which
# VIctory's frame generation reaches MetalFX's frame interpolator
# (VICTORY_FRAME_GEN_APPLE=1; winemetal has no export for it), and lays them
# out in a folder of their own, without touching any Wine install:
#
#   tools/macos/build-victoryfx.sh [<folder>]    (default target/victoryfx)
#
# giving <folder>/x86_64-windows/victoryfx.dll and
# <folder>/x86_64-unix/victoryfx.so. Run Wine with WINEDLLPATH=<folder>: it
# then loads the DLL as a builtin from there, and its unix library from
# beside it (VIctory loads it by its path there: Wine loads a builtin by name
# only where a placeholder of it is in system32). The DLL (crates/victoryfx)
# is built for Windows and marked
# builtin ("Wine builtin DLL" and its NUL at offset 0x40, as winebuild
# --builtin writes them); the unix library (crates/victoryfx-unix) is built
# for x86_64-apple-darwin, since the Wine process runs under Rosetta.
set -eu
ROOT="${0:A:h:h:h}"
OUT=${1:-$ROOT/target/victoryfx}
cd "$ROOT"
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
rustup target add x86_64-apple-darwin > /dev/null
cargo build --quiet --release -p victoryfx --target x86_64-pc-windows-gnullvm
cargo build --quiet --release -p victoryfx-unix --target x86_64-apple-darwin
mkdir -p "$OUT/x86_64-windows" "$OUT/x86_64-unix"
dll="$OUT/x86_64-windows/victoryfx.dll"
cp target/x86_64-pc-windows-gnullvm/release/victoryfx.dll "$dll"
# The PE header must start past the marker.
lfanew=$(( $(od -An -tu4 -j 60 -N 4 "$dll") ))
if (( lfanew < 0x50 )); then
  print -u2 "victoryfx.dll's PE header is at $lfanew: no room for the builtin marker"
  exit 1
fi
printf 'Wine builtin DLL\0' | dd of="$dll" bs=1 seek=64 conv=notrunc 2> /dev/null
cp target/x86_64-apple-darwin/release/libvictoryfx_unix.dylib "$OUT/x86_64-unix/victoryfx.so"
print "victoryfx in $OUT: run Wine with WINEDLLPATH=$OUT"
