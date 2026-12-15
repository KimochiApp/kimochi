//! Portable pixel helpers shared by every capture backend.
//!
//! Backends hand these whatever their OS produced (BGRA rows with padding,
//! premultiplied alpha) and get back the crate's one frame format: tightly packed
//! RGBA8, straight alpha, top-left rows.

/// Copy a rectangle out of a BGRA buffer with padded rows as RGBA.
pub fn bgra_crop_to_rgba(source: &[u8], stride: usize, crop: [u32; 4]) -> Vec<u8> {
    bgra_crop_to_rgba_checked(source, stride, crop).0
}

/// Full-frame caches keep premultiplied data for thumbnail averaging.
/// Remember opacity so opaque captures can skip the second alpha pass.
pub(crate) fn bgra_crop_to_rgba_checked(source: &[u8], stride: usize, crop: [u32; 4]) -> (Vec<u8>, bool) {
    convert_bgra::<false>(source, stride, crop)
}

/// Convert a premultiplied BGRA crop directly to straight RGBA.
pub fn bgra_crop_to_rgba_straight(source: &[u8], stride: usize, crop: [u32; 4]) -> Vec<u8> {
    convert_bgra::<true>(source, stride, crop).0
}

fn convert_bgra<const STRAIGHT: bool>(source: &[u8], stride: usize, [x, y, w, h]: [u32; 4]) -> (Vec<u8>, bool) {
    if w == 0 || h == 0 {
        return (Vec::new(), true);
    }
    let bytes = w as usize * 4;
    let mut out = Vec::with_capacity(bytes.checked_mul(h as usize).expect("crop too large"));
    let convert = bgra_kernel::<STRAIGHT>();
    let mut opaque = true;
    for row in 0..h as usize {
        let start = (y as usize + row) * stride + x as usize * 4;
        opaque &= convert(&source[start..start + bytes], &mut out);
    }
    (out, opaque)
}

