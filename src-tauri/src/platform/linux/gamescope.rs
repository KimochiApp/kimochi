//! Gamescope-specific XWayland renderer with independent public portal capture.
//! Only Kimochi's own overlay properties change; Steam windows are never modified.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use tauri::{Emitter, Manager};
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode},
    wrapper::ConnectionExt as _,
};

static EDITING: AtomicBool = AtomicBool::new(false);
static CONTROL_OWNER: Mutex<Option<String>> = Mutex::new(None);
static ROUTED_AWAY: AtomicBool = AtomicBool::new(false);
static YIELDING: AtomicBool = AtomicBool::new(false);

fn set_control_owner(owner: &mut Option<String>, label: &str, focused: bool) {
    if focused {
        *owner = Some(label.to_owned());
    } else if owner.as_deref() == Some(label) {
        *owner = None;
    }
}
fn owns_input(navigation: bool, controls: bool, yielding: bool, managed: bool) -> bool {
    !yielding && (navigation || (controls && !managed))
}
/// External overlays need the watchdog because Steam reads HID directly.
/// A registered ordinary Steam app uses Steam's own foreground routing, just
/// like the session harness: do not suspend its launcher while using controls.
/// Only while the controller in use is one Kimochi reads itself (`steam_hid.rs`): any other's
/// input comes through Steam's virtual pad, which a paused Steam stops sending.
pub fn refresh_input_lease() -> Result<(), String> {
    let controls = CONTROL_OWNER.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    let routed_here = super::gamescope_focus::owns_input(crate::flatpak::own_pid());
    super::steam_input::update(
        routed_here
            && crate::gamepad::direct_controller_live()
            && owns_input(crate::gamepad::navigating(), controls, YIELDING.load(Ordering::SeqCst), managed()),
    )
}
pub fn control_focus(window: &tauri::WebviewWindow, focused: bool) {
    if !active() || !controls(window) {
        return;
    }
    if focused && !YIELDING.load(Ordering::SeqCst) && super::gamescope_focus::owns_input(crate::flatpak::own_pid()) {
        YIELDING.store(false, Ordering::SeqCst);
        ROUTED_AWAY.store(false, Ordering::SeqCst);
    }
    set_control_owner(&mut CONTROL_OWNER.lock().unwrap_or_else(|e| e.into_inner()), window.label(), focused);
    if let Err(error) = refresh_input_lease() {
        eprintln!("Gamescope controls input: {error}");
    }
}
/// Renew only from the live, focused control document. If it hangs, the existing
/// independent watchdog resumes Steam; native polling never renews this lease.
pub fn control_heartbeat(window: &tauri::WebviewWindow) -> Result<(), String> {
    if !active() || !controls(window) {
        return Ok(());
    }
    if !super::gamescope_focus::owns_input(crate::flatpak::own_pid()) {
        ROUTED_AWAY.store(true, Ordering::SeqCst);
        return Ok(());
    }
    if YIELDING.load(Ordering::SeqCst) {
        if !ROUTED_AWAY.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        YIELDING.store(false, Ordering::SeqCst);
    }
    if window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false) {
        set_control_owner(&mut CONTROL_OWNER.lock().unwrap_or_else(|e| e.into_inner()), window.label(), true);
        refresh_input_lease()?;
    }
    Ok(())
}

