//! Windows Graphics Capture backend, through the `windows-capture` crate.
//!
//! Mirrors the ScreenCaptureKit backend's shape (see `macos.rs`): a source that is
//! captured keeps a capture session running, each session publishes its newest frame
//! into a mailbox, and later captures copy that frame instead of starting again. At
//! most `MAX_SESSIONS` run at once (least recently used is stopped first), and a
//! session nobody has captured from for `SESSION_IDLE` stops itself.
//!
//! Coordinates. `Source.bounds` and `FrameInfo.source_bounds` are in the Windows
//! desktop's own space: **physical virtual-screen pixels**, top-left origin, possibly
//! negative. That is what `DWMWA_EXTENDED_FRAME_BOUNDS` and `GetMonitorInfoW` report
//! to a Per-Monitor-V2 DPI aware process, which the app is under tao. Frames are
//! physical pixels too, so `scale_factor` is 1.0 (frame pixels per desktop unit).
//!
//! Window frames. WGC sizes a window's frame like `GetWindowRect`, which on Windows 10
//! and 11 includes the invisible resize borders around the visible frame. Each capture
//! measures both rectangles and cuts the visible one out, so a frame (and every crop
//! reference) is exactly the rectangle `Source.bounds` describes.
//!
//! Consent. WGC needs no OS permission for an unpackaged desktop app. Removing the
//! yellow capture border does: `GraphicsCaptureAccess::RequestAccessAsync(Borderless)`,
//! which shows no prompt and answers from Settings → Privacy & security → Screenshot
//! borders. Each session asks, and drops the border when it is allowed
//! ([`capture_border`] reports the answer to the app). Cursor capture is turned off
//! where the OS allows it.
//!
//! The pure decisions compile on every platform, so they are tested on the macOS
//! development machine too: which windows are listed and how handles are spelled live
//! in `win_rules` (shared with the app's Windows adapter); where the visible rectangle
//! sits in a frame lives at the top of this file.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

#[cfg(target_os = "windows")]
pub use wgc::{capture_border, WgcCapture};

/// Whether Kimochi's captures can hide the yellow border Windows draws around a
/// captured window or screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureBorder {
    /// Allowed: captures show no border.
    Hidden,
    /// Turned off in Settings → Privacy & security → Screenshot borders (for every app,
    /// or for Kimochi), so the border shows.
    Denied,
    /// This Windows build cannot hide the border (Windows 10, early Windows 11).
    Unsupported,
}

/// The file stem of a process image path: `C:\Games\vn.exe` -> `vn`.
pub(crate) fn image_stem(path: &str) -> Option<String> {
    let file = path.rsplit(['\\', '/']).next()?;
    let stem = match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => file,
    };
    (!stem.is_empty()).then(|| stem.to_string())
}

/// Runs `work` on a thread of its own and waits up to `limit` for it to finish. True
/// when it did (or panicked); false when it is still running, in which case it is
/// left to finish, or not, on its own.
///
/// Stopping a WGC session joins its thread, and that thread can wedge inside Windows'
/// own `GraphicsCaptureSession::Close` (an RPC to the capture server that never
/// returns, #49). The caller holds the capture backend's lock, so an unbounded join
/// would queue every later scan and thumbnail behind it until Kimochi restarts.
pub(crate) fn finish_within(limit: std::time::Duration, work: impl FnOnce() + Send + 'static) -> bool {
    let (done, finished) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        work();
        drop(done);
    });
    // Nothing is ever sent: the channel disconnects when `work` returns or panics.
    !matches!(finished.recv_timeout(limit), Err(std::sync::mpsc::RecvTimeoutError::Timeout))
}

/// Runs `work` on a thread of its own and waits up to `limit` for its value. `None` when it
/// panicked or is still running; a value that arrives after the caller gave up goes to
/// `abandoned` instead (a session that started late is stopped there, not leaked running).
///
/// Starting a WGC session waits for its thread to begin capturing, an RPC to the same capture
/// server a stop waits on (#49), and the caller holds the backend's lock just the same.
pub(crate) fn within<T: Send + 'static>(
    limit: std::time::Duration,
    work: impl FnOnce() -> T + Send + 'static,
    abandoned: impl FnOnce(T) + Send + 'static,
) -> Option<T> {
    // Zero capacity: a send completes only once the caller has taken the value, so after a
    // timeout the value can only come back to the sender, never be lost in between.
    let (send, receive) = std::sync::mpsc::sync_channel::<T>(0);
    std::thread::spawn(move || {
        if let Err(std::sync::mpsc::SendError(value)) = send.send(work()) {
            abandoned(value);
        }
    });
    receive.recv_timeout(limit).ok()
}

/// A Win32 `RECT`, as plain values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn to_rect(self) -> crate::Rect {
        crate::Rect {
            x: f64::from(self.left),
            y: f64::from(self.top),
            width: f64::from(self.width()),
            height: f64::from(self.height()),
        }
    }
}

/// Where the visible frame of a window sits in a captured frame, as `[x, y, w, h]`.
///
/// `outer` is `GetWindowRect` (invisible borders included) and `visible` is
/// `DWMWA_EXTENDED_FRAME_BOUNDS`. A frame the size of `outer` has the visible
/// rectangle at their offset; a frame already the size of `visible` is all visible.
/// `None` means the frame matches neither, which happens for the frame or two after a
/// resize, before a frame of the new size arrives.
pub(crate) fn visible_region(frame_width: u32, frame_height: u32, outer: PxRect, visible: PxRect) -> Option<[u32; 4]> {
    let near = |frame: u32, size: i32| size > 0 && (i64::from(frame) - i64::from(size)).abs() <= 1;
    if near(frame_width, outer.width()) && near(frame_height, outer.height()) {
        let x = (visible.left - outer.left).max(0) as u32;
        let y = (visible.top - outer.top).max(0) as u32;
        let width = (visible.width().max(0) as u32).min(frame_width.saturating_sub(x));
        let height = (visible.height().max(0) as u32).min(frame_height.saturating_sub(y));
        return (width > 0 && height > 0).then_some([x, y, width, height]);
    }
    if near(frame_width, visible.width()) && near(frame_height, visible.height()) {
        return Some([0, 0, frame_width, frame_height]);
    }
    None
}

