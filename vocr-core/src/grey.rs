//! Grey images and the recognizer's line preprocessing (`runtime/vocr.c`, `vocr_onnx.preprocess`),
//! integer for integer.

/// An 8-bit grey image, row-major with no padding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grey {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Grey {
    pub fn new(width: usize, height: usize, data: Vec<u8>) -> Self {
        assert_eq!(data.len(), width * height, "grey buffer size");
        Self { width, height, data }
    }

    /// Integer luma `(77 R + 150 G + 29 B) >> 8` of interleaved RGB or RGBA pixels (`channels` 3 or 4),
    /// rows `stride` bytes apart.
    pub fn from_interleaved(pixels: &[u8], width: usize, height: usize, stride: usize, channels: usize) -> Self {
        assert!(channels == 3 || channels == 4, "3 or 4 channels");
        assert!(stride >= width * channels && pixels.len() >= stride * height.saturating_sub(1) + width * channels);
        let mut data = Vec::with_capacity(width * height);
        for row in 0..height {
            let line = &pixels[row * stride..row * stride + width * channels];
            data.extend(line.chunks_exact(channels).map(|p| luma(p[0], p[1], p[2])));
        }
        Self { width, height, data }
    }

    #[inline]
    pub fn at(&self, x: usize, y: usize) -> u8 {
        self.data[y * self.width + x]
    }

    /// The rectangle `x, y, w, h` (inside the image) as its own image.
    pub fn crop(&self, x: usize, y: usize, w: usize, h: usize) -> Grey {
        let mut data = Vec::with_capacity(w * h);
        for row in y..y + h {
            data.extend_from_slice(&self.data[row * self.width + x..row * self.width + x + w]);
        }
        Grey { width: w, height: h, data }
    }

    /// An area-average (box filter) resize to `w x h`, for scaling a capture down to the frame size
    /// VOCR was trained on. Not part of the reference pipeline.
    pub fn resize_area(&self, w: usize, h: usize) -> Grey {
        if w == self.width && h == self.height {
            return self.clone();
        }
        // Exact box averages for common whole-frame reductions. A 3x3 mean
        // is at least 1/18 from a half-integer, well beyond f32 rounding
        // error. Halves and quarters in a 2x2 mean are exactly representable.
        if w > 0 && h > 0 {
            if self.width == 3 * w && self.height == 3 * h {
                return self.reduce::<3>(w, h);
            }
            if self.width == 2 * w && self.height == 2 * h {
                return self.reduce::<2>(w, h);
            }
        }
        let ys = spans(self.height, h);
        // Horizontal pass into f32 rows, then vertical with `x` innermost for cache locality
        // and SIMD auto-vectorization.
        let mut tmp = vec![0f32; w * self.height];
        // Whole groups of two or three have constant weights. Keep the same f32 summation order.
        if self.width == 3 * w {
            for (out, &[a, b, c]) in tmp.iter_mut().zip(self.data.as_chunks::<3>().0) {
                *out = a as f32 * (1. / 3.) + b as f32 * (1. / 3.) + c as f32 * (1. / 3.);
            }
        } else if self.width == 2 * w {
            for (out, &[a, b]) in tmp.iter_mut().zip(self.data.as_chunks::<2>().0) {
                *out = (a as f32 + b as f32) * 0.5;
            }
        } else {
            let xs = spans(self.width, w);
            for y in 0..self.height {
                let row = &self.data[y * self.width..(y + 1) * self.width];
                let out_row = &mut tmp[y * w..(y + 1) * w];
                for (x, &(src_start, w_off, len)) in xs.meta.iter().enumerate() {
                    let src = &row[src_start..src_start + len];
                    let wts = &xs.weights[w_off..w_off + len];
                    out_row[x] = match src {
                        [a, b] => *a as f32 * wts[0] + *b as f32 * wts[1],
                        [a, b, c] => *a as f32 * wts[0] + *b as f32 * wts[1] + *c as f32 * wts[2],
                        _ => src.iter().zip(wts).map(|(&p, &k)| p as f32 * k).sum(),
                    };
                }
            }
        }
        let mut data = vec![0u8; w * h];
        let mut acc = vec![0f32; w];
        for (y, &(src_start, w_off, len)) in ys.meta.iter().enumerate() {
            let wts = &ys.weights[w_off..w_off + len];
            acc.fill(0.);
            for (di, &k) in wts.iter().enumerate() {
                let src = &tmp[(src_start + di) * w..(src_start + 1 + di) * w];
                for (a, &s) in acc.iter_mut().zip(src) {
                    *a += s * k;
                }
            }

            let dst_row = &mut data[y * w..(y + 1) * w];
            for (d, &v) in dst_row.iter_mut().zip(&acc) {
                *d = v.round().clamp(0.0, 255.0) as u8;
            }
        }
        Grey { width: w, height: h, data }
    }

    fn reduce<const N: usize>(&self, w: usize, h: usize) -> Grey {
        let mut data = vec![0; w * h];
        let area = (N * N) as u16;
        for (src, dst) in self.data.chunks_exact(self.width * N).zip(data.chunks_exact_mut(w)) {
            let rows: [&[[u8; N]]; N] =
                std::array::from_fn(|r| src[r * self.width..(r + 1) * self.width].as_chunks::<N>().0);
            for (x, pixel) in dst.iter_mut().enumerate() {
                let mut sum = 0u16;
                for row in rows {
                    for v in row[x] {
                        sum += u16::from(v);
                    }
                }
                *pixel = ((sum + area / 2) / area) as u8;
            }
        }
        Grey { width: w, height: h, data }
    }
}

