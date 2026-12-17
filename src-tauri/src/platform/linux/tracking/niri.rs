//! Niri portal streams are anonymous. Reuse the native inventory without opening
//! a second capture stream. Once paired, follow only that id, even after a resize.
use super::super::{layer, native};
use kimochi_capture::linux_native::{self, Inventory, NativeWindow};
use kimochi_capture::Rect;
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct Binding {
    source: String,
    handle: String,
    bounds: Rect,
    margin: f64,
}

static BINDING: Mutex<Option<Binding>> = Mutex::new(None);

pub fn available() -> bool {
    layer::available() && std::env::var_os("NIRI_SOCKET").is_some_and(|p| std::path::Path::new(&p).exists())
}

fn snapshot() -> Option<Inventory> {
    if !available() {
        return None;
    }
    static CACHE: Mutex<Option<(Instant, Option<Inventory>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().ok()?;
    if let Some((at, value)) = cache.as_ref() {
        if at.elapsed() < Duration::from_millis(200) {
            return value.clone();
        }
    }
    let value = linux_native::niri::window_inventory().ok();
    *cache = Some((Instant::now(), value.clone()));
    value
}

fn margin(inv: &Inventory, w: &NativeWindow, width: u32, height: u32) -> Option<f64> {
    native::niri_margin(w.bounds?, inv.output(w.output.as_deref()?)?.scale, width, height)
}

fn choose<'a>(inv: &'a Inventory, address: Option<&str>, width: u32, height: u32) -> Option<&'a NativeWindow> {
    let own = crate::flatpak::own_pid();
    let mut chosen = None;
    for w in inv.windows.iter().filter(|w| w.pid != Some(own)) {
        if address.is_some_and(|id| id != w.handle) {
            continue;
        }
        // A tiled window whose position is unknown could be the shared one.
        // Do not silently pick a floating window of the same size instead.
        w.bounds?;
        inv.output(w.output.as_deref()?)?;
        if margin(inv, w, width, height).is_some() {
            if chosen.is_some() {
                return None;
            }
            chosen = Some(w);
        }
    }
    chosen.filter(|w| w.on_screen == Some(true))
}

fn binding(source: &str) -> Option<Binding> {
    BINDING.lock().ok()?.as_ref().filter(|b| b.source == source).cloned()
}

pub fn clear() {
    if let Ok(mut b) = BINDING.lock() {
        *b = None;
    }
}

pub fn tracked(source: &str) -> Option<(Rect, bool)> {
    let b = binding(source)?;
    let current = snapshot().and_then(|inv| inv.window(&b.handle).map(|w| native::tracked(&inv, w)));
    let (rect, visible) = current.unwrap_or((b.bounds, false));
    Some((native::with_margin(rect, b.margin), visible))
}

fn bind(source: &str, inv: &Inventory, address: Option<&str>, width: u32, height: u32) -> Option<Rect> {
    let mut slot = BINDING.lock().ok()?;
    let w = match slot.as_ref() {
        Some(b) if b.source == source && address.is_none() => inv.window(&b.handle)?,
        _ => choose(inv, address, width, height)?,
    };
    let margin = margin(inv, w, width, height)?;
    let bounds = native::overlay_rect(inv, w, w.bounds?)?;
    *slot = Some(Binding { source: source.into(), handle: w.handle.clone(), bounds, margin });
    Some(native::with_margin(bounds, margin))
}

pub fn frame_bounds(source: &str, width: u32, height: u32) -> Option<Rect> {
    if !source.starts_with("portal:window:") {
        return None;
    }
    bind(source, &snapshot()?, None, width, height)
}

pub fn link(source: &str, address: &str, width: u32, height: u32) -> Result<(), String> {
    let inv = snapshot().ok_or("Niri window geometry unavailable")?;
    bind(source, &inv, Some(address), width, height)
        .map(|_| ())
        .ok_or_else(|| "The chosen window no longer matches this shared frame.".into())
}

pub fn candidates(width: u32, height: u32) -> Result<Value, String> {
    let inv = snapshot().ok_or("Niri window geometry unavailable")?;
    Ok(inv
        .windows
        .iter()
        .filter(|w| {
            w.pid != Some(crate::flatpak::own_pid())
                && w.on_screen == Some(true)
                && margin(&inv, w, width, height).is_some()
        })
        .map(|w| json!({"address":w.handle,"title":w.title,"app":w.app_id.as_deref().unwrap_or_default()}))
        .collect())
}

pub fn status(source: &str) -> Value {
    let inv = snapshot();
    let linked = binding(source).is_some_and(|b| inv.as_ref().is_some_and(|i| i.window(&b.handle).is_some()));
    let current = tracked(source);
    json!({"available":inv.is_some(),"linked":linked,"bounds":current.map(|c|c.0),"visible":current.is_some_and(|c|c.1)})
}