#[cfg(target_os = "windows")]
mod wgc {
    use super::{image_stem, visible_region, PxRect};
    use crate::pixels::{
        bgra_crop_to_rgba, bgra_crop_to_rgba_straight, box_downscale, crop_pixels, fit_within, unpremultiply,
    };
    use crate::win_rules::{hex_handle, listable, owner_hides, parse_hex_handle, WindowMeta};
    use crate::{
        crop_rect, elapsed_ms, Capabilities, CaptureBackend, CaptureError, CaptureRequest, Crop, Frame, FrameInfo,
        Platform, Rect, Result, Source, SourceId,
    };
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    use super::CaptureBorder;
    use ::windows::core::{Interface, BOOL, PWSTR};
    use ::windows::Graphics::Capture::{GraphicsCaptureAccess, GraphicsCaptureAccessKind};
    use ::windows::Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus;
    use ::windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, TRUE};
    use ::windows::Win32::Graphics::Direct3D11::{
        ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use ::windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
    use ::windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
    use ::windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
    use ::windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use ::windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE, GW_OWNER,
    };
    use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
    use windows_capture::frame::Frame as WgcFrame;
    use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
    use windows_capture::monitor::Monitor;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
        SecondaryWindowSettings, Settings,
    };
    use windows_capture::window::Window;

    /// Longest a caller waits for a session to stop before leaving it behind (#49).
    /// A healthy stop takes a few milliseconds.
    const STOP_WAIT: Duration = Duration::from_secs(2);
    /// Longest a caller waits for a session to start (#49). A healthy start is well under a
    /// second, even on a slow VM.
    const START_WAIT: Duration = Duration::from_secs(5);
    /// A session nobody has captured from for this long is stopped.
    const SESSION_IDLE: Duration = Duration::from_secs(30);
    /// Sessions kept at once: the selected source, plus one the user is looking at.
    const MAX_SESSIONS: usize = 2;
    /// WGC delivers a session's first frame as soon as it starts.
    const FIRST_FRAME_WAIT: Duration = Duration::from_millis(500);
    /// Fastest a session delivers frames (20 per second, as on macOS). WGC sends
    /// nothing while the source is still, so this only bounds staleness.
    const FRAME_INTERVAL: Duration = Duration::from_millis(50);
    /// Bound allocation and PNG preview size, as macOS does.
    const MAX_PIXELS: u64 = 64_000_000;

    const PIXEL_FORMAT: &str = "RGBA8 straight alpha, top-left rows";
    const COLOR_SPACE: &str = "Display native (SDR; no embedded ICC profile)";

    fn native_error(e: impl ToString) -> CaptureError {
        CaptureError::new("native", e)
    }
    fn stale_source() -> CaptureError {
        CaptureError::new("stale_source", "Source has closed or disconnected. Refresh sources and select again.")
    }
    /// Same code and wording family as macOS's minimized/off-Space window, so the app
    /// reports it the same way ("gone:").
    fn minimized() -> CaptureError {
        CaptureError::new(
            "unavailable",
            "Window is minimized; restore it before capturing. Occluded on-screen windows are supported.",
        )
    }

    // ----- Win32 lookups -------------------------------------------------------------

    fn hwnd(raw: usize) -> HWND {
        HWND(raw as *mut c_void)
    }
    fn px(r: RECT) -> PxRect {
        PxRect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
    fn window_pid(h: HWND) -> u32 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    }
    fn window_text(h: HWND) -> String {
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(h, &mut buf) };
        String::from_utf16_lossy(&buf[..n.clamp(0, buf.len() as i32) as usize])
    }
    fn class_name(h: HWND) -> String {
        let mut buf = [0u16; 256];
        let n = unsafe { GetClassNameW(h, &mut buf) };
        String::from_utf16_lossy(&buf[..n.clamp(0, buf.len() as i32) as usize])
    }
    /// `GetWindowRect`: invisible resize borders included.
    fn outer_rect(h: HWND) -> Option<PxRect> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r) }.ok()?;
        Some(px(r))
    }
    /// `DWMWA_EXTENDED_FRAME_BOUNDS`: the visible frame, always physical pixels.
    fn visible_rect(h: HWND) -> Option<PxRect> {
        let mut r = RECT::default();
        unsafe {
            DwmGetWindowAttribute(
                h,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut r as *mut RECT as *mut c_void,
                std::mem::size_of::<RECT>() as u32,
            )
        }
        .ok()?;
        Some(px(r))
    }
    fn is_cloaked(h: HWND) -> bool {
        let mut cloaked = 0u32;
        unsafe {
            DwmGetWindowAttribute(
                h,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                std::mem::size_of::<u32>() as u32,
            )
        }
        .is_ok()
            && cloaked != 0
    }
    /// Owned by a window on screen: a dialog or popup of it (`win_rules::owner_hides`).
    fn has_owner(h: HWND) -> bool {
        unsafe { GetWindow(h, GW_OWNER) }.is_ok_and(|owner| {
            let size = visible_rect(owner).or_else(|| outer_rect(owner));
            !owner.is_invalid()
                && owner_hides(
                    unsafe { IsWindowVisible(owner) }.as_bool(),
                    size.map_or(0., |r| f64::from(r.width())),
                    size.map_or(0., |r| f64::from(r.height())),
                )
        })
    }
    fn process_stem(pid: u32) -> Option<String> {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let named =
            unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size) };
        let _ = unsafe { CloseHandle(process) };
        named.ok()?;
        image_stem(&String::from_utf16_lossy(&buf[..size as usize]))
    }

    unsafe extern "system" fn collect_window(h: HWND, data: LPARAM) -> BOOL {
        let found = unsafe { &mut *(data.0 as *mut Vec<usize>) };
        found.push(h.0 as usize);
        TRUE
    }
    /// Every top-level window, front to back.
    fn top_level_windows() -> Result<Vec<usize>> {
        let mut found: Vec<usize> = Vec::new();
        unsafe { EnumWindows(Some(collect_window), LPARAM(&mut found as *mut Vec<usize> as isize)) }
            .map_err(native_error)?;
        Ok(found)
    }

    fn monitors() -> Result<Vec<usize>> {
        Ok(Monitor::enumerate().map_err(native_error)?.iter().map(|m| m.as_raw_hmonitor() as usize).collect())
    }
    /// The monitor's rectangle in physical virtual-screen pixels.
    fn monitor_rect(raw: usize) -> Option<PxRect> {
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe { GetMonitorInfoW(HMONITOR(raw as *mut c_void), &mut info) }.as_bool().then(|| px(info.rcMonitor))
    }

    fn window_source(raw: usize, own_pid: u32) -> Option<Source> {
        let h = hwnd(raw);
        let visible = unsafe { IsWindowVisible(h) }.as_bool();
        if !visible {
            return None;
        }
        let title = window_text(h);
        let class = class_name(h);
        let minimized = unsafe { IsIconic(h) }.as_bool();
        let bounds = visible_rect(h).or_else(|| outer_rect(h))?;
        let pid = window_pid(h);
        let meta = WindowMeta {
            visible,
            iconic: minimized,
            cloaked: is_cloaked(h),
            has_owner: has_owner(h),
            tool_window: false,
            app_window: false,
            title_nonempty: !title.trim().is_empty(),
            class_name: &class,
            pid,
            own_pid,
            width: f64::from(bounds.width()),
            height: f64::from(bounds.height()),
        }
        .with_ex_style(unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32);
        if !listable(&meta) {
            return None;
        }
        Some(Source {
            id: SourceId::window(Platform::Windows, hex_handle(raw), pid).to_string(),
            kind: "window",
            name: title,
            app: process_stem(pid),
            // A minimized window's rectangle is the iconic placeholder, not where it
            // will be: say nothing rather than something wrong.
            bounds: (!minimized).then(|| bounds.to_rect()),
            on_screen: Some(!minimized),
        })
    }

    fn display_source(index: usize, raw: usize) -> Option<Source> {
        let bounds = monitor_rect(raw)?;
        let name = Monitor::from_raw_hmonitor(raw as *mut c_void).name().ok().filter(|n| !n.trim().is_empty());
        Some(Source {
            id: SourceId::display(Platform::Windows, hex_handle(raw)).to_string(),
            kind: "display",
            name: match name {
                Some(n) => format!("Display {} ({n})", index + 1),
                None => format!("Display {}", index + 1),
            },
            app: None,
            bounds: Some(bounds.to_rect()),
            on_screen: Some(true),
        })
    }

    // ----- Targets ------------------------------------------------------------------

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Target {
        Window { hwnd: usize, pid: u32 },
        Display { hmonitor: usize },
    }

    fn parse_target(id: &str) -> Result<Target> {
        let parsed = SourceId::parse(id).filter(|p| p.platform() == Platform::Windows).ok_or_else(stale_source)?;
        let raw = parse_hex_handle(parsed.handle()).ok_or_else(stale_source)?;
        Ok(match parsed {
            SourceId::Display { .. } => Target::Display { hmonitor: raw },
            SourceId::Window { pid, .. } => Target::Window { hwnd: raw, pid: pid.ok_or_else(stale_source)? },
        })
    }

    /// Whether the target still exists and can deliver pixels now.
    ///
    /// Handles are reused: a window id names the window only while the same process
    /// still owns that `HWND`, and a display id only while that monitor is attached.
    fn check_target(target: Target) -> Result<()> {
        match target {
            Target::Window { hwnd: raw, pid } => {
                let h = hwnd(raw);
                if !unsafe { IsWindow(Some(h)) }.as_bool() || window_pid(h) != pid {
                    return Err(stale_source());
                }
                if unsafe { IsIconic(h) }.as_bool() {
                    return Err(minimized());
                }
                // On another virtual desktop: Windows Graphics Capture would wait out its
                // timeout for frames DWM is not composing.
                if is_cloaked(h) {
                    return Err(CaptureError::new(
                        "unavailable",
                        "Window is on another desktop; switch to that desktop to read it.",
                    ));
                }
            }
            Target::Display { hmonitor } => {
                if monitor_rect(hmonitor).is_none() {
                    return Err(stale_source());
                }
            }
        }
        Ok(())
    }

    // ----- Sessions -----------------------------------------------------------------

    /// A premultiplied full frame or a straight-alpha display crop.
    struct LatestFrame {
        pixels: Vec<u8>,
        crop: Option<[u32; 4]>, // width and height below always describe the full texture
        width: u32,
        height: u32,
        /// Increases by one per frame; the first is 1.
        generation: u64,
    }

    /// The newest frame as WGC delivered it, copied on the GPU into a texture the CPU
    /// can map. Reading it back and converting it waits for a capture that asks: a
    /// game presenting 20 frames a second would otherwise cost a full readback and
    /// conversion each (about a CPU core at 6880×2880, #40) for frames nobody reads.
    struct GpuFrame {
        texture: ID3D11Texture2D,
        context: ID3D11DeviceContext,
        width: u32,
        height: u32,
        generation: u64,
    }

    // SAFETY: the texture is only touched under `Slot::frames`, and the device's
    // immediate context is multithread-protected before a frame is kept on the GPU
    // (`Handler::protected`), so the capture thread may map it.
    unsafe impl Send for GpuFrame {}

    impl GpuFrame {
        fn read_crop(&self, crop: Option<[u32; 4]>) -> Option<LatestFrame> {
            let (width, height) = (self.width, self.height);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                self.context.Map(&self.texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).ok()?;
            }
            // Mapped staging textures pad rows to the driver's pitch.
            let stride = mapped.RowPitch as usize;
            let row_bytes = width as usize * 4;
            let pixels = (stride >= row_bytes && !mapped.pData.is_null()).then(|| {
                let len = stride * (height as usize - 1) + row_bytes;
                let raw = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, len) };
                match crop {
                    Some(rect) => bgra_crop_to_rgba_straight(raw, stride, rect),
                    None => bgra_crop_to_rgba(raw, stride, [0, 0, width, height]),
                }
            });
            unsafe { self.context.Unmap(&self.texture, 0) };
            Some(LatestFrame { pixels: pixels?, crop, width, height, generation: self.generation })
        }
    }

    fn staging_texture(
        device: &ID3D11Device,
        source: &D3D11_TEXTURE2D_DESC,
    ) -> ::windows::core::Result<Option<ID3D11Texture2D>> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: source.Width,
            Height: source.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: source.Format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        Ok(texture)
    }

    #[derive(Default)]
    struct Frames {
        gpu: Option<GpuFrame>,
        /// The last frame read back, reused until a newer one arrives.
        latest: Option<Arc<LatestFrame>>,
    }

    impl Frames {
        fn newest(&self) -> u64 {
            self.gpu.as_ref().map(|g| g.generation).max(self.latest.as_ref().map(|f| f.generation)).unwrap_or(0)
        }
        /// Resolve display crops before conversion. The premultiplied full frame
        /// remains available for thumbnails and different crops of one generation.
        fn resolve(&mut self, display_crop: Option<Crop>) -> Option<Arc<LatestFrame>> {
            if let Some(gpu) = &self.gpu {
                let requested = display_crop
                    .and_then(|c| crop_rect(Some(c), gpu.width, gpu.height).ok())
                    .filter(|r| *r != [0, 0, gpu.width, gpu.height]);
                let same = self.latest.as_ref().filter(|f| f.generation == gpu.generation);
                if let Some(frame) = same {
                    if frame.crop.is_none() || frame.crop == requested {
                        return Some(frame.clone());
                    }
                }
                // A second rectangle (including a thumbnail) needs the whole
                // premultiplied frame. Never serve a different crop on map failure.
                let crop = if same.is_some() { None } else { requested };
                if let Some(frame) = gpu.read_crop(crop) {
                    self.latest = Some(Arc::new(frame));
                }
            }
            self.latest
                .as_ref()
                .filter(|f| {
                    f.crop.is_none_or(|rect| {
                        display_crop.is_some() && crop_rect(display_crop, f.width, f.height).ok() == Some(rect)
                    })
                })
                .cloned()
        }
    }

    #[test]
    fn cached_display_crop_is_never_used_for_another_region_or_straightened_twice() {
        let pixels = vec![100, 80, 20, 128];
        let mut frames = Frames {
            gpu: None,
            latest: Some(Arc::new(LatestFrame {
                width: 3,
                height: 2,
                pixels: pixels.clone(),
                crop: Some([1, 1, 1, 1]),
                generation: 1,
            })),
        };
        let crop = Crop { x: 2, y: 2, width: 2, height: 2, reference_width: 6, reference_height: 4 };
        assert!(frames.resolve(None).is_none());
        assert!(frames.resolve(Some(Crop { x: 0, ..crop })).is_none());
        let located =
            Located { frame: frames.resolve(Some(crop)).unwrap(), region: [0, 0, 3, 2], bounds: None, matched: true };
        let timings = Timings { start: Instant::now(), resolve_ms: 0.0, acquisition_ms: 0.0 };
        let result = compose("display", &located, Some(crop), None, timings).unwrap();
        assert_eq!(result.info.crop_pixels, [1, 1, 1, 1]);
        assert_eq!(result.pixels, pixels);
    }

    /// What a session's handler shares with captures and with its idle timer.
    #[derive(Default)]
    struct Slot {
        frames: Mutex<Frames>,
        arrived: Condvar,
        generation: AtomicU64,
        /// The session has stopped, failed, or its item closed: nothing more comes.
        ended: AtomicBool,
        /// The item itself closed (window destroyed, monitor detached).
        closed: AtomicBool,
        used: Mutex<Option<Instant>>,
    }

    impl Slot {
        fn touch(&self) {
            *self.used.lock().unwrap() = Some(Instant::now());
        }
        fn idle_for(&self) -> Duration {
            self.used.lock().unwrap().map_or(Duration::ZERO, |at| at.elapsed())
        }
        fn end(&self) {
            self.ended.store(true, Ordering::SeqCst);
            self.arrived.notify_all();
        }
        /// The newest frame newer than generation `after`, waiting up to `limit`.
        fn wait_newer(&self, after: u64, limit: Duration, display_crop: Option<Crop>) -> Option<Arc<LatestFrame>> {
            let frames = self.frames.lock().unwrap();
            let (mut frames, _) = self
                .arrived
                .wait_timeout_while(frames, limit, |frames| {
                    frames.newest() <= after && !self.ended.load(Ordering::SeqCst)
                })
                .unwrap();
            frames.resolve(display_crop).filter(|f| f.generation > after)
        }
        fn current(&self) -> Option<Arc<LatestFrame>> {
            self.frames.lock().unwrap().resolve(None)
        }
    }

    /// Runs on the session's own thread (windows-capture's message loop).
    struct Handler {
        slot: Arc<Slot>,
        /// The immediate context is multithread-protected, so frames may stay on the
        /// GPU for the capture thread to map. Without it (it never fails on the
        /// Windows versions WGC runs on), each frame is read back here as before.
        protected: Option<bool>,
    }

    impl GraphicsCaptureApiHandler for Handler {
        type Flags = Arc<Slot>;
        type Error = String;

        fn new(ctx: Context<Self::Flags>) -> std::result::Result<Self, Self::Error> {
            Ok(Self { slot: ctx.flags, protected: None })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut WgcFrame,
            _control: InternalCaptureControl,
        ) -> std::result::Result<(), Self::Error> {
            let (width, height) = (frame.width(), frame.height());
            if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
                return Ok(());
            }
            let context = frame.device_context();
            let protected = *self.protected.get_or_insert_with(|| {
                context.cast::<ID3D11Multithread>().map(|m| unsafe { m.SetMultithreadProtected(true) }).is_ok()
            });
            {
                let mut frames = self.slot.frames.lock().unwrap();
                // One staging texture per session, replaced when the source resizes.
                let reuse = frames.gpu.take().filter(|g| (g.width, g.height) == (width, height)).map(|g| g.texture);
                let texture = match reuse {
                    Some(texture) => texture,
                    None => match staging_texture(frame.device(), frame.desc()) {
                        Ok(Some(texture)) => texture,
                        Ok(None) => return Ok(()),
                        Err(e) => return Err(e.to_string()),
                    },
                };
                unsafe { context.CopyResource(&texture, frame.as_raw_texture()) };
                let generation = self.slot.generation.fetch_add(1, Ordering::SeqCst) + 1;
                frames.gpu = Some(GpuFrame { texture, context: context.clone(), width, height, generation });
                if !protected {
                    frames.resolve(None);
                }
            }
            self.slot.arrived.notify_all();
            Ok(())
        }

        fn on_closed(&mut self) -> std::result::Result<(), Self::Error> {
            self.slot.closed.store(true, Ordering::SeqCst);
            self.slot.end();
            Ok(())
        }
    }

    type Control = CaptureControl<Handler, String>;

    /// One running capture session.
    struct Session {
        slot: Arc<Slot>,
        control: Arc<Mutex<Option<Control>>>,
    }

    impl Session {
        fn alive(&self) -> bool {
            !self.slot.ended.load(Ordering::SeqCst)
                && self.control.lock().unwrap().as_ref().is_some_and(|c| !c.is_finished())
        }
        fn stop(&self) {
            stop_control(&self.slot, &self.control);
        }
    }

    fn stop_control(slot: &Slot, control: &Mutex<Option<Control>>) {
        slot.end();
        // Take it out first: `stop` joins the session thread.
        let taken = control.lock().unwrap().take();
        if let Some(control) = taken {
            // The join can wedge inside Windows (#49); don't let it hold the backend.
            let stopped = super::finish_within(STOP_WAIT, move || {
                let _ = control.stop();
            });
            if !stopped {
                crate::diagnostic(serde_json::json!({
                    "check": "windows-capture-stop-timeout",
                    "waitedMs": STOP_WAIT.as_millis() as u64,
                }));
            }
        }
    }

    fn start_session(target: Target) -> Result<Session> {
        let slot = Arc::new(Slot::default());
        slot.touch();
        // Starting waits on Windows' capture server, which can wedge (#49): bounded, so
        // the caller (holding the backend's lock) isn't stuck behind it.
        let flags = slot.clone();
        let started = super::within(
            START_WAIT,
            move || start_control(target, flags),
            |late| {
                // It started after all, with nobody to use it.
                if let Ok(control) = late {
                    let _ = control.stop();
                }
            },
        );
        let Some(started) = started else {
            crate::diagnostic(serde_json::json!({
                "check": "windows-capture-start-timeout",
                "waitedMs": START_WAIT.as_millis() as u64,
            }));
            return Err(native_error(format!(
                "Windows did not start capturing within {} s; retry",
                START_WAIT.as_secs()
            )));
        };
        let control = Arc::new(Mutex::new(Some(started.map_err(native_error)?)));

        // Stop the session once nobody has captured from it for a while, or reap it
        // once it has ended on its own (closed item, lost device). The timer holds the
        // session itself, so this runs even if the backend is never called again.
        let (timer_slot, timer_control) = (slot.clone(), control.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            let finished = timer_control.lock().unwrap().as_ref().is_none_or(|c| c.is_finished());
            if finished || timer_slot.ended.load(Ordering::SeqCst) || timer_slot.idle_for() > SESSION_IDLE {
                stop_control(&timer_slot, &timer_control);
                return;
            }
        });
        Ok(Session { slot, control })
    }

    /// Starts the WGC session itself, on a thread `start_session` waits on.
    fn start_control(target: Target, slot: Arc<Slot>) -> std::result::Result<Control, String> {
        // Older Windows 10 builds lack these properties; the library refuses a
        // non-default setting it cannot apply, so ask before setting either.
        let cursor = if GraphicsCaptureApi::is_cursor_settings_supported().unwrap_or(false) {
            CursorCaptureSettings::WithoutCursor
        } else {
            CursorCaptureSettings::Default
        };
        let interval = if GraphicsCaptureApi::is_minimum_update_interval_supported().unwrap_or(false) {
            MinimumUpdateIntervalSettings::Custom(FRAME_INTERVAL)
        } else {
            MinimumUpdateIntervalSettings::Default
        };
        // Asked per session, so turning the setting on takes effect on the next one.
        let border = if capture_border() == CaptureBorder::Hidden {
            DrawBorderSettings::WithoutBorder
        } else {
            DrawBorderSettings::Default
        };
        match target {
            Target::Window { hwnd: raw, .. } => Handler::start_free_threaded(Settings::new(
                Window::from_raw_hwnd(raw as *mut c_void),
                cursor,
                border,
                SecondaryWindowSettings::Default,
                interval,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                slot,
            )),
            Target::Display { hmonitor } => Handler::start_free_threaded(Settings::new(
                Monitor::from_raw_hmonitor(hmonitor as *mut c_void),
                cursor,
                border,
                SecondaryWindowSettings::Default,
                interval,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                slot,
            )),
        }
        .map_err(|e| e.to_string())
    }

    /// The newest frame and the part of it that is the source, with its bounds.
    struct Located {
        frame: Arc<LatestFrame>,
        /// `[x, y, w, h]` of the visible source inside `frame`.
        region: [u32; 4],
        bounds: Option<Rect>,
        /// False when the frame is the size of neither the window nor its visible frame: one
        /// from before a resize, labelled with where the window is now (best effort).
        matched: bool,
    }

    fn locate(target: Target, slot: &Slot, frame: Arc<LatestFrame>) -> Located {
        match target {
            Target::Display { hmonitor } => Located {
                region: [0, 0, frame.width, frame.height],
                bounds: monitor_rect(hmonitor).map(PxRect::to_rect),
                frame,
                matched: true,
            },
            Target::Window { hwnd: raw, .. } => {
                let h = hwnd(raw);
                let mut frame = frame;
                for attempt in 0..2 {
                    let (Some(outer), Some(visible)) = (outer_rect(h), visible_rect(h)) else {
                        break;
                    };
                    if let Some(region) = visible_region(frame.width, frame.height, outer, visible) {
                        return Located { frame, region, bounds: Some(visible.to_rect()), matched: true };
                    }
                    // Just resized: the newest frame predates the new size. A window that keeps
                    // drawing sends one of the new size soon, so wait once. One that does not
                    // (a still page) never does: windows-capture recreates its pool on the
                    // frame that reports the new size and drops that frame, so the caller
                    // restarts the session instead (`matched: false`).
                    if attempt == 0 {
                        match slot.wait_newer(frame.generation, FIRST_FRAME_WAIT, None) {
                            Some(newer) => frame = newer,
                            None => break,
                        }
                    }
                }
                // Best effort: the whole frame, labelled with where the window is.
                Located {
                    region: [0, 0, frame.width, frame.height],
                    bounds: visible_rect(h).or_else(|| outer_rect(h)).map(PxRect::to_rect),
                    frame,
                    matched: false,
                }
            }
        }
    }

    struct Timings {
        start: Instant,
        resolve_ms: f64,
        acquisition_ms: f64,
    }

    /// Crop (relative to the visible source), optionally shrink so the longest edge
    /// is at most `edge`, and convert to straight alpha.
    fn compose(
        source_id: &str,
        located: &Located,
        crop: Option<Crop>,
        edge: Option<u32>,
        timings: Timings,
    ) -> Result<Frame> {
        let [rx, ry, rw, rh] = located.region;
        if rw == 0 || rh == 0 || u64::from(rw) * u64::from(rh) > MAX_PIXELS {
            return Err(CaptureError::new("dimensions", "Invalid or larger than 64 megapixel source"));
        }
        let crop = crop_rect(crop, rw, rh)?;
        let copying = Instant::now();
        let frame = &located.frame;
        let absolute = [rx + crop[0], ry + crop[1], crop[2], crop[3]];
        let mut pixels = if frame.crop == Some(absolute) || absolute == [0, 0, frame.width, frame.height] {
            frame.pixels.clone()
        } else {
            crop_pixels(&frame.pixels, frame.width, absolute)
        };
        let (mut info_crop, mut full, mut scale) = (crop, (rw, rh), 1.0);
        if let Some(edge) = edge {
            let (w, h) = fit_within(crop[2], crop[3], edge);
            if (w, h) != (crop[2], crop[3]) {
                // Average premultiplied pixels, then unpremultiply: the right order.
                pixels = box_downscale(&pixels, crop[2], crop[3], w, h);
            }
            scale = f64::from(w) / f64::from(rw);
            info_crop = [0, 0, w, h];
            full = (w, h);
        }
        // WGC's BGRA8 surfaces are premultiplied. PNG and OCR expect straight alpha.
        if frame.crop.is_none() {
            unpremultiply(&mut pixels);
        }
        let [_, _, w, h] = info_crop;
        Ok(Frame {
            info: FrameInfo {
                source_id: source_id.to_string(),
                width: w,
                height: h,
                stride: w as usize * 4,
                full_width: full.0,
                full_height: full.1,
                crop_pixels: info_crop,
                scale_factor: scale,
                source_bounds: located.bounds,
                pixel_format: PIXEL_FORMAT,
                color_space: COLOR_SPACE,
                resolve_ms: timings.resolve_ms,
                acquisition_ms: timings.acquisition_ms,
                pixels_ms: elapsed_ms(copying),
                total_ms: elapsed_ms(timings.start),
            },
            pixels,
        })
    }

    fn no_frame(target: Target, slot: &Slot) -> CaptureError {
        if slot.closed.load(Ordering::SeqCst) {
            return stale_source();
        }
        match target {
            Target::Window { .. } => CaptureError::new(
                "unavailable",
                "Window produced no image; it may be hidden or on another desktop. Bring it into view before capturing.",
            ),
            Target::Display { .. } => native_error("Display produced no image in time; retry"),
        }
    }

    pub struct WgcCapture {
        sessions: HashMap<String, Session>,
    }

    impl WgcCapture {
        pub fn new() -> Self {
            Self { sessions: HashMap::new() }
        }

        fn drop_session(&mut self, source_id: &str) {
            if let Some(session) = self.sessions.remove(source_id) {
                session.stop();
            }
        }

        /// Make room for one more session, stopping the one used longest ago.
        fn evict_for_new_session(&mut self) {
            let dead: Vec<_> = self.sessions.iter().filter(|(_, s)| !s.alive()).map(|(id, _)| id.clone()).collect();
            for id in dead {
                self.drop_session(&id);
            }
            while self.sessions.len() >= MAX_SESSIONS {
                let oldest = self.sessions.iter().max_by_key(|(_, s)| s.slot.idle_for()).map(|(id, _)| id.clone());
                match oldest {
                    Some(id) => self.drop_session(&id),
                    None => break,
                }
            }
        }

        /// The running session for a source, started (or restarted) if need be.
        fn session(&mut self, source_id: &str, target: Target) -> Result<Arc<Slot>> {
            if self.sessions.get(source_id).is_some_and(|s| !s.alive()) {
                self.drop_session(source_id);
            }
            if !self.sessions.contains_key(source_id) {
                self.evict_for_new_session();
                let session = start_session(target)?;
                self.sessions.insert(source_id.to_string(), session);
            }
            let slot = self.sessions[source_id].slot.clone();
            slot.touch();
            Ok(slot)
        }
    }

    impl Default for WgcCapture {
        fn default() -> Self {
            Self::new()
        }
    }

    /// Whether captures can hide the yellow border. A query: Windows shows no prompt for
    /// borderless access, it answers from the Screenshot borders settings page, so this is
    /// safe to poll.
    pub fn capture_border() -> CaptureBorder {
        if !GraphicsCaptureApi::is_border_settings_supported().unwrap_or(false) {
            return CaptureBorder::Unsupported;
        }
        let status =
            GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).and_then(|op| op.join());
        match status {
            Ok(AppCapabilityAccessStatus::Allowed) => CaptureBorder::Hidden,
            Ok(_) => CaptureBorder::Denied,
            // `GraphicsCaptureAccess` arrived with the border property; a build that has
            // one without the other cannot hide it.
            Err(_) => CaptureBorder::Unsupported,
        }
    }

    impl CaptureBackend for WgcCapture {
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                backend: "windows-graphics-capture",
                enumeration: true,
                system_picker_required: false,
                retained_session: true,
            }
        }
        fn permission(&self) -> &'static str {
            // Desktop apps need no OS consent for WGC capture.
            "granted"
        }
        fn request_permission(&self) -> bool {
            true
        }
        fn enumerate(&mut self) -> Result<Vec<Source>> {
            let own_pid = std::process::id();
            let mut result: Vec<_> =
                monitors()?.into_iter().enumerate().filter_map(|(i, raw)| display_source(i, raw)).collect();
            result.extend(top_level_windows()?.into_iter().filter_map(|raw| window_source(raw, own_pid)));
            Ok(result)
        }
        fn capture(&mut self, request: &CaptureRequest) -> Result<Frame> {
            let start = Instant::now();
            let target = parse_target(&request.source_id)?;
            // A minimized window keeps its session (and last frame) so restoring it
            // resumes at once, but reports itself unavailable meanwhile, as macOS does.
            if let Err(error) = check_target(target) {
                if error.code == "stale_source" {
                    self.drop_session(&request.source_id);
                }
                return Err(error);
            }
            let slot = self.session(&request.source_id, target)?;
            let resolve_ms = elapsed_ms(start);
            let acquisition = Instant::now();
            // Window crops need the visible DWM offset, known only after locate.
            let display_crop = match target {
                Target::Display { .. } => request.crop,
                Target::Window { .. } => None,
            };
            let frame = slot.wait_newer(0, FIRST_FRAME_WAIT, display_crop).ok_or_else(|| no_frame(target, &slot))?;
            let mut located = locate(target, &slot, frame);
            if !located.matched {
                // Still the size from before a resize (`locate`): a window that went full
                // screen and then stopped drawing never sends a frame of its new size. A new
                // session is created at the window's current size and sends its first frame at
                // once, redraw or not.
                self.drop_session(&request.source_id);
                let slot = self.session(&request.source_id, target)?;
                if let Some(frame) = slot.wait_newer(0, FIRST_FRAME_WAIT, None) {
                    let fresh = locate(target, &slot, frame);
                    crate::diagnostic(serde_json::json!({
                        "check": "windows-capture-resize-restart",
                        "matched": fresh.matched,
                        "frame": [fresh.frame.width, fresh.frame.height],
                    }));
                    located = fresh;
                }
            }
            compose(
                &request.source_id,
                &located,
                request.crop,
                None,
                Timings { start, resolve_ms, acquisition_ms: elapsed_ms(acquisition) },
            )
        }
        fn thumbnail(&mut self, source_id: &str, edge: u32) -> Result<Frame> {
            let start = Instant::now();
            let target = parse_target(source_id)?;
            check_target(target)?;
            let resolve_ms = elapsed_ms(start);
            let acquisition = Instant::now();
            // Reuse a running session's frame without touching it: a thumbnail must
            // not keep a session alive, nor evict the one the user selected.
            let running = self
                .sessions
                .get(source_id)
                .filter(|s| s.alive())
                .and_then(|s| s.slot.current().map(|f| (s.slot.clone(), f)));
            let located = match running {
                Some((slot, frame)) => locate(target, &slot, frame),
                None => {
                    let session = start_session(target)?;
                    let frame = session.slot.wait_newer(0, FIRST_FRAME_WAIT, None);
                    let located = frame.map(|f| locate(target, &session.slot, f));
                    let error = located.is_none().then(|| no_frame(target, &session.slot));
                    session.stop();
                    match (located, error) {
                        (Some(located), _) => located,
                        (None, error) => return Err(error.unwrap_or_else(stale_source)),
                    }
                }
            };
            compose(
                source_id,
                &located,
                None,
                Some(edge.max(1)),
                Timings { start, resolve_ms, acquisition_ms: elapsed_ms(acquisition) },
            )
        }
        fn close(&mut self) {
            for (_, session) in self.sessions.drain() {
                session.stop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn work_that_finishes_in_time_is_reported_finished() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let ran = std::sync::Arc::new(AtomicBool::new(false));
        let flag = ran.clone();
        assert!(finish_within(Duration::from_secs(5), move || {
            flag.store(true, Ordering::SeqCst);
        }));
        assert!(ran.load(Ordering::SeqCst));
    }

    #[test]
    fn work_that_panics_counts_as_finished() {
        let stop = || panic!("stop failed");
        assert!(finish_within(Duration::from_secs(5), stop));
    }

    #[test]
    fn a_wedged_stop_is_left_behind_instead_of_blocking_the_caller() {
        // Stands in for a session thread stuck in `GraphicsCaptureSession::Close`.
        let (release, wedged) = std::sync::mpsc::channel::<()>();
        let started = std::time::Instant::now();
        assert!(!finish_within(Duration::from_millis(100), move || {
            let _ = wedged.recv();
        }));
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(release);
    }

    #[test]
    fn a_start_in_time_hands_its_value_back() {
        let started = within(Duration::from_secs(5), || 7, |_| panic!("not abandoned"));
        assert_eq!(started, Some(7));
    }

    #[test]
    fn a_start_that_panics_is_none() {
        let work = || -> u32 { panic!("start failed") };
        assert_eq!(within(Duration::from_secs(5), work, |_| ()), None);
    }

    #[test]
    fn a_late_start_is_abandoned_not_leaked() {
        // Stands in for a session that starts once a wedged capture server recovers: the
        // caller has moved on, so the session must reach `abandoned` (which stops it).
        let (release, wedged) = std::sync::mpsc::channel::<()>();
        let (stopped, late) = std::sync::mpsc::channel::<u32>();
        let started = std::time::Instant::now();
        let result = within(
            Duration::from_millis(100),
            move || {
                let _ = wedged.recv();
                42
            },
            move |value| {
                let _ = stopped.send(value);
            },
        );
        assert_eq!(result, None);
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(release);
        assert_eq!(late.recv_timeout(Duration::from_secs(5)), Ok(42));
    }

    #[test]
    fn process_image_stems() {
        assert_eq!(image_stem(r"C:\Games\Novel\vn.exe").as_deref(), Some("vn"));
        assert_eq!(image_stem(r"C:\Program Files\App\my.app.exe").as_deref(), Some("my.app"));
        assert_eq!(image_stem("noext").as_deref(), Some("noext"));
        assert_eq!(image_stem(r"C:\dir\.hidden").as_deref(), Some(".hidden"));
        assert_eq!(image_stem(r"C:\dir\"), None);
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> PxRect {
        PxRect { left, top, right, bottom }
    }

    #[test]
    fn a_frame_with_invisible_borders_is_cut_to_the_visible_rect() {
        // Windows 10/11: 7px invisible borders left, right and bottom; none on top.
        let outer = rect(93, 50, 1307, 777);
        let visible = rect(100, 50, 1300, 770);
        assert_eq!(visible_region(1214, 727, outer, visible), Some([7, 0, 1200, 720]));
    }

    #[test]
    fn negative_origins_on_a_left_monitor_keep_the_same_offsets() {
        let outer = rect(-1927, -10, -713, 717);
        let visible = rect(-1920, -10, -720, 710);
        assert_eq!(visible_region(1214, 727, outer, visible), Some([7, 0, 1200, 720]));
    }

    #[test]
    fn a_frame_already_the_visible_size_is_used_whole() {
        let outer = rect(93, 50, 1307, 777);
        let visible = rect(100, 50, 1300, 770);
        assert_eq!(visible_region(1200, 720, outer, visible), Some([0, 0, 1200, 720]));
        // Borderless windows: both rectangles agree.
        let same = rect(0, 0, 800, 600);
        assert_eq!(visible_region(800, 600, same, same), Some([0, 0, 800, 600]));
    }

    #[test]
    fn a_stale_frame_from_before_a_resize_matches_nothing() {
        let outer = rect(93, 50, 1607, 977);
        let visible = rect(100, 50, 1600, 970);
        assert_eq!(visible_region(1214, 727, outer, visible), None);
    }

    #[test]
    fn the_visible_region_never_reaches_outside_the_frame() {
        // Off-by-one frame (rounding at fractional DPI) still yields an in-bounds rect.
        let outer = rect(0, 0, 1214, 727);
        let visible = rect(7, 0, 1207, 720);
        let [x, y, w, h] = visible_region(1213, 726, outer, visible).unwrap();
        assert!(x + w <= 1213 && y + h <= 726);
    }
}

/// Prints what this machine answers. `cargo test --lib border_probe -- --ignored --nocapture`
#[cfg(all(test, target_os = "windows"))]
#[test]
#[ignore]
fn border_probe() {
    eprintln!("capture border: {:?}", capture_border());
}

/// Starts and stops real WGC sessions and prints how long each stop took (#49).
/// Read-only: thumbnails of a display and a few windows, one retained capture, then
/// `close`. `cargo test --lib session_stop_probe -- --ignored --nocapture`
#[cfg(all(test, target_os = "windows"))]
#[test]
#[ignore]
fn session_stop_probe() {
    use crate::{CaptureBackend, CaptureRequest};
    use std::time::Instant;
    let mut backend = WgcCapture::new();
    let sources = backend.enumerate().expect("enumerate");
    let display = sources.iter().find(|s| s.kind == "display").expect("display");
    let windows = sources.iter().filter(|s| s.kind == "window").take(4);
    for source in std::iter::once(display).chain(windows) {
        let start = Instant::now();
        let outcome = match backend.thumbnail(&source.id, 320) {
            Ok(f) => format!("{}x{}", f.info.width, f.info.height),
            Err(e) => e.code.to_string(),
        };
        let ms = start.elapsed().as_millis();
        eprintln!("thumbnail {} ({:?}): {outcome} in {ms} ms", source.id, source.name);
    }
    let request = CaptureRequest { source_id: display.id.clone(), crop: None };
    let frame = backend.capture(&request).expect("capture the display");
    eprintln!("capture {}: {}x{}", display.id, frame.info.width, frame.info.height);
    let start = Instant::now();
    backend.close();
    let took = start.elapsed();
    eprintln!("close: {} ms", took.as_millis());
    assert!(took < std::time::Duration::from_secs(3));
}
