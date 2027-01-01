//! Turns and mirrors pictures. The result keeps the size of the original, as programs expect a wide
//! camera: a picture turned on its side is shrunk to fit, with black at the left and right, or its middle
//! is enlarged to fill everything.

/// How to turn a picture before programs see it.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Turn {
    /// Clockwise, in quarters.
    pub quarters: u8,
    /// Left and right swapped, after turning.
    pub mirror: bool,
    /// Cut off top and bottom of a picture on its side instead of adding black.
    pub fill: bool,
}

impl Turn {
    pub fn none(self) -> bool {
        self.quarters.is_multiple_of(4) && !self.mirror
    }
}

/// Where a new pixel starts, and how much (of 256) it takes from there and the next two.
type Tap = (usize, [u16; 3]);

/// Reused between pictures.
#[derive(Default)]
pub struct Turner {
    rows: Vec<u8>,
    small: Vec<u8>,
}

impl Turner {
    /// Writes the tightly packed NV12 picture `src` to `dst`, both `w` x `h`.
    pub fn turn(&mut self, src: &[u8], dst: &mut [u8], w: usize, h: usize, t: Turn) {
        let (luma, chroma) = src.split_at(w * h);
        let (out_luma, out_chroma) = dst.split_at_mut(w * h);
        let (chroma, out_chroma) = (&chroma[..w * h / 2], &mut out_chroma[..w * h / 2]);
        let (luma, _) = luma.as_chunks::<1>();
        let (out_luma, _) = out_luma.as_chunks_mut::<1>();
        let (chroma, _) = chroma.as_chunks::<2>();
        let (out_chroma, _) = out_chroma.as_chunks_mut::<2>();
        if t.quarters.is_multiple_of(2) {
            let down = t.quarters % 4 == 2;
            flat(luma, out_luma, w, down, down != t.mirror);
            flat(chroma, out_chroma, w / 2, down, down != t.mirror);
        } else {
            // Even, so that chroma lines up with luma.
            let wide = (h * h / w + 1) & !1;
            let left = ((w - wide) / 2) & !1;
            if t.fill {
                self.middle(luma, out_luma, (w, h), (left, wide), t);
                self.middle(chroma, out_chroma, (w / 2, h / 2), (left / 2, wide / 2), t);
            } else {
                self.side(luma, out_luma, (w, h), (left, wide), t, [16]);
                self.side(chroma, out_chroma, (w / 2, h / 2), (left / 2, wide / 2), t, [128, 128]);
            }
        }
    }

    /// Quarter turn of the middle of one plane, enlarged to fill it: cuts and turns, then stretches
    /// rows, then columns.
    fn middle<const N: usize>(&mut self, src: &[[u8; N]], dst: &mut [[u8; N]], (w, h): (usize, usize), (left, wide): (usize, usize), t: Turn) {
        self.small.resize(h * wide * N, 0);
        let (small, _) = self.small.as_chunks_mut::<N>();
        let clockwise = t.quarters % 4 == 1;
        for top in (0..wide).step_by(16) {
            for from in 0..h {
                let line = &src[from * w + left..][..wide];
                let x = if clockwise != t.mirror { h - 1 - from } else { from };
                for y in top..(top + 16).min(wide) {
                    small[y * h + x] = line[if clockwise { y } else { wide - 1 - y }];
                }
            }
        }
        self.rows.resize(w * wide * N, 0);
        mix_columns::<N>(&self.small, &mut self.rows, h, &blend(h, w));
        mix_rows(&self.rows, dst.as_flattened_mut(), w * N, &blend(wide, h));
    }

