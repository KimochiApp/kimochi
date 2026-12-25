//! Global shortcuts, using Electron's accelerator syntax unchanged.
//!
//! `global-hotkey` accepts `CommandOrControl` (mapping to Super on macOS) and digit
//! names such as `8`, so `CommandOrControl+Shift+8` and the rest of
//! `src/shared/defaults.ts` register without translation.
use crate::actions;
use crate::mouse_buttons::Button as MouseButton;
use crate::settings::{merged_hotkeys, Settings};
use crate::state::Shared;
use serde_json::{json, Value};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Emitter;
use tauri::Manager;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// The longest a suspension can last without being lifted, in case the window that asked
/// for it goes away without saying so. Recording a shortcut takes seconds, not minutes.
const SUSPEND_LIMIT: Duration = Duration::from_secs(120);

/// Which action shortcuts are registered, and whether they are suspended while Settings
/// records a new shortcut or gamepad button. Only the action shortcuts are tracked, so
/// suspending never touches the region editor's Escape / Return keys.
struct Registry {
    suspended: bool,
    /// Bumped on every suspend, so a stale safety timer cannot lift a newer suspension.
    generation: u64,
    active: Vec<Shortcut>,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry { suspended: false, generation: 0, active: Vec::new() });

fn lock() -> std::sync::MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether actions are suspended; the gamepad poller checks this before dispatching.
pub fn suspended() -> bool {
    lock().suspended
}

/// A shortcut nobody presses, only ever released: see `flush_releases`.
#[cfg(target_os = "linux")]
const FLUSH_SHORTCUT: &str = "Control+Alt+Shift+Super+F24";

/// Make the shortcuts released so far take effect; call it after the last `unregister`.
///
/// On X11, `global-hotkey` leaves its ungrab requests in its connection's write buffer, and they
/// reach the X server only with its next request that waits for a reply. Without one, the last
/// key released stays grabbed: Space, after the region editor, reached no other app until
/// Kimochi quit. Releasing any shortcut starts with such a request (a keymap lookup), so release
/// one that is never registered.
#[cfg(target_os = "linux")]
fn flush_releases(app: &tauri::AppHandle) {
    if let Ok(shortcut) = Shortcut::from_str(FLUSH_SHORTCUT) {
        let _ = app.global_shortcut().unregister(shortcut);
    }
}

#[cfg(not(target_os = "linux"))]
fn flush_releases(_app: &tauri::AppHandle) {}

/// Re-register every enabled shortcut. Failures are reported per key rather than
/// aborting the set, so one bad accelerator cannot disable the others silently.
///
/// While suspended this only clears the old set: a save during recording must not bring
/// the shortcuts back early, and `suspend(false)` registers the saved set afterwards.
pub fn apply(app: &tauri::AppHandle, settings: &Arc<Settings>) -> Value {
    #[cfg(target_os = "linux")]
    if crate::platform::capabilities()["session"]["backend"] == "wayland" {
        return crate::platform::shortcuts::apply(app, settings, suspended());
    }
    let mut registry = lock();
    let _ = app.global_shortcut().unregister_all();
    registry.active.clear();
    crate::mouse_buttons::disarm();
    // That also took the region editor's and the controller menu's keys; put back any
    // still in use.
    let _ = sync_keys(app);
    flush_releases(app);
    if registry.suspended {
        return json!({ "registered": [], "failed": [], "suspended": true });
    }
    register(app, settings, &mut registry)
}

