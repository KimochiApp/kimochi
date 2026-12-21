//! Global shortcuts on Wayland (X11 uses tauri-plugin-global-shortcut in `hotkeys.rs`).
//!
//! One generic layer: `apply` turns the shortcut settings into `Shortcut`s, `plan` picks the
//! backends to try for this session, and the first that binds wins. Every backend implements
//! `Backend`, and each compositor's peculiarities stay in its own module:
//!
//! - `portal`: the XDG GlobalShortcuts portal (KDE Plasma, and any other desktop whose portal has it).
//! - `hyprland`: the portal, plus the binds Hyprland needs before it fires one (`hyprland_binds`).
//! - `gnome`: Kimochi's GNOME Shell extension, when it is running.
//! - `niri`: binds written to `~/.config/niri/kimochi.kdl`, for a niri without the portal.
//! - `xx_hotkey`: the `xx-hotkey-v1` Wayland protocol, first wherever the compositor offers it
//!   (Hyprland 0.57, niri after 26.04, FlakeWM).
//!
//! A backend that cannot bind hands over to the next in the plan (on niri: the portal, then the
//! kdl binds), so a shortcut is never bound twice. `xx_hotkey` binds what it can and hands the
//! rest on (`Bound::handed_on`): those shortcuts, and only those, go to the next backend.
mod gnome;
mod hyprland;
pub mod niri;
mod portal;
mod xx_hotkey;

use crate::{
    actions,
    settings::{merged_hotkeys, Settings},
    state::Shared,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use tauri::{Emitter, Manager};

pub use gnome::dispatch as dispatch_gnome;

static GENERATION: AtomicU64 = AtomicU64::new(0);
static AVAILABLE: AtomicBool = AtomicBool::new(false);
/// The plan starts with `xx-hotkey-v1`: the compositor decides which keys it takes.
static COMPOSITOR_DECIDES: AtomicBool = AtomicBool::new(false);
/// The plan goes on to Hyprland's backend, which takes a key `xx-hotkey-v1` found already bound
/// without asking the user anything (`xx_hotkey::Taken::HandOn`).
static HANDS_ON_TAKEN: AtomicBool = AtomicBool::new(false);
static REPORT: Mutex<Option<Value>> = Mutex::new(None);

/// The XKB keysym name of a key Settings records only where the compositor decides (`keys.anyKey`,
/// named as the DOM names it: `MediaPause`, `NumpadSubtract`, `PrintScreen`), for the backends
/// that spell keys by name (Hyprland's binds, the portal). `None` for every other key.
pub(crate) fn keysym_name(key: &str) -> Option<&'static str> {
    Some(match key {
        "Plus" | "NumpadAdd" => "KP_Add",
        "NumpadSubtract" => "KP_Subtract",
        "NumpadMultiply" => "KP_Multiply",
        "NumpadDivide" => "KP_Divide",
        "NumpadDecimal" => "KP_Decimal",
        "NumpadEnter" => "KP_Enter",
        "PrintScreen" => "Print",
        "ContextMenu" => "Menu",
        "NumLock" => "Num_Lock",
        "MediaPlayPause" | "MediaPlay" => "XF86AudioPlay",
        "MediaPause" => "XF86AudioPause",
        "MediaStop" => "XF86AudioStop",
        "MediaTrackNext" => "XF86AudioNext",
        "MediaTrackPrevious" => "XF86AudioPrev",
        "MediaRecord" => "XF86AudioRecord",
        "MediaRewind" => "XF86AudioRewind",
        "MediaFastForward" => "XF86AudioForward",
        "AudioVolumeMute" => "XF86AudioMute",
        "AudioVolumeDown" => "XF86AudioLowerVolume",
        "AudioVolumeUp" => "XF86AudioRaiseVolume",
        "BrowserHome" => "XF86HomePage",
        "BrowserBack" => "XF86Back",
        "BrowserForward" => "XF86Forward",
        "BrowserRefresh" => "XF86Refresh",
        "BrowserStop" => "XF86Stop",
        "BrowserSearch" => "XF86Search",
        "BrowserFavorites" => "XF86Favorites",
        "LaunchMail" => "XF86Mail",
        "Eject" => "XF86Eject",
        _ => return None,
    })
}

/// One action shortcut, as the settings give it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shortcut {
    /// The action (`triggerScan`).
    pub name: String,
    /// Electron-style (`Alt+Z`); empty when the action has no keys yet.
    pub accelerator: String,
    /// What the desktop shows for it ("Scan text").
    pub description: String,
}