#[inline]
pub fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((77 * r as u32 + 150 * g as u32 + 29 * b as u32) >> 8) as u8
}

/// Flattened span table: per output index `(src_start, weight_offset, len)` with all weights
/// stored contiguously in a single `Vec<f32>` (two allocations total instead of `n_out`).
struct Spans {
    meta: Vec<(usize, usize, usize)>,
    weights: Vec<f32>,
}

/// Per output index, the contiguous source range and weights (summing to 1) an area resize from
/// `n_in` to `n_out` averages; an enlargement samples linearly.
fn spans(n_in: usize, n_out: usize) -> Spans {
    let scale = n_in as f64 / n_out as f64;
    let mut meta = Vec::with_capacity(n_out);
    let est_per = if scale <= 1.0 { 2 } else { scale.ceil() as usize + 1 };
    let mut weights = Vec::with_capacity(n_out * est_per);
    for o in 0..n_out {
        let w_off = weights.len();
        if scale <= 1.0 {
            let c = ((o as f64 + 0.5) * scale - 0.5).max(0.0);
            let i = (c.floor() as usize).min(n_in - 1);
            let j = (i + 1).min(n_in - 1);
            let t = (c - i as f64) as f32;
            if j == i {
                weights.push(1.0);
                meta.push((i, w_off, 1));
            } else {
                weights.push(1.0 - t);
                weights.push(t);
                meta.push((i, w_off, 2));
            }
            continue;
        }
        let (a, b) = (o as f64 * scale, (o as f64 + 1.0) * scale);
        let mut i = a.floor() as usize;
        let mut src_start = i;
        let mut len = 0usize;
        while (i as f64) < b && i < n_in {
            let cover = (b.min(i as f64 + 1.0) - a.max(i as f64)) / scale;
            if cover > 0.0 {
                if len == 0 {
                    src_start = i;
                }
                weights.push(cover as f32);
                len += 1;
            }
            i += 1;
        }
        meta.push((src_start, w_off, len));
    }
    Spans { meta, weights }
}

/// `vocr_resized_width()`: round(w * height / h), half to even, clamped to [min_width, max_width].
pub fn resized_width(w: usize, h: usize, height: usize, max_width: usize, min_width: usize) -> usize {
    let (w, h, height) = (w as i64, h as i64, height as i64);
    let num = w * height;
    let mut q = (2 * num + h) / (2 * h);
    if (2 * num + h) % (2 * h) == 0 && q & 1 == 1 {
        q -= 1;
    }
    (q as usize).clamp(min_width, max_width)
}

/// `runtime/vocr.c` row_table / col_coef for an `n_in -> n_out` resize: per output index the first source
/// index and the fraction, from the same double / float arithmetic as OpenCV's INTER_LINEAR.
fn coef(n_out: usize, n_in: usize) -> (Vec<i64>, Vec<f32>) {
    let scale = 1.0 / (n_out as f64 / n_in as f64);
    let mut s = Vec::with_capacity(n_out);
    let mut f = Vec::with_capacity(n_out);
    for i in 0..n_out {
        let t = (i as f64 + 0.5) * scale;
        let fi = (t - 0.5) as f32;
        let mut si = fi as i64;
        if si as f32 > fi {
            si -= 1;
        }
        s.push(si);
        f.push(fi - si as f32);
    }
    (s, f)
}

#[inline]
fn round_even(v: f32) -> i64 {
    v.round_ties_even() as i64
}

