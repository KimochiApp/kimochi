//! Consume overlay presses before the foreground game can observe them. Native
//! transparent-window routing alone does not prevent games polling mouse state.
//! The hook only reads a prepared snapshot with try_lock and queues fixed-size
//! messages. Region conversion and WebView delivery happen off the hook thread.
//!
//! The wheel over a dictionary pop-up is taken too: Windows can send it to the focused game instead
//! of the pop-up ("Scroll inactive windows" off). It is posted to the pop-up's own web view
//! (`pass_wheel`). No hook keeps the mouse from a game reading raw input or DirectInput, which
//! Windows gives to the application in front whatever a hook answers: with `popupTakesFocus` on (off
//! by default), the pop-up's window is the one in front while the pointer is on it
//! (`update_hover_focus`).
//!
//! The same hook catches a mouse button bound as an action shortcut (`mouse_buttons`):
//! middle, back and forward only, never left or right, and only while one is bound.
use crate::mouse_buttons::{self, Button, Step};
use crate::state::Service;
use kimochi_capture::{Rect, SourceId};
use std::cell::RefCell;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    mpsc::{self, SyncSender},
    Mutex,
};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_RBUTTON, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, EnumChildWindows, GetAncestor, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, IsWindowVisible, PeekMessageW, PostMessageW, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WindowFromPoint, GA_ROOT, HC_ACTION, KBDLLHOOKSTRUCT, LLMHF_INJECTED, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, SM_SWAPBUTTON, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_USER, WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1, XBUTTON2,
};

#[derive(Clone, Copy)]
struct Target {
    rect: Rect,
    window: usize,
    source: usize,
    origin: (f64, f64),
    scale: f64,
    popup: bool,
}
/// A dictionary pop-up's card, which takes the wheel (physical pixels), and the window it is in.
#[derive(Clone, Copy)]
struct Card {
    rect: Rect,
    window: usize,
    source: usize,
}
#[derive(Clone, Copy)]
struct Press {
    target: Target,
    x: i32,
    y: i32,
    button: u8,
    down: bool,
    /// The pointer moved with the left press held; neither a press nor a release.
    moved: bool,
    /// `MSLLHOOKSTRUCT.flags` and `dwExtraInfo`, for verbose logging only: they tell a real
    /// mouse from injected input and from a pen or touch press Windows promoted to the mouse.
    flags: u32,
    extra: usize,
}

/// Where a hooked press came from, read from its `dwExtraInfo` and flags (verbose logging).
/// Windows marks mouse messages it synthesises from pen and touch input with the signature
/// `0xFF515700` in the extra info (`0x80` set for touch); `LLMHF_INJECTED` marks
/// `SendInput` (tablet drivers in mouse mode, remote desktops, automation).
fn press_origin(flags: u32, extra: usize) -> (&'static str, bool) {
    const SIGNATURE_MASK: usize = 0xFFFF_FF00;
    const PEN_OR_TOUCH: usize = 0xFF51_5700;
    const TOUCH: usize = 0x80;
    const LLMHF_INJECTED: u32 = 0x1;
    let kind = if extra & SIGNATURE_MASK == PEN_OR_TOUCH {
        if extra & TOUCH != 0 {
            "touch"
        } else {
            "pen"
        }
    } else {
        "mouse"
    };
    (kind, flags & LLMHF_INJECTED != 0)
}
struct Hook {
    sender: SyncSender<Press>,
    keys: SyncSender<KeyEvent>,
    key_owners: [bool; 256],
    keys_down: [bool; 256],
    owners: [Option<Target>; 2],
    /// `MSLLHOOKSTRUCT.time` of the last held move sent (`MOVE_EVERY_MS`).
    moved_at: u32,
    swapped: bool,
    /// Bound mouse buttons: presses go to `mouse_buttons::fire` on a delivery thread.
    buttons: SyncSender<u8>,
    /// Bound-button presses swallowed and not yet released (`mouse_buttons::step`).
    buttons_owned: u8,
    /// Lookup-button presses swallowed and not yet released (`mouse_buttons::lookup_step`).
    lookup_owned: u8,
}
thread_local! { static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) }; }
static TARGETS: Mutex<Vec<Target>> = Mutex::new(Vec::new());
static CARDS: Mutex<Vec<Card>> = Mutex::new(Vec::new());
static RUNNING: Mutex<Option<u32>> = Mutex::new(None);
static PRIMARY_DOWN: AtomicBool = AtomicBool::new(false);
static REGION: AtomicBool = AtomicBool::new(false);
static NAV: AtomicBool = AtomicBool::new(false);
/// The reader paused the game (Pause game): Escape on it resumes it (`hotkeys::set_pause_keys`).
static MANUAL_PAUSE: AtomicBool = AtomicBool::new(false);
/// The selected source window (0 for a display), whether or not the overlay shows words on it:
/// `TARGETS` names it only while the overlay has words there.
static SOURCE_WINDOW: AtomicUsize = AtomicUsize::new(0);

/// Held moves go to the page at most this often: a mouse can report every millisecond.
const MOVE_EVERY_MS: u32 = 8;