pub fn active() -> bool {
    kimochi_capture::gamescope_portal_now()
}
/// Steam keeps this process alive as the registered app, rather than a thin launcher.
pub fn managed() -> bool {
    active()
        && std::env::var("KIMOCHI_STEAM_MANAGED").as_deref() == Ok("1")
        && super::gamescope_handoff::own_id().is_some()
}
pub(super) fn managed_controls(window: &tauri::WebviewWindow) -> bool {
    managed() && controls(window)
}
pub(super) fn prepare_control(window: &tauri::WebviewWindow) -> Result<(), String> {
    window.set_focusable(true).map_err(|e| e.to_string())?;
    window.set_skip_taskbar(false).map_err(|e| e.to_string())?;
    window.set_always_on_top(false).map_err(|e| e.to_string())?;
    property(window, b"STEAM_GAME", super::gamescope_handoff::own_id().ok_or("Steam app ID unavailable")?)?;
    Ok(())
}
pub fn start() {
    super::gamescope_handoff::start();
    if let Some(record) = environment(|key| std::env::var(key).ok(), |path| std::fs::read_to_string(path).ok()) {
        crate::debug_report::record_now(record);
    }
}
/// What tells one Gaming Mode machine from another in a report (#165): the distribution
/// (SteamOS, Bazzite…), the hardware, and what the session gave Kimochi to work with.
/// `None` outside Gamescope.
fn environment(
    var: impl Fn(&str) -> Option<String>,
    read: impl Fn(&str) -> Option<String>,
) -> Option<serde_json::Value> {
    let in_gamescope = var("XDG_CURRENT_DESKTOP").is_some_and(|desktop| desktop.eq_ignore_ascii_case("gamescope"));
    if !in_gamescope && !active() {
        return None;
    }
    let os = read("/run/host/os-release").or_else(|| read("/etc/os-release")).unwrap_or_default();
    let field = |name: &str| {
        os.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .map(|value| value.trim().trim_matches('"').to_owned())
    };
    let dmi = |name: &str| read(&format!("/sys/class/dmi/id/{name}")).map(|value| value.trim().to_owned());
    let socket = match (var("XDG_RUNTIME_DIR"), var("WAYLAND_DISPLAY")) {
        (Some(runtime), Some(display)) => {
            let path = if display.starts_with('/') { display } else { format!("{runtime}/{display}") };
            Some(std::path::Path::new(&path).exists())
        }
        _ => None,
    };
    let env: serde_json::Map<_, _> = [
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "GDK_BACKEND",
        "KIMOCHI_GAMESCOPE_OVERLAY",
        "KIMOCHI_STEAM_MANAGED",
        "KIMOCHI_GAMING_RELAUNCHED",
    ]
    .into_iter()
    .map(|key| (key.to_owned(), serde_json::json!(var(key))))
    .collect();
    Some(serde_json::json!({
        "check": "gaming-mode-environment",
        "gamescope": active(),
        "managed": managed(),
        "os": { "id": field("ID"), "variant": field("VARIANT_ID"), "version": field("VERSION_ID"), "name": field("PRETTY_NAME") },
        "machine": { "vendor": dmi("sys_vendor"), "product": dmi("product_name"), "board": dmi("board_name") },
        "steamDeck": crate::steam_library::is_steam_deck(),
        "steamAppId": var("SteamAppId").is_some() || var("KIMOCHI_STEAM_APP_ID").is_some(),
        "waylandSocket": socket,
        "env": env,
    }))
}
/// How controller navigation opened in Gaming Mode (#165): whether Kimochi reads the Deck's
/// own controller, whether Steam is paused, and who Gamescope gives input to.
pub fn nav_opened(lease: &Result<(), String>, input: &Result<(), String>) -> serde_json::Value {
    serde_json::json!({
        "check": "controller-nav-opened",
        "directControllerLive": crate::gamepad::direct_controller_live(),
        "steamPaused": super::steam_input::paused(),
        "leaseError": lease.as_ref().err(),
        "inputError": input.as_ref().err(),
        "gamescopeInputHere": super::gamescope_focus::owns_input(crate::flatpak::own_pid()),
        "managed": managed(),
        "controlsRouted": controls_routed(),
    })
}
/// Tell the windows whether Gamescope is showing Kimochi (`gamescope-shown`, a bool): at once
/// on every change, and again every few seconds for a window that has (re)loaded since. A
/// managed main window stays mapped behind the game, so WebKit calls it visible and keeps
/// painting its animations at the display's rate; the main window pauses them while false.
/// The same thread notices the output changing (`refit`).
pub fn watch_shown(app: &tauri::AppHandle) {
    if !active() {
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("kimochi-gamescope-shown".into()).spawn(move || {
        let mut last = None;
        let mut since = 0u32;
        let mut output = overlay_fit(false);
        loop {
            let fits = overlay_fit(false);
            if fits != output {
                output = fits;
                let target = app.clone();
                let _ = app.run_on_main_thread(move || refit(&target));
            }
            let now = shown();
            since += 1;
            if last != Some(now) || since >= 20 {
                last = Some(now);
                since = 0;
                let _ = app.emit("gamescope-shown", now);
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    });
    if let Err(error) = spawned {
        eprintln!("Gamescope shown watcher: {error}");
    }
}
pub fn controls_routed() -> bool {
    managed()
        && !crate::gamepad::navigating()
        && CONTROL_OWNER.lock().unwrap_or_else(|e| e.into_inner()).is_some()
        && super::gamescope_focus::owns_input(crate::flatpak::own_pid())
}
/// Whether Gamescope is showing Kimochi's own windows rather than the game or Steam. A
/// managed main window stays mapped behind the game, so GTK still calls it visible.
pub fn shown() -> bool {
    let Some(own) = super::gamescope_handoff::own_id() else { return true };
    graphics_app().is_none_or(|app| app == own)
}
/// The app Gamescope is drawing in front (`GAMESCOPE_FOCUSED_APP_GFX`): a game, Steam's own UI
/// (769) or Kimochi. None when it cannot be read.
pub fn graphics_app() -> Option<u32> {
    let d = super::x11::desktop()?;
    d.conn
        .intern_atom(true, b"GAMESCOPE_FOCUSED_APP_GFX")
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .and_then(|atom| d.property32(d.root, atom.atom, AtomEnum::CARDINAL))
        .and_then(|values| values.first().copied())
}
pub fn return_to_game(app: &tauri::AppHandle) {
    return_to(app, None);
}
/// Hand input back to Steam and show `target` (a running app ID), or the game.
pub fn return_to(app: &tauri::AppHandle, target: Option<u32>) {
    // Input goes back to the game only once it runs: a stopped game would get it replayed later.
    // The wait for the resume happens off the caller's thread (often the main thread), then the
    // return runs again with the game running.
    if crate::game_pause::paused() {
        let app = app.clone();
        std::thread::spawn(move || {
            if crate::game_pause::app::resume_before_activating("returning to the game") {
                return_to(&app, target);
            } else {
                eprintln!("Gamescope return: the game is still paused; not handing it input");
            }
        });
        return;
    }
    if !managed() {
        yield_to_steam(app);
        if let Some(target) = target {
            if let Err(error) = super::gamescope_handoff::select(target) {
                eprintln!("Gamescope switch: {error}");
            }
        }
        return;
    }
    let Some(game) = target.or_else(super::gamescope_handoff::game_id) else {
        eprintln!("Gamescope return: select a running game through Steam first");
        return;
    };
    YIELDING.store(true, Ordering::SeqCst);
    ROUTED_AWAY.store(false, Ordering::SeqCst);
    *CONTROL_OWNER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let _ = super::steam_input::update(false);
    let app = app.clone();
    let dispatch = app.clone();
    let _ = dispatch.run_on_main_thread(move || {
        for window in app.webview_windows().into_values() {
            if controls(&window) {
                crate::gamepad::panel_focus(window.label(), false);
                if window.label() != "log" {
                    let _ = window.hide();
                }
            } else if window.label() == "overlay" {
                let _ = keyboard(&window, false);
            }
        }
        if let Some(main) = app.get_webview_window("log") {
            let _ = main.show();
        }
        if let Err(error) = super::gamescope_handoff::select(game) {
            eprintln!("Gamescope return: {error}");
        }
        let _ = app.emit("controller-nav-cancel", serde_json::json!({"reason": "returned to the game"}));
    });
}
pub fn handles(window: &tauri::WebviewWindow) -> bool {
    active() && (window.label() == "overlay" || controls(window))
}
fn controls(window: &tauri::WebviewWindow) -> bool {
    crate::panels::spec(window.label()).is_some() && !matches!(window.label(), "crop-host" | "controller-host")
}
/// Browser zoom is local to Gaming Mode controls; capture and annotation
/// coordinates continue using the unzoomed GTK/output scale.
pub fn controls_zoom(window: &tauri::WebviewWindow) -> f64 {
    if !active() || !controls(window) {
        return 1.;
    }
    let gtk_scale = super::x11::scale();
    let desired = std::env::var("KIMOCHI_GAMESCOPE_UI_SCALE")
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite() && (1. ..=4.).contains(value))
        .unwrap_or(gtk_scale);
    desired / gtk_scale
}

// Panel actions and the synchronous editor/navigation commands run on GTK's
// thread. A newly built hidden control panel has no native X handle until realized.
fn input(window: &tauri::WebviewWindow, on: bool) -> Result<(), String> {
    use glib::object::ObjectType as _;
    unsafe extern "C" {
        fn gtk_widget_realize(widget: *mut std::ffi::c_void);
    }
    let gtk = window.gtk_window().map_err(|e| e.to_string())?;
    unsafe {
        gtk_widget_realize(gtk.as_ptr().cast());
    }
    if controls(window) {
        // Gamescope presents controls as a fixed fullscreen view. GTK's fallback
        // move/resize emulation can retain a touchscreen grab on an off-screen
        // input-only window; there is no desktop frame to resize here.
        window.set_resizable(false).map_err(|e| e.to_string())?;
        window.set_zoom(controls_zoom(window)).map_err(|e| e.to_string())?;
        // At 2x scale the Deck is 640x400 logical pixels. A panel's desktop
        // minimum (Yomitan: 720x480) otherwise forces compositor rescaling while
        // XWayland still reports the larger viewport, offsetting touch targets.
        window.set_min_size(Some(tauri::LogicalSize::new(1., 1.))).map_err(|e| e.to_string())?;
        fill_screen(window)?;
    }
    if managed_controls(window) {
        prepare_control(window)?;
        property(window, b"STEAM_OVERLAY", 0)?;
        property(window, b"STEAM_INPUT_FOCUS", 0)?;
        if on {
            super::gamescope_touch::show(window.app_handle());
        }
        return Ok(());
    }
    window.set_focusable(on).map_err(|e| e.to_string())?;
    if window.label() == "overlay" {
        return claim(window, on);
    }
    property(window, b"STEAM_OVERLAY", u32::from(on))?;
    property(window, b"STEAM_INPUT_FOCUS", u32::from(on))?;
    if on && controls(window) {
        super::gamescope_touch::show(window.app_handle());
    }
    Ok(())
}

/// The overlay holds Gamescope's input (`claim`).
static CLAIMED: AtomicBool = AtomicBool::new(false);
/// Released, but still painted as the Steam overlay until its window has the new size.
static SETTLING: AtomicBool = AtomicBool::new(false);
/// How long the overlay's window gets to redraw at a new size before Gamescope paints it another way.
const RESIZE_SETTLE: std::time::Duration = std::time::Duration::from_millis(150);

/// Take or release Gamescope's input for the overlay.
///
/// Gamescope paints an external overlay and the Steam overlay separately: the first unscaled, the
/// second scaled to fill the output. A window that is both is drawn twice, and unless it is
/// exactly the output's size the two copies differ in size and place. So it is only ever one of
/// them: the Steam overlay while it holds input (which only that one can), else the external one.
fn claim(window: &tauri::WebviewWindow, on: bool) -> Result<(), String> {
    // Guarded before it is claimed, so a claim is never left without its guard.
    if on {
        super::input_guard::renew(super::window::xid(window)?);
    } else {
        super::input_guard::release();
    }
    let was = CLAIMED.swap(on, Ordering::SeqCst);
    if on {
        property(window, b"STEAM_OVERLAY", 1)?;
        property(window, b"STEAM_INPUT_FOCUS", 1)?;
        property(window, b"GAMESCOPE_EXTERNAL_OVERLAY", 0)?;
        return fit_overlay(window);
    }
    property(window, b"STEAM_INPUT_FOCUS", 0)?;
    let resized = overlay_fit(true) != overlay_fit(false);
    fit_overlay(window)?;
    if SETTLING.load(Ordering::SeqCst) {
        return Ok(());
    }
    if was && resized {
        SETTLING.store(true, Ordering::SeqCst);
        // Still scaled to fit until it has its new size: unscaled, the old one is a small copy
        // in the output's corner.
        let window = window.clone();
        glib::timeout_add_once(RESIZE_SETTLE, move || {
            SETTLING.store(false, Ordering::SeqCst);
            if !CLAIMED.load(Ordering::SeqCst) {
                if let Err(error) = unclaimed(&window) {
                    eprintln!("Gamescope overlay: {error}");
                }
            }
        });
        return Ok(());
    }
    unclaimed(window)
}
fn unclaimed(window: &tauri::WebviewWindow) -> Result<(), String> {
    property(window, b"GAMESCOPE_EXTERNAL_OVERLAY", 1)?;
    property(window, b"STEAM_OVERLAY", 0)
}

/// The overlay window's size in X pixels and its page zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OverlayFit {
    width: u32,
    height: u32,
    zoom: f64,
}
/// The Steam overlay is scaled to the output, and the pointer and touch reach it in X pixels, so
/// it is the X screen's size. The external overlay is not scaled: it is the output's size, zoomed
/// so that the page still measures the X screen and every coordinate in it stays the same.
fn fit(screen: (u32, u32), output: Option<(u32, u32)>, claimed: bool) -> OverlayFit {
    let (width, height) = output.filter(|_| !claimed).unwrap_or(screen);
    OverlayFit { width, height, zoom: f64::from(width) / f64::from(screen.0.max(1)) }
}
fn overlay_fit(claimed: bool) -> Option<OverlayFit> {
    let rect = super::x11::monitors().first()?.rect;
    let screen = (rect.width.max(1) as u32, rect.height.max(1) as u32);
    Some(fit(screen, super::gamescope_output::size(screen), claimed))
}
/// What the overlay's page measures once it holds input, for the page to wait for before it lays
/// anything out (`ui/viewport-settled.ts`). None where taking the input does not resize it.
pub fn settled_page(on: bool) -> Option<serde_json::Value> {
    if !on || !active() {
        return None;
    }
    let claimed = overlay_fit(true)?;
    if overlay_fit(false)? == claimed {
        return None;
    }
    let width = f64::from(claimed.width) / super::x11::scale();
    Some(serde_json::json!({ "window": width, "viewport": width / claimed.zoom }))
}
/// Size the overlay for the output as it is now.
fn fit_overlay(window: &tauri::WebviewWindow) -> Result<(), String> {
    static APPLIED: Mutex<Option<OverlayFit>> = Mutex::new(None);
    let Some(fit) = overlay_fit(CLAIMED.load(Ordering::SeqCst)) else { return Ok(()) };
    if APPLIED.lock().unwrap_or_else(|e| e.into_inner()).replace(fit) == Some(fit) {
        return Ok(());
    }
    let scale = super::x11::scale();
    window.set_zoom(fit.zoom).map_err(|e| e.to_string())?;
    window.set_position(tauri::LogicalPosition::new(0., 0.)).map_err(|e| e.to_string())?;
    window
        .set_size(tauri::LogicalSize::new(f64::from(fit.width) / scale, f64::from(fit.height) / scale))
        .map_err(|e| e.to_string())?;
    crate::debug_report::record_now(serde_json::json!({
        "check": "gamescope-overlay-fit",
        "width": fit.width,
        "height": fit.height,
        "zoom": fit.zoom,
        "claimed": CLAIMED.load(Ordering::SeqCst),
    }));
    Ok(())
}
/// The overlay's place in desktop units: the whole screen, whatever its window measures.
pub fn overlay_bounds(window: &tauri::WebviewWindow) -> Option<kimochi_capture::Rect> {
    if !active() || window.label() != "overlay" {
        return None;
    }
    Some(super::x11::monitors().first()?.rect.to_desktop(super::x11::scale()))
}
/// What a full-screen page has to place its pop-ups in, in its own CSS pixels, and its zoom
/// (reader/popover.rs). The overlay's page measures the screen whatever its window's zoom is.
pub fn page_area(window: &tauri::WebviewWindow) -> Result<(kimochi_capture::Rect, f64), String> {
    let screen = super::x11::monitors().first().ok_or("Gamescope: no screen")?.rect.to_desktop(super::x11::scale());
    let zoom = controls_zoom(window);
    Ok((kimochi_capture::Rect { x: 0., y: 0., width: screen.width / zoom, height: screen.height / zoom }, zoom))
}
/// Place the overlay, which always covers the screen. False for any other window.
pub fn place_overlay(window: &tauri::WebviewWindow) -> Result<bool, String> {
    if !active() || window.label() != "overlay" {
        return Ok(false);
    }
    fit_overlay(window).map(|()| true)
}
/// Fit every full-screen window to the output again: the Deck was docked or undocked, or the
/// display's resolution changed.
fn refit(app: &tauri::AppHandle) {
    for window in app.webview_windows().into_values() {
        let result = if window.label() == "overlay" {
            fit_overlay(&window)
        } else if controls(&window) && window.is_visible().unwrap_or(false) {
            fill_screen(&window)
        } else {
            Ok(())
        };
        if let Err(error) = result {
            eprintln!("Gamescope output change: {}: {error}", window.label());
        }
    }
}
/// Cover the X screen, for a window Gamescope scales to the output.
fn fill_screen(window: &tauri::WebviewWindow) -> Result<(), String> {
    let Some(monitor) = super::x11::monitors().into_iter().next() else { return Ok(()) };
    let rect = monitor.rect.to_desktop(super::x11::scale());
    window.set_position(tauri::LogicalPosition::new(rect.x, rect.y)).map_err(|e| e.to_string())?;
    window.set_size(tauri::LogicalSize::new(rect.width, rect.height)).map_err(|e| e.to_string())
}
fn hide_controls(window: &tauri::WebviewWindow) -> Result<(), String> {
    for other in window.app_handle().webview_windows().into_values() {
        if other.label() != window.label()
            && controls(&other)
            && !(managed() && other.label() == "log")
            && other.is_visible().unwrap_or(false)
        {
            input(&other, false)?;
            other.hide().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
pub fn scene_capture() -> bool {
    active() && std::env::var("KIMOCHI_GAMESCOPE_HIDE_FOR_CAPTURE").as_deref() != Ok("1")
}
pub fn editing() -> bool {
    EDITING.load(Ordering::SeqCst)
}

fn property(window: &tauri::WebviewWindow, name: &[u8], value: u32) -> Result<(), String> {
    let d = super::x11::desktop().ok_or("Gamescope: no XWayland connection")?;
    let atom = d.conn.intern_atom(false, name).map_err(|e| e.to_string())?.reply().map_err(|e| e.to_string())?.atom;
    d.conn
        .change_property32(PropMode::REPLACE, super::window::xid(window)?, atom, AtomEnum::CARDINAL, &[value])
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| e.to_string())?;
    d.conn.flush().map_err(|e| e.to_string())
}

pub fn make_overlay(window: &tauri::WebviewWindow) -> Result<(), String> {
    property(window, b"GAMESCOPE_EXTERNAL_OVERLAY", 1)?;
    // Its geometry follows the output, not the source stream's pixel dimensions or ordinary panels.
    fit_overlay(window)
}

/// Explicit editor/controller reading mode owns input until closed. Passive
/// annotations remain external overlays without a keyboard focus request.
pub fn keyboard(window: &tauri::WebviewWindow, on: bool) -> Result<(), String> {
    if !handles(window) {
        return Ok(());
    }
    if on {
        YIELDING.store(false, Ordering::SeqCst);
    }
    if on {
        hide_controls(window)?;
    }
    // Only as controller mode takes the input: its 500 ms renewals land here too, and one
    // arriving as the main window opens would put the game back over Kimochi.
    if on && managed() && window.label() == "overlay" && !EDITING.load(Ordering::SeqCst) {
        if let Some(game) = super::gamescope_handoff::game_id() {
            super::gamescope_handoff::select(game)?;
        }
    }
    input(window, on)?;
    EDITING.store(on, Ordering::SeqCst);
    refresh_input_lease()
}
static REGION: AtomicBool = AtomicBool::new(false);
/// The crop editor is open over the game: the overlay takes touch while it is
/// (gamescope_touch.rs), so a finger can draw, move and resize the box.
pub fn region_editing() -> bool {
    REGION.load(Ordering::SeqCst)
}
pub fn region_keyboard(window: &tauri::WebviewWindow, on: bool) -> Result<(), String> {
    REGION.store(on, Ordering::SeqCst);
    keyboard(window, on)?;
    if on && handles(window) {
        super::gamescope_touch::show(window.app_handle());
    }
    Ok(())
}
pub fn is_visible(window: &tauri::WebviewWindow) -> bool {
    window.is_visible().unwrap_or(false)
}
/// `hide` left the overlay fully transparent, and `show` has not run since.
static TRANSPARENT: AtomicBool = AtomicBool::new(false);
/// Whether `show` or `hide` has to run for the overlay to be `visible`. An action maps the window
/// before its page has anything to draw (`actions::dispatch`), and that leaves it transparent: it
/// takes the input, but only `show` puts it on the screen (#515).
pub fn out_of_step(window: &tauri::WebviewWindow, visible: bool) -> bool {
    needs_change(is_visible(window), TRANSPARENT.load(Ordering::SeqCst), visible)
}
fn needs_change(mapped: bool, transparent: bool, visible: bool) -> bool {
    mapped != visible || (visible && transparent)
}
pub fn show(window: &tauri::WebviewWindow) -> Result<(), String> {
    if active() && window.label() == "overlay" {
        // Gamescope caches external-overlay buffers independently of X mapping.
        // Its opacity property handler explicitly repaints the composition.
        property(window, b"_NET_WM_WINDOW_OPACITY", u32::MAX)?;
        TRANSPARENT.store(false, Ordering::SeqCst);
    }
    if active() && controls(window) {
        // Only one own control panel requests Steam-overlay focus at a time.
        hide_controls(window)?;
        input(window, true)?;
        YIELDING.store(false, Ordering::SeqCst);
        control_focus(window, true);
        let _ = window.app_handle().emit("controller-nav-cancel", serde_json::json!({"reason": "controls opened"}));
    }
    window.show().map_err(|e| e.to_string())?;
    if managed_controls(window) {
        super::gamescope_handoff::select(super::gamescope_handoff::own_id().ok_or("Steam app ID unavailable")?)?;
        window.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub fn hide(window: &tauri::WebviewWindow) -> Result<(), String> {
    if managed_controls(window) && window.label() == "log" {
        return_to_game(window.app_handle());
        return Ok(());
    }
    if active() && window.label() == "overlay" {
        let _ = window.emit("controller-nav-cancel", serde_json::json!({"reason": "overlay hidden"}));
        property(window, b"_NET_WM_WINDOW_OPACITY", 0)?;
        TRANSPARENT.store(true, Ordering::SeqCst);
    }
    if active() && controls(window) {
        control_focus(window, false);
        input(window, false)?;
    } else if handles(window) {
        keyboard(window, false)?;
    }
    window.hide().map_err(|e| e.to_string())?;
    if managed_controls(window) {
        if let Some(main) = window.app_handle().get_webview_window("log") {
            show(&main)?;
        }
    }
    Ok(())
}
/// XWayland destroy/disconnect passes the focused lifecycle probes; no native
/// wl_surface workaround or delayed GTK teardown is needed on this transport.
pub fn prepare_exit(app: &tauri::AppHandle, _code: i32) -> bool {
    if active() {
        let _ = super::steam_input::update(false);
        super::gamescope_touch::stop();
        for window in app.webview_windows().into_values() {
            if handles(&window) {
                let _ = input(&window, false);
            }
        }
    }
    false
}

/// Release every control view before Steam handles its system-menu buttons.
/// Keep passive annotations mapped, but stop requesting keyboard/input focus.
pub fn yield_to_steam(app: &tauri::AppHandle) {
    YIELDING.store(true, Ordering::SeqCst);
    *CONTROL_OWNER.lock().unwrap_or_else(|e| e.into_inner()) = None;
    super::steam_input::handoff();
    let app = app.clone();
    let dispatch = app.clone();
    let _ = dispatch.run_on_main_thread(move || {
        for window in app.webview_windows().into_values() {
            if controls(&window) && !managed() {
                let _ = hide(&window);
            } else if window.label() == "overlay" {
                let _ = keyboard(&window, false);
            }
        }
        let _ = app.emit("controller-nav-cancel", serde_json::json!({"reason": "Steam system button"}));
    });
}

#[cfg(test)]
mod input_tests {
    use super::*;
    #[test]
    fn an_overlay_mapped_while_transparent_is_still_shown() {
        // The crop editor, opened again: the action mapped the window that `hide` made transparent.
        assert!(needs_change(true, true, true));
        assert!(!needs_change(true, false, true));
        assert!(needs_change(false, true, true));
        assert!(needs_change(true, true, false));
        assert!(!needs_change(false, true, false));
    }
    #[test]
    fn the_external_overlay_covers_a_4k_output_and_keeps_its_page_size() {
        let (screen, output) = ((1920, 1080), Some((3840, 2160)));
        assert_eq!(fit(screen, output, false), OverlayFit { width: 3840, height: 2160, zoom: 2. });
        // Scaled by Gamescope while it holds input, so the pointer's X pixels are its own.
        assert_eq!(fit(screen, output, true), OverlayFit { width: 1920, height: 1080, zoom: 1. });
    }
    #[test]
    fn the_overlay_is_the_screens_size_where_the_output_matches_or_is_unknown() {
        let deck = OverlayFit { width: 1280, height: 800, zoom: 1. };
        for claimed in [false, true] {
            assert_eq!(fit((1280, 800), Some((1280, 800)), claimed), deck);
            assert_eq!(fit((1280, 800), None, claimed), deck);
        }
    }
    #[test]
    fn the_gaming_mode_environment_names_the_distribution_and_machine() {
        let vars = |key: &str| match key {
            "XDG_CURRENT_DESKTOP" => Some("gamescope".to_owned()),
            "DISPLAY" => Some(":0".to_owned()),
            _ => None,
        };
        let files = |path: &str| match path {
            "/etc/os-release" => {
                Some("NAME=\"Bazzite\"\nID=bazzite\nVARIANT_ID=bazzite-deck\nVERSION_ID=\"43\"\n".to_owned())
            }
            "/sys/class/dmi/id/product_name" => Some("ROG Ally RC71L\n".to_owned()),
            _ => None,
        };
        let record = environment(vars, files).expect("in gamescope");
        assert_eq!(record["check"], "gaming-mode-environment");
        assert_eq!(record["os"]["id"], "bazzite");
        assert_eq!(record["os"]["variant"], "bazzite-deck");
        assert_eq!(record["os"]["version"], "43");
        assert_eq!(record["machine"]["product"], "ROG Ally RC71L");
        assert_eq!(record["env"]["DISPLAY"], ":0");
        assert_eq!(record["env"]["WAYLAND_DISPLAY"], serde_json::Value::Null);
        assert!(environment(|_| None, |_| None).is_none() || active());
    }
    #[test]
    fn closing_radial_keeps_focused_controls_owned() {
        assert!(owns_input(true, false, false, false));
        assert!(owns_input(true, true, false, false));
        assert!(owns_input(false, true, false, false));
        assert!(!owns_input(false, false, false, false));
        assert!(!owns_input(true, true, true, false));
    }
    #[test]
    fn steam_managed_controls_leave_steam_running_but_modal_overlay_blocks() {
        assert!(!owns_input(false, true, false, true));
        assert!(owns_input(true, true, false, true));
        assert!(owns_input(true, false, false, true));
        assert!(!owns_input(true, true, true, true));
    }
    #[test]
    fn late_blur_does_not_release_the_new_control_window() {
        let mut owner = None;
        set_control_owner(&mut owner, "log", true);
        set_control_owner(&mut owner, "dictionary", true);
        set_control_owner(&mut owner, "log", false);
        assert_eq!(owner.as_deref(), Some("dictionary"));
        set_control_owner(&mut owner, "dictionary", false);
        assert_eq!(owner, None);
    }
}

/// A text field's place in a window that fills the screen, as fractions of it (0–1).
#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub struct FieldRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
/// The URL that opens Steam's on-screen keyboard for a field at `field` on an output of
/// `output` pixels: what SDL sends for its text input on a Steam Deck. Steam keeps the
/// rectangle in view above the keyboard; `Mode` 1 is a multi-line field (Enter adds a line).
fn keyboard_url(field: Option<FieldRect>, output: (u32, u32), multiline: bool) -> String {
    let (width, height) = (f64::from(output.0), f64::from(output.1));
    let pixel = |fraction: f64, size: f64| (fraction.clamp(0., 1.) * size).round() as u32;
    let field = field.filter(|f| [f.x, f.y, f.width, f.height].iter().all(|v| v.is_finite()));
    let (x, y, w, h) = field.map_or((0, 0, 0, 0), |f| {
        (pixel(f.x, width), pixel(f.y, height), pixel(f.width, width), pixel(f.height, height))
    });
    format!("steam://open/keyboard?XPosition={x}&YPosition={y}&Width={w}&Height={h}&Mode={}", u8::from(multiline))
}
static KEYBOARD_ASKED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// Show Steam's on-screen keyboard for a text field the user tapped in one of Kimochi's
/// windows (host/gaming-input.js). Steam's own Steam + X does this only while Steam counts
/// Kimochi as the app in front; asking covers the rest. Returns at once: Steam's command runs
/// on a thread of its own.
pub fn show_keyboard(field: Option<FieldRect>, multiline: bool) -> Result<(), String> {
    if !active() {
        return Ok(());
    }
    // One tap is one request, however many frames reported it.
    {
        let mut asked = KEYBOARD_ASKED.lock().unwrap_or_else(|e| e.into_inner());
        if asked.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(400)) {
            return Ok(());
        }
        *asked = Some(std::time::Instant::now());
    }
    let output = super::x11::monitors()
        .first()
        .map(|monitor| (monitor.rect.width.max(0) as u32, monitor.rect.height.max(0) as u32))
        .ok_or("Gamescope: no output to place the keyboard on")?;
    let url = keyboard_url(field, output, multiline);
    std::thread::Builder::new()
        .name("kimochi-steam-keyboard".into())
        .spawn(move || {
            if let Err(error) = crate::steam_library::open_url(&url) {
                eprintln!("Gamescope keyboard: {error}");
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod keyboard_tests {
    use super::*;
    #[test]
    fn the_keyboard_url_places_the_field_in_output_pixels() {
        let field = FieldRect { x: 0.25, y: 0.5, width: 0.5, height: 0.05 };
        assert_eq!(
            keyboard_url(Some(field), (1280, 800), false),
            "steam://open/keyboard?XPosition=320&YPosition=400&Width=640&Height=40&Mode=0"
        );
        assert!(keyboard_url(Some(field), (1280, 800), true).ends_with("&Mode=1"));
    }
    #[test]
    fn a_missing_or_broken_field_still_opens_the_keyboard() {
        let nowhere = "steam://open/keyboard?XPosition=0&YPosition=0&Width=0&Height=0&Mode=0";
        assert_eq!(keyboard_url(None, (1280, 800), false), nowhere);
        let broken = FieldRect { x: f64::NAN, y: 0., width: 1., height: 1. };
        assert_eq!(keyboard_url(Some(broken), (1280, 800), false), nowhere);
        let outside = FieldRect { x: -2., y: 3., width: 9., height: 0.5 };
        assert_eq!(
            keyboard_url(Some(outside), (1280, 800), false),
            "steam://open/keyboard?XPosition=0&YPosition=800&Width=1280&Height=400&Mode=0"
        );
    }
}

/// The Steam app id of the game Gamescope shows in front, in Gaming Mode (game pause's target).
pub fn focused_app_id() -> Option<u32> {
    if !active() {
        return None;
    }
    super::gamescope_handoff::game_id()
}
