//! Looks for a newer release on GitHub and installs it when asked to. The updater only accepts
//! installers signed with the project's key, for the very version that was announced.
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};
use vioptra_host::journal;

#[derive(Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    #[default]
    None,
    Checking,
    /// This is the newest version.
    Newest,
    /// The check did not work, for example without internet.
    Unknown,
    Available,
    Downloading,
    Installing,
    /// The new version is still offered.
    Failed,
}

#[derive(Clone, Default, Serialize)]
pub struct Progress {
    step: Step,
    /// The newer version, once found.
    version: String,
    percent: u32,
}

#[derive(Default)]
pub struct Updates {
    now: Mutex<Progress>,
    found: Mutex<Option<Update>>,
}

impl Updates {
    pub fn progress(&self) -> Progress {
        self.now.lock().unwrap().clone()
    }
    fn step(&self, s: Step) {
        self.now.lock().unwrap().step = s;
    }
    /// Moves to `to` unless something is already going on.
    fn begin(&self, to: Step) -> bool {
        let mut n = self.now.lock().unwrap();
        let free = !matches!(n.step, Step::Checking | Step::Downloading | Step::Installing);
        if free {
            n.step = to;
        }
        free
    }
}

async fn look(app: &AppHandle) -> tauri_plugin_updater::Result<Option<Update>> {
    // By default the updater hides the window and removes the tray icon before Windows asks for
    // permission, so answering No would leave the program running out of sight.
    app.updater_builder().timeout(Duration::from_secs(20)).on_before_exit(|| {}).build()?.check().await
}

/// `asked`: someone pressed the button and wants to know the outcome in any case.
async fn check(app: &AppHandle, asked: bool) {
    let u = app.state::<Updates>();
    if !u.begin(Step::Checking) {
        return;
    }
    let r = look(app).await;
    if let Err(e) = &r {
        journal::note(&format!("looking for updates: {e}"));
    }
    let mut n = u.now.lock().unwrap();
    n.step = match r {
        Ok(Some(new)) => {
            n.version = new.version.clone();
            *u.found.lock().unwrap() = Some(new);
            Step::Available
        }
        Ok(None) => Step::Newest,
        // An earlier find stays valid when this look failed.
        Err(_) if !n.version.is_empty() => Step::Available,
        Err(_) if asked => Step::Unknown,
        Err(_) => Step::None,
    };
}

/// Checks soon after the start and then once a day, while `wanted`.
pub fn watch(app: AppHandle, wanted: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        loop {
            if wanted() {
                tauri::async_runtime::block_on(check(&app, false));
            }
            std::thread::sleep(Duration::from_secs(24 * 3600));
        }
    });
}

#[tauri::command]
pub async fn check_update(app: AppHandle) {
    check(&app, true).await;
}

/// Downloads the new version and starts its installer, which closes this program and opens it again.
#[tauri::command]
pub async fn install_update(app: AppHandle, u: State<'_, Updates>) -> Result<(), String> {
    let Some(new) = u.found.lock().unwrap().clone() else { return Ok(()) };
    if !u.begin(Step::Downloading) {
        return Ok(());
    }
    u.now.lock().unwrap().percent = 0;
    let mut have = 0;
    let on_part = |n: usize, all: Option<u64>| {
        have += n as u64;
        u.now.lock().unwrap().percent = all.filter(|a| *a > 0).map_or(0, |a| (have * 100 / a).min(100) as u32);
    };
    let r = match new.download(on_part, || u.step(Step::Installing)).await {
        // Waits for the answer to Windows' question; returns only if the installer did not start.
        Ok(file) => tauri::async_runtime::spawn_blocking(move || new.install(file)).await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string())),
        Err(e) => Err(e.to_string()),
    };
    if let Err(e) = &r {
        journal::note(&format!("updating: {e}"));
    }
    app.state::<Updates>().step(if r.is_ok() { Step::Installing } else { Step::Failed });
    r
}