/// The network's input for a line crop (`height x padded` uint8) and the resized width before padding:
/// `255 - grey` for dark text, the fixed-point INTER_LINEAR resize to `height`, then the right pad to a
/// multiple of `stride` repeating the last column.
pub fn preprocess(g: &Grey, invert: bool, height: usize, stride: usize, max_width: usize) -> (Vec<u8>, usize) {
    let (h, w) = (g.height, g.width);
    assert!(h > 0 && w > 0 && h <= 65535 && w <= 65535, "an empty or oversized crop");
    let px = |x: i64, y: i64| -> i64 {
        let v = g.data[y as usize * w + x as usize] as i64;
        if invert {
            255 - v
        } else {
            v
        }
    };
    let nw = resized_width(w, h, height, max_width, 8);
    let padded = nw.div_ceil(stride) * stride;
    let (sy, fy) = coef(height, h);
    let (sx, fx) = coef(nw, w);
    let (w_, h_) = (w as i64, h as i64);
    let mut cols = Vec::with_capacity(nw);
    for i in 0..nw {
        let (mut s, mut f) = (sx[i], fx[i]);
        if s < 0 {
            f = 0.0;
            s = 0;
        }
        if s >= w_ - 1 {
            f = 0.0;
            s = w_ - 1;
        }
        let a0 = round_even((1.0f32 - f) * 2048.0f32);
        let a1 = round_even(f * 2048.0f32);
        let s1 = if s + 1 < w_ { s + 1 } else { s };
        cols.push((s, s1, a0, a1));
    }
    let mut out = vec![0u8; height * padded];
    for r in 0..height {
        let r0 = sy[r].clamp(0, h_ - 1);
        let r1 = (sy[r] + 1).clamp(0, h_ - 1);
        let b0 = round_even((1.0f32 - fy[r]) * 2048.0f32);
        let b1 = round_even(fy[r] * 2048.0f32);
        for c in 0..padded {
            let (s, s1, a0, a1) = cols[c.min(nw - 1)];
            let h0 = px(s, r0) * a0 + px(s1, r0) * a1;
            let h1 = px(s, r1) * a0 + px(s1, r1) * a1;
            let v = (((b0 * (h0 >> 4)) >> 16) + ((b1 * (h1 >> 4)) >> 16) + 2) >> 2;
            out[r * padded + c] = v as u8;
        }
    }
    (out, nw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resized_width_rounds_half_to_even_and_clamps() {
        assert_eq!(resized_width(100, 32, 32, 1024, 8), 100);
        assert_eq!(resized_width(5, 64, 32, 1024, 8), 8); // 2.5 -> clamped
        assert_eq!(resized_width(3, 2, 32, 1024, 8), 48);
        assert_eq!(resized_width(1, 64, 32, 1024, 8), 8);
        assert_eq!(resized_width(5000, 32, 32, 1024, 8), 1024);
        // 13 * 32 / 16 = 26 exactly; 25 * 32 / 64 = 12.5 -> 12 (even)
        assert_eq!(resized_width(25, 64, 32, 1024, 8), 12);
        assert_eq!(resized_width(27, 64, 32, 1024, 8), 14); // 13.5 -> 14
    }

    #[test]
    fn preprocess_pads_by_repeating_the_last_column() {
        let g = Grey::new(10, 32, (0..320).map(|i| (i % 10 * 20) as u8).collect());
        let (x, nw) = preprocess(&g, false, 32, 8, 1024);
        assert_eq!(nw, 10);
        assert_eq!(x.len(), 32 * 16);
        for r in 0..32 {
            for c in 10..16 {
                assert_eq!(x[r * 16 + c], x[r * 16 + 9]);
            }
            // Same height: the resize is the identity.
            for c in 0..10 {
                assert_eq!(x[r * 16 + c], (c * 20) as u8);
            }
        }
        let (inv, _) = preprocess(&g, true, 32, 8, 1024);
        assert_eq!(inv[0], 255);
    }

    #[test]
    fn integer_reductions_round_at_the_original_boundaries() {
        for n in [2usize, 3] {
            let area = n * n;
            for sum in 0..=255 * area {
                let pixels = (0..area).map(|i| sum.saturating_sub(i * 255).min(255) as u8).collect();
                let g = Grey::new(n, n, pixels);
                let k = 1.0 / n as f32;
                let reference: f32 =
                    g.data.chunks_exact(n).map(|row| row.iter().map(|&v| v as f32 * k).sum::<f32>() * k).sum();
                assert_eq!(g.resize_area(1, 1).data, [reference.round() as u8]);
            }
        }
    }

    #[test]
    fn area_resize_averages() {
        let thirds = Grey::new(6, 1, vec![0, 0, 255, 100, 101, 101]);
        assert_eq!(thirds.resize_area(2, 1).data, [85, 101]);
        let odd = Grey::new(3, 1, vec![0, 60, 240]);
        assert_eq!(odd.resize_area(2, 1).data, [20, 180]);
        let g = Grey::new(4, 2, vec![0, 100, 200, 0, 0, 100, 200, 0]);
        let r = g.resize_area(2, 1);
        assert_eq!(r.data, vec![50, 100]);
    }
}