/// What a backend set up.
pub(super) struct Bound {
    /// `globalShortcutReport`: `backend`, `registered`, `failed`, and anything backend-specific.
    pub report: Value,
    /// Whether any shortcut can fire (`capabilities.input.globalShortcuts`).
    pub available: bool,
    /// Runs on the backend's thread until the shortcuts change, for a backend that is told of
    /// presses (the portal's signals); `None` when presses reach Kimochi some other way.
    pub listen: Option<Box<dyn FnOnce() -> Result<(), String> + Send>>,
    /// `Some`: this backend bound only part of the set, and the plan goes on with these (maybe
    /// none) on the next backend. `None`: it took the whole set, and the plan ends.
    pub handed_on: Option<Vec<Shortcut>>,
}

/// One way of binding global shortcuts on this desktop.
pub(super) trait Backend: Sync {
    /// `globalShortcutBackend`.
    fn id(&self) -> &'static str;
    /// Bind `shortcuts`, or say why not (then the plan's next backend is tried). Runs on a thread
    /// of its own and may block.
    fn bind(&self, run: &Run, shortcuts: &[Shortcut]) -> Result<Bound, String>;
    /// Take back what `bind` set up: before every new set, and on quit.
    fn stop(&self);
    /// Whether `bind` replaces the last set itself, so a new set needs no `stop` first (niri's
    /// file: emptying it before rewriting it would make niri reload twice, without shortcuts in
    /// between). Such a backend is stopped only on suspend, on quit, or when another one binds.
    fn rebinds_in_place(&self) -> bool {
        false
    }
    /// Whether it binds something of its own even when handed no shortcut (Hyprland: the held
    /// dictionary Shift), so it still runs after a backend that bound every shortcut.
    fn binds_extras(&self) -> bool {
        false
    }
}

/// The backends, in the order `plan` names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    XxHotkey,
    Gnome,
    Hyprland,
    Portal,
    Niri,
}

const BACKENDS: [(Kind, &dyn Backend); 5] = [
    (Kind::XxHotkey, &xx_hotkey::XxHotkey),
    (Kind::Gnome, &gnome::Gnome),
    (Kind::Hyprland, &hyprland::Hyprland),
    (Kind::Portal, &portal::Portal),
    (Kind::Niri, &niri::Niri),
];

fn backend(kind: Kind) -> &'static dyn Backend {
    BACKENDS.iter().find(|(k, _)| *k == kind).map(|(_, b)| *b).expect("every kind has a backend")
}

/// What the choice of backend depends on.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Facts {
    /// Kimochi's GNOME Shell extension is running and takes shortcuts.
    pub gnome_extension: bool,
    pub hyprland: bool,
    pub niri: bool,
    /// On niri: a GlobalShortcuts portal that can grab keys there (niri itself serves
    /// `org.gnome.Shell` for xdg-desktop-portal-gnome, after 26.04).
    pub niri_portal: bool,
    /// The compositor advertises `xx_hotkey_manager_v1`.
    pub xx_hotkey: bool,
}

/// The backends to try, best first. Where the compositor offers `xx-hotkey-v1`, it goes first and
/// the session's usual plan follows unchanged, for what it hands on (and on Hyprland the held
/// Shift); elsewhere the usual plan is all there is.
pub(super) fn plan(facts: Facts) -> Vec<Kind> {
    // Kimochi's GNOME extension wins wherever it runs.
    if facts.gnome_extension {
        return vec![Kind::Gnome];
    }
    let usual = usual_plan(facts);
    if facts.xx_hotkey {
        [Kind::XxHotkey].into_iter().chain(usual).collect()
    } else {
        usual
    }
}

/// Whether `xx-hotkey-v1` hands a key the compositor already binds to the rest of `plan`: only to
/// Hyprland's backend, which asks nothing (its portal shows no dialog) and binds the key to Kimochi
/// when the user's own config bind dispatches `global` to it. Never to the plain portal, whose
/// dialog would ask the user again (niri, #477), nor to niri's kdl, which would only bind it twice.
pub(super) fn hands_on_taken_in(plan: &[Kind]) -> bool {
    plan.first() == Some(&Kind::XxHotkey) && plan.get(1) == Some(&Kind::Hyprland)
}

fn usual_plan(facts: Facts) -> Vec<Kind> {
    if facts.hyprland {
        vec![Kind::Hyprland]
    } else if facts.niri && facts.niri_portal {
        vec![Kind::Portal, Kind::Niri]
    } else if facts.niri {
        vec![Kind::Niri]
    } else {
        vec![Kind::Portal]
    }
}

