//! Optional native Wayland panels. All GTK calls execute on the GTK main thread.
//! Keep the library loaded for the process lifetime: GTK retains its callbacks.
use glib::object::ObjectType as _;
use kimochi_capture::Rect;
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

struct Api {
    is_layer: unsafe extern "C" fn(*mut c_void) -> c_int,
    init: unsafe extern "C" fn(*mut c_void),
    namespace: unsafe extern "C" fn(*mut c_void, *const c_char),
    layer: unsafe extern "C" fn(*mut c_void, c_int),
    keyboard: unsafe extern "C" fn(*mut c_void, c_int),
    exclusive: unsafe extern "C" fn(*mut c_void, c_int),
    anchor: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    margin: unsafe extern "C" fn(*mut c_void, c_int, c_int),
    monitor: unsafe extern "C" fn(*mut c_void, *mut c_void),
}
static API: OnceLock<Option<Api>> = OnceLock::new();
static REGION_EDITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn region_editing() -> bool {
    REGION_EDITING.load(std::sync::atomic::Ordering::SeqCst)
}

/// Called during Tauri setup, after GTK initialization and before panel creation.
pub fn initialize() {
    API.get_or_init(|| {
        // Prefer native layers when supported; explicit 0 disables them.
        if super::session().backend != super::Backend::Wayland
            || std::env::var("KIMOCHI_WAYLAND_OVERLAY").as_deref() == Ok("0")
        {
            return None;
        }
        unsafe {
            let library = libc::dlopen(c"libgtk-layer-shell.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if library.is_null() {
                eprintln!(
                    "Wayland layer-shell unavailable: {}",
                    std::ffi::CStr::from_ptr(libc::dlerror()).to_string_lossy()
                );
                return None;
            }
            macro_rules! symbol {
                ($name:literal, $ty:ty) => {{
                    let pointer = libc::dlsym(library, concat!($name, "\0").as_ptr().cast());
                    if pointer.is_null() {
                        eprintln!("Wayland layer-shell unavailable: missing {}", $name);
                        return None;
                    }
                    std::mem::transmute::<*mut c_void, $ty>(pointer)
                }};
            }
            let supported = symbol!("gtk_layer_is_supported", unsafe extern "C" fn() -> c_int);
            if supported() == 0 {
                eprintln!("Wayland layer-shell unavailable: compositor does not support the protocol");
                return None;
            }
            let api = Api {
                is_layer: symbol!("gtk_layer_is_layer_window", unsafe extern "C" fn(*mut c_void) -> c_int),
                init: symbol!("gtk_layer_init_for_window", unsafe extern "C" fn(*mut c_void)),
                namespace: symbol!("gtk_layer_set_namespace", unsafe extern "C" fn(*mut c_void, *const c_char)),
                layer: symbol!("gtk_layer_set_layer", unsafe extern "C" fn(*mut c_void, c_int)),
                keyboard: symbol!("gtk_layer_set_keyboard_mode", unsafe extern "C" fn(*mut c_void, c_int)),
                exclusive: symbol!("gtk_layer_set_exclusive_zone", unsafe extern "C" fn(*mut c_void, c_int)),
                anchor: symbol!("gtk_layer_set_anchor", unsafe extern "C" fn(*mut c_void, c_int, c_int)),
                margin: symbol!("gtk_layer_set_margin", unsafe extern "C" fn(*mut c_void, c_int, c_int)),
                monitor: symbol!("gtk_layer_set_monitor", unsafe extern "C" fn(*mut c_void, *mut c_void)),
            };
            eprintln!("Wayland layer-shell enabled: keyboard=NONE; native input regions");
            Some(api)
        }
    });
}

pub fn available() -> bool {
    API.get().is_some_and(Option::is_some)
}

/// Whether `window` is a layer-shell surface (the overlay and the pop-ups, where the compositor
/// offers it), which only Kimochi places and sizes: never the reader, by its edges.
pub fn is_layer_window(window: &gtk::Window) -> bool {
    let Some(api) = API.get().and_then(Option::as_ref) else {
        return false;
    };
    // SAFETY: a live GtkWindow, on the GTK main thread (the caller is a GTK signal handler).
    unsafe { (api.is_layer)(window.as_ptr().cast()) != 0 }
}

