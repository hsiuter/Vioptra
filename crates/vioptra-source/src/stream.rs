//! The single video stream: answers sample requests from a worker thread so the camera service
//! is never blocked while waiting for the next frame.
use crate::frame::Surface;
use crate::pace::{Pacer, Picture};
use crate::{lock, Shared};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{sleep, JoinHandle};
use std::time::{Duration, Instant};
use vioptra_ipc::{nv12_len, tick_ms, Consumer, Demand};
use windows::core::{implement, IUnknown, Interface, Ref, Result, GUID, HRESULT};
use windows::Win32::Foundation::E_UNEXPECTED;
use windows::Win32::Media::KernelStreaming::PINNAME_VIDEO_CAPTURE;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

pub const STREAM_ID: u32 = 0;
/// The first entry is what apps get when they do not choose.
const FORMATS: [(u32, u32, u32); 6] =
    [(1920, 1080, 30), (1920, 1080, 60), (1280, 720, 30), (1280, 720, 60), (3840, 2160, 30), (640, 360, 30)];

fn media_type(w: u32, h: u32, fps: u32) -> Result<IMFMediaType> {
    let pair = |a: u32, b: u32| (a as u64) << 32 | b as u64;
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        t.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1)?;
        t.SetUINT32(&MF_MT_DEFAULT_STRIDE, w)?;
        t.SetUINT32(&MF_MT_SAMPLE_SIZE, nv12_len(w, h) as u32)?;
        t.SetUINT32(&MF_MT_AVG_BITRATE, (nv12_len(w, h) as u64 * 8 * fps as u64).min(u32::MAX as u64) as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        // What Android camera encoders produce, and what webcams conventionally use.
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32)?;
        Ok(t)
    }
}

fn parse_type(t: &IMFMediaType) -> Result<Demand> {
    unsafe {
        let (size, rate) = (t.GetUINT64(&MF_MT_FRAME_SIZE)?, t.GetUINT64(&MF_MT_FRAME_RATE)?);
        let (w, h) = ((size >> 32) as u32, size as u32);
        if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 || !FORMATS.iter().any(|f| (f.0, f.1) == (w, h)) {
            return Err(MF_E_INVALIDMEDIATYPE.into());
        }
        let fps = ((rate >> 32) / (rate & 0xFFFF_FFFF).max(1)).clamp(1, 240) as u32;
        Ok(Demand { width: w, height: h, fps })
    }
}

struct Worker {
    requests: Sender<Option<Shared<IUnknown>>>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

struct Inner {
    state: MF_STREAM_STATE,
    allocator: Option<IMFVideoSampleAllocator>,
    worker: Option<Worker>,
    parent: Option<IMFMediaSource>,
    down: bool,
}

pub struct Core {
    pub queue: IMFMediaEventQueue,
    pub descriptor: IMFStreamDescriptor,
    pub attrs: IMFAttributes,
    inner: Mutex<Inner>,
}

// SAFETY: these Media Foundation objects are free-threaded and the rest is behind the mutex.
unsafe impl Send for Core {}
unsafe impl Sync for Core {}

impl Core {
    pub fn new() -> Result<Self> {
        unsafe {
            let attrs = crate::source::new_attributes()?;
            attrs.SetGUID(&MF_DEVICESTREAM_STREAM_CATEGORY, &PINNAME_VIDEO_CAPTURE)?;
            attrs.SetUINT32(&MF_DEVICESTREAM_STREAM_ID, STREAM_ID)?;
            attrs.SetUINT32(&MF_DEVICESTREAM_FRAMESERVER_SHARED, 1)?;
            attrs.SetUINT32(&MF_DEVICESTREAM_ATTRIBUTE_FRAMESOURCE_TYPES, MFFrameSourceTypes_Color.0 as u32)?;
            let types = FORMATS.iter().map(|f| media_type(f.0, f.1, f.2).map(Some)).collect::<Result<Vec<_>>>()?;
            let descriptor = MFCreateStreamDescriptor(STREAM_ID, &types)?;
            descriptor.GetMediaTypeHandler()?.SetCurrentMediaType(types[0].as_ref())?;
            let inner = Inner { state: MF_STREAM_STATE_STOPPED, allocator: None, worker: None, parent: None, down: false };
            Ok(Self { queue: MFCreateEventQueue()?, descriptor, attrs, inner: Mutex::new(inner) })
        }
    }

    pub fn set_parent(&self, s: IMFMediaSource) {
        lock(&self.inner).parent = Some(s);
    }

    pub fn set_allocator(&self, a: IMFVideoSampleAllocator) {
        lock(&self.inner).allocator = Some(a);
    }

