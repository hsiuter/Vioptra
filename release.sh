#!/bin/sh
# Builds what a GitHub release needs, in target/release-<version>/. Needs
# .keys/updater.key: the installed program only accepts updates signed with it.
set -e
cd "$(dirname "$0")"
version=$(node -p 'require("./app/src-tauri/tauri.conf.json").version')
grep -q "^version = \"$version\"" Cargo.toml && grep -q -- "--version-name $version " android/build.sh ||
    { echo "Cargo.toml, tauri.conf.json and android/build.sh name different versions"; exit 1; }
target="${1:-target}"
out="target/release-$version"
setup="Vioptra_${version}_x64-setup.exe"
sh build-installer.sh "$target"
rm -rf "$out" && mkdir -p "$out"
cp "$target/release/bundle/nsis/$setup" "$out/"
cp android/build/vioptra.apk "$out/Vioptra_${version}_android.apk"
(cd app && TAURI_SIGNING_PRIVATE_KEY_PASSWORD=$(cat ../.keys/updater.password) \
    pnpm -s tauri signer sign -f ../.keys/updater.key --app-version "$version" "../$out/$setup" > /dev/null)
node -e '
    const fs = require("fs"), [version, out, setup] = process.argv.slice(1);
    const signature = fs.readFileSync(`${out}/${setup}.sig`, "utf8").trim();
    const url = `https://github.com/hsiuter/Vioptra/releases/download/v${version}/${setup}`;
    const about = { version, pub_date: new Date().toISOString(), platforms: { "windows-x86_64": { signature, url } } };
    fs.writeFileSync(`${out}/latest.json`, JSON.stringify(about, null, 2) + "\n");
' "$version" "$out" "$setup"
rm "$out/$setup.sig"
(cd "$out" && sha256sum -t *.exe *.apk > SHA256SUMS.txt)
ls -l "$out"
