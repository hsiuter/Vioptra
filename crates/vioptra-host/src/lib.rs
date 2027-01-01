//! Everything behind the `vioptra` command and the Vioptra window.
mod courier;
pub mod decode;
mod flow;
pub mod journal;
pub mod live;
pub mod measure;
pub mod pattern;
pub mod orient;
pub mod phone;
pub mod settings;
pub mod setup;
pub mod wifi;

use vioptra_ipc::{CAMERA_NAME, CLSID_STR};
use windows::core::HSTRING;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub type AnyResult<T> = Result<T, Box<dyn std::error::Error>>;

/// Windows slows programs down while their window is hidden, which halves the frame rate of a
/// camera living in the tray. This opts out.
fn full_speed() -> windows::core::Result<()> {
    let p = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const p).cast(), size_of_val(&p) as u32) }
}

/// Prepares COM and Media Foundation on this thread, and the process for steady streaming.
pub fn init() -> AnyResult<()> {
    full_speed()?;
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    }
    Ok(())
}

/// Shows the camera to Windows while `body` runs.
pub fn with_camera(body: impl FnOnce() -> AnyResult<()>) -> AnyResult<()> {
    unsafe {
        let cam = MFCreateVirtualCamera(
            MFVirtualCameraType_SoftwareCameraSource,
            MFVirtualCameraLifetime_Session,
            MFVirtualCameraAccess_CurrentUser,
            &HSTRING::from(CAMERA_NAME),
            &HSTRING::from(CLSID_STR),
            None,
        )?;
        cam.Start(None)?;
        let r = body();
        cam.Remove()?;
        let _ = cam.Shutdown();
        r
    }
}
