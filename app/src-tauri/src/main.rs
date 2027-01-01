#![windows_subsystem = "windows"]
//! The Vioptra window: a thin shell around `vioptra_host::live`. Closing it keeps the camera in the tray.
mod update;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::ipc::Response;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow, WindowEvent, Wry};
use vioptra_host::decode::Codec;
use vioptra_host::live::{self, Control, Options, Way};
use vioptra_host::orient::Turn;
use vioptra_host::phone::Tools;
use vioptra_host::{journal, settings, setup, wifi};

type Controls = BTreeMap<String, String>;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Profile {
    name: String,
    controls: Controls,
    /// Missing in profiles saved before these were included; those leave the choice alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    video: Option<Video>,
}

/// The lens and format part of a profile.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
struct Video {
    camera: String,
    size: String,
    fps: u32,
    mbps: u32,
    /// Missing in profiles saved before 0.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rotate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mirror: Option<bool>,
    /// Missing in profiles saved before 0.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fill: Option<bool>,
}

/// What the window edits and what is kept on disk.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Config {
    /// "auto", "zh" or "en"; the window holds the texts.
    language: String,
    /// Look for new versions without being asked.
    updates: bool,
    way: Way,
    /// The model to use when there are several; empty for the first that is there.
    phone: String,
    camera: String,
    /// "auto" follows the app using the camera; otherwise like "1920x1080".
    size: String,
    fps: u32,
    /// Megabits per second; 0 = chosen from the size.
    mbps: u32,
    /// Degrees clockwise: 0, 90, 180 or 270.
    rotate: u32,
    mirror: bool,
    /// Fill the picture when it is turned on its side, rather than show all of it.
    fill: bool,
    codec: Codec,
    /// Kept, so that a restart does not turn the camera on; only `set_paused` changes it.
    paused: bool,
    controls: Controls,
    profiles: Vec<Profile>,
    /// Lenses the phone listed last time, so they can be offered before the camera opens.
    lenses: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: "auto".into(), updates: true, way: Way::Auto, phone: String::new(), camera: "0".into(), size: "auto".into(), fps: 30, mbps: 0, rotate: 0, mirror: false, fill: false, codec: Codec::H264, paused: false,
            controls: Default::default(), profiles: vec![], lenses: String::new(),
        }
    }
}

impl Config {
    /// Everything that the profile does not name becomes automatic. An empty name means only that.
    fn use_profile(&mut self, name: &str) {
        let p = self.profiles.iter().find(|p| p.name == name).cloned();
        if p.is_none() && !name.is_empty() {
            return;
        }
        self.controls = ["iso", "shutter", "focus", "wb", "ev", "zoom"].map(|k| (k.into(), "auto".into())).into();
        self.controls.insert("torch".into(), "0".into());
        self.controls.insert("point".into(), "off".into());
        let Some(p) = p else { return };
        self.controls.extend(p.controls);
        if let Some(v) = p.video {
            (self.camera, self.size, self.fps, self.mbps) = (v.camera, v.size, v.fps, v.mbps);
            self.rotate = v.rotate.unwrap_or(self.rotate);
            self.mirror = v.mirror.unwrap_or(self.mirror);
            self.fill = v.fill.unwrap_or(self.fill);
        }
    }

    fn options(&self) -> Result<Options, String> {
        let size = match self.size.as_str() {
            "auto" => None,
            "3840x2160" => Some((3840, 2160)),
            "1920x1080" => Some((1920, 1080)),
            "1280x720" => Some((1280, 720)),
            s => return Err(format!("unsupported size {s}")),
        };
        if self.camera.is_empty() || !self.camera.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("invalid camera".into());
        }
        if !matches!(self.rotate, 0 | 90 | 180 | 270) {
            return Err(format!("unsupported rotation {}", self.rotate));
        }
        let turn = Turn { quarters: (self.rotate / 90) as u8, mirror: self.mirror, fill: self.fill };
        let mbps = (self.mbps > 0).then_some(self.mbps.min(200));
        Ok(Options { way: self.way, phone: self.phone.clone(), camera: self.camera.clone(), size, fps: self.fps.clamp(1, 60), mbps, gpu: true, codec: self.codec, turn })
    }
}