unsafe extern "C" {
    fn gtk_widget_realize(widget: *mut c_void);
    fn gtk_widget_add_events(widget: *mut c_void, events: c_int);
    fn gtk_widget_get_realized(widget: *mut c_void) -> c_int;
    fn gtk_widget_get_window(widget: *mut c_void) -> *mut c_void;
    fn gtk_widget_queue_draw(widget: *mut c_void);
    fn gtk_widget_input_shape_combine_region(widget: *mut c_void, region: *mut c_void);
    fn gdk_window_input_shape_combine_region(window: *mut c_void, region: *mut c_void, x: c_int, y: c_int);
    fn cairo_region_create() -> *mut c_void;
    fn cairo_region_union_rectangle(region: *mut c_void, rectangle: *const CairoRect) -> c_int;
    fn cairo_region_destroy(region: *mut c_void);
    fn gdk_display_get_default() -> *mut c_void;
    fn gdk_display_get_n_monitors(display: *mut c_void) -> c_int;
    fn gdk_display_get_monitor(display: *mut c_void, index: c_int) -> *mut c_void;
    fn gdk_monitor_get_geometry(monitor: *mut c_void, geometry: *mut CairoRect);
}

/// Kimochi's layer surfaces, which share one output: the overlay (anchored to its edges) and the
/// panels placed by margins in its coordinates (the dictionary pop-up, the hook card…).
static LAYERS: std::sync::Mutex<Vec<tauri::WebviewWindow>> = std::sync::Mutex::new(Vec::new());
/// The output (logical geometry) they were last moved to; `None` = the compositor's choice.
static OUTPUT: std::sync::Mutex<Option<(i32, i32, i32, i32)>> = std::sync::Mutex::new(None);
/// Dictionary pop-up layer surfaces (`reader-popup*`) that currently hold the pointer. Tracked as
/// a set so moving between nested pop-ups (or out-of-order enter/leave across two surfaces) never
/// reports "left" while another pop-up still has the pointer.
static POPUP_POINTER: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

fn is_reader_popup(label: &str) -> bool {
    label == "reader-popup" || label.starts_with("reader-popup-")
}

/// Record a pop-up layer surface's pointer enter/leave; returns `Some(now)` only when the combined
/// "pointer is over any pop-up surface" state flips.
fn update_popup_pointer(set: &mut std::collections::HashSet<String>, label: &str, inside: bool) -> Option<bool> {
    let was = !set.is_empty();
    if inside {
        set.insert(label.to_string());
    } else {
        set.remove(label);
    }
    let now = !set.is_empty();
    (was != now).then_some(now)
}

fn set_popup_pointer(app: &tauri::AppHandle, label: &str, inside: bool) {
    use tauri::Emitter;
    let changed = POPUP_POINTER.lock().ok().and_then(|mut set| update_popup_pointer(&mut set, label, inside));
    if let Some(now) = changed {
        let _ = app.emit_to("overlay", "wayland-layer-popup-pointer", now);
        let _ = app.emit_to("log", "wayland-layer-popup-pointer", now);
    }
}

/// The pointer over one of Kimochi's own layer surfaces, from that surface's own GTK events: where
/// it is in the overlay output's logical coordinates and whether the primary button is down. A
/// compositor that reports no cursor (Niri) is answered from here while the pointer is over the
/// overlay's words, the hook card or a pop-up; the button keeps the words taking the mouse through
/// a Shift-drag, which XWayland, watching only the game's window, cannot see.
#[derive(Clone, Copy, Debug)]
pub struct OwnPointer {
    pub x: f64,
    pub y: f64,
    pub down: bool,
    /// When the surface last heard the pointer. An enter can come with no leave after it (a game
    /// holding the pointer, #541): only a recent event, or the pointer still where it was heard,
    /// says it is really there (`state::surface_hears`).
    pub at: std::time::Instant,
}

