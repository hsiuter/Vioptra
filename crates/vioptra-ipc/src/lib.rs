//! Frame channel between the desktop app (producer) and the camera DLL that Windows loads into
//! the Frame Server service (consumer, LocalService, session 0).
//!
//! Three NV12 slots; the producer always writes the slot after the newest one, and each slot has
//! a sequence number that is odd while it is being written, so a reader can detect a torn copy.
//! The mapping is writable by both sides, so the consumer must treat everything in it as untrusted.
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering::*};
use windows::core::{w, Error, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Memory::*;
use windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::CreateMutexW;

pub const CLSID_STR: &str = "{8E7E83BF-7059-4335-894C-93C0659C57A5}";
pub const CLSID_U128: u128 = 0x8E7E83BF_7059_4335_894C_93C0659C57A5;
pub const CAMERA_NAME: &str = "Vioptra";
const MAPPING: &str = "VioptraFrames";

pub const MAX_W: u32 = 3840;
pub const MAX_H: u32 = 2160;
/// With no new frame for this long the camera shows the standby picture.
pub const STALE_MS: u64 = 1000;

const MAGIC: u32 = 0x504F_4956; // "VIOP"
const VERSION: u32 = 1;
const SLOTS: u64 = 3;
const HEADER: usize = 4096;
const SLOT_BYTES: usize = nv12_len(MAX_W, MAX_H);
const TOTAL: usize = HEADER + SLOT_BYTES * SLOTS as usize;

pub const fn nv12_len(w: u32, h: u32) -> usize {
    w as usize * h as usize * 3 / 2
}

pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

#[repr(C)]
struct Slot {
    lock: AtomicU64,
    width: AtomicU32,
    height: AtomicU32,
}

#[repr(C)]
struct Header {
    magic: AtomicU32,
    version: AtomicU32,
    /// Number of the newest complete frame; 0 = none yet.
    latest: AtomicU64,
    producer_tick: AtomicU64,
    consumer_tick: AtomicU64,
    want_width: AtomicU32,
    want_height: AtomicU32,
    want_fps: AtomicU32,
    _pad: AtomicU32,
    slots: [Slot; SLOTS as usize],
}

/// What the app using the camera asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Demand {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

struct Mapping {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}
// SAFETY: the view is plain shared memory, accessed through atomics and guarded copies.
unsafe impl Send for Mapping {}

impl Mapping {
    fn map(handle: HANDLE) -> Result<Self> {
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, TOTAL) };
        if view.Value.is_null() {
            let e = Error::from_thread();
            unsafe { let _ = CloseHandle(handle); }
            return Err(e);
        }
        Ok(Self { handle, view })
    }
    fn header(&self) -> &Header {
        unsafe { &*(self.view.Value as *const Header) }
    }
    fn slot_ptr(&self, n: u64) -> *mut u8 {
        unsafe { (self.view.Value as *mut u8).add(HEADER + (n % SLOTS) as usize * SLOT_BYTES) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// Held for as long as this program feeds the camera, even while it sends nothing.
struct Claim(HANDLE);
// SAFETY: only used to close the handle.
unsafe impl Send for Claim {}

impl Claim {
    fn take(name: &str) -> Result<Self> {
        unsafe {
            let h = CreateMutexW(None, false, &HSTRING::from(format!("{name}-owner")))?;
            let taken = GetLastError() == ERROR_ALREADY_EXISTS;
            let claim = Self(h);
            if taken { Err(busy()) } else { Ok(claim) }
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        unsafe { let _ = CloseHandle(self.0); }
    }
}

fn busy() -> Error {
    Error::new(E_ACCESSDENIED, "another program is already feeding the camera")
}

pub struct Producer {
    map: Mapping,
    _claim: Claim,
    next: u64,
}

impl Producer {
    pub fn create() -> Result<Self> {
        Self::create_named(&format!("Local\\{MAPPING}"))
    }

    fn create_named(name: &str) -> Result<Self> {
        let claim = Claim::take(name)?;
        unsafe {
            // Only SYSTEM, LocalService (Frame Server), administrators and the owner get access.
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                w!("D:P(A;;GA;;;SY)(A;;GA;;;LS)(A;;GA;;;BA)(A;;GA;;;OW)"),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                Some(&sa),
                PAGE_READWRITE,
                0,
                TOTAL as u32,
                &HSTRING::from(name),
            );
            LocalFree(Some(HLOCAL(sd.0)));
            let map = Mapping::map(handle?)?;
            let h = map.header();
            // The mapping outlives a crashed producer while the DLL holds it, so continue its count.
            let live = h.magic.load(Acquire) == MAGIC
                && tick_ms().saturating_sub(h.producer_tick.load(Acquire)) < STALE_MS;
            if live {
                return Err(busy());
            }
            h.version.store(VERSION, Relaxed);
            h.magic.store(MAGIC, Release);
            let next = h.latest.load(Acquire).wrapping_add(1).max(1);
            Ok(Self { map, _claim: claim, next })
        }
    }

    /// Writes one NV12 frame in place: `fill` gets a tightly packed `nv12_len(w, h)` buffer.
    pub fn publish(&mut self, w: u32, h: u32, fill: impl FnOnce(&mut [u8])) {
        assert!(valid_size(w, h), "unsupported frame size {w}x{h}");
        let n = self.next;
        let hdr = self.map.header();
        let slot = &hdr.slots[(n % SLOTS) as usize];
        slot.lock.store(n * 2 + 1, Relaxed);
        fence(Release);
        slot.width.store(w, Relaxed);
        slot.height.store(h, Relaxed);
        fill(unsafe { std::slice::from_raw_parts_mut(self.map.slot_ptr(n), nv12_len(w, h)) });
        slot.lock.store(n * 2, Release);
        hdr.latest.store(n, Release);
        hdr.producer_tick.store(tick_ms(), Release);
        self.next = n + 1;
    }

    /// `Some` while an app is reading the camera.
    pub fn demand(&self) -> Option<Demand> {
        let h = self.map.header();
        (tick_ms().saturating_sub(h.consumer_tick.load(Acquire)) < STALE_MS).then(|| Demand {
            width: h.want_width.load(Relaxed),
            height: h.want_height.load(Relaxed),
            fps: h.want_fps.load(Relaxed),
        })
    }
}

fn valid_size(w: u32, h: u32) -> bool {
    w >= 2 && h >= 2 && w <= MAX_W && h <= MAX_H && w.is_multiple_of(2) && h.is_multiple_of(2)
}

pub struct Consumer {
    map: Mapping,
}

impl Consumer {
    /// Finds the producer's mapping from its own session or, as a service, from session 0.
    pub fn open() -> Option<Self> {
        if let Some(c) = Self::open_named(&format!("Local\\{MAPPING}")) {
            return Some(c);
        }
        let console = unsafe { WTSGetActiveConsoleSessionId() };
        std::iter::once(console)
            .chain((1..=16).filter(|s| *s != console))
            .filter(|s| *s != u32::MAX)
            .find_map(|s| Self::open_named(&format!("Session\\{s}\\{MAPPING}")))
    }

    fn open_named(name: &str) -> Option<Self> {
        let name = HSTRING::from(name);
        let access = (FILE_MAP_READ | FILE_MAP_WRITE).0;
        let handle = unsafe { OpenFileMappingW(access, false, PCWSTR(name.as_ptr())) }.ok()?;
        let map = Mapping::map(handle).ok()?;
        let h = map.header();
        (h.magic.load(Acquire) == MAGIC && h.version.load(Relaxed) == VERSION).then_some(Self { map })
    }

    /// Number of the newest frame, or `None` when the producer went quiet.
    pub fn latest(&self) -> Option<u64> {
        let h = self.map.header();
        let n = h.latest.load(Acquire);
        (n != 0 && tick_ms().saturating_sub(h.producer_tick.load(Acquire)) < STALE_MS).then_some(n)
    }

    pub fn set_demand(&self, d: Demand) {
        let h = self.map.header();
        h.want_width.store(d.width, Relaxed);
        h.want_height.store(d.height, Relaxed);
        h.want_fps.store(d.fps, Relaxed);
        h.consumer_tick.store(tick_ms(), Release);
    }

    /// Copies the newest frame out through `copy(ptr, w, h)` and returns its number.
    /// `ptr` holds `nv12_len(w, h)` bytes that may change underneath; a torn copy is retried.
    pub fn read(&self, mut copy: impl FnMut(*const u8, u32, u32)) -> Option<u64> {
        let hdr = self.map.header();
        for _ in 0..4 {
            let n = hdr.latest.load(Acquire);
            if n == 0 {
                return None;
            }
            let slot = &hdr.slots[(n % SLOTS) as usize];
            let before = slot.lock.load(Acquire);
            let (w, h) = (slot.width.load(Relaxed), slot.height.load(Relaxed));
            if before % 2 == 1 || !valid_size(w, h) {
                continue;
            }
            copy(self.map.slot_ptr(n), w, h);
            fence(Acquire);
            if slot.lock.load(Relaxed) == before {
                return Some(n);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(tag: &str) -> (Producer, Consumer) {
        let name = format!("Local\\VioptraTest-{tag}-{}", std::process::id());
        (Producer::create_named(&name).unwrap(), Consumer::open_named(&name).unwrap())
    }

    #[test]
    fn both_forms_of_the_id_agree() {
        let digits: String = CLSID_STR.chars().filter(char::is_ascii_hexdigit).collect();
        assert_eq!(u128::from_str_radix(&digits, 16).unwrap(), CLSID_U128);
    }

    #[test]
    fn header_fits() {
        assert!(size_of::<Header>() <= HEADER);
    }

    #[test]
    fn frames_and_demand_cross_over() {
        let (mut p, c) = pair("basic");
        assert_eq!(c.latest(), None);
        assert_eq!(p.demand(), None);
        p.publish(64, 32, |b| b.fill(7));
        let mut got = vec![];
        let n = c.read(|s, w, h| got = unsafe { std::slice::from_raw_parts(s, nv12_len(w, h)) }.to_vec());
        assert_eq!(n, c.latest());
        assert_eq!(got, vec![7; nv12_len(64, 32)]);
        let d = Demand { width: 1920, height: 1080, fps: 60 };
        c.set_demand(d);
        assert_eq!(p.demand(), Some(d));
    }

    #[test]
    fn second_live_producer_is_refused() {
        let name = format!("Local\\VioptraTest-dup-{}", std::process::id());
        let a = Producer::create_named(&name).unwrap();
        assert!(Producer::create_named(&name).is_err());
        drop(a);
        assert!(Producer::create_named(&name).is_ok());
    }

    #[test]
    fn never_returns_a_torn_frame() {
        let (mut p, c) = pair("torn");
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s2 = stop.clone();
        let t = std::thread::spawn(move || {
            let mut v = 0u8;
            while !s2.load(Relaxed) {
                v = v.wrapping_add(1);
                p.publish(640, 360, |b| b.fill(v));
            }
        });
        let mut buf = vec![0u8; nv12_len(640, 360)];
        let mut ok = 0;
        let t0 = std::time::Instant::now();
        while ok < 2000 && t0.elapsed().as_secs() < 10 {
            let r = c.read(|s, w, h| unsafe { std::ptr::copy_nonoverlapping(s, buf.as_mut_ptr(), nv12_len(w, h)) });
            if r.is_some() {
                ok += 1;
                assert!(buf.iter().all(|b| *b == buf[0]), "torn frame");
            }
        }
        stop.store(true, Relaxed);
        t.join().unwrap();
        assert_eq!(ok, 2000, "reader starved");
    }
}
