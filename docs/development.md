# Development

| Part | What |
|---|---|
| `crates/vioptra-ipc` | Shared-memory frame channel: 3 NV12 slots up to 4K, tear detection, disconnect detection |
| `crates/vioptra-source` | Media Foundation source DLL, loaded by the Windows camera service |
| `crates/vioptra-host` | The engine, and the `vioptra` command: install, stream the phone, run a test pattern, measure |
| `app/` | The Vioptra window (Tauri + Vue): preview, controls, profiles, tray |
| `android/src` | Camera and encoder on the phone. Over USB it runs through ADB; nothing is installed |
| `android/app` | Phone app for Wi-Fi: pairing, foreground service, encrypted link |

## Building

You need Windows 11, Rust (MSVC), Node with pnpm, a JDK (17 or later), a POSIX shell such as Git Bash,
`adb` on `PATH`, and the Android SDK packages `platforms;android-36` and `build-tools;36.0.0` in
`$ANDROID_HOME` or `.android-sdk/`.

`sh build-installer.sh` builds everything and leaves an installer in `target/release/bundle/nsis/`.
Step by step:

```sh
sh android/build.sh  # first: the PC program contains the phone's part
(cd app && pnpm install && pnpm build)
cargo build --release --workspace --features vioptra-app/custom-protocol
cargo test --release --workspace --features vioptra-app/custom-protocol

target/release/vioptra-app.exe  # the window
target/release/vioptra.exe selftest  # tests the camera DLL without installing it
target/release/vioptra.exe install  # administrator terminal; the window can do this too
target/release/vioptra.exe phone  # the same without a window; type "iso 400", "auto"...
target/release/vioptra.exe probe  # measures the camera the way an app sees it
target/release/vioptra.exe app  # installs the phone app over USB
target/release/vioptra.exe pair  # pairs it
```

The first build creates `.keys/`, which signs the phone app. Keep it: phones refuse updates signed
with another key.

`pnpm dev` in `app/` shows the interface in a browser with made-up data. Add `?manual`, `?fast`,
`?slow`, `?lowered`, `?wifi`, `?wifi&app=old`, `?paused`, `?phones`, `?lens=9`, `?point`, `?rotate=90&fill`, `?nohevc`, `?formats=1920x1080@30`, `?phase=no_phone` or `?setup` for other states, and `?lang=en` or `?lang=zh`.
The texts of both languages are in `app/src/text.ts`.

## Releasing

1. Raise the version in `Cargo.toml`, `app/src-tauri/tauri.conf.json` and `android/build.sh` (also its version code).
2. `sh release.sh` builds everything and leaves the files in `target/release-<version>/`.
3. Publish a GitHub release tagged `v<version>` with **all** of them, not marked as a pre-release.

Installed copies read `latest.json` from the newest release (`app/src-tauri/src/update.rs`). They only accept
an installer signed with `.keys/updater.key` for exactly the announced version. If that key is lost,
nobody can update from inside the program any more. A fork needs its own key and address in
`tauri.conf.json`.

## When a phone cannot do a format

The phone answers with an error starting with `unsupported format: `, and the PC tries the next lower one:
1080p instead of 4K, then 30 fps instead of 60, then 720p (`Mode::lower` in
`crates/vioptra-host/src/live.rs`). It remembers the result for that phone and lens until it is closed.
To see this on a phone without 4K at 60 fps, run `vioptra phone --size 3840x2160 --fps 60` and open the camera.

**Copy diagnostics** in the settings gives the state and the recent events (`crates/vioptra-host/src/journal.rs`).
They are kept in memory only. Serial numbers, network addresses and the user's folder are replaced; pass
anything else that identifies someone to `journal::hide`.

## How Wi-Fi works

**Security.** The pairing code holds a random 256-bit secret that never crosses the network. Video
travels over TLS 1.3, and each side proves that it knows the secret, bound to the certificate in use,
before any picture or setting is sent. Windows keeps the secret encrypted for the current user.

**Updating the phone app.** When the PC finds the phone, both learn the other's version
(`crates/vioptra-host/src/courier.rs`, `android/app/src/vioptra/Update.java`) and say when the app is older.
It is replaced over USB from the window, or by hand from the release page. The phone asks GitHub only for the
newest version number, when **Check for a new version** is pressed. The app must not install anything by
itself: with `REQUEST_INSTALL_PACKAGES`, a test version was reported as harmful by Google Play Protect.

**Bitrate.** When pictures start to queue on the network, the PC asks the phone for a lower bitrate and
raises it again once they arrive on time (`crates/vioptra-host/src/flow.rs`). The chosen bitrate is the
upper limit.