/// What the keyboard hook hands the delivery thread.
enum KeyEvent {
    /// A key for the region editor (`region`) and/or the controller menu (`nav`).
    Modal { key: u32, down: bool, region: bool, nav: bool },
    /// Escape pressed on the game the reader paused (Pause game).
    PauseEscape,
}
static BLOCKED_MODIFIERS: AtomicU32 = AtomicU32::new(0);
static HOVER_LEASE: AtomicBool = AtomicBool::new(false);
/// The lease was taken for the pointer on a pop-up's card, not for the controller: it ends as the
/// pointer leaves the card, whatever word is beside it.
static CARD_LEASE: AtomicBool = AtomicBool::new(false);
/// The `popupTakesFocus` setting. Off, no card takes a lease, and one held ends at the next poll.
static CARDS_TAKE_FOCUS: AtomicBool = AtomicBool::new(false);
static FOCUS_PENDING: AtomicBool = AtomicBool::new(false);
static RETURN_WINDOW: Mutex<Option<(usize, usize)>> = Mutex::new(None);
static LAST_HOVER: Mutex<Option<Instant>> = Mutex::new(None);
static LAST_FOCUS_TRY: Mutex<Option<Instant>> = Mutex::new(None);

fn modifier_bit(key: u32) -> u32 {
    match key {
        16 | 160 => 1,
        161 => 2,
        17 | 162 => 4,
        163 => 8,
        _ => 0,
    }
}

pub(super) fn modifier_down(key: u16) -> bool {
    let bits = BLOCKED_MODIFIERS.load(Ordering::Relaxed);
    match key {
        16 => bits & 3 != 0,
        17 => bits & 12 != 0,
        _ => false,
    }
}

pub fn set_keyboard_guard(region: bool, navigation: bool, manual_pause: bool) {
    REGION.store(region, Ordering::Relaxed);
    NAV.store(navigation, Ordering::Relaxed);
    MANUAL_PAUSE.store(manual_pause, Ordering::Relaxed);
}

fn key_name(key: u32) -> Option<&'static str> {
    match key {
        13 => Some("Enter"),
        27 => Some("Escape"),
        32 => Some(" "),
        37 => Some("ArrowLeft"),
        38 => Some("ArrowUp"),
        39 => Some("ArrowRight"),
        40 => Some("ArrowDown"),
        _ => None,
    }
}

// Preserve OS escape routes. Blocked Shift/Control state is supplied to pointer polling.
fn protected_key(key: u32) -> bool {
    matches!(key, 9 | 18 | 91..=92 | 164..=165)
}

fn captures_key(owned: bool, down: bool, was_down: bool, modal: bool, hover: bool, ours: bool, source: bool) -> bool {
    owned || down && !was_down && (modal && (ours || source) || hover && source && !ours)
}

/// Quick Shot has a display, not a source HWND. Its editing keys must still reach the
/// selector while a foreign application owns the keyboard. Keep ordinary typing and
/// system escape routes subject to the existing focus policy.
///
/// The controller menu's keys (arrows, Return, Escape, Space) likewise, whatever is in front:
/// opened from the keyboard, the game can keep the foreground (the overlay's activation is not
/// guaranteed), and with no scanned text on screen no target names the game's window either, so
/// the keys went to the game and the menu could not be driven. As macOS's global
/// shortcuts do, they are Kimochi's while the menu is open; navigation ends by itself when
/// another application comes to the front (`gamepad::release_if_elsewhere`).
fn modal_key_target(region: bool, nav: bool, key: u32, source: bool) -> bool {
    source || region && matches!(key, 13 | 27 | 32) || nav && key_name(key).is_some()
}

/// Whether the pointer may take the foreground (see `update_hover_focus`): on a dictionary pop-up,
/// or anywhere of ours with controller buttons held. Never for the mouse on a word.
fn lease_wanted(buttons_held: bool, on_card: bool) -> bool {
    buttons_held || on_card
}

pub(super) fn primary_down() -> Option<bool> {
    PRIMARY_DOWN.load(Ordering::Relaxed).then_some(true)
}

pub fn update_mouse_guard(app: &tauri::AppHandle, service: &Service) {
    let source = service
        .selection
        .lock()
        .unwrap()
        .as_deref()
        .and_then(SourceId::parse)
        .filter(SourceId::is_window)
        .and_then(|id| usize::from_str_radix(id.handle().trim_start_matches("0x"), 16).ok())
        .unwrap_or(0);
    SOURCE_WINDOW.store(source, Ordering::Relaxed);
    let geometry = crate::platform::DesktopGeometry::current();
    // hwnd()/bounds() may dispatch to the UI thread. Never hold the shared view
    // lock across them: UI commands also acquire that lock.
    let (regions, overlay_visible) = {
        let view = service.view.lock().unwrap();
        (view.live_regions(), view.overlay_visible)
    };
    let mut targets = Vec::new();
    let mut cards = Vec::new();
    // Popup takes precedence over a word underneath it.
    for label in ["popup-host", "overlay"] {
        if label == "overlay" && !overlay_visible {
            continue;
        }
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        let Ok(hwnd) = window.hwnd() else {
            continue;
        };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            continue;
        }
        let Ok(bounds) = super::bounds(&window) else {
            continue;
        };
        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }).max(96.) / 96.;
        for region in regions.get(label).into_iter().flatten() {
            if !region.usable() {
                continue;
            }
            let rect = geometry.rect_from_desktop(Rect {
                x: region.x,
                y: region.y,
                width: region.width,
                height: region.height,
            });
            if region.popup {
                cards.push(Card { rect, window: hwnd.0 as usize, source });
            }
            targets.push(Target {
                rect,
                window: hwnd.0 as usize,
                source,
                origin: (bounds.x, bounds.y),
                scale,
                popup: label == "popup-host",
            });
        }
    }
    // The Yomitan API's pop-ups are windows of their own that publish no regions: their presses are
    // theirs already, and only the wheel is taken for them.
    for (label, rect) in crate::reader::popover::visible_cards() {
        let Some(hwnd) = app.get_webview_window(&label).and_then(|window| window.hwnd().ok()) else {
            continue;
        };
        cards.push(Card { rect: geometry.rect_from_desktop(rect), window: hwnd.0 as usize, source });
    }
    *TARGETS.lock().unwrap() = targets;
    *CARDS.lock().unwrap() = cards;
    update_hover_focus(app);
}

