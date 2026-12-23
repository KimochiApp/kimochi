//! The size of the output Gamescope draws on, in its own pixels.
//!
//! Gamescope paints an external overlay unscaled, one window pixel to one output pixel, and Steam
//! gives a 4K TV an XWayland screen of 1920×1080: a window the size of the X screen would cover a
//! quarter of it. Nothing on the X side says how large the output is, so the display's mode is
//! read from the kernel (DRM `GETRESOURCES` and `GETCRTC`, which need no privileges).
use std::os::fd::AsRawFd;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const fn request(number: u64, size: usize) -> u64 {
    // _IOWR('d', number, size)
    (3 << 30) | ((size as u64) << 16) | (0x64 << 8) | number
}

/// `struct drm_mode_card_res`
#[repr(C)]
#[derive(Default)]
struct CardResources {
    framebuffers: u64,
    crtcs: u64,
    connectors: u64,
    encoders: u64,
    framebuffer_count: u32,
    crtc_count: u32,
    connector_count: u32,
    encoder_count: u32,
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
}

/// `struct drm_mode_crtc`, its `drm_mode_modeinfo` spelled out as far as it is read.
#[repr(C)]
#[derive(Default)]
struct Crtc {
    connectors: u64,
    connector_count: u32,
    id: u32,
    framebuffer: u32,
    x: u32,
    y: u32,
    gamma_size: u32,
    mode_valid: u32,
    clock: u32,
    /// hdisplay, hsync_start, hsync_end, htotal, hskew, vdisplay, …
    timings: [u16; 10],
    refresh: u32,
    flags: u32,
    kind: u32,
    name: [u8; 32],
}
const _: () = assert!(size_of::<CardResources>() == 64 && size_of::<Crtc>() == 104);

fn ioctl<T>(card: &std::fs::File, number: u64, value: &mut T) -> bool {
    // SAFETY: the request carries T's size, and T is the kernel's own layout for it.
    unsafe { libc::ioctl(card.as_raw_fd(), request(number, size_of::<T>()) as _, std::ptr::from_mut(value)) == 0 }
}

/// The modes `card` is showing.
fn modes(card: &std::fs::File) -> Vec<(u32, u32)> {
    let mut counts = CardResources::default();
    if !ioctl(card, 0xA0, &mut counts) || counts.crtc_count == 0 {
        return Vec::new();
    }
    let mut ids = vec![0u32; counts.crtc_count as usize];
    // Only the CRTCs are asked for: every other count stays 0, so the kernel fills in nothing else.
    let mut listed =
        CardResources { crtcs: ids.as_mut_ptr() as u64, crtc_count: counts.crtc_count, ..Default::default() };
    if !ioctl(card, 0xA0, &mut listed) {
        return Vec::new();
    }
    ids.truncate(listed.crtc_count as usize);
    ids.into_iter()
        .filter_map(|id| {
            let mut crtc = Crtc { id, ..Default::default() };
            (ioctl(card, 0xA1, &mut crtc) && crtc.mode_valid != 0)
                .then(|| (u32::from(crtc.timings[0]), u32::from(crtc.timings[5])))
        })
        .filter(|(width, height)| *width > 0 && *height > 0)
        .collect()
}

/// The mode of the one display in use. None when there is none or more than one (Gamescope
/// drives one), or when it cannot be read.
fn mode() -> Option<(u32, u32)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir("/dev/dri").ok()?.flatten() {
        if !entry.file_name().to_string_lossy().starts_with("card") {
            continue;
        }
        if let Ok(card) = std::fs::File::options().read(true).write(true).open(entry.path()) {
            found.extend(modes(&card));
        }
    }
    (found.len() == 1).then(|| found[0])
}

/// `mode` as Gamescope shows it over an X screen of `screen` pixels: turned when the panel is
/// mounted sideways (the Deck's is 800×1280). None when the shapes do not match, since the X
/// screen then says nothing about how the output is filled.
fn oriented(mode: (u32, u32), screen: (u32, u32)) -> Option<(u32, u32)> {
    let (width, height) = if (mode.0 > mode.1) == (screen.0 > screen.1) { mode } else { (mode.1, mode.0) };
    let ratio = |w: u32, h: u32| f64::from(w) / f64::from(h.max(1));
    ((ratio(width, height) / ratio(screen.0, screen.1).max(f64::EPSILON) - 1.).abs() < 0.02).then_some((width, height))
}

/// The output's size in its own pixels, for an X screen of `screen` pixels. An answer is kept for
/// two seconds while the X screen stays the same: a TV can change mode behind it (4K and 1080p
/// both have a 1920×1080 one), but not often enough to ask the display every time.
pub fn size(screen: (u32, u32)) -> Option<(u32, u32)> {
    type Size = (u32, u32);
    static KEPT: Mutex<Option<(Instant, Size, Size)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, of, output)) = *kept {
        if of == screen && at.elapsed() < Duration::from_secs(2) {
            return Some(output);
        }
    }
    let output = mode().and_then(|mode| oriented(mode, screen));
    *kept = output.map(|output| (Instant::now(), screen, output));
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_4k_tv_is_larger_than_its_x_screen() {
        assert_eq!(oriented((3840, 2160), (1920, 1080)), Some((3840, 2160)));
        assert_eq!(oriented((1920, 1080), (1920, 1080)), Some((1920, 1080)));
    }
    #[test]
    fn the_decks_sideways_panel_is_turned() {
        assert_eq!(oriented((800, 1280), (1280, 800)), Some((1280, 800)));
    }
    #[test]
    fn an_x_screen_of_another_shape_is_not_matched() {
        // Docked, before Gamescope has resized the X screen from the Deck's own.
        assert_eq!(oriented((1920, 1080), (1280, 800)), None);
    }
}
