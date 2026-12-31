# Vioptra

Open-source Android phone webcam for Windows 11 over USB. Early prototype: 1080p and 4K
at 30 fps with manual ISO, shutter, focus and white balance, or 1080p60 with automatic settings.

| Crate | What |
|---|---|
| `vioptra-ipc` | Shared-memory frame channel: 3 NV12 slots up to 4K, tear detection, disconnect detection |
| `vioptra-source` | Media Foundation source DLL, loaded by the Windows camera service |
| `vioptra-host` | `vioptra` command: install, stream the phone, run a test pattern, measure |
| `app/` | The Vioptra window (Tauri + Vue): preview, controls, profiles, tray |
| `android/` | Program that runs on the phone over ADB; nothing is installed there |

```sh
sh android/build.sh                      # first; needs a JDK and the Android SDK, see the script
(cd app && pnpm install && pnpm build)
cargo build --release --workspace --features vioptra-app/custom-protocol
cargo test --release --workspace --features vioptra-app/custom-protocol

target/release/vioptra-app.exe  # the window; adb must be on PATH for now
target/release/vioptra.exe selftest  # tests the camera DLL without installing it
target/release/vioptra.exe install  # administrator terminal; the window can do this too
target/release/vioptra.exe phone  # the same without a window; type "iso 400", "auto"...
target/release/vioptra.exe probe  # measures the camera the way an app sees it
```

`sh build-installer.sh` does all of it and leaves an installer in `target/release/bundle/nsis/`.

`pnpm dev` in `app/` shows the interface in a browser with made-up data; add `?manual`, `?fast`,
`?phase=no_phone` or `?setup` for other states.

## License

[Apache-2.0](LICENSE). See [NOTICE](NOTICE) for the parts that come from other projects.