/// Whether the pointer on one of our windows has the foreground for now (`update_hover_focus`).
pub fn hover_leased() -> bool {
    HOVER_LEASE.load(Ordering::Relaxed)
}

/// Follows the `popupTakesFocus` setting (the cursor poll reads it).
pub fn set_popup_takes_focus(on: bool) {
    CARDS_TAKE_FOCUS.store(on, Ordering::Relaxed);
}

/// Who has the foreground now and which of our windows takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lease {
    source: usize,
    window: usize,
}

impl Lease {
    fn source(&self) -> HWND {
        HWND(self.source as *mut _)
    }
}

/// The lease a card under the pointer asks for, or None: only from the game (with a display as the
/// source, from whichever application is in front), never from something else in front of it. Once
/// leased, any of our windows in front keeps it.
fn lease_of(card: &Card, foreground: usize, ours: bool, leased: bool) -> Option<Lease> {
    if foreground == card.window || leased && ours {
        return Some(Lease { source: card.source, window: card.window });
    }
    let game = if card.source == 0 { foreground != 0 && !ours } else { foreground == card.source };
    game.then_some(Lease { source: foreground, window: card.window })
}

// A foreground lease also stops games that read input only while active from
// polling the controller under a hovered dictionary. Never activate the main
// window, and never pull focus back after an intentional Alt-Tab elsewhere.
//
// Only while controller buttons are held or, with `popupTakesFocus` on, the pointer is on a
// dictionary pop-up (`lease_wanted`): a mouse hovering words leaves the game in front (#27). On a pop-up the
// reader scrolls and clicks, and a game reading raw input or DirectInput (KiriKiri's wheel)
// hears both for as long as it is in front: the hook cannot keep them from it (#488). The keys
// were already kept from the game there (`keyboard_proc`).
fn update_hover_focus(app: &tauri::AppHandle) {
    let mut point = POINT::default();
    let foreground = unsafe { GetForegroundWindow() }.0 as usize;
    let leased = HOVER_LEASE.load(Ordering::Relaxed);
    let ours = super::window_pid(HWND(foreground as *mut _)) == std::process::id();
    let card_lease = leased && CARD_LEASE.load(Ordering::Relaxed);
    // A drag off the card (its scrollbar, a selection) is still the card's. The hook takes the
    // presses on most cards, so Windows does not count them as held; the Yomitan API's are its own.
    let dragging = || PRIMARY_DOWN.load(Ordering::Relaxed) || held(VK_LBUTTON.0) || held(VK_RBUTTON.0);
    if card_lease && ours && dragging() {
        return;
    }
    // The reader paused the game with the pointer here: handing it the foreground would resume it,
    // so it waits until the game runs again.
    if card_lease && ours {
        let source = RETURN_WINDOW.lock().unwrap().map_or(0, |(source, _)| source);
        if crate::game_pause::app::holds_pid(super::window_pid(HWND(source as *mut _))) {
            return;
        }
    }
    let on_screen = unsafe { GetCursorPos(&mut point) }.is_ok();
    let cards = on_screen && CARDS_TAKE_FOCUS.load(Ordering::Relaxed);
    let card = if cards { card_at(point) } else { None }.and_then(|card| lease_of(&card, foreground, ours, leased));
    // A paused game reads nothing, and handing it the foreground back would resume it.
    let card = card.filter(|lease| leased || !crate::game_pause::app::holds_pid(super::window_pid(lease.source())));
    let on_card = card.is_some();
    let target = card.or_else(|| {
        if card_lease || !on_screen {
            return None;
        }
        target_at(point)
            .filter(|target| foreground == target.source || foreground == target.window || leased && ours)
            .map(|target| Lease { source: target.source, window: target.window })
    });
    if REGION.load(Ordering::Relaxed) || NAV.load(Ordering::Relaxed) {
        *LAST_HOVER.lock().unwrap() = Some(Instant::now());
        return;
    }
    if target.is_some() {
        *LAST_HOVER.lock().unwrap() = Some(Instant::now());
    }
    if target.is_none()
        && leased
        && LAST_HOVER.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_millis(120))
    {
        return;
    }
    if target.is_none()
        && leased
        && crate::gamepad::buttons_held()
        && LAST_HOVER.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_millis(1500))
    {
        return;
    }
    if target.is_none() && !HOVER_LEASE.load(Ordering::Relaxed) {
        return;
    }
    if target.is_some() && HOVER_LEASE.load(Ordering::Relaxed) {
        return;
    }
    // The Yomitan API's pop-up takes the foreground by itself as the pointer arrives
    // (`reader_popup_focus`): remember whose it was, to hand it back like any other.
    if let Some(card) = card.filter(|card| !leased && card.source != 0 && card.window == foreground) {
        *RETURN_WINDOW.lock().unwrap() = Some((card.source, card.window));
        CARD_LEASE.store(true, Ordering::Relaxed);
        HOVER_LEASE.store(true, Ordering::Relaxed);
        return;
    }
    if !leased {
        if !lease_wanted(crate::gamepad::buttons_held(), on_card) {
            return;
        }
        if target.is_none_or(|target| target.source == 0 || target.source != foreground) {
            return;
        }
        let mut retry = LAST_FOCUS_TRY.lock().unwrap();
        if retry.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return;
        }
        *retry = Some(Instant::now());
    }
    if FOCUS_PENDING.swap(true, Ordering::Relaxed) {
        return;
    }
    let handle = app.clone();
    if app
        .run_on_main_thread(move || {
            if !REGION.load(Ordering::Relaxed) && !NAV.load(Ordering::Relaxed) {
                let foreground = unsafe { GetForegroundWindow() };
                let mut previous = RETURN_WINDOW.lock().unwrap();
                let was_leased = previous.is_some();
                if let Some(target) = target {
                    if target.source != 0 && foreground.0 as usize == target.source {
                        let window = handle
                            .webview_windows()
                            .into_values()
                            .find(|window| window.hwnd().is_ok_and(|hwnd| hwnd.0 as usize == target.window));
                        if window.is_some_and(|window| super::promote_to_key(&window).unwrap_or(false)) {
                            *previous = Some((target.source, target.window));
                            CARD_LEASE.store(on_card, Ordering::Relaxed);
                        }
                    }
                } else if let Some((source, owner)) = previous.take() {
                    // A pop-up closed under the pointer (Escape) can leave the foreground with
                    // nobody, or with another of our windows.
                    let closed = !unsafe { IsWindowVisible(HWND(owner as *mut _)) }.as_bool();
                    let ours = || super::window_pid(foreground) == std::process::id();
                    if foreground.0 as usize == owner || closed && (foreground.is_invalid() || ours()) {
                        let pid = super::window_pid(HWND(source as *mut _));
                        if crate::game_pause::app::holds_pid(pid) {
                            // A paused game runs again before it gets the keyboard back (the hand-off
                            // waits on its input thread); off the main thread, as the wait may be long.
                            let later = handle.clone();
                            std::thread::spawn(move || {
                                if crate::game_pause::app::resume_before_activating("hover lease ended") {
                                    let _ = later.run_on_main_thread(move || {
                                        super::window::restore_input_focus(HWND(source as *mut _));
                                    });
                                }
                            });
                        } else {
                            super::window::restore_input_focus(HWND(source as *mut _));
                        }
                    }
                }
                HOVER_LEASE.store(previous.is_some(), Ordering::Relaxed);
                if was_leased != previous.is_some() {
                    if let Some(service) = handle.try_state::<crate::state::Shared>() {
                        crate::record(
                            &handle,
                            &service,
                            serde_json::json!({
                                "check": "windows-input-focus", "hover": previous.is_some(),
                                "foreground": unsafe { GetForegroundWindow() }.0 as usize,
                            }),
                        );
                    }
                }
            }
            FOCUS_PENDING.store(false, Ordering::Relaxed);
        })
        .is_err()
    {
        FOCUS_PENDING.store(false, Ordering::Relaxed);
    }
}