/// The code on screen: "waiting" until a phone proves it scanned it, then "done", or "expired".
#[derive(Default)]
struct Pairing {
    number: u32,
    state: &'static str,
}

struct Vioptra {
    control: Arc<Control>,
    pairing: Arc<Mutex<Pairing>>,
    config: Mutex<Config>,
    file: PathBuf,
}

impl Vioptra {
    fn apply(&self, new: &Config, old: &Controls) -> Result<(), String> {
        let options = new.options()?;
        if let Some((k, v)) = new.controls.iter().find(|(k, v)| !settings::valid(k, v)) {
            return Err(format!("invalid setting {k}={v}"));
        }
        self.control.set_options(options);
        let changed: Vec<_> = new.controls.iter().filter(|(k, v)| old.get(*k) != Some(v)).map(|(k, v)| format!("{k}={v}")).collect();
        if !changed.is_empty() {
            self.control.set(&changed.join(" "));
        }
        Ok(())
    }

    fn save(&self, c: &Config) -> std::io::Result<()> {
        std::fs::create_dir_all(self.file.parent().unwrap_or(&self.file))?;
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(c)?)?;
        std::fs::rename(tmp, &self.file)
    }
}

#[derive(Serialize)]
struct View {
    #[serde(flatten)]
    state: live::State,
    installed: bool,
    version: String,
    update: update::Progress,
}

#[tauri::command(async)]
fn state(app: AppHandle, v: State<Vioptra>, u: State<update::Updates>) -> View {
    View { state: v.control.state(), installed: setup::installed().is_some(), version: app.package_info().version.to_string(), update: u.progress() }
}

#[tauri::command]
fn load_config(v: State<Vioptra>) -> Config {
    v.config.lock().unwrap().clone()
}

/// Applies a configuration at once; `save` also writes it to disk.
#[tauri::command(async)]
fn set_config(v: State<Vioptra>, mut config: Config, save: bool) -> Result<(), String> {
    let mut held = v.config.lock().unwrap();
    config.paused = held.paused;
    v.apply(&config, &held.controls)?;
    *held = config;
    if save { v.save(&held).map_err(|e| e.to_string()) } else { Ok(()) }
}

/// See `Control::preview`. A hidden window gets nothing and lets the phone's camera close.
#[tauri::command(async)]
fn preview(v: State<Vioptra>, window: WebviewWindow, seen: u64) -> Response {
    let visible = window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true);
    Response::new(if visible { v.control.preview(seen) } else { vec![] })
}

#[tauri::command(async)]
fn install() -> Result<(), String> {
    setup::elevated("--install").map_err(|e| {
        journal::note(&format!("installing the camera: {e}"));
        e.to_string()
    })
}

/// What someone helping with a problem needs to know. Leaves out profile names, which are personal.
#[tauri::command(async)]
fn report(app: AppHandle, v: State<Vioptra>) -> String {
    let (c, s) = (v.config.lock().unwrap().clone(), v.control.state());
    let way = if s.wifi { "Wi-Fi" } else { "USB" };
    let controls: Vec<_> = c.controls.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let or_none = |s: &str| if s.is_empty() { "-".to_string() } else { s.to_string() };
    let head = [
        format!("Vioptra {}", app.package_info().version),
        format!("Windows: {}", setup::windows_version()),
        format!("Virtual camera installed: {}", if setup::installed().is_some() { "yes" } else { "no" }),
        format!("Phone: {} by {way}, {:?}, paired: {}", or_none(&s.phone), s.phase, s.paired.len()),
        format!("Phones to choose from: {}, chosen: {}", or_none(&s.phones.join(", ")), if c.phone.is_empty() { "first" } else { &c.phone }),
        format!("Phone app: {}", or_none(&s.app)),
        format!("Chosen: connection {:?}, lens {}, {} at {} fps, {} Mb/s (0 = auto), {:?}, turned {}, filled {}, mirrored {}", c.way, c.camera, c.size, c.fps, c.mbps, c.codec, c.rotate, c.fill, c.mirror),
        format!("Paused: {}, starts with Windows: {}", s.paused, setup::starts_with_windows()),
        format!("Controls: {}", or_none(&controls.join(" "))),
        format!("Picture: {}x{}, {:.1} fps, {:.1} Mb/s, used by a program: {}, slow Wi-Fi: {}, can decode HEVC: {}", s.width, s.height, s.fps, s.mbps, s.in_use, s.slow, s.hevc),
        format!("Lens: {}", or_none(&s.info)),
        format!("Sensor: {}", or_none(&s.status)),
        format!("Error: {}", or_none(&s.error)),
    ];
    journal::report(&head.join("\n"))
}