    /// Quarter turn of one plane: shrinks rows, then columns, then swaps them.
    fn side<const N: usize>(&mut self, src: &[[u8; N]], dst: &mut [[u8; N]], (w, h): (usize, usize), (left, wide): (usize, usize), t: Turn, black: [u8; N]) {
        self.rows.resize(w * wide * N, 0);
        mix_rows(src.as_flattened(), &mut self.rows, w * N, &taps(h, wide));
        self.small.resize(h * wide * N, 0);
        mix_columns::<N>(&self.rows, &mut self.small, w, &taps(w, h));
        // `small` is `h` across and `wide` down. In blocks, as walking down columns is slow.
        let (small, _) = self.small.as_chunks::<N>();
        let clockwise = t.quarters % 4 == 1;
        for top in (0..h).step_by(16) {
            for (y, line) in dst[top * w..].chunks_exact_mut(w).take(16).enumerate().map(|(i, l)| (top + i, l)) {
                line[..left].fill(black);
                line[left + wide..].fill(black);
                let sx = if clockwise { y } else { h - 1 - y };
                for (x, o) in line[left..left + wide].iter_mut().enumerate() {
                    let sy = if clockwise != t.mirror { wide - 1 - x } else { x };
                    *o = small[sy * h + sx];
                }
            }
        }
    }
}

/// Makes each new row from three old ones; `len` bytes per row.
fn mix_rows(src: &[u8], dst: &mut [u8], len: usize, taps: &[Tap]) {
    for (out, (at, k)) in dst.chunks_exact_mut(len).zip(taps) {
        let row = |i: usize| &src[(at + i) * len..][..len];
        for (((o, a), b), c) in out.iter_mut().zip(row(0)).zip(row(1)).zip(row(2)) {
            *o = ((*a as u16 * k[0] + *b as u16 * k[1] + *c as u16 * k[2] + 128) >> 8) as u8;
        }
    }
}

/// The same for columns, from rows of `w` pixels.
fn mix_columns<const N: usize>(src: &[u8], dst: &mut [u8], w: usize, taps: &[Tap]) {
    for (out, row) in dst.chunks_exact_mut(taps.len() * N).zip(src.chunks_exact(w * N)) {
        let (row, _) = row.as_chunks::<N>();
        for (o, (at, k)) in out.as_chunks_mut::<N>().0.iter_mut().zip(taps) {
            let p: &[[u8; N]; 3] = row[*at..at + 3].try_into().unwrap();
            *o = std::array::from_fn(|i| ((p[0][i] as u16 * k[0] + p[1][i] as u16 * k[1] + p[2][i] as u16 * k[2] + 128) >> 8) as u8);
        }
    }
}

/// Copies a plane, upside down or with each row reversed if asked.
fn flat<const N: usize>(src: &[[u8; N]], dst: &mut [[u8; N]], w: usize, down: bool, reverse: bool) {
    let rows = src.len() / w;
    for (y, out) in dst.chunks_exact_mut(w).enumerate() {
        let row = &src[if down { rows - 1 - y } else { y } * w..][..w];
        if reverse {
            out.iter_mut().zip(row.iter().rev()).for_each(|(o, i)| *o = *i);
        } else {
            out.copy_from_slice(row);
        }
    }
}

/// For enlarging `from` to `to` pixels: like `taps`, but fading from one old pixel to the next.
fn blend(from: usize, to: usize) -> Vec<Tap> {
    (0..to)
        .map(|i| {
            let x = ((i as f64 + 0.5) * from as f64 / to as f64 - 0.5).clamp(0.0, (from - 1) as f64);
            let at = (x as usize).min(from - 3);
            let part = |n: usize| ((1.0 - (x - n as f64).abs()).max(0.0) * 256.0).round() as u16;
            let (first, last) = (part(at), part(at + 2));
            (at, [first, 256 - first - last, last])
        })
        .collect()
}