pub fn start_mouse_guard(app: &tauri::AppHandle) -> Result<(), String> {
    let mut running = RUNNING.lock().unwrap();
    if running.is_some() {
        return Ok(());
    }
    let (sender, receiver) = mpsc::sync_channel::<Press>(1024);
    let (keys, key_receiver) = mpsc::sync_channel(1024);
    let (buttons, button_receiver) = mpsc::sync_channel::<u8>(16);
    let (ready_tx, ready_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("kimochi-mouse-guard".into())
        .spawn(move || unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
            HOOK.with(|state| {
                *state.borrow_mut() = Some(Hook {
                    sender,
                    keys,
                    key_owners: [false; 256],
                    keys_down: [false; 256],
                    owners: [None, None],
                    moved_at: 0,
                    swapped: GetSystemMetrics(SM_SWAPBUTTON) != 0,
                    buttons,
                    buttons_owned: 0,
                    lookup_owned: 0,
                })
            });
            let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
            let hook = match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0) {
                Ok(hook) => hook,
                Err(error) => {
                    HOOK.with(|state| state.borrow_mut().take());
                    let _ = ready_tx.send(Err(format!("mouse click guard: {error}")));
                    return;
                }
            };
            let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), module, 0);
            if let Err(error) = &keyboard {
                let _ = UnhookWindowsHookEx(hook);
                HOOK.with(|state| state.borrow_mut().take());
                let _ = ready_tx.send(Err(format!("keyboard guard: {error}")));
                return;
            }
            let _ = ready_tx.send(Ok(GetCurrentThreadId()));
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = UnhookWindowsHookEx(hook);
            if let Ok(keyboard) = keyboard {
                let _ = UnhookWindowsHookEx(keyboard);
            }
            HOOK.with(|state| state.borrow_mut().take());
            PRIMARY_DOWN.store(false, Ordering::Relaxed);
            BLOCKED_MODIFIERS.store(0, Ordering::Relaxed);
        })
        .map_err(|error| error.to_string())?;
    *running = Some(ready_rx.recv().map_err(|error| error.to_string())??);
    let app = app.clone();
    let key_app = app.clone();
    let button_app = app.clone();
    std::thread::Builder::new()
        .name("kimochi-mouse-shortcuts".into())
        .spawn(move || {
            for button in button_receiver {
                mouse_buttons::fire(&button_app, button);
            }
        })
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("kimochi-key-delivery".into())
        .spawn(move || {
            for event in key_receiver {
                let (key, down, region, nav) = match event {
                    KeyEvent::PauseEscape => {
                        crate::hotkeys::pause_escape(&key_app);
                        continue;
                    }
                    KeyEvent::Modal { key, down, region, nav } => (key, down, region, nav),
                };
                let Some(name) = key_name(key) else { continue };
                let payload = serde_json::json!({ "key": name, "type": if down { "keydown" } else { "keyup" } });
                if region && matches!(key, 13 | 27 | 32) {
                    let _ = key_app.emit("region-key", &payload);
                }
                if nav {
                    let _ = key_app.emit("controller-key", &payload);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("kimochi-mouse-delivery".into())
        .spawn(move || {
            for press in receiver {
                let label = if press.target.popup { "popup-host" } else { "overlay" };
                let x = (f64::from(press.x) - press.target.origin.0) / press.target.scale;
                let y = (f64::from(press.y) - press.target.origin.1) / press.target.scale;
                if press.moved {
                    let _ = app.emit_to(
                        label,
                        "windows-pointer-button",
                        serde_json::json!({ "x": x, "y": y, "button": press.button, "move": true }),
                    );
                    continue;
                }
                let _ = app.emit_to(
                    label,
                    "windows-pointer-button",
                    serde_json::json!({ "x": x, "y": y, "button": press.button, "down": press.down }),
                );
                // A Quick Shot box starts where this press says; a ghost anchor shows up here
                // as a point away from where the page's own pointer events put the cursor.
                let (origin, injected) = press_origin(press.flags, press.extra);
                crate::debug_report::trace(
                    &app,
                    serde_json::json!({
                        "check": "pointer-press",
                        "window": label,
                        "button": press.button,
                        "down": press.down,
                        "screen": [press.x, press.y],
                        "local": [x, y],
                        "targetOrigin": [press.target.origin.0, press.target.origin.1],
                        "targetScale": press.target.scale,
                        "source": origin,
                        "injected": injected,
                    }),
                );
            }
        })
        .map_err(|error| error.to_string())?;
    Ok(())
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let up = matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP);
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let key = info.vkCode;
        if key < 256 && (down || up) && !protected_key(key) {
            let consumed = HOOK.with(|state| {
                let mut state = state.borrow_mut();
                let Some(hook) = state.as_mut() else { return false };
                let region = REGION.load(Ordering::Relaxed);
                let nav = NAV.load(Ordering::Relaxed);
                let foreground = unsafe { GetForegroundWindow() };
                let ours = super::window_pid(foreground) == std::process::id();
                let mut point = POINT::default();
                let hover = unsafe { GetCursorPos(&mut point) }.is_ok() && target_at(point).is_some();
                let source = TARGETS
                    .try_lock()
                    .ok()
                    .is_some_and(|targets| targets.iter().any(|t| t.source == foreground.0 as usize));
                let owned = hook.key_owners[key as usize];
                let was_down = hook.keys_down[key as usize];
                hook.keys_down[key as usize] = down;
                // Pause game: Escape pressed on the paused game resumes it, and never reaches
                // the game (which would act on it once resumed). Its release and repeats are
                // swallowed with it, as an owned key.
                if key == 27
                    && down
                    && !was_down
                    && MANUAL_PAUSE.load(Ordering::Relaxed)
                    && !region
                    && !nav
                    && !foreground.0.is_null()
                    && foreground.0 as usize == SOURCE_WINDOW.load(Ordering::Relaxed)
                {
                    if hook.keys.try_send(KeyEvent::PauseEscape).is_err() {
                        return false;
                    }
                    hook.key_owners[key as usize] = true;
                    return true;
                }
                if !captures_key(
                    owned,
                    down,
                    was_down,
                    region || nav,
                    hover,
                    ours,
                    modal_key_target(region, nav, key, source),
                ) {
                    return false;
                }
                if down
                    && (region || nav)
                    && key_name(key).is_some()
                    && hook.keys.try_send(KeyEvent::Modal { key, down: true, region, nav }).is_err()
                {
                    return owned;
                }
                if up {
                    let _ = hook.keys.try_send(KeyEvent::Modal { key, down: false, region, nav });
                }
                hook.key_owners[key as usize] = down;
                if down {
                    BLOCKED_MODIFIERS.fetch_or(modifier_bit(key), Ordering::Relaxed);
                } else {
                    BLOCKED_MODIFIERS.fetch_and(!modifier_bit(key), Ordering::Relaxed);
                }
                true
            });
            if consumed {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_shot_editing_keys_work_with_a_foreign_foreground_and_no_window_source() {
        // Quick Shot leaves the game focused and its full-display target has source == 0.
        // Previously Escape was delivered to that game, leaving the selector stuck open.
        for key in [13, 27, 32] {
            let target = modal_key_target(true, false, key, false);
            assert!(captures_key(false, true, false, true, false, false, target));
            // Closing the selector on key-down must not leak the matching release.
            assert!(captures_key(true, false, true, false, false, false, false));
            assert!(!captures_key(false, true, false, false, false, false, modal_key_target(false, false, key, false)));
        }
        for key in [9, 18, 65, 91, 162] {
            assert!(
                !captures_key(false, true, false, true, false, false, modal_key_target(true, false, key, false)),
                "foreign app keeps key {key}"
            );
        }
    }

    #[test]
    fn controller_menu_keys_work_while_the_game_keeps_the_foreground() {
        // Opened from the keyboard: the game is in front (not ours), no scanned text names its
        // window (source false). Every menu key is captured and its release follows.
        for key in [13, 27, 32, 37, 38, 39, 40] {
            let target = modal_key_target(false, true, key, false);
            assert!(captures_key(false, true, false, true, false, false, target), "menu key {key}");
            assert!(captures_key(true, false, true, false, false, false, false), "release of {key}");
            // Menu closed: the game gets the key again.
            assert!(!captures_key(false, true, false, false, false, false, modal_key_target(false, false, key, false)));
        }
        // Ordinary typing and the OS's escape routes stay the game's while the menu is open.
        for key in [9, 18, 65, 91, 162] {
            assert!(
                !captures_key(false, true, false, true, false, false, modal_key_target(false, true, key, false)),
                "game keeps key {key}"
            );
        }
    }

    #[test]
    fn a_press_says_whether_it_was_a_mouse_a_pen_or_a_finger() {
        assert_eq!(press_origin(0, 0), ("mouse", false));
        assert_eq!(press_origin(0x1, 0), ("mouse", true));
        assert_eq!(press_origin(0, 0xFF51_5700), ("pen", false));
        assert_eq!(press_origin(0, 0xFF51_5780), ("touch", false));
        // Another app's extra info is not the pen signature.
        assert_eq!(press_origin(0, 0x1234_5678), ("mouse", false));
    }

    #[test]
    fn a_popup_takes_the_wheel_from_the_game_under_it_and_from_nothing_else() {
        let card = Card { rect: Rect { x: 100., y: 100., width: 300., height: 200. }, window: 7, source: 9 };
        assert!(covers_pointer(&card, 150., 150., 7, true));
        // Still click-through: Windows names the game under the pop-up.
        assert!(covers_pointer(&card, 150., 150., 9, false));
        assert!(!covers_pointer(&card, 99., 150., 9, false), "beside it the wheel is the game's");
        assert!(!covers_pointer(&card, 150., 300., 9, false), "the far edge is outside");
        assert!(!covers_pointer(&card, 150., 150., 8, false), "another app's window over the pop-up");
        let display = Card { source: 0, ..card };
        assert!(covers_pointer(&display, 150., 150., 8, false));
        assert!(!covers_pointer(&display, 150., 150., 8, true), "another of Kimochi's windows over it");
        assert!(!covers_pointer(&display, 150., 150., 0, false));
    }

    #[test]
    fn a_passed_wheel_keeps_its_turn_its_keys_and_a_point_left_of_the_main_display() {
        let down = (-120i32 as u32) << 16;
        let wparam = wheel_wparam(down, false, true);
        assert_eq!((wparam >> 16) as u16 as i16, -120);
        assert_eq!(wparam & 0xFFFF, 0x8);
        assert_eq!(wheel_wparam(120 << 16, true, false), (120 << 16) | 0x4);
        let lparam = point_lparam(-1500, 40);
        assert_eq!((lparam & 0xFFFF) as u16 as i16, -1500);
        assert_eq!(((lparam >> 16) & 0xFFFF) as u16 as i16, 40);
    }

    #[test]
    fn a_mouse_on_a_word_never_takes_the_games_focus_but_one_on_a_popup_does() {
        assert!(!lease_wanted(false, false));
        assert!(lease_wanted(true, false));
        assert!(lease_wanted(false, true));
    }

    #[test]
    fn a_popup_takes_the_foreground_only_from_the_game_and_names_who_gets_it_back() {
        let rect = Rect { x: 0., y: 0., width: 1., height: 1. };
        let card = Card { rect, window: 7, source: 9 };
        assert_eq!(lease_of(&card, 9, false, false), Some(Lease { source: 9, window: 7 }));
        assert_eq!(lease_of(&card, 8, false, false), None, "another app in front of the game");
        assert_eq!(lease_of(&card, 5, true, false), None, "Kimochi's own window, opened by the reader");
        assert!(lease_of(&card, 5, true, true).is_some(), "a nested pop-up's window took it over");
        assert_eq!(lease_of(&card, 8, false, true), None, "the reader switched away meanwhile");
        let display = Card { source: 0, ..card };
        assert_eq!(lease_of(&display, 8, false, false), Some(Lease { source: 8, window: 7 }));
        assert_eq!(lease_of(&display, 5, true, false), None);
        assert_eq!(lease_of(&display, 0, false, false), None);
    }

    #[test]
    fn a_claimed_key_keeps_its_release_after_the_menu_closes_or_focus_changes() {
        assert!(captures_key(false, true, false, true, false, false, true));
        assert!(captures_key(true, false, true, false, false, false, false));
        assert!(captures_key(true, true, true, false, false, false, false));
    }

    #[test]
    fn keys_held_before_opening_do_not_lose_their_release() {
        assert!(!captures_key(false, false, true, true, false, true, false));
        assert!(!captures_key(false, true, true, true, false, true, false));
    }

    #[test]
    fn another_application_keeps_its_keys_and_dictionary_fields_keep_typing() {
        assert!(!captures_key(false, true, false, true, false, false, false));
        assert!(!captures_key(false, true, false, false, true, true, false));
        assert!(captures_key(false, true, false, false, true, false, true));
    }

    #[test]
    fn system_escape_routes_stay_available_but_menu_modifiers_are_guarded() {
        for key in [9, 18, 91, 92, 164, 165] {
            assert!(protected_key(key));
        }
        for key in [13, 16, 17, 27, 37, 160, 163] {
            assert!(!protected_key(key));
        }
        assert_eq!(modifier_bit(160) | modifier_bit(161), 3);
        assert_eq!(modifier_bit(162) | modifier_bit(163), 12);
    }
}

fn target_at(point: POINT) -> Option<Target> {
    let root = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
    // Where the reader sees the cursor, over a game Magpie scales (as in `mouse_proc`).
    let (x, y) = super::magpie::shown_press((f64::from(point.x), f64::from(point.y)))
        .unwrap_or((f64::from(point.x), f64::from(point.y)));
    TARGETS
        .try_lock()
        .ok()?
        .iter()
        .find(|target| {
            let r = target.rect;
            x >= r.x
                && x < r.x + r.width
                && y >= r.y
                && y < r.y + r.height
                && unsafe { IsWindowVisible(HWND(target.window as *mut _)) }.as_bool()
                && (root.0 as usize == target.window || root.0 as usize == target.source)
        })
        .copied()
}

/// Whether a bound mouse button can fire: the hook that catches it is the mouse guard, which
/// runs for the app's lifetime, so there is nothing to install or remove here.
pub fn sync_mouse_buttons(_app: &tauri::AppHandle, wanted: bool) -> Result<(), String> {
    if wanted && RUNNING.lock().unwrap().is_none() {
        return Err("the mouse hook is not running".into());
    }
    Ok(())
}

/// Middle, back and forward against the lookup button and the bound buttons. With nothing bound and nothing owned
/// this is a match on the message and two loads; when a button fires, one `try_send`.
/// True when the event is swallowed.
fn bound_button(message: u32, info: &MSLLHOOKSTRUCT) -> bool {
    let (button, down) = match message {
        WM_MBUTTONDOWN => (Button::Middle, true),
        WM_MBUTTONUP => (Button::Middle, false),
        WM_XBUTTONDOWN | WM_XBUTTONUP => {
            let button = match (info.mouseData >> 16) as u16 {
                XBUTTON1 => Button::Back,
                XBUTTON2 => Button::Forward,
                _ => return false,
            };
            (button, message == WM_XBUTTONDOWN)
        }
        _ => return false,
    };
    let injected = info.flags & LLMHF_INJECTED != 0;
    HOOK.with(|state| {
        let mut state = state.borrow_mut();
        let Some(hook) = state.as_mut() else { return false };
        // The lookup key first: a button that is both stays the lookup key (Settings warns).
        match mouse_buttons::lookup_transition(&mut hook.lookup_owned, button, down, injected) {
            Some(Step::Swallow) => return true,
            Some(_) => return false,
            None => {}
        }
        match mouse_buttons::step(&mut hook.buttons_owned, mouse_buttons::armed(), button, down, injected) {
            Step::Pass => false,
            Step::Swallow => true,
            Step::Fire => {
                let _ = hook.buttons.try_send(button as u8);
                true
            }
        }
    })
}

/// Whether a card has the pointer at a point where `root` is the window on top: the card's own
/// window, or the game (the pop-up's window can still be click-through just after it opens). With a
/// display as the source (0) there is no game window to name, so anything not Kimochi's counts.
fn covers_pointer(card: &Card, x: f64, y: f64, root: usize, root_is_ours: bool) -> bool {
    let r = card.rect;
    let inside = x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
    inside && root != 0 && (root == card.window || root == card.source || card.source == 0 && !root_is_ours)
}

fn held(key: u16) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(key)) } as u16) & 0x8000 != 0
}

