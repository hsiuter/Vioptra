//! NV12 pixel work: fitting the producer's frame into the size the app asked for, and the
//! standby picture shown while no phone is connected.
use std::ptr::{copy_nonoverlapping, write_bytes};

/// A locked NV12 surface: luma, then interleaved chroma right after `pitch * h` bytes.
#[derive(Clone, Copy)]
pub struct Surface {
    ptr: *mut u8,
    pitch: usize,
    w: usize,
    h: usize,
}

impl Surface {
    /// # Safety
    /// `ptr` must be writable for `len` bytes. Returns `None` if the picture does not fit in it.
    pub unsafe fn new(ptr: *mut u8, pitch: i32, len: u32, w: u32, h: u32) -> Option<Self> {
        let (pitch, w, h) = (usize::try_from(pitch).ok()?, w as usize, h as usize);
        (!ptr.is_null() && pitch >= w && pitch * h * 3 / 2 <= len as usize).then_some(Self { ptr, pitch, w, h })
    }
    fn luma(&self, y: usize) -> *mut u8 {
        unsafe { self.ptr.add(y * self.pitch) }
    }
    fn chroma(&self, y: usize) -> *mut u8 {
        self.luma(self.h + y)
    }

    fn fill(&self, y: u8) {
        for r in 0..self.h {
            unsafe { write_bytes(self.luma(r), y, self.w) };
        }
        for r in 0..self.h / 2 {
            unsafe { write_bytes(self.chroma(r), 128, self.w) };
        }
    }

    fn rect(&self, x: usize, y: usize, w: usize, h: usize, v: u8) {
        for r in y..(y + h).min(self.h) {
            if x < self.w {
                unsafe { write_bytes(self.luma(r).add(x), v, w.min(self.w - x)) };
            }
        }
    }

    /// Dark picture with three dots lighting up in turn, so it reads as "waiting", not "broken".
    pub fn standby(&self, millis: u64) {
        self.fill(28);
        let d = (self.h / 24).max(2);
        let lit = (millis / 400 % 4) as usize;
        let left = (self.w / 2).saturating_sub(d * 5 / 2);
        for i in 0..3 {
            self.rect(left + i * d * 2, (self.h - d) / 2, d, d, if i < lit { 200 } else { 70 });
        }
    }

    /// Copies a tightly packed NV12 picture, scaling with black bars when the size differs.
    ///
    /// # Safety
    /// `src` must be readable for a `sw` x `sh` NV12 picture; both sizes even and non-zero.
    pub unsafe fn blit(&self, src: *const u8, sw: u32, sh: u32) {
        let (sw, sh) = (sw as usize, sh as usize);
        let src_uv = src.add(sw * sh);
        if (sw, sh) == (self.w, self.h) {
            for y in 0..sh {
                copy_nonoverlapping(src.add(y * sw), self.luma(y), sw);
            }
            for y in 0..sh / 2 {
                copy_nonoverlapping(src_uv.add(y * sw), self.chroma(y), sw);
            }
            return;
        }
        let dw = (self.h * sw / sh).min(self.w) & !1;
        let dh = (self.w * sh / sw).min(self.h) & !1;
        if (dw, dh) != (self.w, self.h) {
            self.fill(16);
        }
        if dw == 0 || dh == 0 {
            return;
        }
        let (ox, oy) = (((self.w - dw) / 2) & !1, ((self.h - dh) / 2) & !1);
        let xs: Vec<usize> = (0..dw).map(|x| x * sw / dw).collect();
        for y in 0..dh {
            let (s, d) = (src.add(y * sh / dh * sw), self.luma(oy + y).add(ox));
            for (x, sx) in xs.iter().enumerate() {
                *d.add(x) = *s.add(*sx);
            }
        }
        for y in 0..dh / 2 {
            let (s, d) = (src_uv.add(y * sh / dh * sw), self.chroma(oy / 2 + y).add(ox));
            for x in 0..dw / 2 {
                let sx = xs[x * 2] & !1;
                *d.add(x * 2) = *s.add(sx);
                *d.add(x * 2 + 1) = *s.add(sx + 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(w: usize, h: usize, pitch: usize, f: impl Fn(Surface)) -> Vec<u8> {
        let mut b = vec![0xEE; pitch * h * 3 / 2];
        f(unsafe { Surface::new(b.as_mut_ptr(), pitch as i32, b.len() as u32, w as u32, h as u32) }.unwrap());
        b
    }

    #[test]
    fn rejects_buffers_that_are_too_small() {
        let mut b = [0u8; 23];
        assert!(unsafe { Surface::new(b.as_mut_ptr(), 4, 23, 4, 4) }.is_none());
        assert!(unsafe { Surface::new(b.as_mut_ptr(), -4, 23, 4, 2) }.is_none());
    }

    #[test]
    fn same_size_copy_respects_pitch() {
        let src: Vec<u8> = (0..24).collect();
        let b = with(4, 4, 6, |s| unsafe { s.blit(src.as_ptr(), 4, 4) });
        assert_eq!(&b[..6], &[0, 1, 2, 3, 0xEE, 0xEE]);
        assert_eq!(&b[24..28], &[16, 17, 18, 19]);
    }

    #[test]
    fn portrait_is_letterboxed_and_every_size_stays_in_bounds() {
        let src = [200u8; 8 * 16 * 3 / 2];
        let b = with(32, 16, 32, |s| unsafe { s.blit(src.as_ptr(), 8, 16) });
        assert_eq!((b[0], b[16], b[31]), (16, 200, 16));
        for (sw, sh) in [(2u32, 2u32), (2, 200), (200, 2), (64, 36), (38, 22)] {
            let src = vec![1u8; vioptra_ipc::nv12_len(sw, sh)];
            with(64, 36, 64, |s| unsafe { s.blit(src.as_ptr(), sw, sh) });
        }
        with(2, 2, 2, |s| s.standby(1200));
    }
}
