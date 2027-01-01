//! H.264 or HEVC to NV12 with Windows' own decoders, on the GPU when possible.
use std::mem::ManuallyDrop;
use windows::core::{Error, Interface, Result};
use windows::Win32::Foundation::{E_FAIL, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};

#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Codec {
    #[default]
    H264,
    /// Needs less data for the same picture, but Windows only has it with an extension from its store.
    Hevc,
}

impl Codec {
    /// Whether this computer can decode it.
    pub fn works(self) -> bool {
        Decoder::new(self, true).is_ok()
    }

    unsafe fn decoder(self) -> Result<IMFTransform> {
        if self == Codec::H264 {
            return CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER);
        }
        let from = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_HEVC };
        let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
        MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, Some(&from), None, &mut list, &mut n)?;
        // Taking each one out releases it.
        let all: Vec<_> = (0..n as usize).filter_map(|i| (*list.add(i)).take()).collect();
        CoTaskMemFree(Some(list.cast_const().cast()));
        all.first().ok_or(Error::from(MF_E_TOPO_CODEC_NOT_FOUND))?.ActivateObject()
    }
}

pub struct Decoder {
    mft: IMFTransform,
    _gpu: Option<IMFDXGIDeviceManager>,
    own_samples: Option<u32>,
    size: (u32, u32),
    clock: i64,
}

fn gpu_manager() -> Result<IMFDXGIDeviceManager> {
    unsafe {
        let mut dev = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None)?;
        let dev = dev.ok_or(E_FAIL)?;
        let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
        let (mut token, mut m) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut m)?;
        let m = m.ok_or(E_FAIL)?;
        m.ResetDevice(&dev, token)?;
        Ok(m)
    }
}

impl Decoder {
    pub fn new(codec: Codec, gpu: bool) -> Result<Self> {
        unsafe {
            let mft: IMFTransform = codec.decoder()?;
            // Without this it holds several frames back before releasing the first.
            mft.GetAttributes()?.SetUINT32(&MF_LOW_LATENCY, 1)?;
            let gpu = gpu.then(gpu_manager).and_then(|m| {
                let m = m.ok()?;
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, m.as_raw() as usize).ok()?;
                Some(m)
            });
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, if codec == Codec::Hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 })?;
            if codec == Codec::Hevc {
                t.SetUINT64(&MF_MT_FRAME_SIZE, 1920 << 32 | 1080)?; // it insists on one; the stream corrects it
            }
            mft.SetInputType(0, &t, 0)?;
            let mut d = Self { mft, _gpu: gpu, own_samples: None, size: (0, 0), clock: 0 };
            d.choose_output()?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(d)
        }
    }

    pub fn on_gpu(&self) -> bool {
        self._gpu.is_some()
    }

    fn choose_output(&mut self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.mft.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.mft.SetOutputType(0, &t, 0)?;
                let s = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
                self.size = ((s >> 32) as u32, s as u32);
                // Both pad 1080 lines to 1088; the aperture is the real picture.
                let mut a = MFVideoArea::default();
                let raw = std::slice::from_raw_parts_mut((&raw mut a).cast::<u8>(), size_of::<MFVideoArea>());
                if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, raw, None).is_ok() && a.Area.cx > 0 && a.Area.cy > 0 {
                    self.size = (self.size.0.min(a.Area.cx as u32), self.size.1.min(a.Area.cy as u32));
                }
                let info = self.mft.GetOutputStreamInfo(0)?;
                let theirs = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
                self.own_samples = (info.dwFlags & theirs == 0).then_some(info.cbSize);
                return Ok(());
            }
        }
        Err(E_FAIL.into())
    }

    /// The stream's colour matrix as Media Foundation names it (1 = BT.709, 2 = BT.601).
    pub fn matrix(&self) -> u32 {
        unsafe { self.mft.GetOutputCurrentType(0).and_then(|t| t.GetUINT32(&MF_MT_YUV_MATRIX)) }.unwrap_or(0)
    }

    /// Feeds one access unit and hands each finished picture to `out`.
    pub fn decode(&mut self, data: &[u8], mut out: impl FnMut(&Picture)) -> Result<()> {
        unsafe {
            let b = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut p = std::ptr::null_mut();
            b.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            b.Unlock()?;
            b.SetCurrentLength(data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&b)?;
            self.clock += 1;
            s.SetSampleTime(self.clock * 10_000)?;
            self.mft.ProcessInput(0, &s, 0)?;
            while let Some(s) = self.output()? {
                Picture::with(&s, self.size, &mut out)?;
            }
            Ok(())
        }
    }

    fn output(&mut self) -> Result<Option<IMFSample>> {
        loop {
            unsafe {
                let mine = match self.own_samples {
                    Some(n) => {
                        let s = MFCreateSample()?;
                        s.AddBuffer(&MFCreateMemoryBuffer(n)?)?;
                        Some(s)
                    }
                    None => None,
                };
                let mut o = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(mine), ..Default::default() }];
                let r = self.mft.ProcessOutput(0, &mut o, &mut 0);
                let sample = ManuallyDrop::take(&mut o[0].pSample);
                ManuallyDrop::drop(&mut o[0].pEvents);
                match r {
                    Ok(()) => return Ok(Some(sample.ok_or(E_FAIL)?)),
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.choose_output()?,
                    Err(e) => return Err(e),
                }
            }
        }
    }
}