/// Where the reader sees a cursor position, over a game Magpie scales (as in `mouse_proc`).
fn shown_point(point: POINT) -> (f64, f64) {
    let at = (f64::from(point.x), f64::from(point.y));
    super::magpie::shown_press(at).unwrap_or(at)
}

/// The dictionary pop-up's card at a cursor position. Runs in the mouse hook: never waits.
fn card_at(point: POINT) -> Option<Card> {
    let cards = CARDS.try_lock().ok()?;
    if cards.is_empty() {
        return None;
    }
    let (x, y) = shown_point(point);
    let root = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
    let ours = super::window_pid(root) == std::process::id();
    let card = cards.iter().find(|card| covers_pointer(card, x, y, root.0 as usize, ours)).copied()?;
    unsafe { IsWindowVisible(HWND(card.window as *mut _)) }.as_bool().then_some(card)
}

/// The window of a web view that handles input: WebView2 puts Chromium's under the app's own.
fn web_input_window(window: HWND) -> Option<HWND> {
    unsafe extern "system" fn visit(child: HWND, found: LPARAM) -> windows::core::BOOL {
        let mut name = [0u16; 64];
        let length = unsafe { GetClassNameW(child, &mut name) }.max(0) as usize;
        if String::from_utf16_lossy(&name[..length]) == "Chrome_RenderWidgetHostHWND" {
            unsafe { *(found.0 as *mut HWND) = child };
            return false.into();
        }
        true.into()
    }
    let mut found = HWND::default();
    let _ = unsafe { EnumChildWindows(Some(window), Some(visit), LPARAM(&mut found as *mut HWND as isize)) };
    (!found.is_invalid()).then_some(found)
}