    pub fn running(&self) -> bool {
        lock(&self.inner).state != MF_STREAM_STATE_STOPPED
    }

    pub fn start(&self, t: &IMFMediaType) -> Result<()> {
        let mut g = lock(&self.inner);
        if g.down {
            return Err(MF_E_SHUTDOWN.into());
        }
        let format = parse_type(t)?;
        halt(&mut g);
        unsafe {
            self.descriptor.GetMediaTypeHandler()?.SetCurrentMediaType(t)?;
            if let Some(a) = &g.allocator {
                a.InitializeSampleAllocator(10, t)?;
            }
        }
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let job = Shared(Job { queue: self.queue.clone(), allocator: g.allocator.clone(), format, stop: stop.clone() });
        let thread = std::thread::Builder::new()
            .name("vioptra-stream".into())
            .spawn(move || {
                let job = job;
                job.0.run(rx)
            })
            .map_err(|_| windows::core::Error::from(E_UNEXPECTED))?;
        g.worker = Some(Worker { requests: tx, stop, thread });
        g.state = MF_STREAM_STATE_RUNNING;
        unsafe { self.queue.QueueEventParamVar(MEStreamStarted.0 as u32, &GUID::zeroed(), HRESULT(0), std::ptr::null()) }
    }

    pub fn stop(&self) -> Result<()> {
        let mut g = lock(&self.inner);
        if g.state == MF_STREAM_STATE_STOPPED {
            return Ok(());
        }
        halt(&mut g);
        unsafe { self.queue.QueueEventParamVar(MEStreamStopped.0 as u32, &GUID::zeroed(), HRESULT(0), std::ptr::null()) }
    }

    pub fn shutdown(&self) {
        let mut g = lock(&self.inner);
        halt(&mut g);
        g.down = true;
        g.allocator = None;
        g.parent = None; // breaks the source <-> stream cycle
        let _ = unsafe { self.queue.Shutdown() };
    }
}

fn halt(g: &mut Inner) {
    if let Some(w) = g.worker.take() {
        w.stop.store(true, Relaxed);
        drop(w.requests);
        let _ = w.thread.join();
        if let Some(a) = &g.allocator {
            let _ = unsafe { a.UninitializeSampleAllocator() };
        }
    }
    g.state = MF_STREAM_STATE_STOPPED;
}

struct Job {
    queue: IMFMediaEventQueue,
    allocator: Option<IMFVideoSampleAllocator>,
    format: Demand,
    stop: Arc<AtomicBool>,
}

/// The shared frames; looks for the producer again once a second while it is silent.
#[derive(Default)]
struct Feed {
    consumer: Option<Consumer>,
    looked: Option<Instant>,
}

impl Feed {
    fn latest(&mut self) -> Option<u64> {
        if let Some(n) = self.consumer.as_ref().and_then(|c| c.latest()) {
            return Some(n);
        }
        if self.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.looked = Some(Instant::now());
            self.consumer = Consumer::open();
        }
        None
    }
}

