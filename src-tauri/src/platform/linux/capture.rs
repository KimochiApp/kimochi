//! Linux has no portable capture-exclusion flag. Suppress annotation surfaces while acquiring pixels.
use kimochi_capture::{Capabilities, CaptureBackend, CaptureError, CaptureRequest, Frame, Result, Source, SourceId};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};

static SUPPRESSED: AtomicBool = AtomicBool::new(false);
static LAST_HIDE: Mutex<Option<Instant>> = Mutex::new(None);
/// Also fence captures when the user/region scheduler has just hidden annotations.
pub fn mark_hidden() {
    *LAST_HIDE.lock().unwrap() = Some(Instant::now());
}

pub fn suppressed() -> bool {
    SUPPRESSED.load(Ordering::SeqCst)
}
// The dictionary pop-up and the ones nested on it (`reader::popover::LEVELS`).
const LABELS: [&str; 7] =
    ["overlay", "popup-host", "reader-popup", "reader-popup-2", "reader-popup-3", "reader-popup-4", "reader-popup-5"];
pub fn annotation_window(label: &str) -> bool {
    LABELS.contains(&label)
}

struct Hidden {
    app: AppHandle,
    visible: Vec<String>,
    after: Option<Instant>,
}
impl Drop for Hidden {
    fn drop(&mut self) {
        let app = self.app.clone();
        let visible = self.visible.clone();
        let (tx, rx) = mpsc::channel();
        if self
            .app
            .run_on_main_thread(move || {
                SUPPRESSED.store(false, Ordering::SeqCst);
                for label in visible {
                    if label == "overlay"
                        && app
                            .try_state::<crate::state::Shared>()
                            .is_some_and(|s| !s.view.lock().unwrap().overlay_visible && !super::region_editing())
                    {
                        continue;
                    }
                    if let Some(window) = app.get_webview_window(&label) {
                        if let Err(error) = super::gamescope::show(&window) {
                            eprintln!("Capture overlay restore ({label}): {error}");
                        }
                    }
                }
                let _ = tx.send(());
            })
            .is_ok()
        {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
    }
}

fn hide(app: &AppHandle) -> Result<Hidden> {
    if super::region_editing() {
        return Err(CaptureError::new("busy", "Finish crop editing before capturing"));
    }
    let handle = app.clone();
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        SUPPRESSED.store(true, Ordering::SeqCst);
        let mut visible = Vec::new();
        let mut error = None;
        for label in LABELS {
            if let Some(window) = handle.get_webview_window(label) {
                if window.is_visible().unwrap_or(false) {
                    if visible.is_empty() {
                        mark_hidden();
                    }
                    visible.push(label.to_string());
                    if let Err(e) = super::gamescope::hide(&window) {
                        error = Some(e.to_string());
                        break;
                    }
                }
            }
        }
        let after = *LAST_HIDE.lock().unwrap();
        if let Err(unsent) = tx.send((visible, error, after)) {
            // The caller timed out; do not hide surfaces after it has already returned.
            SUPPRESSED.store(false, Ordering::SeqCst);
            let (visible, _, _) = unsent.0;
            for label in visible {
                if let Some(window) = handle.get_webview_window(&label) {
                    let _ = super::gamescope::show(&window);
                }
            }
        }
    })
    .map_err(|e| CaptureError::new("native", e.to_string()))?;
    let (visible, error, after) = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| CaptureError::new("native", format!("Overlay hide did not complete: {e}")))?;
    let guard = Hidden { app: app.clone(), visible, after };
    if let Some(error) = error {
        return Err(CaptureError::new("native", error));
    }
    Ok(guard)
}

