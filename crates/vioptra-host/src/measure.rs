//! Reads the camera the way an app does and reports what arrives.
use crate::pattern;
use std::ffi::c_void;
use std::time::{Duration, Instant};
use vioptra_ipc::{tick_ms, CAMERA_NAME, CLSID_U128};
use windows::core::{s, Interface, Result, GUID, HRESULT, HSTRING, PWSTR};
use windows::Win32::Foundation::{E_FAIL, E_POINTER};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoTaskMemFree, IClassFactory};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const FIRST: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

pub struct Report {
    pub format: String,
    pub frames: u32,
    pub fps: f64,
    /// Frames showing the test pattern, and how many of those differ from the one before.
    pub live: u32,
    pub fresh: u32,
    pub latency_ms: f64,
    pub worst_gap_ms: u128,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:<18} {:>5.1} fps  {:>4} frames, {:>4} live, {:>4} fresh  latency {:>5.1} ms  worst gap {:>4} ms",
            self.format, self.fps, self.frames, self.live, self.fresh, self.latency_ms, self.worst_gap_ms)
    }
}

/// Loads the freshly built DLL into this process: no install or administrator needed.
pub fn open_dll(path: &std::path::Path) -> Result<IMFMediaSource> {
    type GetClassObject = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
    unsafe {
        let lib = LoadLibraryW(&HSTRING::from(path))?;
        let f = GetProcAddress(lib, s!("DllGetClassObject")).ok_or(E_FAIL)?;
        let f: GetClassObject = std::mem::transmute(f);
        let mut p = std::ptr::null_mut();
        f(&GUID::from_u128(CLSID_U128), &IClassFactory::IID, &mut p).ok()?;
        let activate: IMFActivate = IClassFactory::from_raw(p).CreateInstance(None)?;
        activate.ActivateObject()
    }
}

/// Finds the installed camera among the system's devices, going through the real Frame Server.
pub fn open_device() -> Result<Option<IMFMediaSource>> {
    unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, 1)?;
        let a = a.ok_or(E_POINTER)?;
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut list, mut n) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&a, &mut list, &mut n)?;
        let mut found = None;
        for i in 0..n as usize {
            let Some(d) = (*list.add(i)).take() else { continue };
            let (mut name, mut len) = (PWSTR::null(), 0);
            d.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut name, &mut len)?;
            let text = name.to_string().unwrap_or_default();
            CoTaskMemFree(Some(name.0.cast()));
            println!("camera: {text}");
            if text.starts_with(CAMERA_NAME) {
                found = Some(d);
            }
        }
        CoTaskMemFree(Some(list.cast()));
        found.map(|d| d.ActivateObject()).transpose()
    }
}

pub struct Reader(IMFSourceReader, IMFMediaSource);

impl Reader {
    pub fn new(source: IMFMediaSource) -> Result<Self> {
        Ok(Self(unsafe { MFCreateSourceReaderFromMediaSource(&source, None)? }, source))
    }

    pub fn formats(&self) -> Vec<IMFMediaType> {
        (0..).map_while(|i| unsafe { self.0.GetNativeMediaType(FIRST, i) }.ok()).collect()
    }

    pub fn measure(&self, t: &IMFMediaType, time: Duration) -> Result<Report> {
        unsafe {
            self.0.SetCurrentMediaType(FIRST, None, t)?;
            let (size, rate) = (t.GetUINT64(&MF_MT_FRAME_SIZE)?, t.GetUINT64(&MF_MT_FRAME_RATE)?);
            let (w, h) = ((size >> 32) as usize, size as u32 as usize);
            let hz = (rate >> 32) as f64 / (rate as u32).max(1) as f64;
            let mut r = Report { format: format!("{w}x{h}@{hz:.0}"), frames: 0, fps: 0.0, live: 0, fresh: 0, latency_ms: 0.0, worst_gap_ms: 0 };
            let (mut start, mut last, mut prev, mut age) = (Instant::now(), Instant::now(), None, 0);
            let mut warmup = 10;
            while warmup > 0 || start.elapsed() < time {
                let (mut sample, mut flags, mut stamp) = (None, 0, 0);
                self.0.ReadSample(FIRST, 0, None, Some(&mut flags), Some(&mut stamp), Some(&mut sample))?;
                if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                    return Err(windows::core::Error::new(E_FAIL, format!("stream ended, flags {flags:#x}")));
                }
                let Some(sample) = sample else { continue };
                let now = tick_ms();
                if warmup > 0 {
                    warmup -= 1;
                    (start, last) = (Instant::now(), Instant::now());
                    continue;
                }
                r.frames += 1;
                r.worst_gap_ms = r.worst_gap_ms.max(last.elapsed().as_millis());
                last = Instant::now();
                let b = sample.ConvertToContiguousBuffer()?;
                let (mut p, mut len) = (std::ptr::null_mut(), 0);
                b.Lock(&mut p, None, Some(&mut len))?;
                let stamp = pattern::read(std::slice::from_raw_parts(p, len as usize), w, w, h);
                b.Unlock()?;
                if let Some(s) = stamp {
                    r.live += 1;
                    age += pattern::age(now, s);
                    r.fresh += (prev != Some(s)) as u32;
                }
                prev = stamp;
            }
            r.fps = r.frames as f64 / start.elapsed().as_secs_f64();
            r.latency_ms = age as f64 / r.live.max(1) as f64;
            Ok(r)
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = unsafe { self.1.Shutdown() };
    }
}