/// For shrinking `from` to `to` pixels, at most by half: where each new pixel starts, and how much
/// (of 256) it takes from there and the next two.
fn taps(from: usize, to: usize) -> Vec<Tap> {
    let r = from as f64 / to as f64;
    (0..to)
        .map(|i| {
            let (a, b) = (i as f64 * r, (i + 1) as f64 * r);
            let at = (a as usize).min(from - 3);
            let part = |n: usize| ((b.min((n + 1) as f64) - a.max(n as f64)).max(0.0) / r * 256.0).round() as u16;
            let (first, last) = (part(at), part(at + 2));
            (at, [first, 256 - first - last, last])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Corners of the picture hold 50, 100, 150 and 200 (clockwise from the top left), with matching chroma.
    fn sample(w: usize, h: usize) -> Vec<u8> {
        let corner = |x: usize, y: usize, w: usize, h: usize| [50, 100, 200, 150][(y >= h / 2) as usize * 2 + (x >= w / 2) as usize];
        let luma = (0..h).flat_map(|y| (0..w).map(move |x| corner(x, y, w, h)));
        let chroma = (0..h / 2).flat_map(|y| (0..w / 2).flat_map(move |x| [corner(x, y, w / 2, h / 2), corner(x, y, w / 2, h / 2) + 1]));
        luma.chain(chroma).collect()
    }

    #[test]
    fn corners_end_up_in_the_right_place() {
        for (w, h) in [(1920, 1080), (1280, 720), (3840, 2160), (640, 360)] {
            let (src, mut out, mut t) = (sample(w, h), vec![7; w * h * 3 / 2], Turner::default());
            for (quarters, mirror, want) in [
                (0, false, [50, 100, 150, 200]), (1, false, [200, 50, 100, 150]), (2, false, [150, 200, 50, 100]), (3, false, [100, 150, 200, 50]),
                (0, true, [100, 50, 200, 150]), (1, true, [50, 200, 150, 100]), (2, true, [200, 150, 100, 50]), (3, true, [150, 100, 50, 200]),
            ] {
                t.turn(&src, &mut out, w, h, Turn { quarters, mirror, fill: true });
                let at = |x: usize, y: usize| out[y * w + x];
                assert_eq!([at(0, 0), at(w - 1, 0), at(w - 1, h - 1), at(0, h - 1)], want, "filled {w}x{h} {quarters} {mirror}");
                let c = |x: usize, y: usize| out[w * h + y * w + x * 2 + 1] - 1;
                assert_eq!([c(0, 0), c(w / 2 - 1, 0), c(w / 2 - 1, h / 2 - 1), c(0, h / 2 - 1)], want, "filled chroma {w}x{h} {quarters} {mirror}");
                t.turn(&src, &mut out, w, h, Turn { quarters, mirror, fill: false });
                let (l, r) = (w / 2 - 20, w / 2 + 20);
                let spots = [(l, 10), (r, 10), (r, h - 10), (l, h - 10)];
                assert_eq!(spots.map(|(x, y)| out[y * w + x]), want, "{w}x{h} {quarters} {mirror}");
                let c = |i: usize| spots.map(|(x, y)| out[w * h + y / 2 * w + x / 2 * 2 + i]);
                assert_eq!((c(0), c(1)), (want, want.map(|v| v + 1)), "chroma {w}x{h} {quarters} {mirror}");
                let edge = [out[h / 4 * w], out[h / 4 * w + w - 1], out[w * h], out[w * h + w - 1]];
                assert_eq!(edge == [16, 16, 128, 128], quarters % 2 == 1, "black at the sides {quarters}");
            }
        }
    }

    #[test]
    fn enlarging_keeps_brightness_and_order() {
        for (from, to) in [(1080, 1920), (608, 1080), (304, 540), (102, 180)] {
            let t = blend(from, to);
            assert!(t.iter().all(|(at, k)| at + 3 <= from && k.iter().sum::<u16>() == 256));
            let x: Vec<_> = t.iter().map(|(at, k)| *at * 256 + k[1] as usize + 2 * k[2] as usize).collect();
            assert!(x.is_sorted() && x[0] == 0 && x[to - 1] == (from - 1) * 256);
        }
    }

    #[test]
    fn shrinking_keeps_brightness_and_reaches_both_ends() {
        for (from, to) in [(1920, 1080), (1080, 608), (720, 406), (2160, 1216), (540, 304), (320, 180), (180, 102)] {
            let t = taps(from, to);
            assert!(t.iter().all(|(at, k)| at + 3 <= from && k.iter().sum::<u16>() == 256));
            assert_eq!((t[0].0, t[to - 1].0), (0, from - 3));
        }
    }
}
