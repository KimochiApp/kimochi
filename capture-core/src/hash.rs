//! A perceptual hash of captured pixels, computed where the pixels already are.
//!
//! The browser side used to produce this by fetching the frame's PNG over the
//! `capture:` protocol, decoding it, drawing it into a 9x8 canvas and reading the
//! pixels back — a PNG encode, an HTTP round trip, a decode and a canvas readback
//! to produce sixteen hex characters. Something in that sequence threw
//! `Load failed` in a saved diagnostic sample, and the loop carried on to the
//! expensive request anyway. Which step failed was never established.
//!
//! Here the same number is computed straight off the RGBA buffer the capture
//! already owns, so the whole sequence is gone rather than repaired.
//!
//! This is a cheap signal, not a semantic one: it says whether the picture moved,
//! never whether the words did. The scheduler reports it and, only when the user
//! explicitly chooses the image observer, settles on it.

/// dHash needs one extra column to produce 8 horizontal comparisons per row.
pub const HASH_WIDTH: u32 = 9;
pub const HASH_HEIGHT: u32 = 8;

/// Exact-content digest for observation identity, NOT the approximate dHash.
/// The native observation cache also compares bytes, so cache reuse never
/// depends on a hash collision. This digest is only a session-local UI hint.
pub fn content_fingerprint(frame: &crate::Frame) -> String {
    format!("{:016x}", content_key(frame))
}

/// The digest behind `content_fingerprint`, as the number it is: the key the text observers
/// cache their reads under, so a read is handed only to the frame it was made from. One
/// function, so the two can never drift apart; and here rather than in the app so that it
/// is compiled optimised in development builds too (hashing a 1910x997 frame took 31 ms
/// unoptimised, 2 ms here).
pub fn content_key(frame: &crate::Frame) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    frame.info.source_id.hash(&mut hash);
    frame.info.width.hash(&mut hash);
    frame.info.height.hash(&mut hash);
    frame.info.crop_pixels.hash(&mut hash);
    // Keep structured metadata hashing, but stream the large pixel buffer only once.
    xxhash_rust::xxh3::xxh3_64(&frame.pixels).hash(&mut hash);
    hash.finish()
}

/// 64-bit difference hash of an RGBA buffer, as 16 lowercase hex characters.
///
/// The image is box-averaged down to 9x8 and each bit records whether a cell is
/// brighter than the one to its right. Averaging rather than sampling matters for
/// text: a nearest-neighbour downscale of a thin glyph flickers between frames
/// that look identical to a reader.
///
/// Deliberately not bit-compatible with the canvas implementation it replaces —
/// a browser's `drawImage` filter is not specified — and it does not need to be.
/// Hashes are only ever compared with other hashes from this function.
pub fn dhash_rgba(pixels: &[u8], width: u32, height: u32) -> Option<String> {
    if width == 0 || height == 0 {
        return None;
    }
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    if pixels.len() < expected {
        return None;
    }

    let x_ranges = cell_ranges::<{ HASH_WIDTH as usize }>(width);
    let y_ranges = cell_ranges::<{ HASH_HEIGHT as usize }>(height);
    let cells = dhash_cells(pixels, width as usize, &x_ranges, &y_ranges, luma_kernel());

    let mut bits: u64 = 0;
    let mut n = 0;
    for cy in 0..HASH_HEIGHT {
        for cx in 0..HASH_WIDTH - 1 {
            let left = cells[(cy * HASH_WIDTH + cx) as usize];
            let right = cells[(cy * HASH_WIDTH + cx + 1) as usize];
            bits = (bits << 1) | u64::from(left > right);
            n += 1;
        }
    }
    debug_assert_eq!(n, 64);
    Some(format!("{bits:016x}"))
}

/// Integer cell edges so every source pixel belongs to at least one cell and no
/// cell is ever empty even for an image smaller than the hash grid.
fn cell_ranges<const N: usize>(extent: u32) -> [(u32, u32); N] {
    let cells = N as u64;
    let mut out = [(0u32, 0u32); N];
    for (i, slot) in out.iter_mut().enumerate() {
        let start = (i as u64 * u64::from(extent) / cells) as u32;
        let end = (((i as u64 + 1) * u64::from(extent)).div_ceil(cells) as u32).max(start + 1).min(extent);
        *slot = (start, end);
    }
    out
}

#[inline]
fn sum_luma_span_scalar(span: &[u8]) -> u64 {
    let mut r = 0u64;
    let mut g = 0u64;
    let mut b = 0u64;
    for p in span.as_chunks::<4>().0 {
        r += u64::from(p[0]);
        g += u64::from(p[1]);
        b += u64::from(p[2]);
    }
    299 * r + 587 * g + 114 * b
}