/// Suspend (`true`) or restore (`false`) the action shortcuts and gamepad actions, so a
/// combination pressed while recording is captured instead of firing. Restoring returns
/// the same report as `apply`. Both directions are idempotent.
pub fn suspend(app: &tauri::AppHandle, settings: &Arc<Settings>, on: bool) -> Value {
    #[cfg(target_os = "linux")]
    if crate::platform::capabilities()["session"]["backend"] == "wayland" {
        let mut registry = lock();
        registry.suspended = on;
        registry.generation += 1;
        let generation = registry.generation;
        drop(registry);
        if on {
            let app = app.clone();
            let settings = settings.clone();
            std::thread::spawn(move || {
                std::thread::sleep(SUSPEND_LIMIT);
                if lock().generation == generation {
                    resume(&app, &settings);
                }
            });
        }
        return crate::platform::shortcuts::apply(app, settings, on);
    }
    let mut registry = lock();
    if on {
        registry.generation += 1;
        let generation = registry.generation;
        registry.suspended = true;
        crate::mouse_buttons::disarm();
        let shortcuts = app.global_shortcut();
        for shortcut in registry.active.drain(..) {
            let _ = shortcuts.unregister(shortcut);
        }
        flush_releases(app);
        drop(registry);
        // Safety net: never leave the shortcuts off if nobody restores them.
        let app = app.clone();
        let settings = settings.clone();
        std::thread::spawn(move || {
            std::thread::sleep(SUSPEND_LIMIT);
            if lock().generation == generation {
                resume(&app, &settings);
            }
        });
        return json!({ "registered": [], "failed": [], "suspended": true });
    }
    if !registry.suspended {
        // Already live; report the current set without re-registering it.
        return json!({ "registered": [], "failed": [], "suspended": false, "unchanged": true });
    }
    registry.suspended = false;
    let shortcuts = app.global_shortcut();
    for shortcut in registry.active.drain(..) {
        let _ = shortcuts.unregister(shortcut);
    }
    register(app, settings, &mut registry)
}

/// Lift a suspension if one is in place; used when a window hides or the timer runs out.
pub fn resume(app: &tauri::AppHandle, settings: &Arc<Settings>) {
    if suspended() {
        suspend(app, settings, false);
    }
}

fn register(app: &tauri::AppHandle, settings: &Arc<Settings>, registry: &mut Registry) -> Value {
    let shortcuts = app.global_shortcut();
    let mut registered = Vec::new();
    let mut failed = Vec::new();
    let mut buttons: Vec<(String, MouseButton)> = Vec::new();
    for (name, definition) in merged_hotkeys(settings) {
        if definition.get("enabled") == Some(&Value::Bool(false)) {
            continue;
        }
        let Some(accelerator) = definition.get("accelerator").and_then(Value::as_str) else {
            failed.push(json!({"name": name, "accelerator": null, "error": "no accelerator"}));
            continue;
        };
        // No keys: a menu item with only a controller chord, or none yet. Nothing to register.
        if accelerator.is_empty() && actions::is_menu_item(&name) {
            continue;
        }
        // Mouse buttons are caught by the platform's input hook, not registered as shortcuts.
        if let Some(button) = MouseButton::parse(accelerator) {
            if buttons.iter().any(|(_, bound)| *bound == button) {
                failed.push(json!({"name": name, "accelerator": accelerator,
                    "error": "this mouse button is already bound"}));
            } else {
                buttons.push((name, button));
            }
            continue;
        }
        let parsed = match Shortcut::from_str(accelerator) {
            Ok(parsed) => parsed,
            Err(e) => {
                failed.push(json!({"name": name, "accelerator": accelerator, "error": e.to_string()}));
                continue;
            }
        };
        let action = name.clone();
        let result = shortcuts.on_shortcut(parsed, move |app, _shortcut, event| {
            // Fire on press only: the plugin reports release as a second event.
            if event.state != ShortcutState::Pressed {
                return;
            }
            let service = app.state::<Shared>().inner().clone();
            actions::dispatch(app, &service, &action);
        });
        match result {
            Ok(()) => {
                registry.active.push(parsed);
                registered.push(name)
            }
            Err(e) => failed.push(json!({"name": name, "accelerator": accelerator, "error": e.to_string()})),
        }
    }
    // Always, even with no button bound: an empty set removes a hook that is no longer needed.
    match crate::mouse_buttons::bind(app, &buttons) {
        Ok(()) => registered.extend(buttons.into_iter().map(|(name, _)| name)),
        Err(error) => failed.extend(
            buttons
                .into_iter()
                .map(|(name, button)| json!({"name": name, "accelerator": button.accelerator(), "error": error})),
        ),
    }
    json!({ "registered": registered, "failed": failed })
}

