#!/bin/zsh
# Runs a crate's tests under Wine on VIctory's own D3D12 and DXGI on Metal
# (crates/victory-d3d12, crates/victory-dxgi) instead of D3DMetal's
# (docs/backend.md):
#
#   tools/macos/test-metal.sh <package> [cargo test arguments...]
#
# e.g. tools/macos/test-metal.sh victory-dxgi --test present, or
#      tools/macos/test-metal.sh victory-gpu --lib -- draw::tests
#
# It builds both DLLs (victory_d3d12.dll and victory_dxgi.dll, named so that
# they never stand in for the system's by accident), puts them beside the
# test executables as d3d12.dll and dxgi.dll (Windows loads a DLL from there
# before the system's), runs the tests with WINEDLLOVERRIDES="d3d12,dxgi=n",
# and takes the DLLs away again, so the next plain run is on D3DMetal. The
# Wine needs winemetal and victorymsc (VICTORY_WINEMETAL=1 ./setup.sh).
# victory-d3d12's own tests call the crate directly and need none of this:
# tools/macos/test-wine.sh -p victory-d3d12 --test <name>.
set -u
ROOT="${0:A:h:h:h}"
cd "$ROOT"
pkg=${1:?usage: test-metal.sh <package> [cargo test arguments...]}
shift
export PATH="$(brew --prefix)/opt/rustup/bin:$PATH"
target=x86_64-pc-windows-gnullvm
cargo build --quiet -p victory-d3d12 -p victory-dxgi --target $target || exit 1
# Build the test executables before putting the DLLs beside them. Keep this
# Cargo flag ahead of any `--` in the forwarded test arguments.
tools/macos/test-wine.sh -p "$pkg" --no-run "$@" || exit $?
dir="$(cargo metadata --format-version 1 --no-deps | /usr/bin/plutil -extract target_directory raw -o - -)/$target/debug"
cp "$dir/victory_d3d12.dll" "$dir/deps/d3d12.dll"
cp "$dir/victory_dxgi.dll" "$dir/deps/dxgi.dll"
trap 'rm -f "$dir/deps/d3d12.dll" "$dir/deps/dxgi.dll"' EXIT INT TERM
WINEDLLOVERRIDES="d3d12,dxgi=n;d3d12core=b${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}" tools/macos/test-wine.sh -p "$pkg" "$@"