fn facts() -> Facts {
    let compositor = super::session().compositor.as_deref().unwrap_or("").to_ascii_lowercase();
    let niri = compositor == "niri";
    let gnome_extension = super::gnome::status()["nativeShortcuts"] == true;
    Facts {
        gnome_extension,
        hyprland: compositor.contains("hypr"),
        niri,
        niri_portal: niri && niri::portal_ready(),
        // Not asked where the extension wins: no connection is opened for nothing.
        xx_hotkey: !gnome_extension && xx_hotkey::advertised(),
    }
}

/// One `apply`'s binding, on its thread: stale once the shortcuts change again.
pub(super) struct Run {
    pub app: tauri::AppHandle,
    pub generation: u64,
}

impl Run {
    pub fn current(&self) -> bool {
        GENERATION.load(Ordering::SeqCst) == self.generation
    }
    /// Make `report` the shortcut report and tell every window.
    pub fn publish(&self, report: Value, available: bool) {
        if !self.current() {
            return;
        }
        AVAILABLE.store(available, Ordering::SeqCst);
        *REPORT.lock().unwrap() = Some(report.clone());
        self.record(json!({"check":"global-shortcuts","report":report}));
        self.capabilities_changed();
    }
    pub fn record(&self, entry: Value) {
        crate::record(&self.app, &self.app.state::<Shared>(), entry);
    }
    pub fn capabilities_changed(&self) {
        let _ =
            self.app.emit("platform-capabilities", crate::capabilities_value(&self.app, &self.app.state::<Shared>()));
    }
    pub fn dispatch(&self, action: &str) {
        actions::dispatch(&self.app, &self.app.state::<Shared>(), action);
    }
}

pub fn available() -> bool {
    AVAILABLE.load(Ordering::SeqCst)
}
/// `keys.anyKey`: whether Settings may record any key, for the compositor to take or refuse
/// (`xx-hotkey-v1`), rather than only the keys every backend can bind.
pub fn compositor_decides() -> bool {
    COMPOSITOR_DECIDES.load(Ordering::SeqCst)
}
pub(super) fn hands_on_taken() -> bool {
    HANDS_ON_TAKEN.load(Ordering::SeqCst)
}
pub fn report() -> Value {
    REPORT.lock().unwrap().clone().unwrap_or(json!({"backend":"portal","pending":true}))
}
/// `globalShortcutBackend`.
pub fn backend_id() -> String {
    report()["backend"].as_str().unwrap_or("portal").to_owned()
}
/// What to do about shortcuts the desktop would not take, if anything: Hyprland's binds, or no
/// backend at all.
pub fn remediation() -> Option<String> {
    let report = report();
    let gnome = super::session().compositor.as_deref() == Some("GNOME");
    hyprland::remediation(&report).or_else(|| unbound(&report, gnome))
}

/// When no backend could bind any shortcut (`fail`), what the reader can do. On GNOME before 48
/// the portal has no global shortcuts, so they come through Kimochi's GNOME extension.
fn unbound(report: &Value, gnome: bool) -> Option<String> {
    let all = report["failed"].as_array()?.iter().find(|f| f["name"] == "Wayland shortcuts")?;
    let error = all["error"].as_str().filter(|e| !e.is_empty()).unwrap_or("no shortcut service answered");
    Some(if gnome {
        format!(
            "Shortcuts don't work while another app is in front yet: on this GNOME they need Kimochi's GNOME extension. Set it up from the notice in Kimochi's main window, then log out and back in once. ({error})"
        )
    } else {
        format!(
            "Shortcuts don't work while another app is in front: this desktop didn't let Kimochi take them ({error})."
        )
    })
}

/// Change the report in place (the niri setup Kimochi just re-read). `change` returns whether
/// shortcuts can now fire, when that changed.
pub(super) fn update_report(change: impl FnOnce(&mut Value) -> Option<bool>) {
    if let Some(report) = REPORT.lock().unwrap().as_mut() {
        if let Some(available) = change(report) {
            AVAILABLE.store(available, Ordering::SeqCst);
        }
    }
}

pub fn stop() {
    halt(true);
}

/// Stop the backends (all of them, or those a new set doesn't replace in place) and make any
/// binding still running stale.
fn halt(all: bool) {
    for (_, backend) in BACKENDS {
        if all || !backend.rebinds_in_place() {
            backend.stop();
        }
    }
    GENERATION.fetch_add(1, Ordering::SeqCst);
    AVAILABLE.store(false, Ordering::SeqCst);
}

/// Stop the in-place backends other than `winners`.
fn stop_in_place(winners: &[Kind]) {
    for (kind, backend) in BACKENDS {
        if backend.rebinds_in_place() && !winners.contains(&kind) {
            backend.stop();
        }
    }
}

