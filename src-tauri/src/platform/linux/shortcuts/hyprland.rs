//! Hyprland: the portal registers Kimochi's shortcuts, but fires one only for a bind naming it, so
//! Kimochi adds those binds at runtime (`platform/linux/hyprland_binds.rs`). Hyprland also takes
//! modifier-only, non-consuming binds, so the dictionary's held Shift is offered here too.
use super::portal::{self, Held};
use super::{Backend, Bound, Run, Shortcut};
use crate::platform::linux::hyprland_binds;
use serde_json::{json, Value};

pub(super) struct Hyprland;

const SHIFT: [Held; 2] = [
    Held { name: "dictionaryShiftLeft", key: "Shift_L", description: "Hold Shift for dictionary lookup" },
    Held { name: "dictionaryShiftRight", key: "Shift_R", description: "Hold Shift for dictionary lookup" },
];

impl Backend for Hyprland {
    fn id(&self) -> &'static str {
        "portal"
    }
    fn bind(&self, run: &Run, shortcuts: &[Shortcut]) -> Result<Bound, String> {
        let keyed: Vec<hyprland_binds::Shortcut> = shortcuts
            .iter()
            .map(|s| hyprland_binds::Shortcut {
                id: portal::id(&s.name),
                accelerator: s.accelerator.clone(),
                description: s.description.clone(),
                passive: false,
            })
            .chain(SHIFT.iter().map(|h| hyprland_binds::Shortcut {
                id: portal::id(h.name),
                accelerator: h.key.to_owned(),
                description: h.description.to_owned(),
                passive: true,
            }))
            .collect();
        portal::bind(run, shortcuts, &SHIFT, |bound| {
            let keyed: Vec<_> = keyed.into_iter().filter(|k| bound.contains(&k.id)).collect();
            if !hyprland_binds::available() {
                // Registered, but Hyprland fires a global shortcut only for a bind naming it, and
                // Kimochi can't reach Hyprland to add one: say so, so Settings shows what to bind.
                return keyed
                    .iter()
                    .filter(|k| !k.passive)
                    .map(|k| json!({"name": k.id.strip_prefix("dev.kimochi.app.").unwrap_or(&k.id), "accelerator": k.accelerator, "error": "Kimochi can't reach Hyprland to add the key", "hyprland": true}))
                    .collect();
            }
            let accelerators: Vec<_> = keyed.iter().map(|k| (k.id.clone(), k.accelerator.clone())).collect();
            let failed = hyprland_binds::bind(keyed);
            // Kimochi's own binds hold both Shift keys, so Shift reaches it from the first press:
            // the overlay needn't fall back to looking up on hover until one arrives. (`publish`
            // sends the new capabilities.)
            if hyprland_binds::shift_bound() {
                crate::platform::linux::shift::portal_keys_added();
            }
            failed
                .into_iter()
                .map(|(id, error)| {
                    let accelerator = accelerators.iter().find(|(k, _)| *k == id).map(|(_, a)| a.clone());
                    json!({"name": id.strip_prefix("dev.kimochi.app.").unwrap_or(&id), "accelerator": accelerator, "error": error, "hyprland": true})
                })
                .collect()
        })
    }
    fn binds_extras(&self) -> bool {
        // The held Shift for dictionary lookup, which `xx-hotkey-v1` can't give: it fires a
        // modifier key only as a tap, on release.
        true
    }
    fn stop(&self) {
        hyprland_binds::unbind();
        super::portal::Portal.stop();
    }
}

/// What to do about shortcuts Kimochi could not bind on Hyprland, if any.
pub(super) fn remediation(report: &Value) -> Option<String> {
    let failed: Vec<String> = report["failed"]
        .as_array()?
        .iter()
        .filter(|f| f["hyprland"] == true)
        .filter_map(|f| Some(format!("{} ({})", f["name"].as_str()?, f["error"].as_str()?)))
        .collect();
    // The portal names Kimochi by its Flatpak app id inside a Flatpak, and as it registers outside one.
    let app = if crate::flatpak::in_flatpak() { "dev.kimochi.app" } else { "Kimochi" };
    (!failed.is_empty()).then(|| format!(
        "Hyprland could not take these shortcuts: {}. Choose another key here, or bind one in your Hyprland config to the global shortcut {app}:dev.kimochi.app.<name>, e.g. bind = SHIFT, F8, global, {app}:dev.kimochi.app.triggerScan (hyprland.conf) or hl.bind(\"SHIFT + F8\", hl.dsp.global(\"{app}:dev.kimochi.app.triggerScan\")) (Lua config) for Scan.",
        failed.join("; ")))
}