/// Shrinks a tightly packed NV12 picture to about `width` pixels as RGBA (BT.601, limited range).
/// Takes the packed copy because decoder memory is far too slow to read pixel by pixel.
pub fn small_rgba(nv12: &[u8], w: u32, h: u32, width: u32, out: &mut Vec<u8>) -> (u32, u32) {
    let (step, w, h) = ((w / width).max(1) as usize, w as usize, h as usize);
    let (luma, chroma) = nv12.split_at(w * h);
    out.clear();
    out.reserve((w / step) * (h / step) * 4);
    for y in 0..h / step {
        let (luma, chroma) = (&luma[y * step * w..][..w], &chroma[y * step / 2 * w..][..w]);
        for x in 0..w / step {
            let sx = x * step;
            let c = (luma[sx] as i32 - 16) * 298 + 128;
            let (d, e) = (chroma[sx & !1] as i32 - 128, chroma[sx | 1] as i32 - 128);
            let byte = |v: i32| (v >> 8).clamp(0, 255) as u8;
            out.extend([byte(c + 409 * e), byte(c - 100 * d - 208 * e), byte(c + 516 * d), 255]);
        }
    }
    ((w / step) as u32, (h / step) as u32)
}

/// A decoded NV12 picture, valid only inside the callback.
pub struct Picture<'a> {
    pub w: u32,
    pub h: u32,
    pitch: usize,
    rows: usize,
    data: &'a [u8],
}

impl Picture<'_> {
    unsafe fn with(s: &IMFSample, (w, h): (u32, u32), out: &mut impl FnMut(&Picture)) -> Result<()> {
        let b = s.GetBufferByIndex(0)?;
        if let Ok(b2) = b.cast::<IMF2DBuffer2>() {
            let (mut line, mut pitch, mut start, mut len) = (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
            b2.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut line, &mut pitch, &mut start, &mut len)?;
            let r = Picture::new(w, h, pitch as usize, std::slice::from_raw_parts(start, len as usize)).map(|p| out(&p));
            b2.Unlock2D()?;
            r
        } else {
            let (mut p, mut len) = (std::ptr::null_mut(), 0);
            b.Lock(&mut p, None, Some(&mut len))?;
            let pitch = (w as usize).next_multiple_of(16);
            let r = Picture::new(w, h, pitch, std::slice::from_raw_parts(p, len as usize)).map(|p| out(&p));
            b.Unlock()?;
            r
        }
    }

    fn new(w: u32, h: u32, pitch: usize, data: &[u8]) -> Result<Picture<'_>> {
        // Padding rows sit between luma and chroma, so chroma starts after the allocated height.
        let rows = data.len() * 2 / 3 / pitch.max(1);
        if pitch < w as usize || rows < h as usize {
            return Err(Error::new(E_FAIL, format!("unexpected layout {w}x{h}, pitch {pitch}, {} bytes", data.len())));
        }
        Ok(Picture { w, h, pitch, rows, data })
    }

    /// Writes the picture tightly packed.
    pub fn copy_to(&self, dst: &mut [u8]) {
        let (w, h) = (self.w as usize, self.h as usize);
        let lines = (0..h).chain(self.rows..self.rows + h / 2);
        for (d, y) in dst.chunks_exact_mut(w).zip(lines) {
            d.copy_from_slice(&self.data[y * self.pitch..][..w]);
        }
    }
}

#[test]
fn preview_colours() {
    // 2x2 of BT.601 red, then of white.
    for (yuv, rgb) in [([81u8, 90, 240], [255i32, 0, 0]), ([235, 128, 128], [255, 255, 255])] {
        let data = [yuv[0], yuv[0], yuv[0], yuv[0], yuv[1], yuv[2]];
        let mut out = vec![];
        assert_eq!(small_rgba(&data, 2, 2, 640, &mut out), (2, 2));
        assert_eq!(out.len(), 16);
        assert!(out[..3].iter().zip(rgb).all(|(a, b)| (*a as i32 - b).abs() <= 2), "{out:?}");
    }
}

#[test]
fn padding_is_skipped() {
    // 2x2 picture in a 4-byte pitch with 4 allocated rows.
    let data: Vec<u8> = (0..24).collect();
    let mut out = [0; 6];
    Picture::new(2, 2, 4, &data).unwrap().copy_to(&mut out);
    assert_eq!(out, [0, 1, 4, 5, 16, 17]);
    assert!(Picture::new(2, 6, 4, &data).is_err());
}
