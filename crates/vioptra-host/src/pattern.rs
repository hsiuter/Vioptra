//! Test picture: colour bars, a moving line, and a barcode holding the time it was drawn, so a
//! reader on the other side of the camera can measure latency and spot repeated frames.
use vioptra_ipc::nv12_len;

const BITS: usize = 24;
const GUARD: [bool; 4] = [true, false, true, false];
const CELLS: usize = BITS + GUARD.len();

/// A dark picture with a pause sign, so that others see that the camera is off on purpose.
pub fn draw_pause(buf: &mut [u8], w: usize, h: usize) {
    let (luma, chroma) = buf.split_at_mut(w * h);
    luma.fill(28);
    chroma.fill(128);
    let (tall, wide) = (h / 5, h / 18);
    for y in (h - tall) / 2..(h + tall) / 2 {
        for x in [w / 2 - wide * 3 / 2, w / 2 + wide / 2] {
            luma[y * w + x..][..wide].fill(150);
        }
    }
}

pub fn draw(buf: &mut [u8], w: usize, h: usize, stamp: u64) {
    assert_eq!(buf.len(), nv12_len(w as u32, h as u32));
    // Y, U, V of white, yellow, cyan, green, magenta, red, blue, black (BT.601, limited range)
    const BARS: [[u8; 3]; 8] = [
        [180, 128, 128], [162, 44, 142], [131, 156, 44], [112, 72, 58],
        [84, 184, 198], [65, 100, 212], [35, 212, 114], [16, 128, 128],
    ];
    let (luma, chroma) = buf.split_at_mut(w * h);
    let mut row = vec![0; w];
    for (x, p) in row.iter_mut().enumerate() {
        *p = BARS[x * 8 / w][0];
    }
    let line = (stamp as usize / 4) % w;
    row[line..(line + w / 160).min(w)].fill(235);
    let code: Vec<u8> = (0..w)
        .map(|x| {
            let c = x * CELLS / w;
            let on = if c < GUARD.len() { GUARD[c] } else { stamp >> (c - GUARD.len()) & 1 == 1 };
            if on { 235 } else { 16 }
        })
        .collect();
    for (y, r) in luma.chunks_exact_mut(w).enumerate() {
        r.copy_from_slice(if y < h / 16 { &code } else { &row });
    }
    let mut uv = vec![128; w];
    for x in 0..w / 2 {
        let b = BARS[x * 2 * 8 / w];
        uv[x * 2..x * 2 + 2].copy_from_slice(&b[1..]);
    }
    for (y, r) in chroma.chunks_exact_mut(w).enumerate() {
        if y < h / 32 { r.fill(128) } else { r.copy_from_slice(&uv) }
    }
}

/// Reads the barcode back; `None` when the picture is not the test pattern.
pub fn read(luma: &[u8], stride: usize, w: usize, h: usize) -> Option<u64> {
    let row = luma.get(h / 32 * stride..)?;
    let bit = |c: usize| row.get((c * 2 + 1) * w / (CELLS * 2)).map(|v| *v > 125);
    for (c, g) in GUARD.iter().enumerate() {
        if bit(c)? != *g {
            return None;
        }
    }
    (0..BITS).try_fold(0, |v, b| Some(v | (bit(b + GUARD.len())? as u64) << b))
}

/// Milliseconds from `stamp` (as read from a picture) to `now`.
pub fn age(now: u64, stamp: u64) -> u64 {
    now.wrapping_sub(stamp) & ((1 << BITS) - 1)
}

#[test]
fn barcode_round_trips() {
    for (w, h) in [(1920, 1080), (3840, 2160), (640, 360)] {
        let mut b = vec![0; nv12_len(w as u32, h as u32)];
        for s in [0, 1, 0xABCDEF, 0xFFFFFF] {
            draw(&mut b, w, h, s);
            assert_eq!(read(&b, w, w, h), Some(s));
        }
    }
    assert_eq!(read(&[28; 640 * 360], 640, 640, 360), None);
    assert_eq!(age(5, 0xFFFFFF), 6);
}

#[test]
fn the_pause_sign_is_centred() {
    let (w, h) = (1920, 1080);
    let mut b = vec![0; nv12_len(w as u32, h as u32)];
    draw_pause(&mut b, w, h);
    let middle = &b[h / 2 * w..][..w];
    let lit = |x: usize| middle[x] == 150;
    assert!((0..w).all(|x| lit(x) == lit(w - 1 - x)), "both halves are alike");
    assert_eq!((0..w).filter(|x| lit(*x)).count(), 120);
    assert!(!lit(w / 2) && b[w * h..].iter().all(|c| *c == 128));
}