/// What the shortcut settings ask for, minus what no backend could bind: a mouse button (bound on
/// another computer, then synced), returned as failures.
fn shortcuts(settings: &Settings) -> (Vec<Shortcut>, Vec<Value>) {
    let mut wanted = Vec::new();
    let mut failed = Vec::new();
    for (name, definition) in merged_hotkeys(settings) {
        if definition["enabled"] == json!(false) {
            continue;
        }
        let Some(accelerator) = definition["accelerator"].as_str() else {
            continue;
        };
        if crate::mouse_buttons::Button::parse(accelerator).is_some() {
            failed.push(
                json!({"name":name,"accelerator":accelerator,"error":"mouse buttons can't be shortcuts on Linux"}),
            );
            continue;
        }
        // A menu item with no keys is not offered: the portal would list every item.
        if accelerator.is_empty() && actions::is_menu_item(&name) {
            continue;
        }
        let description = match name.as_str() {
            "triggerScan" => "Scan text",
            "quickShot" => "Quick Shot",
            "openControllerMenu" => "Open the radial menu",
            _ => actions::MENU_ITEM_ACTIONS
                .iter()
                .find(|(action, _, _)| *action == name)
                .map(|(_, label, _)| *label)
                .unwrap_or(name.as_str()),
        }
        .to_owned();
        wanted.push(Shortcut { name, accelerator: accelerator.to_owned(), description });
    }
    (wanted, failed)
}

pub fn apply(app: &tauri::AppHandle, settings: &Arc<Settings>, suspended: bool) -> Value {
    // Suspended (a key is being recorded): nothing may keep a key, so every backend stops.
    halt(suspended);
    super::shift::portal_bound(false);
    let _ = app.emit("linux-dictionary-modifier", json!({"shift":false}));
    if suspended {
        return json!({"registered":[],"failed":[],"suspended":true,"backend":backend_id()});
    }
    let generation = GENERATION.load(Ordering::SeqCst);
    let (wanted, failed) = shortcuts(settings);
    let pending = json!({"registered":[],"failed":failed,"backend":backend_id(),"pending":true});
    *REPORT.lock().unwrap() = Some(pending.clone());
    let run = Run { app: app.clone(), generation };
    std::thread::spawn(move || {
        let plan = plan(facts());
        COMPOSITOR_DECIDES.store(plan.first() == Some(&Kind::XxHotkey), Ordering::SeqCst);
        HANDS_ON_TAKEN.store(hands_on_taken_in(&plan), Ordering::SeqCst);
        let settled = settle(
            &plan,
            wanted,
            |kind, shortcuts| backend(kind).bind(&run, shortcuts),
            |kind| backend(kind).binds_extras(),
            |kind| backend(kind).stop(),
            || run.current(),
        );
        match settled {
            Settled::Superseded => {}
            Settled::Failed { errors } => {
                stop_in_place(&[]);
                let last = errors.last().cloned().unwrap_or(json!({"backend":"portal","error":"no backend"}));
                fail(
                    &run,
                    last["backend"].as_str().unwrap_or("portal"),
                    last["error"].as_str().unwrap_or("").to_owned(),
                );
            }
            Settled::Bound { winners, report, available, listen, errors } => {
                if !errors.is_empty() {
                    let backend = report["backend"].clone();
                    run.record(json!({"check":"global-shortcuts-fallback","backend":backend,"errors":errors}));
                }
                stop_in_place(&winners);
                run.publish(report, available);
                // At most one backend is told of presses on this thread (the portal); any other
                // listens on one of its own.
                let mut listen = listen.into_iter().rev();
                let last = listen.next();
                for (kind, other) in listen {
                    let run = Run { app: run.app.clone(), generation: run.generation };
                    std::thread::spawn(move || {
                        if let Err(error) = other() {
                            fail(&run, backend(kind).id(), error);
                        }
                    });
                }
                if let Some((kind, last)) = last {
                    if let Err(error) = last() {
                        fail(&run, backend(kind).id(), error);
                    }
                }
            }
        }
    });
    pending
}

type Listen = Box<dyn FnOnce() -> Result<(), String> + Send>;

/// Where a plan came to.
pub(super) enum Settled {
    /// The shortcuts changed again meanwhile: nothing is published.
    Superseded,
    /// No backend bound anything.
    Failed { errors: Vec<Value> },
    /// `winners` bound the set between them, in plan order; `report` is theirs, merged.
    Bound { winners: Vec<Kind>, report: Value, available: bool, listen: Vec<(Kind, Listen)>, errors: Vec<Value> },
}