fn dhash_cells(
    pixels: &[u8],
    width: usize,
    x_ranges: &[(u32, u32); HASH_WIDTH as usize],
    y_ranges: &[(u32, u32); HASH_HEIGHT as usize],
    sum: fn(&[u8]) -> u64,
) -> [f64; (HASH_WIDTH * HASH_HEIGHT) as usize] {
    let mut cells = [0.0f64; (HASH_WIDTH * HASH_HEIGHT) as usize];
    let row_bytes = width * 4;
    for (cy, &(y0, y1)) in y_ranges.iter().enumerate() {
        let mut sums = [0u64; HASH_WIDTH as usize];
        for y in y0..y1 {
            let row = y as usize * row_bytes;
            for (cx, &(x0, x1)) in x_ranges.iter().enumerate() {
                sums[cx] += sum(&pixels[row + x0 as usize * 4..row + x1 as usize * 4]);
            }
        }
        let rows = u64::from(y1 - y0);
        for (cx, &(x0, x1)) in x_ranges.iter().enumerate() {
            let count = u64::from(x1 - x0) * rows;
            cells[cy * HASH_WIDTH as usize + cx] = sums[cx] as f64 / count as f64;
        }
    }
    cells
}

// Choose once for the whole frame. Every kernel applies Rec. 601 weights
// without rounding before averaging, including the trailing partial vector.
fn luma_kernel() -> fn(&[u8]) -> u64 {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: this function pointer is only returned on AVX2 hosts.
        return |s| unsafe { luma_avx2(s) };
    }
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: this branch only compiles on targets with NEON enabled.
        |s| unsafe { luma_neon(s) }
    }
    #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
    {
        sum_luma_span_scalar
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn luma_avx2(span: &[u8]) -> u64 {
    use std::arch::x86_64::*;
    let zero = _mm256_setzero_si256();
    let weights = _mm256_setr_epi16(299, 587, 114, 0, 299, 587, 114, 0, 299, 587, 114, 0, 299, 587, 114, 0);
    let (vectors, tail) = span.as_chunks::<32>();
    let mut total = sum_luma_span_scalar(tail);
    // Each lane sums two bytes per vector. 64 * 2 * 255 fits in
    // signed i16, and the weighted pair fits in i32.
    for group in vectors.chunks(64) {
        let mut sums = zero;
        for v in group {
            // SAFETY: each array spans exactly one unaligned vector.
            let rgba = unsafe { _mm256_loadu_si256(v.as_ptr().cast()) };
            let pairs = _mm256_add_epi16(_mm256_unpacklo_epi8(rgba, zero), _mm256_unpackhi_epi8(rgba, zero));
            sums = _mm256_add_epi16(sums, pairs);
        }
        let mut lanes = [0u32; 8];
        // SAFETY: the eight lanes fill exactly 32 bytes.
        unsafe { _mm256_storeu_si256(lanes.as_mut_ptr().cast(), _mm256_madd_epi16(sums, weights)) };
        total += u64::from(lanes.iter().sum::<u32>());
    }
    total
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
#[target_feature(enable = "neon")]
fn luma_neon(span: &[u8]) -> u64 {
    use std::arch::aarch64::*;
    let (vectors, tail) = span.as_chunks::<64>();
    let mut total = sum_luma_span_scalar(tail);
    // At most 16384 bytes per channel in each u32 reduction.
    for group in vectors.chunks(1024) {
        let mut r = vdupq_n_u32(0);
        let mut g = r;
        let mut b = r;
        for v in group {
            // SAFETY: v contains exactly sixteen interleaved RGBA pixels.
            let p = unsafe { vld4q_u8(v.as_ptr()) };
            r = vpadalq_u16(r, vpaddlq_u8(p.0));
            g = vpadalq_u16(g, vpaddlq_u8(p.1));
            b = vpadalq_u16(b, vpaddlq_u8(p.2));
        }
        total += 299 * u64::from(vaddvq_u32(r)) + 587 * u64::from(vaddvq_u32(g)) + 114 * u64::from(vaddvq_u32(b));
    }
    total
}

/// Differing bits between two hashes of the same length; `None` if they differ.
pub fn hamming(a: &str, b: &str) -> Option<u32> {
    if a.len() != b.len() {
        return None;
    }
    let left = u64::from_str_radix(a, 16).ok()?;
    let right = u64::from_str_radix(b, 16).ok()?;
    Some((left ^ right).count_ones())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, value: u8) -> Vec<u8> {
        vec![value; (width * height * 4) as usize]
    }

    /// A left-to-right ramp: every cell is darker than the one to its right.
    fn ramp(width: u32, height: u32) -> Vec<u8> {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..height {
            for x in 0..width {
                let v = (x * 255 / width.max(1)) as u8;
                pixels.extend_from_slice(&[v, v, v, 255]);
            }
        }
        pixels
    }

    #[test]
    fn the_fingerprint_is_the_content_key_and_follows_the_pixels() {
        let frame = |pixels: Vec<u8>| crate::Frame {
            info: crate::FrameInfo {
                source_id: "s".into(),
                width: 4,
                height: 2,
                stride: 16,
                full_width: 4,
                full_height: 2,
                crop_pixels: [0, 0, 4, 2],
                scale_factor: 1.0,
                source_bounds: None,
                pixel_format: "rgba8",
                color_space: "srgb",
                resolve_ms: 0.0,
                acquisition_ms: 0.0,
                pixels_ms: 0.0,
                total_ms: 0.0,
            },
            pixels,
        };
        let a = frame(solid(4, 2, 10));
        assert_eq!(content_fingerprint(&a), format!("{:016x}", content_key(&a)));
        assert_eq!(content_key(&a), content_key(&frame(solid(4, 2, 10))));
        assert_ne!(content_key(&a), content_key(&frame(solid(4, 2, 11))));
    }

    fn patterned(len: usize) -> Vec<u8> {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            out.push((seed & 0xff) as u8);
        }
        out
    }

    #[test]
    fn luma_matches_scalar_at_vector_and_accumulator_boundaries() {
        let sum = luma_kernel();
        for w in [1, 3, 4, 7, 8, 9, 15, 16, 17, 511, 512, 513, 16383, 16384, 16385] {
            let data = patterned(1 + w * 4);
            let row = &data[1..];
            assert_eq!(sum(row), sum_luma_span_scalar(row));
            assert_eq!(sum(&vec![255; w * 4]), 255000 * w as u64);
        }
        for (w, h) in [(1, 1), (7, 5), (9, 8), (17, 13), (321, 181), (3840, 2160)] {
            let data = patterned(w * h * 4 + 1);
            let xs = cell_ranges(w as u32);
            let ys = cell_ranges(h as u32);
            assert_eq!(
                dhash_cells(&data[1..], w, &xs, &ys, sum),
                dhash_cells(&data[1..], w, &xs, &ys, sum_luma_span_scalar)
            );
        }
    }

    #[test]
    fn sub_level_luma_changes_survive_averaging() {
        // A single blue level in the first cell is less than one grey level.
        let mut pixels = solid(18, 8, 0);
        pixels[2] = 1;
        assert_eq!(dhash_rgba(&pixels, 18, 8).unwrap(), "8000000000000000");
    }

    #[test]
    fn a_flat_image_has_no_set_bits() {
        assert_eq!(dhash_rgba(&solid(64, 64, 128), 64, 64).unwrap(), format!("{:016x}", 0u64));
    }

    #[test]
    fn a_left_to_right_ramp_never_sets_a_bit_and_its_mirror_always_does() {
        let hash = dhash_rgba(&ramp(64, 64), 64, 64).unwrap();
        assert_eq!(hash, format!("{:016x}", 0u64));

        let mut mirrored = ramp(64, 64);
        for row in mirrored.as_chunks_mut::<256>().0 {
            let flipped: Vec<u8> = row.as_chunks::<4>().0.iter().rev().flatten().copied().collect();
            row.copy_from_slice(&flipped);
        }
        assert_eq!(dhash_rgba(&mirrored, 64, 64).unwrap(), format!("{:016x}", u64::MAX));
    }

    #[test]
    fn the_same_pixels_always_produce_the_same_hash() {
        let pixels = ramp(200, 120);
        assert_eq!(dhash_rgba(&pixels, 200, 120).unwrap(), dhash_rgba(&pixels, 200, 120).unwrap());
    }

    #[test]
    fn a_hash_is_always_sixteen_hex_characters() {
        for (w, h) in [(1, 1), (3, 2), (9, 8), (1920, 1080)] {
            let hash = dhash_rgba(&solid(w, h, 200), w, h).unwrap();
            assert_eq!(hash.len(), 16, "{w}x{h}");
            assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn an_image_smaller_than_the_hash_grid_still_hashes() {
        // Every cell must borrow a source pixel rather than divide by zero.
        assert!(dhash_rgba(&ramp(2, 2), 2, 2).is_some());
    }

    #[test]
    fn a_short_or_empty_buffer_is_refused_rather_than_read_past() {
        assert!(dhash_rgba(&solid(8, 8, 0)[..100], 8, 8).is_none());
        assert!(dhash_rgba(&[], 0, 0).is_none());
    }

    #[test]
    fn hamming_counts_differing_bits_and_rejects_mismatched_hashes() {
        assert_eq!(hamming("0000000000000000", "0000000000000000"), Some(0));
        assert_eq!(hamming("0000000000000000", "0000000000000001"), Some(1));
        assert_eq!(hamming("0000000000000000", "ffffffffffffffff"), Some(64));
        assert_eq!(hamming("0000", "0000000000000000"), None);
    }
}
