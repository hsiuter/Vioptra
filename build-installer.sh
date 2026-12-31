#!/bin/sh
# Builds everything and the Windows installer. Needs what README lists, plus adb on PATH to include.
set -e
cd "$(dirname "$0")"
target="$PWD/${1:-target}"
adb=$(dirname "$(command -v adb)")
stage=app/src-tauri/stage
sh android/build.sh
cargo build --release -p vioptra-source --target-dir "$target"
rm -rf "$stage" && mkdir -p "$stage/adb"
cp "$target/release/vioptra_source.dll" "$stage/"
cp "$adb/adb.exe" "$adb/AdbWinApi.dll" "$adb/AdbWinUsbApi.dll" "$stage/adb/"
cd app
pnpm install --frozen-lockfile
CARGO_TARGET_DIR="$target" pnpm tauri build --config src-tauri/tauri.bundle.conf.json
ls -l "$target"/release/bundle/nsis/*.exe