type RowConverter = fn(&[u8], &mut Vec<u8>) -> bool;
pub(crate) fn bgra_kernel<const STRAIGHT: bool>() -> RowConverter {
    #[cfg(target_arch = "x86_64")]
    {
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: selected only on AVX2 hosts.
            return |src, dst| unsafe { bgra_avx2::<STRAIGHT>(src, dst) };
        }
        if std::is_x86_feature_detected!("ssse3") {
            // SAFETY: selected only on SSSE3 hosts.
            return |src, dst| unsafe { bgra_ssse3::<STRAIGHT>(src, dst) };
        }
    }
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: this branch only compiles on targets with NEON enabled.
        |s, out| unsafe { bgra_neon::<STRAIGHT>(s, out) }
    }
    #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
    {
        bgra_scalar::<STRAIGHT>
    }
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
#[target_feature(enable = "neon")]
fn bgra_neon<const STRAIGHT: bool>(src: &[u8], dst: &mut Vec<u8>) -> bool {
    use std::arch::aarch64::*;
    let (groups, tail) = src.as_chunks::<64>();
    let mut opaque = true;
    for p in groups {
        let mut q = [0u8; 64];
        // SAFETY: the input and output arrays each hold sixteen four-byte pixels.
        let v = unsafe { vld4q_u8(p.as_ptr()) };
        unsafe { vst4q_u8(q.as_mut_ptr(), uint8x16x4_t(v.2, v.1, v.0, v.3)) };
        if vminvq_u8(v.3) != 255 {
            opaque = false;
            if STRAIGHT {
                straighten_block(&mut q);
            }
        }
        dst.extend_from_slice(&q);
    }
    let tail_opaque = bgra_scalar::<STRAIGHT>(tail, dst);
    opaque && tail_opaque
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn bgra_avx2<const STRAIGHT: bool>(src: &[u8], dst: &mut Vec<u8>) -> bool {
    use std::arch::x86_64::*;
    let shuffle = _mm256_setr_epi8(
        2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, 2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15,
    );
    let (groups, tail) = src.as_chunks::<32>();

    let mut opaque = true;
    for p in groups {
        let mut q = [0u8; 32];
        // SAFETY: p and q each span exactly one unaligned vector.
        let v = unsafe { _mm256_loadu_si256(p.as_ptr().cast()) };
        unsafe { _mm256_storeu_si256(q.as_mut_ptr().cast(), _mm256_shuffle_epi8(v, shuffle)) };
        let alpha = _mm256_set1_epi32(0xff000000u32 as i32);
        if _mm256_testc_si256(v, alpha) == 0 {
            opaque = false;
            if STRAIGHT {
                straighten_block(&mut q);
            }
        }
        dst.extend_from_slice(&q);
    }
    let tail_opaque = bgra_scalar::<STRAIGHT>(tail, dst);
    opaque && tail_opaque
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
fn bgra_ssse3<const STRAIGHT: bool>(src: &[u8], dst: &mut Vec<u8>) -> bool {
    use std::arch::x86_64::*;
    let shuffle = _mm_setr_epi8(2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15);
    let (groups, tail) = src.as_chunks::<16>();

    let mut opaque = true;
    for p in groups {
        let mut q = [0u8; 16];
        // SAFETY: p and q each span exactly one unaligned vector.
        let v = unsafe { _mm_loadu_si128(p.as_ptr().cast()) };
        unsafe { _mm_storeu_si128(q.as_mut_ptr().cast(), _mm_shuffle_epi8(v, shuffle)) };
        if _mm_movemask_epi8(_mm_cmpeq_epi8(v, _mm_set1_epi8(-1))) & 0x8888 != 0x8888 {
            opaque = false;
            if STRAIGHT {
                straighten_block(&mut q);
            }
        }
        dst.extend_from_slice(&q);
    }
    let tail_opaque = bgra_scalar::<STRAIGHT>(tail, dst);
    opaque && tail_opaque
}

#[inline]
fn bgra_scalar<const STRAIGHT: bool>(src: &[u8], dst: &mut Vec<u8>) -> bool {
    let mut opaque = true;
    let start = dst.len();
    for p in src.as_chunks::<4>().0 {
        dst.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        opaque &= p[3] == 255;
    }
    if STRAIGHT && !opaque {
        unpremultiply(&mut dst[start..]);
    }
    opaque
}

/// Straight alpha from premultiplied, in place.
///
/// Fully opaque and fully transparent pixels are already equal in both
/// representations, which is every pixel of an ordinary screen capture, so the
/// division is only paid where there is real translucency.
pub fn unpremultiply(pixels: &mut [u8]) {
    for block in pixels.chunks_mut(64) {
        straighten_block(block);
    }
}

#[inline]
fn straighten_block(block: &mut [u8]) {
    // Most screen pixels are opaque. Test sixteen alphas together before
    // taking the per-pixel branch for blocks containing translucency.
    if let Ok(bytes) = <&[u8; 64]>::try_from(&*block) {
        if bytes.as_chunks::<4>().0.iter().fold(255, |alpha, p| alpha & p[3]) == 255 {
            return;
        }
    }
    for p in block.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for v in &mut p[..3] {
                *v = ((u32::from(*v) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// Packed RGB from `height` rows of RGBA, `stride` bytes apart, dropping alpha: the shape the
/// local OCR engines read. Here rather than in the app so it is compiled optimised in
/// development builds too (`[profile.dev.package.kimochi-capture]`), where it runs on every
/// Auto OCR look.
pub fn rgba_rows_to_rgb(source: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let bytes = width.checked_mul(3).expect("row too large");
    let total = bytes.checked_mul(height).expect("image too large");
    let mut rgb = Vec::with_capacity(total);
    let pack = rgb_kernel();
    for row in source.chunks(stride).take(height) {
        pack(&row[..width * 4], &mut rgb);
    }
    rgb.resize(total, 0);
    rgb
}

fn rgb_kernel() -> fn(&[u8], &mut Vec<u8>) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("ssse3") {
        // SAFETY: selected only on SSSE3 hosts.
        return |src, dst| unsafe { rgb_ssse3(src, dst) };
    }
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    {
        // SAFETY: this branch only compiles on targets with NEON enabled.
        |s, out| unsafe { rgb_neon(s, out) }
    }
    #[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
    {
        rgb_scalar
    }
}

#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
#[target_feature(enable = "neon")]
fn rgb_neon(src: &[u8], dst: &mut Vec<u8>) {
    use std::arch::aarch64::*;
    let (groups, tail) = src.as_chunks::<64>();
    for p in groups {
        let mut q = [0u8; 48];
        // SAFETY: sixteen RGBA pixels in, sixteen RGB pixels out.
        unsafe {
            let v = vld4q_u8(p.as_ptr());
            vst3q_u8(q.as_mut_ptr(), uint8x16x3_t(v.0, v.1, v.2));
        }
        dst.extend_from_slice(&q);
    }
    rgb_scalar(tail, dst)
}

#[inline]
fn rgb_scalar(src: &[u8], dst: &mut Vec<u8>) {
    for p in src.as_chunks::<4>().0 {
        dst.extend_from_slice(&p[..3]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
fn rgb_ssse3(src: &[u8], dst: &mut Vec<u8>) {
    use std::arch::x86_64::*;
    let mask = _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
    let (groups, tail) = src.as_chunks::<64>();

    // Four RGBA vectors pack into three complete stores, including at the row boundary.
    for p in groups {
        let mut q = [0u8; 48];
        // SAFETY: p and q hold exactly four and three unaligned vectors respectively.
        unsafe {
            let input = p.as_ptr().cast::<__m128i>();
            let output = q.as_mut_ptr().cast::<__m128i>();
            let a = _mm_shuffle_epi8(_mm_loadu_si128(input), mask);
            let b = _mm_shuffle_epi8(_mm_loadu_si128(input.add(1)), mask);
            let c = _mm_shuffle_epi8(_mm_loadu_si128(input.add(2)), mask);
            let d = _mm_shuffle_epi8(_mm_loadu_si128(input.add(3)), mask);
            _mm_storeu_si128(output, _mm_or_si128(a, _mm_slli_si128::<12>(b)));
            _mm_storeu_si128(output.add(1), _mm_or_si128(_mm_srli_si128::<4>(b), _mm_slli_si128::<8>(c)));
            _mm_storeu_si128(output.add(2), _mm_or_si128(_mm_srli_si128::<8>(c), _mm_slli_si128::<4>(d)));
        }
        dst.extend_from_slice(&q);
    }
    rgb_scalar(tail, dst);
}

/// Copy a rectangle out of a tightly packed RGBA buffer.
///
/// The caller has already established, via `crop_rect`, that the rectangle lies
/// inside the image, and that `source` holds `width * height * 4` bytes.
pub fn crop_pixels(source: &[u8], width: u32, crop: [u32; 4]) -> Vec<u8> {
    let [x, y, w, h] = crop;
    let row_bytes = w as usize * 4;
    let mut out = Vec::with_capacity(row_bytes * h as usize);
    for row in y..y + h {
        let from = (row as usize * width as usize + x as usize) * 4;
        out.extend_from_slice(&source[from..from + row_bytes]);
    }
    out
}

/// The size of an image scaled so its longest edge is at most `edge`, keeping its
/// aspect ratio; an image already that small is left as it is.
pub fn fit_within(width: u32, height: u32, edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= edge {
        return (width, height);
    }
    (
        (u64::from(width) * u64::from(edge) / u64::from(longest)).max(1) as u32,
        (u64::from(height) * u64::from(edge) / u64::from(longest)).max(1) as u32,
    )
}

/// Shrink a tightly packed RGBA image to `to_width` x `to_height` by averaging each
/// destination pixel's box of source pixels (every source pixel lands in exactly one
/// box). For backends that cannot scale on the GPU while capturing.
///
/// Averaging is done on whatever alpha the caller holds; for premultiplied pixels,
/// shrink first and unpremultiply after, which is the correct order. Never enlarges:
/// a target dimension larger than the source is clamped to it.
pub fn box_downscale(source: &[u8], width: u32, height: u32, to_width: u32, to_height: u32) -> Vec<u8> {
    let (to_width, to_height) = (to_width.clamp(1, width.max(1)), to_height.clamp(1, height.max(1)));
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let span = |i: u32, from: u32, to: u32| -> (usize, usize) {
        let start = u64::from(i) * u64::from(from) / u64::from(to);
        let end = (u64::from(i + 1) * u64::from(from) / u64::from(to)).max(start + 1);
        (start as usize, end as usize)
    };
    let columns: Vec<_> = (0..to_width).map(|x| span(x, width, to_width)).collect();
    let row_bytes = width as usize * 4;
    let mut out = Vec::with_capacity(to_width as usize * to_height as usize * 4);
    for y in 0..to_height {
        let (top, bottom) = span(y, height, to_height);
        for &(left, right) in &columns {
            let mut sum = [0u64; 4];
            for row in top..bottom {
                let line = &source[row * row_bytes..(row + 1) * row_bytes];
                for p in line[left * 4..right * 4].as_chunks::<4>().0 {
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += u64::from(*v);
                    }
                }
            }
            let count = ((bottom - top) * (right - left)) as u64;
            out.extend(sum.iter().map(|s| ((s + count / 2) / count) as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic stand-in for captured pixels, including real translucency
    /// so the conversion has something to do.
    fn buffer(width: u32, height: u32) -> Vec<u8> {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed & 0xff) as u8
            };
            let a = next();
            // Premultiplied means no channel may exceed alpha.
            let clamp = |v: u8| if a == 0 { 0 } else { v.min(a) };
            let (r, g, b) = (clamp(next()), clamp(next()), clamp(next()));
            out.extend_from_slice(&[r, g, b, a]);
        }
        out
    }

    fn bgra_crop_to_rgba_ref(source: &[u8], stride: usize, [x, y, w, h]: [u32; 4]) -> Vec<u8> {
        let row_bytes = w as usize * 4;
        if row_bytes == 0 || h == 0 {
            return Vec::new();
        }
        let mut out = vec![0u8; row_bytes * h as usize];
        for (row, target) in (y..y + h).zip(out.chunks_exact_mut(row_bytes)) {
            let from = row as usize * stride + x as usize * 4;
            for (p, q) in source[from..from + row_bytes].as_chunks::<4>().0.iter().zip(target.as_chunks_mut::<4>().0) {
                *q = [p[2], p[1], p[0], p[3]];
            }
        }
        out
    }

    fn bgra_crop_to_rgba_straight_ref(source: &[u8], stride: usize, rect: [u32; 4]) -> Vec<u8> {
        let mut out = bgra_crop_to_rgba_ref(source, stride, rect);
        for p in out.as_chunks_mut::<4>().0 {
            let a = u32::from(p[3]);
            for v in &mut p[..3] {
                if let Some(value) = (u32::from(*v) * 255 + a / 2).checked_div(a) {
                    *v = value.min(255) as u8;
                }
            }
        }
        out
    }

    fn rgba_rows_to_rgb_ref(source: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
        if width == 0 || height == 0 {
            return Vec::new();
        }
        let mut rgb = vec![0u8; width * height * 3];
        for (row, target) in source.chunks(stride).take(height).zip(rgb.chunks_exact_mut(width * 3)) {
            for (p, q) in row[..width * 4].as_chunks::<4>().0.iter().zip(target.as_chunks_mut::<3>().0) {
                q.copy_from_slice(&p[..3]);
            }
        }
        rgb
    }

    #[test]
    fn fused_crops_match_separate_conversion_across_block_boundaries() {
        let mut source = buffer(53, 7);
        source[0..128].fill(255);
        for rect in [[0, 0, 53, 7], [3, 1, 32, 5], [1, 2, 17, 4], [52, 6, 1, 1]] {
            let mut expected = bgra_crop_to_rgba(&source, 53 * 4, rect);
            unpremultiply(&mut expected);
            assert_eq!(bgra_crop_to_rgba_straight(&source, 53 * 4, rect), expected);
        }
    }

    #[test]
    fn simd_bgra_conversions_match_scalar_across_widths_crops_and_all_alphas() {
        // Construct a buffer covering all 256 alpha values, pure opaque spans, pure transparent
        // spans, saturated premultiplied pixels, and unaligned widths past AVX2/SSSE3/NEON edges.
        let max_w = 131u32;
        let h = 5u32;
        let stride = max_w as usize * 4 + 28; // intentionally padded, non-32-byte-aligned stride
        let mut source = vec![0xAAu8; stride * h as usize];
        for row in 0..h as usize {
            for col in 0..max_w as usize {
                let off = row * stride + col * 4;
                let a = match row {
                    0 => 255,                         // all opaque
                    1 => 0,                           // all transparent
                    2 => ((col * 7 + 3) % 256) as u8, // varying alpha across vector boundaries
                    3 => {
                        if col == 37 {
                            128
                        } else {
                            255
                        }
                    } // single translucent pixel inside opaque row
                    _ => (col % 256) as u8,           // sequential 0..130
                };
                let b = ((col * 13 + row * 17) % 256) as u8;
                let g = ((col * 29 + row * 31) % 256) as u8;
                let r = ((col * 43 + row * 47) % 256) as u8;
                source[off..off + 4].copy_from_slice(&[b, g, r, a]);
            }
        }
        for w in [0, 1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 97, 128, 131] {
            for x in [0, 1, 3, 7] {
                if x + w > max_w {
                    continue;
                }
                let rect = [x, 0, w, h];
                let expected_raw = bgra_crop_to_rgba_ref(&source, stride, rect);
                let expected_straight = bgra_crop_to_rgba_straight_ref(&source, stride, rect);
                let (got_raw, all_opaque) = bgra_crop_to_rgba_checked(&source, stride, rect);
                assert_eq!(got_raw, expected_raw, "raw {rect:?}");
                assert_eq!(
                    all_opaque,
                    expected_raw.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
                    "all_opaque {rect:?}"
                );
                assert_eq!(bgra_crop_to_rgba_straight(&source, stride, rect), expected_straight, "straight {rect:?}");
                let mut in_place = expected_raw.clone();
                unpremultiply(&mut in_place);
                assert_eq!(in_place, expected_straight, "unpremultiply {rect:?}");
            }
        }
        // Verify opaque detection is true on an all-opaque row.
        assert!(bgra_crop_to_rgba_checked(&source, stride, [0, 0, max_w, 1]).1);
        // Explicitly test every single alpha 0..=255 and every single position in a 64-byte block.
        let mut all_alphas = Vec::with_capacity(256 * 4);
        for a in 0..=255u8 {
            all_alphas.extend_from_slice(&[a.saturating_sub(1), a / 2, a, a]);
        }
        assert_eq!(
            bgra_crop_to_rgba_straight(&all_alphas, 256 * 4, [0, 0, 256, 1]),
            bgra_crop_to_rgba_straight_ref(&all_alphas, 256 * 4, [0, 0, 256, 1])
        );
        for pos in 0..32usize {
            let mut row = vec![255u8; 32 * 4];
            row[pos * 4..pos * 4 + 4].copy_from_slice(&[20, 40, 60, 128]);
            assert_eq!(
                bgra_crop_to_rgba_straight(&row, 32 * 4, [0, 0, 32, 1]),
                bgra_crop_to_rgba_straight_ref(&row, 32 * 4, [0, 0, 32, 1]),
                "translucent at pixel {pos}"
            );
        }
        // A large image with an odd row width and mixed alpha.
        let (big_w, big_h) = (515u32, 300u32);
        let big = buffer(big_w, big_h);
        let (big_raw, big_opaque) = bgra_crop_to_rgba_checked(&big, big_w as usize * 4, [0, 0, big_w, big_h]);
        assert!(!big_opaque);
        assert_eq!(big_raw, bgra_crop_to_rgba_ref(&big, big_w as usize * 4, [0, 0, big_w, big_h]));
        assert_eq!(
            bgra_crop_to_rgba_straight(&big, big_w as usize * 4, [0, 0, big_w, big_h]),
            bgra_crop_to_rgba_straight_ref(&big, big_w as usize * 4, [0, 0, big_w, big_h])
        );
        assert_eq!(
            rgba_rows_to_rgb(&big, big_w as usize, big_h as usize, big_w as usize * 4),
            rgba_rows_to_rgb_ref(&big, big_w as usize, big_h as usize, big_w as usize * 4)
        );
    }

    #[test]
    fn each_row_kernel_handles_unaligned_starts_and_tails() {
        let source = buffer(260, 1);
        for width in 0..=258 {
            let row = &source[1..1 + width * 4];
            let mut raw = Vec::new();
            let opaque = bgra_scalar::<false>(row, &mut raw);
            let mut straight = Vec::new();
            bgra_scalar::<true>(row, &mut straight);
            let mut packed = Vec::new();
            rgb_scalar(row, &mut packed);
            let mut rgb = Vec::new();
            rgb_kernel()(row, &mut rgb);
            assert_eq!(rgb, packed);
            let check = |convert: RowConverter, fused: RowConverter| {
                let mut dst = vec![42];
                assert_eq!(convert(row, &mut dst), opaque);
                assert_eq!(dst[1..], raw);
                dst.truncate(1);
                assert_eq!(fused(row, &mut dst), opaque);
                assert_eq!(dst[1..], straight);
            };
            check(bgra_kernel::<false>(), bgra_kernel::<true>());
            #[cfg(target_arch = "x86_64")]
            if std::is_x86_feature_detected!("ssse3") {
                // SAFETY: also exercise the older CPU path on AVX2 hosts.
                check(|p, q| unsafe { bgra_ssse3::<false>(p, q) }, |p, q| unsafe { bgra_ssse3::<true>(p, q) });
            }
        }
    }

    #[test]
    fn packed_rgb_handles_padding_and_every_tail_length() {
        let source = buffer(67, 3);
        let stride = 67 * 4 + 12;
        let mut padded = vec![0xEEu8; stride * 3];
        for row in 0..3 {
            padded[row * stride..row * stride + 67 * 4].copy_from_slice(&source[row * 67 * 4..(row + 1) * 67 * 4]);
        }
        for width in 0..=67 {
            let truncated_len = if width == 0 { 0 } else { stride * 2 + width * 4 };
            let slice = &padded[..truncated_len];
            let expected = rgba_rows_to_rgb_ref(slice, width, 3, stride);
            assert_eq!(rgba_rows_to_rgb(slice, width, 3, stride), expected, "width {width}");
        }
    }
    /// The property the reordering rests on.
    #[test]
    fn crop_then_convert_matches_convert_then_crop() {
        let (width, height) = (64u32, 48u32);
        let source = buffer(width, height);
        for crop in [[0, 0, 64, 48], [0, 0, 1, 1], [10, 20, 17, 9], [63, 47, 1, 1], [32, 0, 32, 48]] {
            // Old order: convert everything, then take the rectangle.
            let mut whole = source.clone();
            unpremultiply(&mut whole);
            let old = crop_pixels(&whole, width, crop);

            // New order: take the rectangle, then convert it.
            let mut new = crop_pixels(&source, width, crop);
            unpremultiply(&mut new);

            assert_eq!(old, new, "crop {crop:?}");
            assert_eq!(new.len(), (crop[2] * crop[3] * 4) as usize);
        }
    }

    /// Stream frames arrive BGRA with padded rows; the copy honours the stride,
    /// swaps red and blue, and takes exactly the rectangle asked for.
    #[test]
    fn stream_frames_are_cropped_through_their_stride_into_rgba() {
        let (width, height, stride) = (5usize, 4usize, 32usize);
        let mut source = vec![0xEEu8; stride * height];
        for y in 0..height {
            for x in 0..width {
                let i = y * stride + x * 4;
                source[i..i + 4].copy_from_slice(&[x as u8, y as u8, 200, 255]);
            }
        }
        let out = bgra_crop_to_rgba(&source, stride, [1, 2, 3, 2]);
        assert_eq!(out.len(), 3 * 2 * 4);
        for row in 0..2usize {
            for column in 0..3usize {
                let i = (row * 3 + column) * 4;
                assert_eq!(&out[i..i + 4], &[200, 2 + row as u8, 1 + column as u8, 255]);
            }
        }
    }

    #[test]
    fn a_full_frame_crop_is_the_whole_buffer_unchanged() {
        let source = buffer(16, 8);
        assert_eq!(crop_pixels(&source, 16, [0, 0, 16, 8]), source);
    }

    #[test]
    fn the_rectangle_taken_is_the_rectangle_asked_for() {
        // Each pixel carries its own coordinates, so a misplaced row or column
        // is visible rather than merely different.
        let (width, height) = (8u32, 6u32);
        let mut source = Vec::new();
        for y in 0..height {
            for x in 0..width {
                source.extend_from_slice(&[x as u8, y as u8, 0, 255]);
            }
        }
        let out = crop_pixels(&source, width, [3, 2, 4, 3]);
        assert_eq!(out.len(), 4 * 3 * 4);
        for row in 0..3usize {
            for column in 0..4usize {
                let i = (row * 4 + column) * 4;
                assert_eq!(out[i], 3 + column as u8, "x at {row},{column}");
                assert_eq!(out[i + 1], 2 + row as u8, "y at {row},{column}");
            }
        }
    }

    #[test]
    fn opaque_and_transparent_pixels_are_left_exactly_as_they_are() {
        let mut pixels = vec![
            10, 20, 30, 255, // opaque: already straight
            0, 0, 0, 0, // transparent: nothing to recover
        ];
        let before = pixels.clone();
        unpremultiply(&mut pixels);
        assert_eq!(pixels, before);
    }

    #[test]
    fn translucent_pixels_are_scaled_back_up_and_never_overflow() {
        // Half alpha: a premultiplied 64 came from a straight 128.
        let mut pixels = vec![64, 32, 0, 128];
        unpremultiply(&mut pixels);
        assert_eq!(pixels, vec![128, 64, 0, 128]);

        // A channel equal to alpha is fully saturated and must clamp at 255,
        // not wrap.
        let mut saturated = vec![7, 7, 7, 7];
        unpremultiply(&mut saturated);
        assert_eq!(saturated, vec![255, 255, 255, 7]);
    }

    #[test]
    fn fit_within_keeps_aspect_and_never_enlarges() {
        assert_eq!(fit_within(3456, 2234, 320), (320, 206));
        assert_eq!(fit_within(2234, 3456, 320), (206, 320));
        assert_eq!(fit_within(100, 50, 320), (100, 50));
        assert_eq!(fit_within(10_000, 1, 320), (320, 1));
    }

    #[test]
    fn box_downscale_averages_each_block() {
        // 4x2 -> 2x1: each output pixel averages one 2x2 block.
        #[rustfmt::skip]
        let source = vec![
            0, 0, 0, 255,     100, 100, 100, 255,   10, 20, 30, 255,  10, 20, 30, 255,
            200, 200, 200, 255, 100, 100, 100, 255, 10, 20, 30, 255,  10, 20, 30, 255,
        ];
        let out = box_downscale(&source, 4, 2, 2, 1);
        assert_eq!(out, vec![100, 100, 100, 255, 10, 20, 30, 255]);
    }

    #[test]
    fn box_downscale_identity_and_uneven_ratios() {
        let source = buffer(7, 5);
        assert_eq!(box_downscale(&source, 7, 5, 7, 5), source);
        // Uneven ratios still produce exactly the requested size, and a solid
        // image stays solid.
        let solid: Vec<u8> = [9u8, 8, 7, 255].repeat(97 * 61);
        let out = box_downscale(&solid, 97, 61, 32, 20);
        assert_eq!(out.len(), 32 * 20 * 4);
        assert!(out.as_chunks::<4>().0.iter().all(|p| *p == [9, 8, 7, 255]));
        // Never enlarges.
        assert_eq!(box_downscale(&source, 7, 5, 100, 100).len(), 7 * 5 * 4);
    }
}
