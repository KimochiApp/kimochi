//! Row-parallel equivalent of image 0.25's vertical then horizontal sampling.
//! Keep its f32 weights and accumulation order so small glyphs retain the same pixels.
use rayon::prelude::*;

#[derive(Clone, Copy)]
pub enum Filter {
    Triangle,
    Lanczos3,
}

struct Span {
    start: usize,
    weights: Vec<f32>,
}

fn sinc(x: f32) -> f32 {
    let a = x * std::f32::consts::PI;
    if x == 0. {
        1.
    } else {
        a.sin() / a
    }
}

fn spans(src: usize, dst: usize, filter: Filter) -> Vec<Span> {
    let ratio = src as f32 / dst as f32;
    let scale = ratio.max(1.);
    let radius = match filter {
        Filter::Triangle => scale,
        Filter::Lanczos3 => 3. * scale,
    };
    (0..dst)
        .map(|i| {
            let center = (i as f32 + 0.5) * ratio;
            let start = ((center - radius).floor() as usize).min(src - 1);
            let end = ((center + radius).ceil() as usize).clamp(start + 1, src);
            let mut weights: Vec<_> = (start..end)
                .map(|j| {
                    let x = (j as f32 - (center - 0.5)) / scale;
                    match filter {
                        Filter::Triangle => (1. - x.abs()).max(0.),
                        Filter::Lanczos3 if x.abs() < 3. => sinc(x) * sinc(x / 3.),
                        Filter::Lanczos3 => 0.,
                    }
                })
                .collect();
            let sum: f32 = weights.iter().sum();
            for weight in &mut weights {
                *weight /= sum;
            }
            Span { start, weights }
        })
        .collect()
}

/// Filter interleaved pixels into one row of scratch per job, then write
/// the final pixels (RGBA or luma) without storing an intermediate image.
pub fn resize<const C: usize, const O: usize>(
    data: &[u8],
    (width, height): (u32, u32),
    stride: usize,
    (w, h): (u32, u32),
    filter: Filter,
    convert: impl Fn([u8; C]) -> [u8; O] + Sync,
) -> Vec<u8> {
    let width = width as usize;
    let columns = spans(width, w as usize, filter);
    let rows = spans(height as usize, h as usize, filter);
    let mut out = vec![0; w as usize * h as usize * O];
    out.par_chunks_mut(w as usize * O).zip(rows.par_iter()).with_min_len(16).for_each_init(
        || vec![0f32; width * C],
        |tmp, (dst, span)| {
            tmp.fill(0.);
            for (i, &weight) in span.weights.iter().enumerate() {
                let offset = (span.start + i) * stride;
                let src = &data[offset..offset + width * C];
                for (sum, &v) in tmp.iter_mut().zip(src) {
                    *sum += v as f32 * weight;
                }
            }
            let pixels = tmp.as_chunks::<C>().0;
            for (dst, x) in dst.as_chunks_mut::<O>().0.iter_mut().zip(&columns) {
                let mut sum = [0f32; C];
                for (pixel, &weight) in pixels[x.start..].iter().zip(&x.weights) {
                    for c in 0..C {
                        sum[c] += pixel[c] * weight;
                    }
                }
                *dst = convert(sum.map(|v| v.round() as u8));
            }
        },
    );
    out
}