/// The `wParam` of a wheel message: the turn in its high word, the held keys in its low one.
fn wheel_wparam(mouse_data: u32, shift: bool, control: bool) -> usize {
    const MK_SHIFT: u32 = 0x4;
    const MK_CONTROL: u32 = 0x8;
    let keys = if shift { MK_SHIFT } else { 0 } | if control { MK_CONTROL } else { 0 };
    ((mouse_data & 0xFFFF_0000) | keys) as usize
}

/// The `lParam` of a mouse message: a screen point, each half a signed 16-bit number.
fn point_lparam(x: i32, y: i32) -> isize {
    ((x as u16 as u32) | ((y as u16 as u32) << 16)) as i32 as isize
}

/// The wheel turned over a dictionary pop-up: post it to the pop-up's web view and keep it from
/// everything else. False leaves it alone. A posted message is a real wheel to the page (it scrolls
/// smoothly, and the engine's own wheel shortcuts work), but no input a game could read.
fn pass_wheel(message: u32, info: &MSLLHOOKSTRUCT) -> bool {
    let Some(card) = card_at(info.pt) else { return false };
    let Some(web) = web_input_window(HWND(card.window as *mut _)) else { return false };
    let (x, y) = shown_point(info.pt);
    let wparam = wheel_wparam(info.mouseData, held(VK_SHIFT.0), held(VK_CONTROL.0));
    unsafe { PostMessageW(Some(web), message, WPARAM(wparam), LPARAM(point_lparam(x as i32, y as i32))) }.is_ok()
}

