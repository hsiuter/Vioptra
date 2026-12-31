//! The media source: one always-available camera, whether or not a phone is connected.
use crate::lock;
use crate::stream::{Core, Stream, STREAM_ID};
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use windows::core::{implement, w, IUnknown, Interface, Ref, Result, GUID, HRESULT};
use windows::Win32::Foundation::{ERROR_SET_NOT_FOUND, E_INVALIDARG, E_POINTER};
use windows::Win32::Media::KernelStreaming::{IKsControl, IKsControl_Impl, KSCAMERAPROFILE_Legacy, KSIDENTIFIER};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

pub fn new_attributes() -> Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, 8)? };
    a.ok_or(E_POINTER.into())
}

#[implement(IMFMediaSourceEx, IMFGetService, IKsControl, IMFSampleAllocatorControl)]
struct Source {
    queue: IMFMediaEventQueue,
    attrs: IMFAttributes,
    descriptor: IMFPresentationDescriptor,
    core: Arc<Core>,
    stream: IMFMediaStream2,
    /// Serializes start/stop/shutdown; true once shut down.
    down: Mutex<bool>,
}

pub fn create(activation: &IMFAttributes) -> Result<IMFMediaSourceEx> {
    unsafe {
        let attrs = new_attributes()?;
        activation.CopyAllItems(&attrs)?;
        let profile = MFCreateSensorProfile(&KSCAMERAPROFILE_Legacy, 0, None)?;
        profile.AddProfileFilter(STREAM_ID, w!("((RES==;FRT<=60,1;SUT==))"))?;
        let profiles = MFCreateSensorProfileCollection()?;
        profiles.AddProfile(&profile)?;
        attrs.SetUnknown(&MF_DEVICEMFT_SENSORPROFILE_COLLECTION, &profiles)?;

        let core = Arc::new(Core::new()?);
        let descriptor = MFCreatePresentationDescriptor(Some(&[Some(core.descriptor.clone())]))?;
        descriptor.SelectStream(0)?;
        let stream = Stream(core.clone()).into();
        let source: IMFMediaSourceEx =
            Source { queue: MFCreateEventQueue()?, attrs, descriptor, core: core.clone(), stream, down: Mutex::new(false) }.into();
        core.set_parent(source.cast()?);
        Ok(source)
    }
}

impl Source {
    fn alive(&self) -> Result<std::sync::MutexGuard<'_, bool>> {
        let g = lock(&self.down);
        if *g { Err(MF_E_SHUTDOWN.into()) } else { Ok(g) }
    }
    fn notify(&self, met: MF_EVENT_TYPE) -> Result<()> {
        let now = PROPVARIANT::from(unsafe { MFGetSystemTime() });
        unsafe { self.queue.QueueEventParamVar(met.0 as u32, &GUID::zeroed(), HRESULT(0), &now) }
    }
}

impl IMFMediaEventGenerator_Impl for Source_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        unsafe { self.queue.GetEvent(flags.0) }
    }
    fn BeginGetEvent(&self, cb: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        unsafe { self.queue.BeginGetEvent(cb.as_ref(), state.as_ref()) }
    }
    fn EndGetEvent(&self, r: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        unsafe { self.queue.EndGetEvent(r.as_ref()) }
    }
    fn QueueEvent(&self, met: u32, ext: *const GUID, hr: HRESULT, v: *const PROPVARIANT) -> Result<()> {
        unsafe { self.queue.QueueEventParamVar(met, ext, hr, v) }
    }
}