struct OwnPointerSlot {
    label: String,
    pointer: OwnPointer,
}

static OWN_POINTER: std::sync::Mutex<Option<OwnPointerSlot>> = std::sync::Mutex::new(None);
/// Where each placed panel's surface starts on its output ([`place`]); the overlay covers it whole.
static ORIGINS: std::sync::Mutex<Vec<(String, f64, f64)>> = std::sync::Mutex::new(Vec::new());

/// [`OwnPointer`], while the pointer is over one of Kimochi's layer surfaces.
pub fn own_pointer() -> Option<OwnPointer> {
    OWN_POINTER.lock().ok()?.as_ref().map(|slot| slot.pointer)
}

fn origin(label: &str) -> (f64, f64) {
    ORIGINS
        .lock()
        .ok()
        .and_then(|o| o.iter().find(|(l, _, _)| l == label).map(|(_, x, y)| (*x, *y)))
        .unwrap_or((0., 0.))
}

fn own_pointer_event(label: &str, position: Option<(f64, f64)>, down: Option<bool>, inside: bool) {
    let Ok(mut slot) = OWN_POINTER.lock() else { return };
    if !inside {
        // Leaving another surface (from the words onto a pop-up) must not forget this one.
        if slot.as_ref().is_some_and(|s| s.label == label && !s.pointer.down) {
            *slot = None;
        }
        return;
    }
    let (ox, oy) = origin(label);
    let previous = slot.as_ref().filter(|s| s.label == label).map(|s| s.pointer);
    let (x, y) = position.map_or_else(|| previous.map_or((-1e6, -1e6), |p| (p.x, p.y)), |(x, y)| (ox + x, oy + y));
    let down = down.unwrap_or_else(|| previous.is_some_and(|p| p.down));
    *slot = Some(OwnPointerSlot {
        label: label.to_string(),
        pointer: OwnPointer { x, y, down, at: std::time::Instant::now() },
    });
}

/// Follow the pointer over `window`'s WebView (see [`OwnPointer`]). Connected on the WebView,
/// before WebKitGTK's own handlers can stop the events.
fn track_own_pointer(window: &tauri::WebviewWindow) {
    let label = window.label().to_string();
    let _ = window.with_webview(move |platform| {
        use gtk::prelude::*;
        let view = platform.inner();
        // Motion, button press and release, enter and leave.
        unsafe { gtk_widget_add_events(view.as_ptr().cast(), (1 << 2) | (1 << 8) | (1 << 9) | (1 << 12) | (1 << 13)) };
        let l = label.clone();
        view.connect_motion_notify_event(move |_, e| {
            own_pointer_event(&l, Some(e.position()), None, true);
            glib::Propagation::Proceed
        });
        let l = label.clone();
        view.connect_button_press_event(move |_, e| {
            if e.button() == 1 {
                own_pointer_event(&l, Some(e.position()), Some(true), true);
            }
            glib::Propagation::Proceed
        });
        let l = label.clone();
        view.connect_button_release_event(move |_, e| {
            if e.button() == 1 {
                own_pointer_event(&l, Some(e.position()), Some(false), true);
            }
            glib::Propagation::Proceed
        });
        let l = label.clone();
        view.connect_enter_notify_event(move |_, e| {
            own_pointer_event(&l, Some(e.position()), None, true);
            glib::Propagation::Proceed
        });
        let l = label.clone();
        view.connect_leave_notify_event(move |_, _| {
            own_pointer_event(&l, None, None, false);
            glib::Propagation::Proceed
        });
        // Hidden under the pointer: no leave arrives.
        view.connect_unmap(move |_| {
            if let Ok(mut slot) = OWN_POINTER.lock() {
                if slot.as_ref().is_some_and(|s| s.label == label) {
                    *slot = None;
                }
            }
        });
    });
}

/// The output (logical geometry) the layer surfaces were last moved to.
pub fn current_output() -> Option<Rect> {
    OUTPUT.lock().ok().and_then(|o| *o).map(|(x, y, width, height)| Rect {
        x: f64::from(x),
        y: f64::from(y),
        width: f64::from(width),
        height: f64::from(height),
    })
}