/// Try `plan`'s backends in order: each binds what is left of `wanted`, and a backend that
/// takes all of what it was handed ends the plan. Every shortcut goes to one backend at most; one
/// that fails is stopped (`stop`) so the next cannot double what it set up. Backends after one
/// that bound everything are tried only for their extras (`binds_extras`).
pub(super) fn settle(
    plan: &[Kind],
    wanted: Vec<Shortcut>,
    mut bind: impl FnMut(Kind, &[Shortcut]) -> Result<Bound, String>,
    binds_extras: impl Fn(Kind) -> bool,
    mut stop: impl FnMut(Kind),
    current: impl Fn() -> bool,
) -> Settled {
    let mut remaining = wanted;
    let mut bound: Vec<(Kind, Bound)> = Vec::new();
    let mut errors = Vec::new();
    for &kind in plan {
        if !bound.is_empty() && remaining.is_empty() && !binds_extras(kind) {
            continue;
        }
        match bind(kind, &remaining) {
            Ok(mut result) => {
                if !current() {
                    return Settled::Superseded;
                }
                let handed_on = result.handed_on.take();
                bound.push((kind, result));
                match handed_on {
                    Some(rest) => remaining = rest,
                    None => {
                        remaining.clear();
                        break;
                    }
                }
            }
            Err(error) => {
                // Superseded: the next set's backend may already be up, so leave it be.
                if !current() {
                    return Settled::Superseded;
                }
                // Whatever it set up before failing goes, so the next one cannot double it.
                stop(kind);
                errors.push(json!({"backend":backend(kind).id(),"error":error}));
            }
        }
    }
    if bound.is_empty() {
        return Settled::Failed { errors };
    }
    let mut report = bound[0].1.report.clone();
    let mut available = false;
    let mut listen = Vec::new();
    let mut winners = Vec::new();
    for (index, (kind, result)) in bound.into_iter().enumerate() {
        available |= result.available;
        if let Some(l) = result.listen {
            listen.push((kind, l));
        }
        winners.push(kind);
        if index == 0 {
            continue;
        }
        let Value::Object(extra) = result.report else { continue };
        for (key, value) in extra {
            match (key.as_str(), value) {
                ("registered" | "failed", Value::Array(items)) => {
                    if let Some(list) = report[key.as_str()].as_array_mut() {
                        list.extend(items);
                    } else {
                        report[key.as_str()] = Value::Array(items);
                    }
                }
                ("backend" | "pending", _) => {}
                (_, value) => {
                    if report.get(&key).is_none() {
                        report[key.as_str()] = value;
                    }
                }
            }
        }
    }
    // Handed on and taken by no later backend: failed, with the reason it was handed on.
    if !remaining.is_empty() {
        let last = errors.last().and_then(|e| e["error"].as_str()).unwrap_or("no other backend").to_owned();
        let handed = report["handedOn"].as_array().cloned().unwrap_or_default();
        let failed: Vec<Value> = remaining
            .iter()
            .map(|s| {
                let why = handed.iter().find(|h| h["name"] == s.name.as_str()).and_then(|h| h["error"].as_str());
                let error = match why {
                    Some(why) => format!("{why}; {last}"),
                    None => last.clone(),
                };
                json!({"name":s.name,"accelerator":s.accelerator,"error":error})
            })
            .collect();
        if let Some(list) = report["failed"].as_array_mut() {
            list.extend(failed);
        } else {
            report["failed"] = Value::Array(failed);
        }
    }
    Settled::Bound { winners, report, available, listen, errors }
}

fn fail(run: &Run, backend: &str, error: String) {
    if !run.current() {
        return;
    }
    let _ = run.app.emit("linux-dictionary-modifier", json!({"shift":false}));
    run.publish(
        json!({"registered":[],"failed":[{"name":"Wayland shortcuts","error":error}],"backend":backend,"pending":false}),
        false,
    );
}