impl IMFMediaSource_Impl for Source_Impl {
    fn GetCharacteristics(&self) -> Result<u32> {
        let _g = self.alive()?;
        Ok(MFMEDIASOURCE_IS_LIVE.0 as u32)
    }
    fn CreatePresentationDescriptor(&self) -> Result<IMFPresentationDescriptor> {
        let _g = self.alive()?;
        unsafe { self.descriptor.Clone() }
    }
    fn Start(&self, pd: Ref<IMFPresentationDescriptor>, time_format: *const GUID, _pos: *const PROPVARIANT) -> Result<()> {
        let _g = self.alive()?;
        let pd = pd.ok()?;
        unsafe {
            if !time_format.is_null() && *time_format != GUID::zeroed() {
                return Err(MF_E_UNSUPPORTED_TIME_FORMAT.into());
            }
            if pd.GetStreamDescriptorCount()? != 1 {
                return Err(E_INVALIDARG.into());
            }
            let (mut selected, mut sd) = (false.into(), None);
            pd.GetStreamDescriptorByIndex(0, &mut selected, &mut sd)?;
            let sd = sd.ok_or(E_POINTER)?;
            if selected.as_bool() {
                let t = sd.GetMediaTypeHandler()?.GetCurrentMediaType()?;
                let met = if self.core.running() { MEUpdatedStream } else { MENewStream };
                self.queue.QueueEventParamUnk(met.0 as u32, &GUID::zeroed(), HRESULT(0), &self.stream)?;
                self.core.start(&t)?;
            } else {
                self.core.stop()?;
            }
        }
        self.notify(MESourceStarted)
    }
    fn Stop(&self) -> Result<()> {
        let _g = self.alive()?;
        self.core.stop()?;
        self.notify(MESourceStopped)
    }
    fn Pause(&self) -> Result<()> {
        Err(MF_E_INVALID_STATE_TRANSITION.into())
    }
    fn Shutdown(&self) -> Result<()> {
        let mut g = self.alive()?;
        *g = true;
        self.core.shutdown();
        unsafe { self.queue.Shutdown() }
    }
}

impl IMFMediaSourceEx_Impl for Source_Impl {
    fn GetSourceAttributes(&self) -> Result<IMFAttributes> {
        let _g = self.alive()?;
        Ok(self.attrs.clone())
    }
    fn GetStreamAttributes(&self, id: u32) -> Result<IMFAttributes> {
        let _g = self.alive()?;
        if id != STREAM_ID {
            return Err(MF_E_INVALIDSTREAMNUMBER.into());
        }
        Ok(self.core.attrs.clone())
    }
    fn SetD3DManager(&self, _manager: Ref<IUnknown>) -> Result<()> {
        Ok(()) // frames are written by the CPU; the provided allocator handles any GPU upload
    }
}

impl IMFGetService_Impl for Source_Impl {
    fn GetService(&self, _service: *const GUID, _riid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if !out.is_null() {
            unsafe { *out = std::ptr::null_mut() };
        }
        Err(MF_E_UNSUPPORTED_SERVICE.into())
    }
}

impl IMFSampleAllocatorControl_Impl for Source_Impl {
    fn SetDefaultAllocator(&self, id: u32, allocator: Ref<IUnknown>) -> Result<()> {
        let _g = self.alive()?;
        if id != STREAM_ID {
            return Err(MF_E_INVALIDSTREAMNUMBER.into());
        }
        self.core.set_allocator(allocator.ok()?.cast()?);
        Ok(())
    }
    fn GetAllocatorUsage(&self, id: u32, input: *mut u32, usage: *mut MFSampleAllocatorUsage) -> Result<()> {
        if input.is_null() || usage.is_null() {
            return Err(E_POINTER.into());
        }
        if id != STREAM_ID {
            return Err(MF_E_INVALIDSTREAMNUMBER.into());
        }
        unsafe {
            *input = id;
            *usage = MFSampleAllocatorUsage_UsesProvidedAllocator;
        }
        Ok(())
    }
}

/// No device properties yet; "set not found" is how a real camera says so.
impl IKsControl_Impl for Source_Impl {
    fn KsProperty(&self, _: *const KSIDENTIFIER, _: u32, _: *mut c_void, _: u32, _: *mut u32) -> Result<()> {
        Err(ERROR_SET_NOT_FOUND.to_hresult().into())
    }
    fn KsMethod(&self, _: *const KSIDENTIFIER, _: u32, _: *mut c_void, _: u32, _: *mut u32) -> Result<()> {
        Err(ERROR_SET_NOT_FOUND.to_hresult().into())
    }
    fn KsEvent(&self, _: *const KSIDENTIFIER, _: u32, _: *mut c_void, _: u32, _: *mut u32) -> Result<()> {
        Err(ERROR_SET_NOT_FOUND.to_hresult().into())
    }
}