#[derive(Serialize)]
struct Code {
    /// Modules per side, and an SVG path of the dark ones.
    size: i32,
    path: String,
}

/// Makes a new pairing code and waits for a phone in the background; replaces an earlier code.
#[tauri::command(async)]
fn pair_start(v: State<Vioptra>) -> Result<Code, String> {
    let key = wifi::Key::new().map_err(|e| e.to_string())?;
    let q = qrcodegen::QrCode::encode_text(&key.code(), qrcodegen::QrCodeEcc::Medium).map_err(|e| e.to_string())?;
    let dark = (0..q.size()).flat_map(|y| (0..q.size()).map(move |x| (x, y))).filter(|(x, y)| q.get_module(*x, *y));
    let path = dark.map(|(x, y)| format!("M{x} {y}h1v1h-1z")).collect();
    let mine = {
        let mut p = v.pairing.lock().unwrap();
        *p = Pairing { number: p.number + 1, state: "waiting" };
        p.number
    };
    let (pairing, control, start) = (v.pairing.clone(), v.control.clone(), Instant::now());
    std::thread::spawn(move || {
        let current = || pairing.lock().unwrap().number == mine;
        let found = wifi::pair(&key, || current() && start.elapsed().as_secs() < 300);
        let mut p = pairing.lock().unwrap();
        if p.number != mine {
            return;
        }
        p.state = match found.map(|f| control.edit_paired(|l| wifi::add(l, wifi::Paired { key, name: f.model }))) {
            None => "expired",
            Some(Ok(())) => "done",
            Some(Err(e)) => {
                control.fail(&e.to_string());
                "expired"
            }
        };
    });
    Ok(Code { size: q.size(), path })
}

#[tauri::command]
fn pair_state(v: State<Vioptra>) -> &'static str {
    v.pairing.lock().unwrap().state
}

#[tauri::command]
fn pair_stop(v: State<Vioptra>) {
    v.pairing.lock().unwrap().number += 1;
}

