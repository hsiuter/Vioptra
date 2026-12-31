#!/bin/sh
# Builds everything and the Windows installer. Needs what README lists, plus adb on PATH to include.
set -e
cd "$(dirname "$0")"
target="$PWD/${1:-target}"
adb=$(dirname "$(command -v adb)")
stage=app/src-tauri/stage
sh android/build.sh
# Keeps the builder's folder names out of the programs. Replaces the flags of .cargo/config.toml.
us=$(printf '\037')
CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+crt-static${us}-Clink-arg=/PDBALTPATH:%_PDB%"
CARGO_ENCODED_RUSTFLAGS="$CARGO_ENCODED_RUSTFLAGS${us}--remap-path-prefix=$(cygpath -w "${CARGO_HOME:-$HOME/.cargo}")=cargo"
CARGO_ENCODED_RUSTFLAGS="$CARGO_ENCODED_RUSTFLAGS${us}--remap-path-prefix=$(cygpath -w "$PWD")=vioptra"
export CARGO_ENCODED_RUSTFLAGS
cargo build --release -p vioptra-source --target-dir "$target"
rm -rf "$stage" && mkdir -p "$stage/adb"
cp "$target/release/vioptra_source.dll" "$stage/"
cp "$adb/adb.exe" "$adb/AdbWinApi.dll" "$adb/AdbWinUsbApi.dll" "$stage/adb/"
(cd app && pnpm install --frozen-lockfile)
node licenses.mjs "$stage/THIRD-PARTY.txt"
cd app
CARGO_TARGET_DIR="$target" pnpm tauri build --config src-tauri/tauri.bundle.conf.json
ls -l "$target"/release/bundle/nsis/*.exe
