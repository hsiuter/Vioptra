//! Installs the camera DLL where the Windows camera service (LocalService) can load it.
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use crate::AnyResult;
use vioptra_ipc::CLSID_STR;
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::IsUserAnAdmin;

fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or("C:\\Program Files".into())).join("Vioptra")
}

fn key() -> HSTRING {
    format!("SOFTWARE\\Classes\\CLSID\\{CLSID_STR}").into()
}

/// The DLL built next to this program.
pub fn built_dll() -> AnyResult<PathBuf> {
    let p = std::env::current_exe()?.with_file_name("vioptra_source.dll");
    if p.exists() { Ok(p) } else { Err(format!("{} not found; run `cargo build --release`", p.display()).into()) }
}

fn need_admin() -> AnyResult<()> {
    if unsafe { IsUserAnAdmin() }.as_bool() { Ok(()) } else { Err("run this from an administrator terminal".into()) }
}

fn set(sub: &HSTRING, name: PCWSTR, value: &str) -> Result<()> {
    let v: Vec<u16> = value.encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_LOCAL_MACHINE, sub, name, REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2).ok() }
}

/// Deletes a file, even one that is loaded right now. That one is renamed first, so that the deletion
/// Windows does at the next restart cannot hit the same version installed again in the meantime.
fn discard(f: &Path) {
    if std::fs::remove_file(f).is_ok() || f.extension().is_some_and(|e| e == "old") {
        return;
    }
    let old = f.with_extension(format!("{}.old", vioptra_ipc::tick_ms()));
    if std::fs::rename(f, &old).is_ok() {
        // Needs administrator rights; without them the next install tries again.
        let _ = unsafe { MoveFileExW(&HSTRING::from(old.as_path()), None, MOVEFILE_DELAY_UNTIL_REBOOT) };
        println!("still in use, removed at the next restart: {}", old.display());
    }
}

/// Removes the camera DLLs of other versions.
fn sweep(keep: Option<&PathBuf>) {
    for f in std::fs::read_dir(dir()).into_iter().flatten().flatten().map(|e| e.path()) {
        let ours = f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("vioptra_source-"));
        if ours && Some(&f) != keep {
            discard(&f);
        }
    }
}

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// Where Task Manager notes what someone turned off there.
const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
/// The installer's uninstaller removes the entry with this name.
const ENTRY: PCWSTR = w!("Vioptra");

/// Whether Windows starts the window, in the tray, when this user signs in.
pub fn starts_with_windows() -> bool {
    let has = |sub: &str, flags, data: Option<*mut std::ffi::c_void>, len: &mut u32| unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(sub), ENTRY, flags, None, data, Some(len)).is_ok()
    };
    let (mut state, mut len) = ([0u8; 12], 12);
    let noted = has(APPROVED, RRF_RT_REG_BINARY, Some(state.as_mut_ptr().cast()), &mut len);
    has(RUN, RRF_RT_REG_SZ, None, &mut 0) && !(noted && state[0] & 1 == 1)
}

pub fn start_with_windows(on: bool) -> AnyResult<()> {
    let clear = |sub: &str| match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(sub), ENTRY) } {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(()),
        e => e.ok(),
    };
    clear(APPROVED)?;
    if !on {
        return Ok(clear(RUN)?);
    }
    let v: Vec<u16> = format!("\"{}\" --hidden", std::env::current_exe()?.display()).encode_utf16().chain([0]).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN), ENTRY, REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2).ok()? };
    Ok(())
}

fn read(sub: &HSTRING, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut len = size_of_val(&buf) as u32;
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, sub, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) }.ok().ok()?;
    let n = buf.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&buf[..n]))
}

/// The DLL Windows is told to load, if it is really there.
pub fn installed() -> Option<PathBuf> {
    let sub = format!("{}\\InprocServer32", key().to_string_lossy()).into();
    read(&sub, PCWSTR::null()).map(PathBuf::from).filter(|p| p.exists())
}

