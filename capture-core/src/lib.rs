//! Synchronous, UI-independent capture API. Call on a worker, never the UI thread.
//! Frames own their bytes; dropping a frame releases them. A backend may keep a
//! source's capture session running between calls, so later captures are a copy.
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{display_name as mac_display_name, MacCapture};
// Compiled everywhere so its pure catalog logic is tested on every machine; the
// WGC backend inside it is Windows-only. Inside, the `windows` crate is `::windows`.
#[cfg(target_os = "windows")]
mod wgc_guard;
mod windows;
pub use windows::CaptureBorder;
#[cfg(target_os = "windows")]
pub use windows::{capture_border, WgcCapture};
// Compiled everywhere for the same reason; the X11 backend and the shared X11 desktop
// queries inside it are Linux-only.
mod linux_x11;
#[cfg(target_os = "linux")]
pub use linux_x11::gamescope_portal_now;
#[cfg(target_os = "linux")]
pub use linux_x11::{desktop as x11, X11Capture};
pub use linux_x11::{is_wayland_session, wayland_session_now};
// DMA-BUF readback for PipeWire streams that offer nothing else (Niri 26.04). Its attribute
// and modifier rules compile everywhere; the EGL reader is Linux-only.
mod linux_dmabuf;
// Wayland: xdg-desktop-portal ScreenCast + PipeWire. Its ids, stride-aware conversion
// and restore-token store compile everywhere; the backend is Linux-only.
mod linux_portal;
#[cfg(target_os = "linux")]
pub use linux_portal::PortalCapture;
pub use linux_portal::{set_portal_token_store, MemoryTokenStore, TokenStore, PICKER_TIMEOUT};
// Gaming Mode: Gamescope's PipeWire node, per app. Ids and catalog rules compile
// everywhere; the backend is Linux-only.
pub mod linux_gamescope;
pub mod linux_native;
#[cfg(target_os = "linux")]
pub use linux_gamescope::GamescopeCapture;
#[cfg(target_os = "linux")]
pub use linux_native::NativeCapture;

pub mod audio;
pub mod counters;
// Compiled everywhere so the numbering rule is tested on every machine; only macOS uses it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod display_number;
pub mod hash;
pub mod ids;
pub mod pixels;
pub mod text;
pub mod win_rules;
pub use hash::{dhash_rgba, hamming};
pub use ids::{Platform, SourceId};
pub use text::{platform_observer, Observation, ObserverStatus, TextLine, TextObserver, TextSegment};

/// Where a backend reports rare events a bug report should carry (a capture session Windows
/// would not stop, #49). Without one installed they go to stderr.
static DIAGNOSTICS: std::sync::OnceLock<fn(serde_json::Value)> = std::sync::OnceLock::new();

/// Installs the app's diagnostics log. Call once at startup; later calls are ignored.
pub fn set_diagnostics(sink: fn(serde_json::Value)) {
    let _ = DIAGNOSTICS.set(sink);
}

/// How to read another process's executable (`/proc/<pid>/exe`) when this process cannot see it
/// itself: from a Flatpak sandbox, whose `/proc` holds only its own processes, the app reads the
/// host's through its relay. Without one installed, `/proc` is read directly.
static PROCESS_EXE: std::sync::OnceLock<fn(u32) -> Option<std::path::PathBuf>> = std::sync::OnceLock::new();

/// Installs the app's reader of other processes' executables. Call once at startup.
pub fn set_process_exe(reader: fn(u32) -> Option<std::path::PathBuf>) {
    let _ = PROCESS_EXE.set(reader);
}

