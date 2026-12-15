//! Black bars cut from a card's screenshot (`cardScreenshot.cropBars`): the letterbox above and
//! below a picture, the pillarbox beside it (a 4:3 game on a 16:9 screen), or both (a 3DS's two
//! screens), so the card shows only the game.
//!
//! Careful by design: it leaves the picture alone unless every side it cuts is plainly a bar.
//!
//! - **A bar is black and even**: lines from the edge in, each at least `BAR_DARK_SHARE` black
//!   pixels (brightest channel at most `DARK`, which JPEG's noise stays under) and on average
//!   darker still (`BAR_MEAN`). A cursor or a speck in the bar is not enough to end it.
//! - **A bar is wide**: at least `MIN_BAR_SHARE` of the picture across (and `MIN_BAR_PX`); a thin
//!   dark border is left.
//! - **A bar ends at the picture**: just inside it, a line at least `EDGE_SHARE` lit. A dark scene,
//!   a fade or white text on black has no such edge, so its dark sides stay.
//! - **Something is left**: at least `MIN_KEPT_SHARE` of each dimension; an all-black frame
//!   (a fade to black) is never cut.
//!
//! Each side is judged on its own, so a picture with subtitles in its bottom bar still loses its
//! top bar but keeps the bottom one, subtitles and all.
use image::RgbImage;

/// The brightest channel of a black pixel, at most.
const DARK: u8 = 24;
/// The share of a bar line's pixels that are black, at least.
const BAR_DARK_SHARE: f64 = 0.99;
/// A bar line's mean brightest channel, at most.
const BAR_MEAN: f64 = 10.0;
/// A bar's size across the picture, at least: this share of it, and `MIN_BAR_PX`.
const MIN_BAR_SHARE: f64 = 0.02;
const MIN_BAR_PX: u32 = 4;
/// The share of the picture's first line, inside a bar, that is lit, at least.
const EDGE_SHARE: f64 = 0.25;
/// Lines looked at for that edge: JPEG smears it over the rest of its 8-pixel block, and a resize
/// over a line or two more.
const EDGE_LINES: u32 = 10;
/// The share of each dimension that stays, at least.
const MIN_KEPT_SHARE: f64 = 0.2;

/// What one line (a row or a column, over part of the picture) holds.
#[derive(Clone, Copy)]
struct Line {
    /// Share of black pixels.
    dark: f64,
    /// Mean brightest channel.
    mean: f64,
}