/// Such as "25H2, build 26200".
pub fn windows_version() -> String {
    let get = |name| read(&"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion".into(), name).unwrap_or("?".into());
    format!("{}, build {}", get(w!("DisplayVersion")), get(w!("CurrentBuild")))
}

/// Runs this program again as administrator with `arg` and waits; Windows asks the user first.
pub fn elevated(arg: &str) -> AnyResult<()> {
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    let (exe, arg) = (HSTRING::from(std::env::current_exe()?.as_path()), HSTRING::from(arg));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(arg.as_ptr()),
        ..Default::default()
    };
    let mut code = 1;
    unsafe {
        ShellExecuteExW(&mut i)?;
        WaitForSingleObject(i.hProcess, INFINITE);
        GetExitCodeProcess(i.hProcess, &mut code)?;
        windows::Win32::Foundation::CloseHandle(i.hProcess)?;
    }
    if code == 0 { Ok(()) } else { Err(format!("setup ended with code {code}").into()) }
}

/// Ends the adb server started from our own folder, which would otherwise keep files there locked.
/// A server belonging to another program is left alone.
pub fn stop_own_adb() {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::Threading::*;
    let Ok(own) = std::env::current_exe().map(|e| e.with_file_name("adb").join("adb.exe")) else { return };
    let own = own.to_string_lossy().to_lowercase();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut e);
        while more.is_ok() {
            let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
            if let Ok(p) = OpenProcess(access, false, e.th32ProcessID) {
                let (mut path, mut len) = ([0u16; 1024], 1024);
                let named = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
                if named.is_ok() && String::from_utf16_lossy(&path[..len as usize]).to_lowercase() == own {
                    let _ = TerminateProcess(p, 0);
                    WaitForSingleObject(p, 3000);
                }
                let _ = CloseHandle(p);
            }
            more = Process32NextW(list, &mut e);
        }
        let _ = CloseHandle(list);
    }
}

pub fn install() -> AnyResult<()> {
    need_admin()?;
    let bytes = std::fs::read(built_dll()?)?;
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    let dll = dir().join(format!("vioptra_source-{:016x}.dll", h.finish()));
    std::fs::create_dir_all(dir())?;
    if !dll.exists() {
        std::fs::write(&dll, bytes)?;
    }
    let inproc = format!("{}\\InprocServer32", key().to_string_lossy()).into();
    set(&key(), PCWSTR::null(), "Vioptra media source")?;
    set(&inproc, PCWSTR::null(), &dll.to_string_lossy())?;
    set(&inproc, w!("ThreadingModel"), "Both")?;
    sweep(Some(&dll));
    println!("installed {}", dll.display());
    Ok(())
}

pub fn uninstall() -> AnyResult<()> {
    need_admin()?;
    let r = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, &key()) };
    if r != ERROR_SUCCESS && r != ERROR_FILE_NOT_FOUND {
        r.ok()?;
    }
    sweep(None);
    if std::fs::remove_dir(dir()).is_err() {
        // A camera file waits here for the restart; Windows then removes the folder if it is empty.
        let _ = unsafe { MoveFileExW(&HSTRING::from(dir().as_path()), None, MOVEFILE_DELAY_UNTIL_REBOOT) };
    }
    println!("uninstalled");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::LoadLibraryW;

    #[test]
    fn a_loaded_dll_gives_up_its_name() {
        let dir = std::env::temp_dir().join(format!("vioptra-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("vioptra_source-0123.dll");
        std::fs::copy("C:\\Windows\\System32\\version.dll", &f).unwrap();
        let lib = unsafe { LoadLibraryW(&HSTRING::from(f.as_path())) }.unwrap();
        assert!(std::fs::remove_file(&f).is_err(), "a loaded DLL should be locked");
        discard(&f);
        assert!(!f.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        unsafe { FreeLibrary(lib) }.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