/// Niri reports no cursor. Over an X11 window (a Wine or Proton game, through xwayland-satellite),
/// XWayland knows where the pointer is inside that window and Niri where the window is: the window
/// is the one Niri lists with the same title, scaled from X11's pixels to its logical size.
fn x_pointer() -> Option<(Inventory, String, f64, f64)> {
    let p = super::super::shift::x_pointer()?;
    let inv = snapshot()?;
    let own = crate::flatpak::own_pid();
    let mut matches = inv
        .windows
        .iter()
        .filter(|w| w.title == p.title && w.pid != Some(own) && w.bounds.is_some() && w.on_screen != Some(false));
    let w = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let (x, y) = x_point(w.bounds?, &p);
    let handle = w.handle.clone();
    Some((inv, handle, x, y))
}

fn x_point(bounds: Rect, p: &super::super::shift::XPointer) -> (f64, f64) {
    let scale = |logical: f64, pixels: f64| if pixels > 0. { logical / pixels } else { 1. };
    (bounds.x + p.x * scale(bounds.width, p.width), bounds.y + p.y * scale(bounds.height, p.height))
}

/// The cursor in global logical coordinates: over Kimochi's own surfaces from their events, over an
/// X11 window from [`x_pointer`].
pub fn pointer_global() -> Option<(f64, f64)> {
    if let Some(own) = layer::own_pointer() {
        let output = layer::current_output().unwrap_or(Rect { x: 0., y: 0., width: 0., height: 0. });
        return Some((output.x + own.x, output.y + own.y));
    }
    x_pointer().map(|(_, _, x, y)| (x, y))
}

/// The cursor relative to the overlay's output: over Kimochi's own surfaces from their events (it
/// is already there; XWayland's last position would be stale), over an X11 window from [`x_pointer`].
pub fn pointer() -> Option<Value> {
    if let Some(own) = layer::own_pointer() {
        return Some(json!({"x": own.x, "y": own.y}));
    }
    let (inv, handle, x, y) = x_pointer()?;
    let point = native::overlay_rect(&inv, inv.window(&handle)?, Rect { x, y, width: 0., height: 0. })?;
    Some(json!({"x": point.x, "y": point.y}))
}

pub fn window_pid(source: &str) -> Option<u32> {
    snapshot()?.window(&binding(source)?.handle)?.pid
}

pub fn identity(source: &str) -> Option<Value> {
    let inv = snapshot()?;
    let w = inv.window(&binding(source)?.handle)?;
    Some(json!({"title":w.title,"appName":w.app_id,"appId":w.app_id,"iconName":null}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kimochi_capture::linux_native::NativeOutput;
    #[test]
    fn x11_pointer_maps_into_the_window_s_logical_bounds() {
        let p = super::super::super::shift::XPointer {
            title: "Game".into(),
            x: 800.,
            y: 300.,
            width: 1600.,
            height: 1200.,
        };
        let bounds = Rect { x: 1752., y: 155., width: 1280., height: 960. };
        assert_eq!(x_point(bounds, &p), (2392., 395.));
    }

    #[test]
    fn niri_requires_one_known_match_or_an_explicit_choice() {
        let w = NativeWindow {
            handle: "12".into(),
            pid: Some(1099),
            title: "Game".into(),
            app_id: None,
            app_name: None,
            bounds: Some(Rect { x: -1100., y: 90., width: 800., height: 500. }),
            output: Some("DP".into()),
            on_screen: Some(true),
            focused: true,
            minimized: false,
            auxiliary: false,
        };
        let mut inv = Inventory {
            windows: vec![w.clone()],
            outputs: vec![NativeOutput {
                handle: "DP".into(),
                name: "DP".into(),
                scale: 1.25,
                bounds: Rect { x: -1280., y: 0., width: 1280., height: 720. },
                primary: false,
            }],
        };
        assert_eq!(choose(&inv, None, 1000, 625), Some(&w));
        assert_eq!(choose(&inv, None, 800, 500), Some(&w));
        assert!(choose(&inv, None, 800, 600).is_none());
        inv.windows.push(NativeWindow { handle: "13".into(), ..w.clone() });
        assert!(choose(&inv, None, 1000, 625).is_none());
        inv.windows[1].bounds = None;
        assert!(choose(&inv, None, 1000, 625).is_none());
        assert_eq!(choose(&inv, Some("12"), 1000, 625), Some(&w));
        assert!(choose(&inv, Some("13"), 1000, 625).is_none());
        inv.windows[0].on_screen = Some(false);
        assert!(choose(&inv, Some("12"), 1000, 625).is_none());
    }
}