/// The output the layer surfaces are on, at the origin (the space their margins are in): the one
/// they were moved to, else the only one there is. `None` without layer-shell, or with several
/// outputs and the compositor's choice unknown.
pub fn panel_area() -> Option<Rect> {
    let output = current_output().or_else(|| {
        let outputs = outputs();
        (outputs.len() == 1).then(|| outputs[0])
    })?;
    Some(Rect { x: 0., y: 0., width: output.width, height: output.height })
}

/// Put every layer surface on the output with this logical geometry (the one the source is on),
/// unless they are there already. The overlay's surface then has that output's size, and its
/// origin is that output's. Returns whether a move was requested.
pub fn follow_output(geometry: Rect) -> bool {
    let key = (
        geometry.x.round() as i32,
        geometry.y.round() as i32,
        geometry.width.round() as i32,
        geometry.height.round() as i32,
    );
    if API.get().and_then(Option::as_ref).is_none() || OUTPUT.lock().is_ok_and(|o| *o == Some(key)) {
        return false;
    }
    let windows = LAYERS.lock().map(|w| w.clone()).unwrap_or_default();
    let Some(first) = windows.first().cloned() else { return false };
    if let Ok(mut output) = OUTPUT.lock() {
        *output = Some(key);
    }
    let _ = first.run_on_main_thread(move || {
        let Some(api) = API.get().and_then(Option::as_ref) else { return };
        unsafe {
            let display = gdk_display_get_default();
            if display.is_null() {
                return;
            }
            let monitor =
                (0..gdk_display_get_n_monitors(display)).map(|i| gdk_display_get_monitor(display, i)).find(|&m| {
                    let mut r = CairoRect { x: 0, y: 0, width: 0, height: 0 };
                    gdk_monitor_get_geometry(m, &mut r);
                    (r.x, r.y, r.width, r.height) == key
                });
            let Some(monitor) = monitor else {
                // Not moved after all: the next attempt (and `current_output`) must know.
                eprintln!("Wayland layer-shell: no GDK monitor at {key:?}");
                if let Ok(mut output) = OUTPUT.lock() {
                    *output = None;
                }
                return;
            };
            for window in &windows {
                if let Ok(gtk) = window.gtk_window() {
                    (api.monitor)(gtk.as_ptr().cast(), monitor);
                }
            }
            eprintln!("Wayland layer-shell: surfaces moved to the output at {key:?}");
        }
    });
    true
}
/// Every output's logical geometry, in GDK's layout: the compositor's global logical space (GTK
/// reads it from xdg-output), which is where a portal monitor stream's position is, and the space
/// [`follow_output`] matches in. Empty without layer-shell. Asked on GTK's main thread and kept
/// for half a second: a capture asks on every scan.
pub fn outputs() -> Vec<Rect> {
    use std::time::{Duration, Instant};
    static CACHE: std::sync::Mutex<Option<(Instant, Vec<Rect>)>> = std::sync::Mutex::new(None);
    if !available() {
        return Vec::new();
    }
    if let Some((at, list)) = CACHE.lock().ok().and_then(|c| c.clone()) {
        if at.elapsed() < Duration::from_millis(500) {
            return list;
        }
    }
    let read = || unsafe {
        let display = gdk_display_get_default();
        if display.is_null() {
            return Vec::new();
        }
        (0..gdk_display_get_n_monitors(display))
            .map(|i| {
                let mut r = CairoRect { x: 0, y: 0, width: 0, height: 0 };
                gdk_monitor_get_geometry(gdk_display_get_monitor(display, i), &mut r);
                Rect { x: f64::from(r.x), y: f64::from(r.y), width: f64::from(r.width), height: f64::from(r.height) }
            })
            .filter(|r| r.width > 0. && r.height > 0.)
            .collect::<Vec<_>>()
    };
    // The last list read, however old, when GTK's main thread is too busy to answer in time: the
    // layout seldom changes, and an empty one would drop a capture's place on the desktop.
    let last = || CACHE.lock().ok().and_then(|c| c.as_ref().map(|(_, list)| list.clone())).unwrap_or_default();
    let list = if glib::MainContext::default().is_owner() {
        read()
    } else {
        let Some(first) = LAYERS.lock().ok().and_then(|w| w.first().cloned()) else { return Vec::new() };
        let (tx, rx) = std::sync::mpsc::channel();
        if first
            .run_on_main_thread(move || {
                let _ = tx.send(read());
            })
            .is_err()
        {
            return last();
        }
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(list) => list,
            Err(_) => {
                eprintln!("Wayland layer-shell: the output list took over a second; using the last one");
                return last();
            }
        }
    };
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((Instant::now(), list.clone()));
    }
    list
}