/// Whether the region editor's keys and the controller menu's keys are wanted. Atomics, not
/// a lock: the key handlers read these on the main thread while `sync_keys` may be waiting
/// on that same thread to register a key.
static REGION_KEYS: AtomicBool = AtomicBool::new(false);
static NAV_KEYS: AtomicBool = AtomicBool::new(false);
/// Whether Escape resumes the game (the reader paused it with Pause game).
static PAUSE_KEYS: AtomicBool = AtomicBool::new(false);
/// Escape while the reader has the game paused and neither the region editor nor the controller
/// menu has it: the overlay resumes the game. From the global shortcut here, or Windows' keyboard hook.
pub fn pause_escape(app: &tauri::AppHandle) {
    let _ = app.emit("pause-escape", json!({}));
}
/// Serialises `sync_keys`, so two callers cannot both decide to register the same key.
#[cfg(not(target_os = "windows"))]
static KEYS_SYNC: Mutex<()> = Mutex::new(());

#[cfg(not(target_os = "windows"))]
const REGION_KEY_NAMES: [&str; 3] = ["Escape", "Enter", "Space"];
#[cfg(not(target_os = "windows"))]
const NAV_KEY_NAMES: [&str; 7] = ["Up", "Down", "Left", "Right", "Enter", "Escape", "Space"];

/// Escape and Return for the region editor, as global shortcuts while it is open.
///
/// The overlay is a borderless non-activating panel, which AppKit will not make key, so
/// it never receives the keyboard; the reader's game keeps it. Registering these keys
/// for the editor's lifetime delivers them anyway, without activating anything, and
/// releasing them afterwards hands them straight back to the game. Space reports both
/// press and release (held, it moves a box being drawn); the others only presses.
pub fn set_region_keys(app: &tauri::AppHandle, on: bool) -> Result<(), String> {
    REGION_KEYS.store(on, Ordering::SeqCst);
    sync_keys(app)
}

/// The arrows, Return, Escape and Space for the controller menu, as global shortcuts while it
/// is open, delivered as `controller-key` events (Space switches word and character steps). The same bargain as `set_region_keys`, and
/// like those keys they are not action shortcuts, so `suspend` never touches them. The
/// arrows report release as well, so the overlay can stop its key repeat.
pub fn set_nav_keys(app: &tauri::AppHandle, on: bool) -> Result<(), String> {
    NAV_KEYS.store(on, Ordering::SeqCst);
    sync_keys(app)
}

/// Escape while the reader has the game paused (Pause game), delivered as `pause-escape`: the game cannot
/// take it then, and it would only reach the game on resume. The region editor and the
/// controller menu keep Escape while they are open.
pub fn set_pause_keys(app: &tauri::AppHandle, on: bool) -> Result<(), String> {
    if PAUSE_KEYS.swap(on, Ordering::SeqCst) == on {
        return Ok(());
    }
    sync_keys(app)
}