/// Drop `action` from the report's failures (and count it registered). True when it was there.
pub(super) fn forget_failure(action: &str) -> bool {
    let mut report = REPORT.lock().unwrap();
    let Some(report) = report.as_mut() else { return false };
    let Some(failed) = report["failed"].as_array_mut() else { return false };
    let before = failed.len();
    failed.retain(|f| f["name"] != action);
    if failed.len() == before {
        return false;
    }
    if let Some(registered) = report["registered"].as_array_mut() {
        registered.push(json!(action));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{plan, Facts, Kind};

    #[test]
    fn plan_picks_one_backend_per_desktop() {
        assert_eq!(plan(Facts::default()), [Kind::Portal]);
        assert_eq!(plan(Facts { hyprland: true, ..Facts::default() }), [Kind::Hyprland]);
        // The extension wins wherever it runs.
        assert_eq!(plan(Facts { gnome_extension: true, ..Facts::default() }), [Kind::Gnome]);
    }

    #[test]
    fn says_why_no_shortcut_works() {
        use serde_json::json;
        let failed =
            json!({"failed":[{"name":"Wayland shortcuts","error":"No GlobalShortcuts portal"}],"pending":false});
        assert!(super::unbound(&failed, true).unwrap().contains("GNOME extension"));
        assert!(super::unbound(&failed, false).unwrap().contains("No GlobalShortcuts portal"));
        let one = json!({"failed":[{"name":"scan","error":"taken"}]});
        assert_eq!(super::unbound(&one, true), None);
        assert_eq!(super::unbound(&json!({"backend":"portal","pending":true}), true), None);
    }

    #[test]
    fn niri_uses_the_portal_only_where_it_can_grab_keys() {
        // niri 26.04: no portal backend can grab keys, so the kdl binds.
        assert_eq!(plan(Facts { niri: true, ..Facts::default() }), [Kind::Niri]);
        // A later niri serves xdg-desktop-portal-gnome: the portal, and the kdl binds if it refuses.
        assert_eq!(plan(Facts { niri: true, niri_portal: true, ..Facts::default() }), [Kind::Portal, Kind::Niri]);
    }

    #[test]
    fn xx_hotkey_goes_first_only_where_the_compositor_offers_it() {
        let xx = |facts: Facts| plan(Facts { xx_hotkey: true, ..facts });
        // Without it, every desktop keeps exactly the plan it had.
        for facts in [
            Facts::default(),
            Facts { hyprland: true, ..Facts::default() },
            Facts { niri: true, ..Facts::default() },
            Facts { niri: true, niri_portal: true, ..Facts::default() },
        ] {
            assert!(!plan(facts).contains(&Kind::XxHotkey), "{facts:?}");
            // With it: first, then that same plan for whatever it hands on.
            assert_eq!(xx(facts), [vec![Kind::XxHotkey], plan(facts)].concat(), "{facts:?}");
        }
        assert_eq!(xx(Facts { hyprland: true, ..Facts::default() }), [Kind::XxHotkey, Kind::Hyprland]);
        assert_eq!(
            xx(Facts { niri: true, niri_portal: true, ..Facts::default() }),
            [Kind::XxHotkey, Kind::Portal, Kind::Niri]
        );
        // The GNOME extension still wins outright.
        assert_eq!(xx(Facts { gnome_extension: true, ..Facts::default() }), [Kind::Gnome]);
    }

    #[test]
    fn only_hyprland_gets_a_key_the_compositor_already_binds() {
        use super::hands_on_taken_in;
        let xx = |facts: Facts| plan(Facts { xx_hotkey: true, ..facts });
        // Hyprland's backend asks nothing, and takes the user's own `global, Kimochi:…` bind.
        assert!(hands_on_taken_in(&xx(Facts { hyprland: true, ..Facts::default() })));
        // The portal would show its dialog (niri, #477); niri's kdl would bind it twice.
        assert!(!hands_on_taken_in(&xx(Facts { niri: true, niri_portal: true, ..Facts::default() })));
        assert!(!hands_on_taken_in(&xx(Facts { niri: true, ..Facts::default() })));
        assert!(!hands_on_taken_in(&xx(Facts::default())));
        // Without the protocol nothing is handed on from it.
        assert!(!hands_on_taken_in(&plan(Facts { hyprland: true, ..Facts::default() })));
    }

    mod settle {
        use super::super::{settle, Bound, Kind, Settled, Shortcut};
        use serde_json::{json, Value};
        use std::cell::RefCell;

        fn shortcut(name: &str, accelerator: &str) -> Shortcut {
            Shortcut { name: name.into(), accelerator: accelerator.into(), description: name.into() }
        }
        fn set() -> Vec<Shortcut> {
            vec![shortcut("triggerScan", "Alt+Z"), shortcut("quickShot", "Shift+F7"), shortcut("toggleOverlay", "Z")]
        }

        /// What a fake backend does with what it's handed.
        #[derive(Clone)]
        enum Does {
            /// Binds everything (`None`) or hands on the named shortcuts.
            Binds(Option<Vec<&'static str>>),
            Fails(&'static str),
        }

        struct Fakes {
            does: Vec<(Kind, Does)>,
            /// Every `bind` call: the backend, and the shortcuts it was handed.
            calls: RefCell<Vec<(Kind, Vec<String>)>>,
            stopped: RefCell<Vec<Kind>>,
        }

        impl Fakes {
            fn new(does: Vec<(Kind, Does)>) -> Self {
                Fakes { does, calls: RefCell::default(), stopped: RefCell::default() }
            }
            fn run(&self, plan: &[Kind], wanted: Vec<Shortcut>) -> Settled {
                settle(
                    plan,
                    wanted,
                    |kind, shortcuts| {
                        let names: Vec<String> = shortcuts.iter().map(|s| s.name.clone()).collect();
                        self.calls.borrow_mut().push((kind, names.clone()));
                        let does = self.does.iter().find(|(k, _)| *k == kind).map(|(_, d)| d.clone()).unwrap();
                        let id = format!("{kind:?}").to_lowercase();
                        match does {
                            Does::Fails(error) => Err(error.into()),
                            Does::Binds(hands_on) => {
                                let rest: Option<Vec<Shortcut>> = hands_on.as_ref().map(|names| {
                                    shortcuts.iter().filter(|s| names.contains(&s.name.as_str())).cloned().collect()
                                });
                                let registered: Vec<String> = names
                                    .iter()
                                    .filter(|n| !rest.iter().flatten().any(|s| &s.name == *n))
                                    .cloned()
                                    .collect();
                                let handed: Vec<Value> = rest
                                    .iter()
                                    .flatten()
                                    .map(|s| json!({"name":s.name,"error":"denied: taken"}))
                                    .collect();
                                Ok(Bound {
                                    report: json!({"backend":id,"pending":false,"registered":registered,"failed":[],"handedOn":handed,"only":id}),
                                    available: !registered.is_empty() || kind == Kind::Hyprland,
                                    listen: None,
                                    handed_on: rest,
                                })
                            }
                        }
                    },
                    |kind| kind == Kind::Hyprland,
                    |kind| self.stopped.borrow_mut().push(kind),
                    || true,
                )
            }
            fn calls(&self) -> Vec<(Kind, Vec<String>)> {
                self.calls.borrow().clone()
            }
            /// No shortcut was given to two backends that both kept it.
            fn assert_bound_once(&self, report: &Value) {
                let mut names: Vec<&str> =
                    report["registered"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
                let all = names.len();
                names.sort();
                names.dedup();
                assert_eq!(names.len(), all, "a shortcut bound twice: {report}");
            }
        }

        fn names(list: &[&str]) -> Vec<String> {
            list.iter().map(|s| s.to_string()).collect()
        }

        #[test]
        fn without_xx_hotkey_the_one_backend_takes_the_whole_set() {
            let fakes = Fakes::new(vec![(Kind::Hyprland, Does::Binds(None))]);
            let Settled::Bound { winners, report, .. } = fakes.run(&[Kind::Hyprland], set()) else { panic!() };
            assert_eq!(winners, [Kind::Hyprland]);
            assert_eq!(fakes.calls(), [(Kind::Hyprland, names(&["triggerScan", "quickShot", "toggleOverlay"]))]);
            assert_eq!(report["backend"], "hyprland");
        }

        #[test]
        fn what_xx_hotkey_denies_goes_to_the_next_backend_and_only_that() {
            let fakes = Fakes::new(vec![
                (Kind::XxHotkey, Does::Binds(Some(vec!["toggleOverlay"]))),
                (Kind::Hyprland, Does::Binds(None)),
            ]);
            let Settled::Bound { winners, report, available, errors, .. } =
                fakes.run(&[Kind::XxHotkey, Kind::Hyprland], set())
            else {
                panic!()
            };
            assert_eq!(winners, [Kind::XxHotkey, Kind::Hyprland]);
            assert_eq!(
                fakes.calls(),
                [
                    (Kind::XxHotkey, names(&["triggerScan", "quickShot", "toggleOverlay"])),
                    (Kind::Hyprland, names(&["toggleOverlay"])),
                ]
            );
            assert_eq!(report["backend"], "xxhotkey");
            assert_eq!(report["registered"], json!(["triggerScan", "quickShot", "toggleOverlay"]));
            assert_eq!(report["failed"], json!([]));
            assert_eq!(report["only"], "xxhotkey");
            assert!(available && errors.is_empty());
            fakes.assert_bound_once(&report);
        }

        #[test]
        fn hyprland_still_binds_the_held_shift_when_xx_hotkey_took_everything() {
            let fakes =
                Fakes::new(vec![(Kind::XxHotkey, Does::Binds(Some(vec![]))), (Kind::Hyprland, Does::Binds(None))]);
            let Settled::Bound { winners, .. } = fakes.run(&[Kind::XxHotkey, Kind::Hyprland], set()) else { panic!() };
            assert_eq!(winners, [Kind::XxHotkey, Kind::Hyprland]);
            // Handed nothing: it binds only its extras.
            assert_eq!(fakes.calls()[1], (Kind::Hyprland, vec![]));
        }

        #[test]
        fn backends_with_nothing_left_to_bind_are_not_tried() {
            // niri with a portal: the portal and the kdl file stay out of it (and the kdl file
            // is emptied by `stop_in_place`, since niri is no winner).
            let fakes = Fakes::new(vec![
                (Kind::XxHotkey, Does::Binds(Some(vec![]))),
                (Kind::Portal, Does::Binds(None)),
                (Kind::Niri, Does::Binds(None)),
            ]);
            let Settled::Bound { winners, report, .. } = fakes.run(&[Kind::XxHotkey, Kind::Portal, Kind::Niri], set())
            else {
                panic!()
            };
            assert_eq!(winners, [Kind::XxHotkey]);
            assert_eq!(fakes.calls().len(), 1);
            assert_eq!(report["registered"], json!(["triggerScan", "quickShot", "toggleOverlay"]));
        }

        #[test]
        fn a_failing_xx_hotkey_leaves_the_whole_set_to_the_usual_plan() {
            let fakes = Fakes::new(vec![
                (Kind::XxHotkey, Does::Fails("the compositor closed the xx-hotkey-v1 connection")),
                (Kind::Portal, Does::Binds(None)),
            ]);
            let Settled::Bound { winners, report, errors, .. } = fakes.run(&[Kind::XxHotkey, Kind::Portal], set())
            else {
                panic!()
            };
            assert_eq!(winners, [Kind::Portal]);
            assert_eq!(*fakes.stopped.borrow(), [Kind::XxHotkey]);
            assert_eq!(fakes.calls()[1], (Kind::Portal, names(&["triggerScan", "quickShot", "toggleOverlay"])));
            assert_eq!(report["backend"], "portal");
            assert_eq!(errors.len(), 1);
        }

        #[test]
        fn handed_on_shortcuts_skip_a_failing_backend_for_the_next() {
            let fakes = Fakes::new(vec![
                (Kind::XxHotkey, Does::Binds(Some(vec!["toggleOverlay"]))),
                (Kind::Portal, Does::Fails("No GlobalShortcuts portal")),
                (Kind::Niri, Does::Binds(None)),
            ]);
            let Settled::Bound { winners, report, .. } = fakes.run(&[Kind::XxHotkey, Kind::Portal, Kind::Niri], set())
            else {
                panic!()
            };
            assert_eq!(winners, [Kind::XxHotkey, Kind::Niri]);
            assert_eq!(fakes.calls()[2], (Kind::Niri, names(&["toggleOverlay"])));
            assert_eq!(*fakes.stopped.borrow(), [Kind::Portal]);
            fakes.assert_bound_once(&report);
        }

        #[test]
        fn a_shortcut_no_backend_takes_is_reported_with_why() {
            let fakes = Fakes::new(vec![
                (Kind::XxHotkey, Does::Binds(Some(vec!["toggleOverlay"]))),
                (Kind::Portal, Does::Fails("No GlobalShortcuts portal")),
            ]);
            let Settled::Bound { report, available, .. } = fakes.run(&[Kind::XxHotkey, Kind::Portal], set()) else {
                panic!()
            };
            assert!(available);
            assert_eq!(report["registered"], json!(["triggerScan", "quickShot"]));
            assert_eq!(
                report["failed"],
                json!([{"name":"toggleOverlay","accelerator":"Z","error":"denied: taken; No GlobalShortcuts portal"}])
            );
        }

        #[test]
        fn nothing_bound_anywhere_fails_as_before() {
            let fakes = Fakes::new(vec![(Kind::Portal, Does::Fails("No GlobalShortcuts portal"))]);
            let Settled::Failed { errors } = fakes.run(&[Kind::Portal], set()) else { panic!() };
            assert_eq!(errors, [json!({"backend":"portal","error":"No GlobalShortcuts portal"})]);
        }

        #[test]
        fn a_superseded_set_publishes_nothing() {
            let settled = settle(
                &[Kind::XxHotkey, Kind::Hyprland],
                set(),
                |_, _| Ok(Bound { report: json!({}), available: true, listen: None, handed_on: Some(vec![]) }),
                |_| true,
                |_| {},
                || false,
            );
            assert!(matches!(settled, Settled::Superseded));
        }
    }
}