#[repr(C)]
struct CairoRect {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

pub fn make_panel(window: &tauri::WebviewWindow) -> Result<bool, String> {
    let Some(api) = API.get().and_then(Option::as_ref) else {
        return Ok(false);
    };
    let gtk = window.gtk_window().map_err(|e| e.to_string())?;
    track_own_pointer(window);
    if window.label() == "overlay" {
        use glib::prelude::*;
        use tauri::Emitter;
        // WebKitGTK does not reliably forward wl_pointer.leave from a shaped
        // layer surface to DOM mouseleave. Deliver the native surface edge too.
        unsafe { gtk_widget_add_events(gtk.as_ptr().cast(), (1 << 13) | (1 << 12)) };
        let leaving = window.clone();
        gtk.connect_local("leave-notify-event", false, move |_| {
            let _ = leaving.emit("wayland-layer-pointer", false);
            Some(false.to_value())
        });
        let entering = window.clone();
        gtk.connect_local("enter-notify-event", false, move |_| {
            let _ = entering.emit("wayland-layer-pointer", true);
            Some(false.to_value())
        });
    } else if is_reader_popup(window.label()) {
        use glib::prelude::*;
        use tauri::Manager;
        // Dictionary cards are separate layer surfaces: moving from a word onto a card leaves the
        // overlay's surface. Connect on the WebView (before WebKitGTK's own leave-notify handler
        // can stop propagation) so leaving the card for another app or empty desktop still fires.
        let label = window.label().to_string();
        let app = window.app_handle().clone();
        let hide_label = label.clone();
        let hide_app = app.clone();
        gtk.connect_local("hide", false, move |_| {
            set_popup_pointer(&hide_app, &hide_label, false);
            None
        });
        let _ = window.with_webview(move |platform| {
            let view = platform.inner();
            unsafe { gtk_widget_add_events(view.as_ptr().cast(), (1 << 13) | (1 << 12)) };
            let enter_label = label.clone();
            let enter_app = app.clone();
            view.connect_local("enter-notify-event", false, move |_| {
                set_popup_pointer(&enter_app, &enter_label, true);
                Some(false.to_value())
            });
            view.connect_local("leave-notify-event", false, move |_| {
                set_popup_pointer(&app, &label, false);
                Some(false.to_value())
            });
        });
    }
    if let Ok(mut layers) = LAYERS.lock() {
        layers.retain(|w| w.label() != window.label());
        layers.push(window.clone());
    }
    let pointer = gtk.as_ptr().cast();
    // Hidden Tauri windows must remain unrealized until their surface role is set.
    unsafe {
        if gtk_widget_get_realized(pointer) != 0 {
            return Err(format!("Wayland layer-shell: {} was realized before role assignment", window.label()));
        }
        (api.init)(pointer);
        (api.namespace)(pointer, c"kimochi".as_ptr());
        (api.layer)(pointer, 3); // OVERLAY
        (api.keyboard)(pointer, 0); // NONE: never take the game's keyboard.
        (api.exclusive)(pointer, -1);
        // Every layer surface is anchored to all four edges before it is realized, so its size is
        // always the compositor's (the output less its margins; see `place`). gtk-layer-shell
        // remembers the size it asks for when the window is realized (the window's own size with
        // two anchors, 0×0 with four) and, up to 0.10 at least, does not ask again when the
        // anchors change while the surface is unmapped. A panel anchored top and left here and on
        // all four edges at its first `place` mapped asking for its old size *and* margins on
        // both sides; KWin found the result smaller than nothing, closed the surface, and
        // gtk-layer-shell waited for a configure that never came, freezing GTK's main thread
        // (the dictionary pop-up never appeared and the overlay stopped repainting).
        for edge in 0..4 {
            (api.anchor)(pointer, edge, 1);
        }
        // Create the native surface without mapping it, and make click-through overlays
        // (`overlay`, `popup-host`) pass clicks before their first show. Dictionary cards
        // (`reader-popup*`) are unmapped while hidden and set their card input region on show.
        gtk_widget_realize(pointer);
        if !is_reader_popup(window.label()) {
            let region = cairo_region_create();
            gdk_window_input_shape_combine_region(gtk_widget_get_window(pointer), region, 0, 0);
            cairo_region_destroy(region);
        }
    }
    Ok(true)
}

pub fn input_regions(window: &tauri::WebviewWindow, regions: Option<&[Rect]>) -> Result<bool, String> {
    if !(available() || matches!(window.label(), "overlay" | "popup-host") && super::gnome::eligible_popup_session()) {
        return Ok(false);
    }
    // GTK on Wayland commits a new input region with its next paint only. Without damage the
    // old shape stays: on a layer overlay whose Shift gate just closed (nothing repaints),
    // clicks on the words land on it and go nowhere (seen on Hyprland).
    widget_input_shape(window, regions, true)?;
    Ok(true)
}

/// Give `window`'s GTK toplevel the input shape `regions` (window-local CSS pixels, which are
/// GDK's units; `None` for the whole window), on the main thread. `repaint` queues a draw, which
/// Wayland needs to commit it (see [`input_regions`]).
///
/// On X11 (#392) this also keeps GDK's own copy of the shape: GDK drops a pointer event whose
/// point lies outside the shape it last set on the toplevel, before any widget sees it, even when
/// the X server delivered it. `set_ignore_cursor_events(true)` (tao) leaves a 1×1 shape there, so
/// a window whose shape is then set over Kimochi's own X connection got every click, wheel and
/// drag from the server and passed none of them to WebKit.
pub(super) fn widget_input_shape(
    window: &tauri::WebviewWindow,
    regions: Option<&[Rect]>,
    repaint: bool,
) -> Result<(), String> {
    let target = window.clone();
    let rectangles = regions.map(<[Rect]>::to_vec);
    let apply = move || {
        let Ok(gtk) = target.gtk_window() else { return };
        unsafe {
            let native = gtk_widget_get_window(gtk.as_ptr().cast());
            if native.is_null() {
                return;
            }
            let region = rectangles.as_ref().map(|rectangles| {
                let region = cairo_region_create();
                for r in rectangles {
                    let left = r.x.floor();
                    let top = r.y.floor();
                    let rectangle = CairoRect {
                        x: left as c_int,
                        y: top as c_int,
                        width: ((r.x + r.width).ceil() - left).max(0.) as c_int,
                        height: ((r.y + r.height).ceil() - top).max(0.) as c_int,
                    };
                    cairo_region_union_rectangle(region, &rectangle);
                }
                region
            });
            // Through the widget, not the GdkWindow: GTK treats an undecorated Wayland toplevel
            // as client-side decorated (GNOME's overlay) and rewrites the window's input shape
            // from its decoration (the whole window and a resize border) whenever it is
            // allocated, which is every few frames. A shape set on the GdkWindow lasts until
            // then, and the overlay took every click on the desktop. The widget's own shape is
            // intersected with the decoration's instead, so it survives. A layer surface has no
            // decoration: there, this is the same call.
            gtk_widget_input_shape_combine_region(gtk.as_ptr().cast(), region.unwrap_or(std::ptr::null_mut()));
            if repaint {
                // Once per shape change.
                gtk_widget_queue_draw(gtk.as_ptr().cast());
            }
            if let Some(region) = region {
                cairo_region_destroy(region);
            }
        }
    };
    if glib::MainContext::default().is_owner() {
        apply();
    } else {
        window.run_on_main_thread(apply).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Place a layer panel (not the overlay) at `r`, in its output's coordinates. Returns whether the
/// margins set its size too, in which case the caller must leave the size alone.
///
/// A panel is anchored to all four edges (`make_panel`) and its four margins leave exactly `r`,
/// so the compositor sizes it, as it sizes the overlay. A WebKitGTK panel that sized itself
/// (anchored top and left, its size the window's) mapped on Hyprland but never drew a frame: the
/// dictionary pop-up looked a word up, played its audio and stayed invisible. It must never go
/// back to two anchors either: with the 0×0 size gtk-layer-shell keeps for four, that is a
/// protocol error that ends the app. Without the output's size (several outputs and the
/// compositor's choice unknown) the margins are for the smallest output, which fit any of them.
pub fn place(window: &tauri::WebviewWindow, r: Rect) -> Result<bool, String> {
    if window.label() == "overlay" {
        return Ok(false);
    }
    let Some(output) = panel_area().or_else(|| smallest(&outputs())) else {
        return Ok(false);
    };
    if let Ok(mut origins) = ORIGINS.lock() {
        let margins = panel_margins(r, output);
        origins.retain(|(label, _, _)| label != window.label());
        origins.push((window.label().to_string(), f64::from(margins[0]), f64::from(margins[2])));
    }
    let target = window.clone();
    let apply = move || {
        let Some(api) = API.get().and_then(Option::as_ref) else {
            return;
        };
        let Ok(gtk) = target.gtk_window() else { return };
        let pointer = gtk.as_ptr().cast();
        if unsafe { (api.is_layer)(pointer) } == 0 {
            return;
        }
        let margins = panel_margins(r, output);
        unsafe {
            for (edge, margin) in margins.into_iter().enumerate() {
                (api.anchor)(pointer, edge as c_int, 1);
                (api.margin)(pointer, edge as c_int, margin);
            }
        }
    };
    if glib::MainContext::default().is_owner() {
        apply();
    } else {
        window.run_on_main_thread(apply).map_err(|e| e.to_string())?;
    }
    Ok(true)
}

/// The smallest of `outputs` (by area), at the origin.
fn smallest(outputs: &[Rect]) -> Option<Rect> {
    outputs.iter().min_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height))).map(|o| Rect {
        x: 0.,
        y: 0.,
        width: o.width,
        height: o.height,
    })
}

