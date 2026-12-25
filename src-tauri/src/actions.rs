//! One dispatch point for every user action, whatever triggered it: a global
//! shortcut, a gamepad button, the gamepad auto-scan trigger, the tray, or a panel
//! calling `trigger_action`. Keeping it single means two input paths can never fire
//! two different code paths for the same action.
use crate::state::Shared;
use serde_json::json;
use tauri::{Emitter, Manager};

/// Every name `trigger_action` accepts. Deliberately one central list: the
/// command-contract test reads it and compares it against the action names the
/// frontend actually calls, so a button cannot ship against an action that does not
/// exist.
pub const ACTIONS: &[&str] = &[
    // Commands. Only `triggerScan`, `quickShot`, `openControllerMenu` and the menu's items are bindable; the
    // rest are still reached from the tray, the panels and the overlay's radial menu.
    "triggerScan",
    // Draw an area anywhere and read it, whatever the source (the overlay's `quickShot`).
    "quickShot",
    "openControllerMenu",
    // The controller menu's items, each run directly by its own shortcut (`MENU_ITEM_ACTIONS`).
    "menuScan",
    "menuReadAlong",
    "menuAutoOcr",
    "menuTextHooker",
    "menuRecentText",
    "menuKimochi",
    "menuSettings",
    "menuPause",
    "menuPauseScan",
    "menuPauseReadAlong",
    "toggleOverlay",
    "setCropArea",
    "setAnkiCropArea",
    "playAudio",
    "selectAndScan",
    // View toggles. Rust does NOT flip these flags — the overlay owns the state and
    // writes it back through `view_flags`. Flipping here as well would toggle twice
    // and leave the switch looking dead in a more confusing way than not working.
    "toggleAutoOcr",
    "toggleTextOverlay",
    "toggleDebugOverlay",
    // Hover affordances. Cosmetic, emit-only.
    "hoverSelectRegionOn",
    "hoverSelectRegionOff",
    "hoverSourceOn",
    "hoverSourceOff",
    "hoverSourceDismiss",
];

/// The subset that can be bound to a shortcut or a gamepad button. The order also breaks
/// ties between gamepad chords of the same size: the earlier action wins.
pub const HOTKEY_ACTIONS: &[&str] = &[
    "triggerScan",
    "quickShot",
    "openControllerMenu",
    "menuScan",
    "menuReadAlong",
    "menuAutoOcr",
    "menuTextHooker",
    "menuRecentText",
    "menuKimochi",
    "menuSettings",
    "menuPause",
    "menuPauseScan",
    "menuPauseReadAlong",
];

/// The controller menu's items, by action, with the name and description Settings shows: each
/// runs that item without opening the menu (the overlay's `controller.runItem`). Unbound by
/// default. Names and descriptions mirror `COMMANDS` in ui/commands.js (scripts/radial-items.test.mjs).
pub const MENU_ITEM_ACTIONS: &[(&str, &str, &str)] = &[
    ("menuScan", "Scan & read along", "Scan, then step through the new text"),
    ("menuReadAlong", "Read along", "Step through the text word by word"),
    ("menuAutoOcr", "Auto OCR", "Turn automatic scanning on or off"),
    ("menuTextHooker", "Text Hooker", "The hooked text and its card"),
    ("menuRecentText", "Recent text", "Read lines from earlier again"),
    ("menuKimochi", "Kimochi", "Open Kimochi's window"),
    ("menuSettings", "Settings", "Open Settings, at OCR with an OCR source"),
    ("menuPause", "Pause game", "Pause the game in front, or resume it"),
    ("menuPauseScan", "Pause & scan", "Pause the game, then scan it"),
    ("menuPauseReadAlong", "Pause & read along", "Pause the game, then read along"),
];

/// Whether `name` is a controller menu item's own action.
pub fn is_menu_item(name: &str) -> bool {
    MENU_ITEM_ACTIONS.iter().any(|(action, _, _)| *action == name)
}