impl Job {
    fn run(self, requests: Receiver<Option<Shared<IUnknown>>>) {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let interval = Duration::from_secs(1) / self.format.fps;
        let mut feed = Feed::default();
        let mut shown = 0;
        let mut pacer = Pacer::new(self.format.fps);
        let start = Instant::now();
        while !self.stop.load(Relaxed) {
            let token = match requests.recv_timeout(Duration::from_millis(50)) {
                Ok(t) => t,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            while !self.stop.load(Relaxed) {
                let picture = match feed.latest() {
                    Some(n) if n != shown => Picture::Fresh,
                    Some(_) => Picture::Repeat,
                    None => Picture::Standby,
                };
                if pacer.poll(start.elapsed(), picture) {
                    break;
                }
                sleep(Duration::from_millis(1));
            }
            if self.stop.load(Relaxed) {
                break;
            }
            let sent = self.sample(&mut feed, &mut shown, interval).and_then(|s| unsafe {
                if let Some(t) = &token {
                    s.SetUnknown(&MFSampleExtension_Token, &t.0)?;
                }
                self.queue.QueueEventParamUnk(MEMediaSample.0 as u32, &GUID::zeroed(), HRESULT(0), &s)
            });
            if let Err(e) = sent {
                if !self.stop.load(Relaxed) {
                    let _ = unsafe { self.queue.QueueEventParamVar(MEError.0 as u32, &GUID::zeroed(), e.code(), std::ptr::null()) };
                }
                break;
            }
        }
        drop(self);
        if com {
            unsafe { CoUninitialize() };
        }
    }

    fn sample(&self, feed: &mut Feed, shown: &mut u64, interval: Duration) -> Result<IMFSample> {
        unsafe {
            let sample = self.allocate()?;
            let buffer: IMF2DBuffer2 = sample.GetBufferByIndex(0)?.cast()?;
            let (mut line, mut pitch, mut start, mut len) = (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
            buffer.Lock2DSize(MF2DBuffer_LockFlags_Write, &mut line, &mut pitch, &mut start, &mut len)?;
            let drawn = Surface::new(line, pitch, len, self.format.width, self.format.height).map(|s| {
                let live = feed.latest().is_some();
                let read = feed.consumer.as_ref().and_then(|c| {
                    c.set_demand(self.format);
                    if live { c.read(|src, w, h| s.blit(src, w, h)) } else { None }
                });
                match read {
                    Some(n) => *shown = n,
                    None => s.standby(tick_ms()),
                }
            });
            buffer.Unlock2D()?;
            drawn.ok_or(E_UNEXPECTED)?;
            sample.SetSampleTime(MFGetSystemTime())?;
            sample.SetSampleDuration(interval.as_nanos() as i64 / 100)?;
            Ok(sample)
        }
    }

    fn allocate(&self) -> Result<IMFSample> {
        let (w, h) = (self.format.width, self.format.height);
        unsafe {
            let Some(a) = &self.allocator else {
                // Only without the Frame Server, e.g. in the self-test.
                let buffer = MFCreate2DMediaBuffer(w, h, MFVideoFormat_NV12.data1, false)?;
                buffer.SetCurrentLength(nv12_len(w, h) as u32)?;
                let s = MFCreateSample()?;
                s.AddBuffer(&buffer)?;
                return Ok(s);
            };
            loop {
                match a.AllocateSample() {
                    // Every sample is still held by the app: wait for one to come back.
                    Err(e) if e.code() == MF_E_SAMPLEALLOCATOR_EMPTY && !self.stop.load(Relaxed) => sleep(Duration::from_millis(2)),
                    r => return r,
                }
            }
        }
    }
}

#[implement(IMFMediaStream2)]
pub struct Stream(pub Arc<Core>);

impl IMFMediaEventGenerator_Impl for Stream_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        unsafe { self.0.queue.GetEvent(flags.0) }
    }
    fn BeginGetEvent(&self, cb: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        unsafe { self.0.queue.BeginGetEvent(cb.as_ref(), state.as_ref()) }
    }
    fn EndGetEvent(&self, r: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        unsafe { self.0.queue.EndGetEvent(r.as_ref()) }
    }
    fn QueueEvent(&self, met: u32, ext: *const GUID, hr: HRESULT, v: *const PROPVARIANT) -> Result<()> {
        unsafe { self.0.queue.QueueEventParamVar(met, ext, hr, v) }
    }
}

impl IMFMediaStream_Impl for Stream_Impl {
    fn GetMediaSource(&self) -> Result<IMFMediaSource> {
        lock(&self.0.inner).parent.clone().ok_or(MF_E_SHUTDOWN.into())
    }
    fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
        if lock(&self.0.inner).down {
            return Err(MF_E_SHUTDOWN.into());
        }
        Ok(self.0.descriptor.clone())
    }
    fn RequestSample(&self, token: Ref<IUnknown>) -> Result<()> {
        let g = lock(&self.0.inner);
        if g.down {
            return Err(MF_E_SHUTDOWN.into());
        }
        let w = g.worker.as_ref().filter(|_| g.state == MF_STREAM_STATE_RUNNING).ok_or(MF_E_INVALIDREQUEST)?;
        w.requests.send(token.as_ref().map(|t| Shared(t.clone()))).map_err(|_| MF_E_INVALIDREQUEST.into())
    }
}

impl IMFMediaStream2_Impl for Stream_Impl {
    fn SetStreamState(&self, value: MF_STREAM_STATE) -> Result<()> {
        let now = lock(&self.0.inner).state;
        match value {
            v if v == now => Ok(()),
            MF_STREAM_STATE_STOPPED => self.0.stop(),
            MF_STREAM_STATE_PAUSED if now == MF_STREAM_STATE_RUNNING => {
                lock(&self.0.inner).state = value;
                Ok(())
            }
            MF_STREAM_STATE_RUNNING if now == MF_STREAM_STATE_PAUSED => {
                lock(&self.0.inner).state = value;
                Ok(())
            }
            MF_STREAM_STATE_RUNNING => {
                let t = unsafe { self.0.descriptor.GetMediaTypeHandler()?.GetCurrentMediaType()? };
                self.0.start(&t)
            }
            _ => Err(MF_E_INVALID_STATE_TRANSITION.into()),
        }
    }
    fn GetStreamState(&self) -> Result<MF_STREAM_STATE> {
        Ok(lock(&self.0.inner).state)
    }
}