/// A panel's layer-shell margins for the rectangle `r` in `output` (left, right, top, bottom, as
/// `GtkLayerShellEdge` numbers them), which stretch a panel anchored to all four edges to exactly
/// `r`. The panel is kept inside the output, at least a pixel each way: margins that left no room
/// would make KWin close the surface (see `make_panel`).
fn panel_margins(r: Rect, output: Rect) -> [c_int; 4] {
    let span = |start: f64, length: f64, total: f64| {
        let total = total.round().max(1.);
        let length = length.round().clamp(1., total);
        let start = start.round().clamp(0., total - length);
        [start as c_int, (total - start - length) as c_int]
    };
    let [left, right] = span(r.x, r.width, output.width);
    let [top, bottom] = span(r.y, r.height, output.height);
    [left, right, top, bottom]
}

/// The explicitly opened crop editor may receive keys after a user click.
/// ON_DEMAND never monopolizes the desktop keyboard; closing restores NONE.
pub fn region_keyboard(window: &tauri::WebviewWindow, on: bool) -> Result<(), String> {
    REGION_EDITING.store(on, std::sync::atomic::Ordering::SeqCst);
    let window = window.clone();
    let handle = window.clone();
    handle
        .run_on_main_thread(move || {
            let Some(api) = API.get().and_then(Option::as_ref) else { return };
            let Ok(gtk) = window.gtk_window() else { return };
            unsafe {
                (api.keyboard)(gtk.as_ptr().cast(), if on { 2 } else { 0 });
            }
        })
        .map_err(|e| e.to_string())
}