/// Commands that bring the overlay back if it is hidden, so a shortcut never appears
/// to do nothing. Deliberately excludes the toggles and the hover affordances: forcing
/// the overlay open because the pointer crossed the controller's Source button would be
/// a worse bug than the one this behaviour fixes.
const RESTORES_OVERLAY: &[&str] = &[
    "triggerScan",
    "quickShot",
    "openControllerMenu",
    "setCropArea",
    "setAnkiCropArea",
    "playAudio",
    "selectAndScan",
    // The menu's items act in the overlay, as the menu does.
    "menuScan",
    "menuReadAlong",
    "menuAutoOcr",
    "menuTextHooker",
    "menuRecentText",
    "menuKimochi",
    "menuSettings",
    "menuPause",
    "menuPauseScan",
    "menuPauseReadAlong",
];

pub fn dispatch(app: &tauri::AppHandle, service: &Shared, name: &str) {
    #[cfg(target_os = "linux")]
    if name == "openControllerMenu" && crate::platform::gamescope::controls_routed() {
        crate::gamepad::set_navigation(app, false, false);
        crate::platform::gamescope::return_to_game(app);
        return;
    }
    let visibility = {
        let mut view = service.view.lock().unwrap();
        view.action_seq += 1;
        view.last_action = Some(name.to_string());
        if name == "toggleOverlay" {
            view.overlay_visible = !view.overlay_visible;
            Some(view.overlay_visible)
        } else if RESTORES_OVERLAY.contains(&name) {
            view.overlay_visible = true;
            Some(true)
        } else {
            // Pure pass-through: emit and touch nothing.
            None
        }
    };
    #[cfg(target_os = "linux")]
    let visibility = if crate::platform::wayland_overlay_unavailable() {
        // The GTK overlay host stays hidden on this path. GNOME Shell uses the
        // logical view flags; do not map/hide or change input on an unrealized
        // GTK window (Tao's CursorIgnoreEvents(true) unwraps its absent GDK window).
        None
    } else {
        visibility
    };
    #[cfg(target_os = "linux")]
    let visibility = if crate::platform::capture::suppressed() { None } else { visibility };
    if let Some(visible) = visibility {
        if let Some(overlay) = app.get_webview_window("overlay") {
            let _ = if visible {
                overlay.show()
            } else {
                #[cfg(target_os = "linux")]
                if overlay.is_visible().unwrap_or(false) {
                    crate::platform::capture::mark_hidden();
                }
                overlay.hide()
            };
            if !visible {
                // Hidden overlays must not keep swallowing clicks.
                let _ = overlay.set_ignore_cursor_events(true);
                // Nor keep the controller and the arrow keys away from the game. Off this
                // thread: a keyboard shortcut runs us inside the shortcut plugin's handler,
                // which holds the lock that unregistering the navigation keys needs.
                if crate::gamepad::navigating() {
                    let app = app.clone();
                    std::thread::spawn(move || {
                        crate::gamepad::set_navigation(&app, false, false);
                        // The page has to leave the menu or Read along too: it renews navigation
                        // while one is open, which took the input back and showed the overlay again.
                        let _ = app.emit("controller-nav-cancel", json!({ "reason": "overlay hidden" }));
                    });
                }
            }
        }
    }
    let seq = service.view.lock().unwrap().action_seq;
    let _ = app.emit("hotkey", json!({ "name": name, "seq": seq }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bindable_action_is_dispatchable() {
        for name in HOTKEY_ACTIONS {
            assert!(ACTIONS.contains(name), "{name}");
        }
        // The controller menu lives in the overlay, so opening it must show the overlay.
        assert!(RESTORES_OVERLAY.contains(&"openControllerMenu"));
        for (name, _, _) in MENU_ITEM_ACTIONS {
            assert!(HOTKEY_ACTIONS.contains(name), "{name} must be bindable");
            assert!(RESTORES_OVERLAY.contains(name), "{name} acts in the overlay");
        }
    }

    #[test]
    fn toggles_and_hovers_have_no_overlay_side_effect() {
        for name in [
            "toggleAutoOcr",
            "toggleTextOverlay",
            "toggleDebugOverlay",
            "hoverSelectRegionOn",
            "hoverSelectRegionOff",
            "hoverSourceOn",
            "hoverSourceOff",
        ] {
            assert!(ACTIONS.contains(&name), "{name} must be dispatchable");
            assert!(!RESTORES_OVERLAY.contains(&name), "{name} must not force the overlay open");
        }
        // toggleOverlay is handled on its own branch and is not in the restore list.
        assert!(!RESTORES_OVERLAY.contains(&"toggleOverlay"));
    }
}