/// Process `pid`'s executable, as the host sees it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn process_exe(pid: u32) -> Option<std::path::PathBuf> {
    match PROCESS_EXE.get() {
        Some(reader) => reader(pid),
        None => std::fs::read_link(format!("/proc/{pid}/exe")).ok(),
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn diagnostic(value: serde_json::Value) {
    match DIAGNOSTICS.get() {
        Some(sink) => sink(value),
        None => eprintln!("kimochi-capture: {value}"),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CaptureError {
    pub code: &'static str,
    pub message: String,
}
impl CaptureError {
    pub fn new(code: &'static str, message: impl ToString) -> Self {
        Self { code, message: message.to_string() }
    }
}
pub type Result<T> = std::result::Result<T, CaptureError>;
#[derive(Debug, Clone, Serialize)]
pub struct Capabilities {
    pub backend: &'static str,
    pub enumeration: bool,
    pub system_picker_required: bool,
    pub retained_session: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
#[derive(Debug, Clone, Serialize)]
pub struct Source {
    /// Opaque and backend-specific. Session-scoped; never persist across app launches.
    pub id: String,
    pub kind: &'static str,
    pub name: String,
    pub app: Option<String>,
    /// The platform's global desktop coordinates, top-left origin. Can be negative.
    /// macOS: desktop points. Windows: physical virtual-screen pixels (the app is
    /// Per-Monitor-V2 DPI aware under tao), the visible frame without the invisible
    /// resize borders. X11: desktop units (root pixels / GDK scale), the client area.
    /// Other backends may not disclose global coordinates (e.g. Wayland).
    pub bounds: Option<Rect>,
    pub on_screen: Option<bool>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Crop {
    /// Integer pixels in a saved full-frame reference. Source-relative, top-left.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub reference_width: u32,
    pub reference_height: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureRequest {
    pub source_id: String,
    pub crop: Option<Crop>,
}
#[derive(Debug, Clone, Serialize)]
pub struct FrameInfo {
    pub source_id: String,
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub full_width: u32,
    pub full_height: u32,
    pub crop_pixels: [u32; 4],
    pub scale_factor: f64,
    pub source_bounds: Option<Rect>,
    pub pixel_format: &'static str,
    pub color_space: &'static str,
    pub resolve_ms: f64,
    pub acquisition_ms: f64,
    pub pixels_ms: f64,
    pub total_ms: f64,
}
pub struct Frame {
    pub info: FrameInfo,
    pub pixels: Vec<u8>,
}
impl Frame {
    /// Preview adapter; OCR should borrow `pixels` directly, avoiding PNG entirely.
    pub fn png(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, self.info.width, self.info.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder.write_header().map_err(|e| CaptureError::new("encode", e))?;
            writer.write_image_data(&self.pixels).map_err(|e| CaptureError::new("encode", e))?;
        }
        Ok(bytes)
    }
}
/// Platform implementations may retain a consent/session handle internally.
/// Picker-based backends (`system_picker_required`, the Wayland portal) open the system
/// picker from `request_permission` and list only what the user shared; they never
/// invent an inventory.
pub trait CaptureBackend: Send {
    fn capabilities(&self) -> Capabilities;
    fn permission(&self) -> &'static str;
    fn request_permission(&self) -> bool;
    fn enumerate(&mut self) -> Result<Vec<Source>>;
    fn capture(&mut self, request: &CaptureRequest) -> Result<Frame>;
    /// Linux streamed captures must not reuse a buffer from before UI suppression.
    #[cfg(target_os = "linux")]
    fn capture_after(&mut self, request: &CaptureRequest, _after: Instant) -> Result<Frame> {
        self.capture(request)
    }
    /// The whole source, scaled so its longest edge is at most `edge` pixels. Backends
    /// that can scale while capturing should, rather than capture full size and shrink.
    fn thumbnail(&mut self, source_id: &str, edge: u32) -> Result<Frame> {
        let _ = edge;
        self.capture(&CaptureRequest { source_id: source_id.to_string(), crop: None })
    }
    /// A UI-only preview must not interrupt Linux annotation surfaces.
    #[cfg(target_os = "linux")]
    fn preview(&mut self, request: &CaptureRequest) -> Result<Frame> {
        self.capture(request)
    }
    fn close(&mut self) {}
}
pub fn platform_backend() -> Result<Box<dyn CaptureBackend>> {
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(MacCapture::new()))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(WgcCapture::new()))
    }
    #[cfg(target_os = "linux")]
    {
        if gamescope_capture_now() {
            Ok(Box::new(GamescopeCapture::new()))
        } else if wayland_session_now() {
            // The compositor's own capture API when this session has one we speak (no system
            // picker, sources by window identity); the ScreenCast portal otherwise.
            match NativeCapture::new() {
                Some(native) => Ok(Box::new(native)),
                None => Ok(Box::new(PortalCapture::new())),
            }
        } else {
            Ok(Box::new(X11Capture::connect()?))
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        Err(CaptureError::new("unsupported", "No capture backend exists for this platform"))
    }
}
/// Gaming Mode with Gamescope's PipeWire node: sources are its running apps, no picker.
#[cfg(target_os = "linux")]
pub fn gamescope_capture_now() -> bool {
    Platform::current() == Platform::Gamescope
}

pub fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

/// Validate first, scale edges (floor start, ceil end), then crop in owned Rust memory.
pub fn crop_rect(crop: Option<Crop>, width: u32, height: u32) -> Result<[u32; 4]> {
    let Some(c) = crop else {
        return Ok([0, 0, width, height]);
    };
    if c.reference_width == 0
        || c.reference_height == 0
        || c.width == 0
        || c.height == 0
        || c.x.checked_add(c.width).is_none_or(|v| v > c.reference_width)
        || c.y.checked_add(c.height).is_none_or(|v| v > c.reference_height)
    {
        return Err(CaptureError::new("invalid_crop", "Crop must be nonempty and inside its reference image"));
    }
    let x = u64::from(c.x) * u64::from(width) / u64::from(c.reference_width);
    let y = u64::from(c.y) * u64::from(height) / u64::from(c.reference_height);
    let right = (u64::from(c.x + c.width) * u64::from(width)).div_ceil(u64::from(c.reference_width));
    let bottom = (u64::from(c.y + c.height) * u64::from(height)).div_ceil(u64::from(c.reference_height));
    Ok([x as u32, y as u32, (right - x) as u32, (bottom - y) as u32])
}

#[cfg(target_os = "linux")]
pub use linux_portal::{
    last_portal_pick_error, last_portal_pick_info, last_portal_stream, PortalPickInfo, PortalStreamInfo,
    PortalStreamReport,
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retina_reference_scaling() {
        assert_eq!(
            crop_rect(
                Some(Crop { x: 10, y: 20, width: 100, height: 50, reference_width: 500, reference_height: 400 }),
                1000,
                800
            )
            .unwrap(),
            [20, 40, 200, 100]
        );
    }
    #[test]
    fn rejects_overflow_and_outside_crop() {
        for x in [450, u32::MAX] {
            assert!(crop_rect(
                Some(Crop { x, y: 0, width: 100, height: 50, reference_width: 500, reference_height: 400 }),
                1000,
                800
            )
            .is_err());
        }
    }
    /// K-054: an 802 × 633 window at 125%. The editor used to send 803 wide (one pixel past the
    /// capture), which stays refused; the edge-converted whole window saves as the whole capture.
    #[test]
    fn whole_window_at_125_percent_fits_its_capture() {
        let old = Crop { x: 0, y: 36, width: 803, height: 598, reference_width: 802, reference_height: 633 };
        assert_eq!(crop_rect(Some(old), 802, 633).unwrap_err().code, "invalid_crop");
        let fixed = Crop { x: 0, y: 36, width: 802, height: 597, reference_width: 802, reference_height: 633 };
        assert_eq!(crop_rect(Some(fixed), 802, 633).unwrap(), [0, 36, 802, 597]);
        let whole = Crop { x: 0, y: 0, width: 802, height: 633, reference_width: 802, reference_height: 633 };
        assert_eq!(crop_rect(Some(whole), 802, 633).unwrap(), [0, 0, 802, 633]);
    }
    #[test]
    fn fractional_edges_include_requested_pixels() {
        assert_eq!(
            crop_rect(Some(Crop { x: 1, y: 1, width: 1, height: 1, reference_width: 3, reference_height: 3 }), 5, 5)
                .unwrap(),
            [1, 1, 3, 3]
        );
    }
}