#[tauri::command(async)]
fn unpair(v: State<Vioptra>, name: String) -> Result<(), String> {
    wifi::forget_old();
    v.control.edit_paired(|l| l.retain(|p| p.name != name)).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn install_app(v: State<Vioptra>) -> Result<(), String> {
    let want = v.control.state().phone;
    Tools::find().and_then(|t| t.install_app(&want)).map(|_| v.control.app_installed()).map_err(|e| {
        journal::note(&format!("installing the phone app: {e}"));
        e.to_string()
    })
}

/// What the tray menu says; the window knows the language, the lens names and what is in use.
#[derive(Clone, Deserialize)]
struct Words {
    open: String,
    quit: String,
    pause: String,
    profiles: String,
    lenses: String,
    all_auto: String,
    /// Names of the profiles in use; "" stands for everything automatic.
    used: Vec<String>,
    /// Number and name of each lens, and which one is in use.
    lens_list: Vec<(String, String)>,
    lens: String,
}

struct Tray {
    icon: TrayIcon<Wry>,
    words: Mutex<Words>,
}

/// Builds the menu anew. Also undoes the tick that Windows itself sets on a clicked entry.
fn fill_tray(app: &AppHandle) -> tauri::Result<()> {
    let (tray, v) = (app.state::<Tray>(), app.state::<Vioptra>());
    let w = tray.words.lock().unwrap().clone();
    let names: Vec<String> = v.config.lock().unwrap().profiles.iter().map(|p| p.name.clone()).collect();
    let paused = v.control.paused();
    // A single & would underline the next letter.
    let tick = |id: String, name: &str, on| CheckMenuItem::with_id(app, id, name.replace('&', "&&"), true, on, None::<&str>);
    let profiles = Submenu::new(app, &w.profiles, true)?;
    profiles.append(&tick("profile:".into(), &w.all_auto, w.used.iter().any(|u| u.is_empty()))?)?;
    for n in &names {
        profiles.append(&tick(format!("profile:{n}"), n, w.used.contains(n))?)?;
    }
    let lenses = Submenu::new(app, &w.lenses, !w.lens_list.is_empty())?;
    for (id, name) in &w.lens_list {
        lenses.append(&tick(format!("lens:{id}"), name, *id == w.lens)?)?;
    }
    let line = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(app, &[
        &MenuItem::with_id(app, "open", &w.open, true, None::<&str>)?,
        &tick("pause".into(), &w.pause, paused)?,
        &line()?, &profiles, &lenses, &line()?,
        &MenuItem::with_id(app, "quit", &w.quit, true, None::<&str>)?,
    ])?;
    tray.icon.set_menu(Some(menu))?;
    tray.icon.set_tooltip(Some(if paused { format!("Vioptra: {}", w.pause) } else { "Vioptra".into() }))
}

#[tauri::command]
fn set_tray(app: AppHandle, tray: State<Tray>, words: Words) -> tauri::Result<()> {
    *tray.words.lock().unwrap() = words;
    fill_tray(&app)
}

/// Changes the configuration from outside the window, which then reads it again.
fn change(app: &AppHandle, f: impl FnOnce(&mut Config)) -> Result<(), String> {
    let v = app.state::<Vioptra>();
    {
        let mut held = v.config.lock().unwrap();
        let mut new = held.clone();
        f(&mut new);
        v.apply(&new, &held.controls)?;
        *held = new;
        v.save(&held).map_err(|e| e.to_string())?;
    }
    app.emit("config", ()).map_err(|e| e.to_string())
}

/// Turns the camera off at once, whatever else goes wrong, and keeps it off after a restart.
#[tauri::command]
fn set_paused(app: AppHandle, on: bool) -> Result<(), String> {
    app.state::<Vioptra>().control.set_paused(on);
    let r = change(&app, |c| c.paused = on);
    fill_tray(&app).map_err(|e| e.to_string())?;
    r
}

fn on_tray(app: &AppHandle, id: &str) {
    let r = match id.split_once(':') {
        None if id == "quit" => return app.exit(0),
        None if id == "pause" => set_paused(app.clone(), !app.state::<Vioptra>().control.paused()),
        Some(("profile", name)) => change(app, |c| c.use_profile(name)),
        Some(("lens", lens)) => change(app, |c| {
            c.camera = lens.into();
            c.controls.insert("point".into(), "off".into()); // it was a spot in the other lens's picture
        }),
        _ => return show(app),
    };
    if let Err(e) = r {
        app.state::<Vioptra>().control.fail(&e);
    }
    let _ = fill_tray(app);
}

#[tauri::command]
fn autostart() -> bool {
    setup::starts_with_windows()
}

#[tauri::command]
fn set_autostart(on: bool) -> Result<(), String> {
    setup::start_with_windows(on).map_err(|e| e.to_string())
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Keeps the camera available, starting over when something outside changes (install, replug).
fn engine(c: &Control) {
    let ready = vioptra_host::init();
    while !c.stopping() {
        let r = match (&ready, setup::installed()) {
            (Err(e), _) => Err(e.to_string()),
            (_, None) => Ok(()), // the window offers to install it
            _ => vioptra_host::with_camera(|| live::run(c)).map_err(|e| e.to_string()),
        };
        if let Err(e) = r {
            c.fail(&e);
        }
        for _ in 0..10 {
            if !c.stopping() {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// Started by Windows at sign-in, to wait in the tray.
fn hidden(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().any(|a| a == "--hidden")
}

fn main() {
    // Used by the installer, which already runs as administrator, and by the window's own button.
    match std::env::args().nth(1).as_deref() {
        Some("--install") => std::process::exit(setup::install().is_err() as i32),
        Some("--uninstall") => std::process::exit(setup::uninstall().is_err() as i32),
        Some("--release-adb") => {
            setup::stop_own_adb();
            return;
        }
        _ => {}
    }
    let control = Arc::new(Control::new(Options::default(), |_| {}));
    control.set_paired(wifi::load());
    let c = control.clone();
    let mut thread = None;
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _| if !hidden(args) { show(app) }))
        .invoke_handler(tauri::generate_handler![state, load_config, set_config, preview, install, report, set_tray, set_paused, autostart, set_autostart, install_app, pair_start, pair_state, pair_stop, unpair, update::check_update, update::install_update])
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .setup(move |app| {
            let file = app.path().app_config_dir()?.join("config.json");
            let config: Config = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            let v = Vioptra { control: c, pairing: Default::default(), config: Mutex::new(config.clone()), file };
            let _ = v.apply(&config, &Controls::new());
            v.control.set_paused(config.paused);
            app.manage(v);
            app.manage(update::Updates::default());
            let handle = app.handle().clone();
            update::watch(handle.clone(), move || handle.state::<Vioptra>().config.lock().unwrap().updates);

            let mut tray = TrayIconBuilder::new()
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| on_tray(app, e.id().as_ref()))
                .on_tray_icon_event(|t, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show(t.app_handle());
                    }
                });
            if let Some(i) = app.default_window_icon() {
                tray = tray.icon(i.clone());
            }
            // Until the window has loaded and says it in the right language.
            let words = Words {
                open: "Open Vioptra".into(), quit: "Quit".into(), pause: "Pause".into(), profiles: "Profiles".into(), lenses: "Lens".into(),
                all_auto: "All automatic".into(), used: vec![], lens_list: vec![], lens: String::new(),
            };
            app.manage(Tray { icon: tray.build(app)?, words: Mutex::new(words) });
            fill_tray(app.handle())?;
            if !hidden(std::env::args()) {
                show(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("could not start the window");
    app.run(move |_, e| match e {
        // After setup, so a second copy has already handed over and exited.
        RunEvent::Ready => {
            let c = control.clone();
            thread = Some(std::thread::spawn(move || engine(&c)));
        }
        RunEvent::Exit => {
            control.stop();
            if let Some(t) = thread.take() {
                let _ = t.join(); // removes the camera from Windows and closes the lens
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_keep_the_lens_and_format() {
        let video = Video { camera: "2".into(), size: "1920x1080".into(), fps: 60, mbps: 35, rotate: Some(90), mirror: Some(true), fill: Some(true) };
        let c = Config { profiles: vec![Profile { name: "a".into(), controls: Controls::new(), video: Some(video.clone()) }], ..Default::default() };
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.profiles[0].video, Some(video));
    }

    #[test]
    fn older_profiles_still_load() {
        let c: Config = serde_json::from_str(r#"{"fps":60,"profiles":[{"name":"60","controls":{"ev":"-0.7"}}]}"#).unwrap();
        assert_eq!((c.profiles[0].name.as_str(), &c.profiles[0].video, c.fps), ("60", &None, 60));
        let c: Config = serde_json::from_str(r#"{"profiles":[{"name":"b","controls":{},"video":{"camera":"0","size":"auto","fps":30,"mbps":0}}]}"#).unwrap();
        assert_eq!(c.profiles[0].video.as_ref().map(|v| (v.rotate, v.mirror)), Some((None, None)));
    }

    #[test]
    fn a_profile_replaces_the_controls() {
        let video = Video { camera: "2".into(), size: "auto".into(), fps: 60, mbps: 8, rotate: None, mirror: Some(true), fill: None };
        let p = |name: &str, video| Profile { name: name.into(), controls: [("iso".to_string(), "400".to_string())].into(), video };
        let mut c = Config { rotate: 180, controls: [("zoom".to_string(), "2".to_string())].into(), profiles: vec![p("a", Some(video)), p("b", None)], ..Default::default() };
        c.use_profile("gone");
        assert_eq!(c.controls["zoom"], "2");
        c.use_profile("a");
        assert_eq!((c.controls["iso"].as_str(), c.controls["zoom"].as_str(), c.camera.as_str(), c.fps, c.rotate, c.mirror), ("400", "auto", "2", 60, 180, true));
        c.use_profile("");
        assert_eq!((c.controls["iso"].as_str(), c.controls["torch"].as_str(), c.camera.as_str()), ("auto", "0", "2"));
        assert!(c.controls.iter().all(|(k, v)| settings::valid(k, v)));
    }

    #[test]
    fn turning_is_checked() {
        let turn = |rotate| Config { rotate, mirror: true, ..Default::default() }.options().map(|o| o.turn);
        assert_eq!(turn(270), Ok(Turn { quarters: 3, mirror: true, fill: false }));
        assert!(turn(45).is_err() && turn(360).is_err());
    }
}
