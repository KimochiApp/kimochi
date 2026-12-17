//! Compositor window geometry for portal window streams: KWin's script bridge on KDE Plasma
//! (`kwin.rs`), Hyprland and Niri IPC sockets. GNOME's Shell extension has
//! its own path (`gnome.rs`). Each backend links a stream to one window and reports it in
//! overlay-local logical pixels; see those modules for the matching rules.
use kimochi_capture::{Frame, Rect};
use serde_json::Value;

use super::{hyprland, kwin};

mod niri;

fn on_niri() -> bool {
    super::session().compositor.as_deref() == Some("niri")
}

/// Which backend answers this session (decided by the session, never both).
fn kde() -> bool {
    super::session().compositor.as_deref() == Some("KDE")
}

pub fn available() -> bool {
    if on_niri() {
        niri::available()
    } else if kde() {
        kwin::available()
    } else {
        hyprland::available()
    }
}
pub fn pointer() -> Option<Value> {
    if on_niri() {
        niri::pointer()
    } else if kde() {
        kwin::pointer()
    } else {
        hyprland::pointer()
    }
}
/// The cursor in the compositor's global logical coordinates (where its outputs are), unlike
/// [`pointer`], which is relative to the overlay's output.
pub fn pointer_global() -> Option<(f64, f64)> {
    if on_niri() {
        niri::pointer_global()
    } else if kde() {
        kwin::pointer_global()
    } else {
        hyprland::pointer_global()
    }
}
/// Kimochi's own ordinary windows, overlay-local, where the compositor bridge knows them.
pub fn own_frames() -> Option<Vec<Rect>> {
    if kde() {
        kwin::own_frames()
    } else {
        hyprland::own_frames()
    }
}
/// Client bounds of one of Kimochi's own windows by title, overlay-local, where the compositor
/// bridge knows them (Wayland clients otherwise report `(0, 0)` for their own origin).
pub fn own_window_bounds(title: &str) -> Option<Rect> {
    if kde() {
        kwin::own_window_bounds(title)
    } else {
        hyprland::own_window_bounds(title)
    }
}
pub fn clear() {
    kwin::clear();
    hyprland::clear();
    niri::clear();
}
pub fn tracked(source: &str) -> Option<(Rect, bool)> {
    if on_niri() {
        niri::tracked(source)
    } else if kde() {
        kwin::tracked(source)
    } else {
        hyprland::tracked(source)
    }
}
pub fn frame_bounds(source: &str, width: u32, height: u32) -> Option<Rect> {
    if on_niri() {
        niri::frame_bounds(source, width, height)
    } else if kde() {
        kwin::frame_bounds(source, width, height)
    } else {
        hyprland::frame_bounds(source, width, height)
    }
}
pub fn enrich(frame: &mut Frame) {
    if let Some(bounds) = frame_bounds(&frame.info.source_id, frame.info.full_width, frame.info.full_height) {
        frame.info.scale_factor = f64::from(frame.info.full_width) / bounds.width;
        frame.info.source_bounds = Some(bounds);
    }
}
pub fn identity(source: &str) -> Option<Value> {
    if on_niri() {
        niri::identity(source)
    } else if kde() {
        kwin::identity(source)
    } else {
        hyprland::identity(source)
    }
}
/// The process of the window a portal stream is linked to, once it is.
pub fn linked_pid(source: &str) -> Option<u32> {
    if on_niri() {
        None // Niri may report the XWayland satellite process for anonymous streams.
    } else if kde() {
        kwin::linked_pid(source)
    } else {
        hyprland::linked_pid(source)
    }
}
/// [`linked_pid`], also on Niri, for recording the window's app: there it can be the XWayland
/// bridge's, which the caller must tell apart.
pub fn window_pid(source: &str) -> Option<u32> {
    if on_niri() {
        niri::window_pid(source)
    } else {
        linked_pid(source)
    }
}
pub fn status(source: &str) -> Value {
    if on_niri() {
        niri::status(source)
    } else if kde() {
        kwin::status(source)
    } else {
        hyprland::status(source)
    }
}
pub fn candidates(width: u32, height: u32) -> Result<Value, String> {
    if on_niri() {
        niri::candidates(width, height)
    } else if kde() {
        kwin::candidates(width, height)
    } else {
        hyprland::candidates(width, height)
    }
}
pub fn link(source: &str, window: &str, width: u32, height: u32) -> Result<(), String> {
    if on_niri() {
        niri::link(source, window, width, height)
    } else if kde() {
        kwin::link(source, window, width, height)
    } else {
        hyprland::link(source, window, width, height)
    }
}
/// A linked window's own stream (KWin renders the window alone, as GNOME does), which Kimochi's
/// overlay and pop-ups cannot appear in: no need to hide them for its captures.
pub fn isolated(source: &str) -> bool {
    kde() && source.starts_with("portal:window:") && kwin::linked(source)
}
/// Whether [`activate`] can bring a linked window forward here (KWin's bridge).
pub fn can_activate() -> bool {
    kde() && kwin::available()
}
/// Bring the linked window forward. `None` when this compositor has no way to.
pub fn activate(source: &str) -> Option<Result<(), String>> {
    (kde() && kwin::available()).then(|| kwin::activate(source))
}