/// Take the keyboard on `window` (EXCLUSIVE), or give it back (NONE), to win the pointer back from a
/// game holding it in a pointer constraint (`state::PointerRescue`, #541). Hyprland, on a layer
/// surface turning exclusive, drops the game's pointer focus "so native constraints … cannot
/// prevent the subsequent mouse movement from hit-testing the layer" and hit-tests at once; turning
/// it back to NONE returns the keyboard to the game while the pointer stays on whichever of
/// Kimochi's surfaces it is over. Not while the crop editor has the keyboard (`region_keyboard`).
pub fn rescue_pointer(window: &tauri::WebviewWindow, take: bool) -> Result<(), String> {
    if !available() || region_editing() {
        return Ok(());
    }
    let window = window.clone();
    let handle = window.clone();
    handle
        .run_on_main_thread(move || {
            let Some(api) = API.get().and_then(Option::as_ref) else { return };
            let Ok(gtk) = window.gtk_window() else { return };
            unsafe {
                (api.keyboard)(gtk.as_ptr().cast(), if take { 1 } else { 0 });
                // gtk-layer-shell sends the new mode with the surface's next commit.
                gtk_widget_queue_draw(gtk.as_ptr().cast());
            }
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: Rect = Rect { x: 0., y: 0., width: 2048., height: 1152. };

    #[test]
    fn four_margins_leave_exactly_the_panel() {
        let r = Rect { x: 300., y: 200., width: 512., height: 392. };
        assert_eq!(panel_margins(r, OUTPUT), [300, 2048 - 300 - 512, 200, 1152 - 200 - 392]);
    }

    #[test]
    fn a_panel_past_an_edge_moves_inside() {
        let r = Rect { x: 1844., y: 968., width: 512., height: 392. };
        assert_eq!(panel_margins(r, OUTPUT), [2048 - 512, 0, 1152 - 392, 0]);
        let r = Rect { x: -40., y: -10., width: 512., height: 392. };
        assert_eq!(panel_margins(r, OUTPUT), [0, 2048 - 512, 0, 1152 - 392]);
    }

    #[test]
    fn the_margins_always_leave_room() {
        // Margins wider than the output are what made KWin close the pop-up (`make_panel`).
        for r in [
            Rect { x: 5000., y: 3000., width: 512., height: 392. },
            Rect { x: 10., y: 10., width: 4000., height: 3000. },
            Rect { x: 10., y: 10., width: 0., height: 0. },
        ] {
            let [left, right, top, bottom] = panel_margins(r, OUTPUT);
            assert!([left, right, top, bottom].iter().all(|m| *m >= 0), "{r:?}");
            assert!(left + right < 2048 && top + bottom < 1152, "{r:?}");
        }
    }

    #[test]
    fn with_the_output_unknown_the_smallest_one() {
        let big = Rect { x: 0., y: 0., width: 3840., height: 2160. };
        let small = Rect { x: 3840., y: 0., width: 1920., height: 1080. };
        assert_eq!(smallest(&[big, small]), Some(Rect { x: 0., y: 0., width: 1920., height: 1080. }));
        assert_eq!(smallest(&[]), None);
    }

    #[test]
    fn popup_pointer_set_survives_nested_surface_handoff() {
        let mut set = std::collections::HashSet::new();
        assert_eq!(update_popup_pointer(&mut set, "reader-popup", true), Some(true));
        assert_eq!(update_popup_pointer(&mut set, "reader-popup", true), None);
        // Entering a nested card before the parent's leave fires keeps the combined state true.
        assert_eq!(update_popup_pointer(&mut set, "reader-popup-2", true), None);
        assert_eq!(update_popup_pointer(&mut set, "reader-popup", false), None);
        assert_eq!(update_popup_pointer(&mut set, "reader-popup-2", false), Some(false));
        assert_eq!(update_popup_pointer(&mut set, "reader-popup-2", false), None);
        assert!(is_reader_popup("reader-popup"));
        assert!(is_reader_popup("reader-popup-2"));
        assert!(!is_reader_popup("overlay"));
        assert!(!is_reader_popup("popup-host"));
    }
}