pub fn stop_mouse_guard() {
    TARGETS.lock().unwrap().clear();
    CARDS.lock().unwrap().clear();
    if let Some(id) = RUNNING.lock().unwrap().take() {
        let _ = unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// The pointer moved: while a left press here is held, the page hears where to. A scrollbar's thumb is
/// dragged past the window's edge, where the page gets no moves of its own. Never consumed.
fn held_move(info: &MSLLHOOKSTRUCT) {
    HOOK.with(|state| {
        let mut state = state.borrow_mut();
        let Some(hook) = state.as_mut() else { return };
        let Some(target) = hook.owners[usize::from(hook.swapped)] else { return };
        if info.time.wrapping_sub(hook.moved_at) < MOVE_EVERY_MS {
            return;
        }
        hook.moved_at = info.time;
        let (x, y) = super::magpie::shown_press((f64::from(info.pt.x), f64::from(info.pt.y)))
            .map_or((info.pt.x, info.pt.y), |(x, y)| (x as i32, y as i32));
        let press =
            Press { target, x, y, button: 0, down: true, moved: true, flags: info.flags, extra: info.dwExtraInfo };
        let _ = hook.sender.try_send(press);
    })
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        let message = wparam.0 as u32;
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if matches!(message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) && pass_wheel(message, info) {
            return LRESULT(1);
        }
        if message == WM_MOUSEMOVE {
            held_move(info);
        }
        if bound_button(message, info) {
            return LRESULT(1);
        }
        let transition = match message {
            WM_LBUTTONDOWN => Some((0, true)),
            WM_LBUTTONUP => Some((0, false)),
            WM_RBUTTONDOWN => Some((1, true)),
            WM_RBUTTONUP => Some((1, false)),
            _ => None,
        };
        if let Some((physical, down)) = transition {
            let consumed = HOOK.with(|state| {
                let mut state = state.borrow_mut();
                let Some(hook) = state.as_mut() else {
                    return false;
                };
                let button = if physical == usize::from(hook.swapped) { 0 } else { 2 };
                // While Magpie hands the mouse to the game it scales, the press is at the game's
                // real (hidden) window; the reader pressed where the cursor is shown, on the picture
                // the regions are placed over. Which window gets the press is still `info.pt`'s.
                let (x, y) = super::magpie::shown_press((f64::from(info.pt.x), f64::from(info.pt.y)))
                    .map_or((info.pt.x, info.pt.y), |(x, y)| (x as i32, y as i32));
                if down {
                    let target = TARGETS.try_lock().ok().and_then(|targets| {
                        targets
                            .iter()
                            .find(|target| {
                                let r = target.rect;
                                let hit = f64::from(x) >= r.x
                                    && f64::from(x) < r.x + r.width
                                    && f64::from(y) >= r.y
                                    && f64::from(y) < r.y + r.height;
                                if !hit {
                                    return false;
                                }
                                let window = HWND(target.window as *mut _);
                                let root = unsafe { GetAncestor(WindowFromPoint(info.pt), GA_ROOT) };
                                unsafe { IsWindowVisible(window) }.as_bool()
                                    && !root.is_invalid()
                                    && (root == window
                                        || root.0 as usize == target.source
                                        // A display capture has no single source HWND.
                                        // Still leave other Kimochi panels above it alone.
                                        || (target.source == 0
                                            && super::window_pid(root) != super::window_pid(window)))
                            })
                            .copied()
                    });
                    if let Some(target) = target {
                        let press = Press {
                            target,
                            x,
                            y,
                            button,
                            down,
                            moved: false,
                            flags: info.flags,
                            extra: info.dwExtraInfo,
                        };
                        if hook.sender.try_send(press).is_ok() {
                            hook.owners[physical] = Some(target);
                            if button == 0 {
                                PRIMARY_DOWN.store(true, Ordering::Relaxed);
                            }
                            return true;
                        }
                    }
                } else if let Some(target) = hook.owners[physical].take() {
                    let _ = hook.sender.try_send(Press {
                        target,
                        x,
                        y,
                        button,
                        down,
                        moved: false,
                        flags: info.flags,
                        extra: info.dwExtraInfo,
                    });
                    if button == 0 {
                        PRIMARY_DOWN.store(false, Ordering::Relaxed);
                    }
                    // Consume the matching release even if the pointer left or the
                    // overlay disappeared. Never deliver half a gesture to the game.
                    return true;
                }
                false
            });
            if consumed {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