struct Protected {
    app: AppHandle,
    inner: Box<dyn CaptureBackend>,
    last_geometry: Option<(String, &'static str)>,
}
pub fn protect(app: AppHandle, inner: Box<dyn CaptureBackend>) -> Box<dyn CaptureBackend> {
    Box::new(Protected { app, inner, last_geometry: None })
}
impl Protected {
    // Log transitions, not every observer frame. Never log titles or IPC replies.
    fn geometry(&mut self, frame: &Frame) {
        let info = &frame.info;
        let source = &info.source_id;
        if !SourceId::parse(source).is_some_and(|id| id.is_window()) {
            self.last_geometry = None;
            return;
        }
        let native = super::native::is_source(source);
        let provider = if super::x11_session() {
            "x11-ewmh"
        } else if super::gnome::eligible_popup_session() {
            "gnome-shell"
        } else if native {
            super::native::driver().unwrap_or("wayland")
        } else {
            match super::session().compositor.as_deref() {
                Some("KDE") => "kwin-bridge",
                Some("Hyprland") => "hyprland-ipc",
                Some("niri") => "niri-ipc",
                _ => "portal",
            }
        };
        let reason = if info.source_bounds.is_some() {
            "placed"
        } else if native {
            match super::native::geometry_available(source) {
                Some(false) => "position-or-output-missing",
                None => "inventory-or-window-missing",
                Some(true) => "frame-size-mismatch",
            }
        } else if provider == "gnome-shell" {
            "shell-window-unlinked-or-resized"
        } else if !super::layer::available() {
            "layer-shell-unavailable"
        } else if !super::tracking::available() {
            "compositor-ipc-unavailable"
        } else {
            "no-unique-window-or-stale-frame"
        };
        if self.last_geometry.as_ref().is_some_and(|(id, last)| id == source && *last == reason) {
            return;
        }
        if let Some(service) = self.app.try_state::<crate::state::Shared>() {
            crate::record(
                &self.app,
                &service,
                serde_json::json!({"check":"window-geometry","sourceId":source,
                "provider":provider,"compositor":super::session().compositor,"reason":reason,
                "frame":[info.full_width,info.full_height],"bounds":info.source_bounds,"scale":info.scale_factor}),
            );
            self.last_geometry = Some((source.clone(), reason));
        }
    }
}
impl CaptureBackend for Protected {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }
    fn permission(&self) -> &'static str {
        self.inner.permission()
    }
    fn request_permission(&self) -> bool {
        super::tracking::clear();
        self.inner.request_permission()
    }
    fn enumerate(&mut self) -> Result<Vec<Source>> {
        let mut sources = self.inner.enumerate()?;
        let native = kimochi_capture::linux_native::inventory();
        for source in &mut sources {
            super::gnome::decorate_source(source);
            super::gaming_sources::decorate(source);
            if let Some(inventory) = &native {
                super::native::decorate(source, inventory);
            }
        }
        Ok(sources)
    }
    fn close(&mut self) {
        self.last_geometry = None;
        super::tracking::clear();
        self.inner.close();
    }
    fn capture(&mut self, request: &CaptureRequest) -> Result<Frame> {
        // Gamescope's public portal stream contains the base scene, without its
        // external layer overlays (measured on SteamOS 3.8.16 / 3.16.23.4). This
        // does not exclude ordinary Kimochi windows, so keep the capability false.
        if super::gamescope::scene_capture()
            && (request.source_id.starts_with("portal:") || request.source_id.starts_with("gamescope:"))
        {
            if super::crop_editing() {
                return Err(CaptureError::new("busy", "Finish crop editing before capturing"));
            }
            return self.inner.capture(request);
        }
        let mut before = super::gnome::tracked_bounds(&request.source_id);
        // GNOME's linked WINDOW stream captures that window actor alone, not
        // the desktop scene. Our separate annotation/popup windows cannot enter
        // it. Hiding them each observation only creates a visible blink.
        // Screen streams and unverified window shares retain full suppression.
        // KWin's window stream renders that window alone as well, once it is linked.
        let isolated_window = (request.source_id.starts_with("portal:window:")
            && (before.is_some() || super::tracking::isolated(&request.source_id)))
            // A native window's stream is that window alone (Mutter, KWin, ext toplevel capture).
            || kimochi_capture::linux_native::window_handle(&request.source_id).is_some();
        if super::region_editing() {
            return Err(CaptureError::new("busy", "Finish crop editing before capturing"));
        }
        let _gnome = if isolated_window {
            None
        } else {
            Some(super::gnome::suppress().map_err(|e| CaptureError::new("native", e))?)
        };
        let hidden = if isolated_window { None } else { Some(hide(&self.app)?) };
        let after = hidden.as_ref().and_then(|hidden| hidden.after);
        // Allow compositor fade-out animations and queued PipeWire buffers to finish.
        if let Some(after) = after {
            if let Some(wait) = Duration::from_millis(350).checked_sub(after.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        let mut result = match after {
            Some(after) => self.inner.capture_after(request, after),
            None => self.inner.capture(request),
        };
        if before.is_none() {
            if let Ok(frame) = &result {
                before = super::gnome::match_window(&request.source_id, frame.info.full_width, frame.info.full_height);
            }
        }
        if let (Some(before), Some(after), Ok(frame)) = (
            before,
            result.as_ref().ok().and_then(|frame| {
                super::gnome::tracked_frame_bounds(&request.source_id, frame.info.full_width, frame.info.full_height)
            }),
            result.as_mut(),
        ) {
            if before.width == after.width && before.height == after.height {
                let sx = f64::from(frame.info.full_width) / after.width;
                let sy = f64::from(frame.info.full_height) / after.height;
                if sx > 0. && (sx - sy).abs() < 0.02 {
                    frame.info.source_bounds = Some(after);
                    frame.info.scale_factor = sx;
                }
            }
        }
        if result.is_ok() {
            if let Some(service) = self.app.try_state::<crate::state::Shared>() {
                super::gnome::refresh_identity(&service, &request.source_id);
            }
        }
        if let Ok(frame) = result.as_mut() {
            super::tracking::enrich(frame);
            super::native::enrich(frame);
            // A shared screen: the overlay goes to the output its crop is on (`screens.rs`).
            super::screens::enrich(frame, request.crop.as_ref());
        }
        drop(hidden);
        if let Ok(frame) = &result {
            self.geometry(frame);
        }
        result
    }
    // Picker/sidebar images never enter OCR or the observer. They may include
    // annotations, but must not disturb what the user is reading.
    fn preview(&mut self, request: &CaptureRequest) -> Result<Frame> {
        let mut frame = self.inner.preview(request)?;
        super::tracking::enrich(&mut frame);
        super::native::enrich(&mut frame);
        // Global coordinates, unlike a capture's (the region editor places itself by them).
        super::screens::assume_bounds(&mut frame);
        self.geometry(&frame);
        Ok(frame)
    }
    fn thumbnail(&mut self, source_id: &str, edge: u32) -> Result<Frame> {
        self.inner.thumbnail(source_id, edge)
    }
}