impl Line {
    fn bar(self) -> bool {
        self.dark >= BAR_DARK_SHARE && self.mean <= BAR_MEAN
    }
    fn lit(self) -> f64 {
        1.0 - self.dark
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Row,
    Column,
}

/// Line `at` across `from..to` (columns of a row, rows of a column).
fn line(picture: &RgbImage, axis: Axis, at: u32, from: u32, to: u32) -> Line {
    let (mut dark, mut sum) = (0u64, 0u64);
    for i in from..to {
        let (x, y) = match axis {
            Axis::Row => (i, at),
            Axis::Column => (at, i),
        };
        let [r, g, b] = picture.get_pixel(x, y).0;
        let v = r.max(g).max(b);
        sum += v as u64;
        if v <= DARK {
            dark += 1;
        }
    }
    let n = (to - from).max(1) as f64;
    Line { dark: dark as f64 / n, mean: sum as f64 / n }
}

/// The bar lines from one edge in: `lines` in order from the edge, each read across the whole
/// picture. Stops at the first line that is not a bar.
fn run(lines: impl Iterator<Item = u32>, read: impl Fn(u32) -> Line) -> u32 {
    let mut count = 0;
    for at in lines {
        if !read(at).bar() {
            break;
        }
        count += 1;
    }
    count
}

/// `bar` lines from an edge, kept if wide enough and if the picture begins right after them:
/// a lit line among the next `EDGE_LINES` (read across `from..to`, the part another axis's bars
/// leave). The bar then reaches up to that lit line, taking in the dim fringe a resize leaves.
/// 0 when it is not a bar to cut.
fn confirmed(bar: u32, size: u32, inward: impl Fn(u32) -> Option<u32>, read: impl Fn(u32) -> Line) -> u32 {
    if bar < MIN_BAR_PX || (bar as f64) < size as f64 * MIN_BAR_SHARE {
        return 0;
    }
    for step in 0..EDGE_LINES {
        let Some(at) = inward(bar + step) else { return 0 };
        let line = read(at);
        if line.lit() >= EDGE_SHARE {
            return bar + step;
        }
        // A fringe line is nearly black; anything else is the picture, dim at its edge.
        if line.dark < 0.9 || line.mean > 2.0 * BAR_MEAN {
            return 0;
        }
    }
    0
}

/// Where the picture is inside its black bars, `[x, y, width, height]`; none when there are no
/// bars to cut, or it is not sure.
pub fn content(picture: &RgbImage) -> Option<[u32; 4]> {
    let (w, h) = picture.dimensions();
    if w < 16 || h < 16 {
        return None;
    }
    let row = |y: u32| line(picture, Axis::Row, y, 0, w);
    let col = |x: u32| line(picture, Axis::Column, x, 0, h);
    let top = run(0..h, row);
    if top == h {
        // All black: a fade, a loading screen. Nothing to keep.
        return None;
    }
    let bottom = run((0..h).rev(), row);
    let left = run(0..w, col);
    let right = run((0..w).rev(), col);

    // Each side's edge is read across what the other axis's bars leave.
    let (x0, x1) = (left.min(w), w.saturating_sub(right).max(left));
    let (y0, y1) = (top.min(h), h.saturating_sub(bottom).max(top));
    let row_in = |y: u32| line(picture, Axis::Row, y, x0, x1);
    let col_in = |x: u32| line(picture, Axis::Column, x, y0, y1);
    let top = confirmed(top, h, |i| (i < h).then_some(i), row_in);
    let bottom = confirmed(bottom, h, |i| (i < h).then(|| h - 1 - i), row_in);
    let left = confirmed(left, w, |i| (i < w).then_some(i), col_in);
    let right = confirmed(right, w, |i| (i < w).then(|| w - 1 - i), col_in);
    if top + bottom + left + right == 0 {
        return None;
    }
    let (kw, kh) = (w.saturating_sub(left + right), h.saturating_sub(top + bottom));
    if (kw as f64) < w as f64 * MIN_KEPT_SHARE || (kh as f64) < h as f64 * MIN_KEPT_SHARE || kw < 8 || kh < 8 {
        return None;
    }
    Some([left, top, kw, kh])
}

/// `picture` without its black bars, or as it was.
pub fn crop(picture: RgbImage) -> RgbImage {
    match content(&picture) {
        Some([x, y, w, h]) => image::imageops::crop_imm(&picture, x, y, w, h).to_image(),
        None => picture,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A `w`×`h` black picture with a textured, lit scene in `[x, y, sw, sh]`.
    fn framed(w: u32, h: u32, scene: [u32; 4]) -> RgbImage {
        let [sx, sy, sw, sh] = scene;
        RgbImage::from_fn(w, h, |x, y| {
            if x >= sx && x < sx + sw && y >= sy && y < sy + sh {
                let v = 90 + ((x * 7 + y * 13) % 120) as u8;
                Rgb([v, v / 2 + 40, 200 - v / 3])
            } else {
                Rgb([0, 0, 0])
            }
        })
    }

    /// Through a JPEG and back, as the kept screenshots are.
    fn jpeg(picture: &RgbImage) -> RgbImage {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode(picture.as_raw(), picture.width(), picture.height(), image::ExtendedColorType::Rgb8)
            .unwrap();
        image::load_from_memory(&out).unwrap().to_rgb8()
    }

    fn near(found: Option<[u32; 4]>, want: [u32; 4]) {
        let found = found.expect("bars found");
        for (a, b) in found.iter().zip(want) {
            assert!(a.abs_diff(b) <= 2, "found {found:?}, want {want:?}");
        }
    }

    #[test]
    fn a_letterbox_loses_its_top_and_bottom_bars() {
        let picture = framed(640, 480, [0, 60, 640, 360]);
        assert_eq!(content(&picture), Some([0, 60, 640, 360]));
        near(content(&jpeg(&picture)), [0, 60, 640, 360]);
    }

    #[test]
    fn a_pillarbox_loses_its_side_bars() {
        // A 4:3 game on a 16:9 screen.
        let picture = framed(1280, 720, [160, 0, 960, 720]);
        assert_eq!(content(&picture), Some([160, 0, 960, 720]));
        near(content(&jpeg(&picture)), [160, 0, 960, 720]);
        assert_eq!(crop(picture).dimensions(), (960, 720));
    }

    #[test]
    fn bars_on_every_side_are_all_cut() {
        let picture = framed(800, 600, [100, 50, 600, 500]);
        assert_eq!(content(&picture), Some([100, 50, 600, 500]));
        near(content(&jpeg(&picture)), [100, 50, 600, 500]);
    }

    #[test]
    fn two_screens_of_different_widths_keep_both() {
        // A 3DS: the wide top screen over the narrower bottom one, black around both.
        let mut picture = framed(1920, 1080, [510, 0, 900, 540]);
        let bottom = framed(1920, 1080, [600, 540, 720, 540]);
        for (x, y, p) in bottom.enumerate_pixels() {
            if p.0 != [0, 0, 0] {
                picture.put_pixel(x, y, *p);
            }
        }
        assert_eq!(content(&picture), Some([510, 0, 900, 1080]));
        near(content(&jpeg(&picture)), [510, 0, 900, 1080]);
    }

    #[test]
    fn a_picture_without_bars_is_left_alone() {
        let picture = framed(640, 480, [0, 0, 640, 480]);
        assert_eq!(content(&picture), None);
        assert_eq!(content(&jpeg(&picture)), None);
    }

    #[test]
    fn a_dark_scene_is_left_alone() {
        // Night: near-black at the edges, brightening to the middle, no edge anywhere.
        let picture = RgbImage::from_fn(640, 480, |x, y| {
            let dx = x.abs_diff(320) as f64 / 320.0;
            let dy = y.abs_diff(240) as f64 / 240.0;
            let v = (120.0 * (1.0 - dx.max(dy)).powi(3)) as u8;
            Rgb([v, v, v.saturating_add(8)])
        });
        assert_eq!(content(&picture), None);
        assert_eq!(content(&jpeg(&picture)), None);
    }

    #[test]
    fn white_text_on_black_is_left_alone() {
        // A dialogue screen: a few lines of text on black, which has no edge to crop to.
        let picture = RgbImage::from_fn(640, 480, |x, y| {
            let glyph = (200..280).contains(&y) && (80..560).contains(&x) && (x / 3 + y / 5) % 4 == 0;
            if glyph {
                Rgb([240, 240, 240])
            } else {
                Rgb([0, 0, 0])
            }
        });
        assert_eq!(content(&picture), None);
    }

    #[test]
    fn a_fade_to_black_is_left_alone() {
        assert_eq!(content(&RgbImage::new(640, 480)), None);
        let almost = RgbImage::from_pixel(640, 480, Rgb([6, 6, 6]));
        assert_eq!(content(&almost), None);
    }

    #[test]
    fn a_thin_border_is_not_a_bar() {
        let picture = framed(640, 480, [3, 3, 634, 474]);
        assert_eq!(content(&picture), None);
    }

    #[test]
    fn a_tiny_scene_in_black_is_left_alone() {
        // Too little would be left: more likely a dark scene with one light in it.
        let picture = framed(1000, 1000, [450, 450, 100, 100]);
        assert_eq!(content(&picture), None);
    }

    #[test]
    fn a_cursor_in_a_bar_does_not_end_it() {
        let mut picture = framed(1280, 720, [160, 0, 960, 720]);
        for y in 300..306 {
            for x in 40..43 {
                picture.put_pixel(x, y, Rgb([255, 255, 255]));
            }
        }
        assert_eq!(content(&picture), Some([160, 0, 960, 720]));
    }

    #[test]
    fn subtitles_in_the_bottom_bar_stay() {
        let mut picture = framed(1280, 720, [0, 90, 1280, 540]);
        for y in 660..690 {
            for x in 400..880 {
                if (x / 4 + y / 3) % 3 == 0 {
                    picture.put_pixel(x, y, Rgb([250, 250, 250]));
                }
            }
        }
        // The top bar goes; the bottom one, with the subtitles in it, stays.
        assert_eq!(content(&picture), Some([0, 90, 1280, 630]));
    }
}