/// Register exactly the keys that the region editor and the controller menu want between
/// them. Escape and Return are shared, so one handler serves both owners and decides at
/// press time who hears about it; releasing one owner's keys never takes the other's.
#[cfg(target_os = "windows")]
fn sync_keys(_app: &tauri::AppHandle) -> Result<(), String> {
    crate::platform::set_keyboard_guard(
        REGION_KEYS.load(Ordering::SeqCst),
        NAV_KEYS.load(Ordering::SeqCst),
        PAUSE_KEYS.load(Ordering::SeqCst),
    );
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn sync_keys(app: &tauri::AppHandle) -> Result<(), String> {
    // Off the main thread, (un)registering blocks until the main thread runs it, while
    // holding KEYS_SYNC, which the main thread may be waiting for: hand the whole sync over
    // instead. It reads the wanted keys when it runs, so the latest request wins.
    if std::thread::current().name() != Some("main") {
        let handle = app.clone();
        return app
            .run_on_main_thread(move || {
                if let Err(error) = sync_keys(&handle) {
                    eprintln!("Controller keys: {error}");
                }
            })
            .map_err(|e| e.to_string());
    }
    let _serial = KEYS_SYNC.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let shortcuts = app.global_shortcut();
    let mut released = false;
    for key in ["Escape", "Enter", "Space", "Up", "Down", "Left", "Right"] {
        let parsed = Shortcut::from_str(key).map_err(|e| e.to_string())?;
        let wanted = (REGION_KEYS.load(Ordering::SeqCst) && REGION_KEY_NAMES.contains(&key))
            || (NAV_KEYS.load(Ordering::SeqCst) && NAV_KEY_NAMES.contains(&key))
            || (PAUSE_KEYS.load(Ordering::SeqCst) && key == "Escape");
        if !wanted {
            if shortcuts.is_registered(parsed) {
                let _ = shortcuts.unregister(parsed);
                released = true;
            }
            continue;
        }
        if shortcuts.is_registered(parsed) {
            continue;
        }
        shortcuts
            .on_shortcut(parsed, move |app, _shortcut, event| {
                let pressed = event.state == ShortcutState::Pressed;
                let kind = if pressed { "keydown" } else { "keyup" };
                if REGION_KEYS.load(Ordering::SeqCst) && REGION_KEY_NAMES.contains(&key) && (pressed || key == "Space")
                {
                    // The DOM's names: the editor replays these as keyboard events.
                    let name = if key == "Space" { " " } else { key };
                    let _ = app.emit("region-key", json!({ "key": name, "type": kind }));
                }
                if NAV_KEYS.load(Ordering::SeqCst) && NAV_KEY_NAMES.contains(&key) {
                    let name = match key {
                        "Up" => "ArrowUp",
                        "Down" => "ArrowDown",
                        "Left" => "ArrowLeft",
                        "Right" => "ArrowRight",
                        other => other,
                    };
                    if pressed || name.starts_with("Arrow") {
                        let _ = app.emit("controller-key", json!({ "key": name, "type": kind }));
                    }
                }
                if pressed
                    && key == "Escape"
                    && PAUSE_KEYS.load(Ordering::SeqCst)
                    && !REGION_KEYS.load(Ordering::SeqCst)
                    && !NAV_KEYS.load(Ordering::SeqCst)
                {
                    pause_escape(app);
                }
            })
            .map_err(|e| e.to_string())?;
    }
    if released {
        flush_releases(app);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_that_stand_alone_parse() {
        // What Settings records for a key on its own (`standsAlone` in accelerator.ts, #19).
        for accelerator in ["Insert", "Pause", "ScrollLock", "F8", "Shift+F8", "Shift+ScrollLock"] {
            assert!(Shortcut::from_str(accelerator).is_ok(), "{accelerator}");
        }
    }

    /// The last key released must reach other apps at once, not at the next shortcut change.
    /// Needs an X server where nothing else holds these keys, such as Xvfb:
    /// `DISPLAY=:97 cargo test hotkeys -- --ignored`
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs an X server"]
    fn x11_releases_the_last_key() {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};

        const SPACE: u8 = 65;
        let (other, screen) = x11rb::connect(None).unwrap();
        let root = other.setup().roots[screen].root;
        // Another client can grab the key only while Kimochi does not hold it.
        let free = || {
            let grab = other.grab_key(false, root, ModMask::default(), SPACE, GrabMode::ASYNC, GrabMode::ASYNC);
            let free = grab.unwrap().check().is_ok();
            other.ungrab_key(SPACE, root, ModMask::default()).unwrap().check().unwrap();
            free
        };
        let manager = global_hotkey::GlobalHotKeyManager::new().unwrap();
        let keys = REGION_KEY_NAMES.map(|key| Shortcut::from_str(key).unwrap());
        assert!(free());
        for key in keys {
            manager.register(key).unwrap();
        }
        assert!(!free());
        for key in keys {
            manager.unregister(key).unwrap();
        }
        // What `flush_releases` does.
        manager.unregister(Shortcut::from_str(FLUSH_SHORTCUT).unwrap()).unwrap();
        assert!(free());
    }
}
