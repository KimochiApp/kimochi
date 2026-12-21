//! Shortcuts through the `xx-hotkey-v1` Wayland protocol (wayland-protocols' experimental
//! `xx-hotkey`, XML vendored in `src-tauri/protocols/`): Kimochi names each key itself and the
//! compositor answers `bound` or `denied`, with no portal dialog and no bind in the user's config.
//! Hyprland 0.57, niri (after 26.04) and FlakeWM serve it.
//!
//! Only where the compositor advertises `xx_hotkey_manager_v1` is this tried, always first. The
//! compositor decides which keys it takes: a shortcut it denies (Hyprland and niri deny a key
//! their own binds hold, or one that types text without Ctrl, Alt or Super), one it revoked, and
//! one whose key the protocol can't name fail, with the compositor's message for Settings to show
//! beside it (#477). They are never handed to the portal: on niri that asked the user again in the
//! portal's dialog, for a key the compositor had just refused. A shortcut with no key isn't
//! offered at all. Only a commit the compositor never answered goes on to the rest of the plan
//! (the portal, Hyprland's binds, niri's kdl), as does the whole set when the connection fails.
//! One exception (`Taken::HandOn`): on Hyprland a key its config already binds (denied as
//! `already_bound`, or revoked since) still goes to Hyprland's own backend, which asks nothing and
//! gives it to Kimochi when that bind is the user's own `global, Kimochi:dev.kimochi.app.…`.
//!
//! One Wayland connection of its own for the life of the process, with one thread dispatching
//! its events: requests on one connection reach the compositor in order, so a new set's commits
//! never race the destruction of the last set's hotkeys.
use super::{Backend, Bound, Run, Shortcut};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex, OnceLock,
};
use std::time::{Duration, Instant};
use wayland_client::{
    globals::{registry_queue_init, GlobalListContents},
    protocol::wl_registry,
    Connection, Dispatch, QueueHandle,
};

#[allow(dead_code, non_upper_case_globals, non_camel_case_types, unused_imports, clippy::all)]
mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/xx-hotkey-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/xx-hotkey-v1.xml");
}
use protocol::{
    xx_hotkey_manager_v1::{Modifiers, XxHotkeyManagerV1},
    xx_hotkey_v1::{self, XxHotkeyV1},
};

/// The reported backend (`globalShortcutBackend`).
pub(super) const ID: &str = "xx-hotkey";
/// How long a compositor may take to answer a set's commits before the rest is handed on.
const ANSWER: Duration = Duration::from_secs(3);

/// A key the protocol can name: a keysym, unshifted, and the modifiers held with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Trigger {
    pub keysym: u32,
    /// `xx_hotkey_manager_v1.modifiers`: Shift 1, Ctrl 2, Alt 4, Super 8.
    pub modifiers: u32,
}

/// An Electron-style accelerator (`Alt+Z`, `CommandOrControl+Shift+Space`) as a trigger, or `None`
/// for what the protocol can't name: no key, a mouse button, AltGr, or a key name this table
/// doesn't know. Whether the compositor takes a key is its own call (it answers `denied`, with a
/// message for Settings): niri and Hyprland refuse a key that types text unless Ctrl, Alt or Super
/// is held, and a key their own binds hold.
pub(super) fn trigger(accelerator: &str) -> Option<Trigger> {
    let mut parts: Vec<&str> = accelerator.split('+').map(str::trim).collect();
    let key = parts.pop().filter(|k| !k.is_empty())?;
    let mut modifiers = 0;
    for part in parts {
        modifiers |= match part.to_ascii_lowercase().as_str() {
            "shift" => 1,
            "commandorcontrol" | "cmdorctrl" | "control" | "ctrl" => 2,
            "alt" | "option" => 4,
            "super" | "meta" | "command" | "cmd" => 8,
            _ => return None,
        };
    }
    Some(Trigger { keysym: keysym(key)?, modifiers })
}

/// The keysym for an accelerator's key, in its unshifted form (`a`, not `A`), and for a key with
/// two meanings its first level (a keypad digit is its navigation key, as with Num Lock off: the
/// spec matches the first level, so it fires whatever Num Lock is). Names are Settings' (the DOM's
/// `KeyboardEvent.key` for media and other named keys, `ui/accelerator.ts`).
fn keysym(key: &str) -> Option<u32> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        // Letters, digits and the punctuation Settings records: Latin-1 keysyms are the character.
        return (c.is_ascii_alphanumeric() || "-=[]\\;',./`".contains(c)).then(|| c.to_ascii_lowercase() as u32);
    }
    if let Some(n) = key.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u32>().ok()) {
        // XKB_KEY_F1 is 0xffbe and F1..F35 run on from it.
        return (1..=35).contains(&n).then(|| 0xffbe + n - 1);
    }
    let lower = key.to_ascii_lowercase();
    if let Some(digit) = lower.strip_prefix("num").and_then(|d| d.parse::<usize>().ok()).filter(|d| *d <= 9) {
        // KP_Insert, KP_End, KP_Down, KP_Next, KP_Left, KP_Begin, KP_Right, KP_Home, KP_Up, KP_Prior.
        const KEYPAD: [u32; 10] = [0xff9e, 0xff9c, 0xff99, 0xff9b, 0xff96, 0xff9d, 0xff98, 0xff95, 0xff97, 0xff9a];
        return Some(KEYPAD[digit]);
    }
    Some(match lower.as_str() {
        "space" => 0x20,
        "enter" | "return" => 0xff0d,
        "tab" => 0xff09,
        "backspace" => 0xff08,
        "esc" | "escape" => 0xff1b,
        "delete" => 0xffff,
        "insert" => 0xff63,
        "home" => 0xff50,
        "left" | "arrowleft" => 0xff51,
        "up" | "arrowup" => 0xff52,
        "right" | "arrowright" => 0xff53,
        "down" | "arrowdown" => 0xff54,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "end" => 0xff57,
        "pause" => 0xff13,
        "scrolllock" => 0xff14,
        "printscreen" | "print" => 0xff61,
        "contextmenu" | "menu" => 0xff67,
        "numlock" => 0xff7f,
        "help" => 0xff6a,
        // The keypad's other keys (`Plus` was always the keypad's +).
        "plus" | "numpadadd" => 0xffab,
        "numpadsubtract" => 0xffad,
        "numpadmultiply" => 0xffaa,
        "numpaddivide" => 0xffaf,
        "numpaddecimal" => 0xff9f,
        "numpadenter" => 0xff8d,
        // Media and browser keys (XF86 keysyms), by the DOM's names for them.
        "mediaplaypause" | "mediaplay" => 0x1008ff14,
        "mediapause" => 0x1008ff31,
        "mediastop" => 0x1008ff15,
        "mediatrackprevious" => 0x1008ff16,
        "mediatracknext" => 0x1008ff17,
        "mediarecord" => 0x1008ff1c,
        "mediarewind" => 0x1008ff3e,
        "mediafastforward" => 0x1008ff97,
        "audiovolumemute" => 0x1008ff12,
        "audiovolumedown" => 0x1008ff11,
        "audiovolumeup" => 0x1008ff13,
        "browserhome" => 0x1008ff18,
        "browserback" => 0x1008ff26,
        "browserforward" => 0x1008ff27,
        "browserrefresh" => 0x1008ff29,
        "browserstop" => 0x1008ff28,
        "browsersearch" => 0x1008ff1b,
        "browserfavorites" => 0x1008ff30,
        "launchmail" => 0x1008ff19,
        "eject" => 0x1008ff2c,
        _ => return None,
    })
}

/// The desktop file id the spec asks for: the one the portal knows Kimochi by.
fn app_id() -> &'static str {
    if crate::flatpak::in_flatpak() {
        "dev.kimochi.app"
    } else {
        "Kimochi"
    }
}

/// What the compositor said about a hotkey after it was bound, or first said about a commit.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Notice {
    Bound,
    /// `deny_reason` and the compositor's message.
    Denied(u32, String),
    Revoked(String),
    Triggered,
    Released,
}

/// One hotkey's object data.
pub(super) struct Entry {
    /// The action (`triggerScan`).
    pub name: String,
    pub accelerator: String,
    /// The `apply` that made it (stale once the shortcuts change).
    pub generation: u64,
    /// Where the answer to its commit goes, while `bind` waits for it.
    answers: mpsc::Sender<(usize, Notice)>,
    index: usize,
}

type Sink = Arc<dyn Fn(&Entry, Notice) + Send + Sync>;

/// The event queue's state: where notices after a commit's answer go.
struct State {
    sink: Sink,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XxHotkeyManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &XxHotkeyManagerV1,
        _: protocol::xx_hotkey_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XxHotkeyV1, Arc<Entry>> for State {
    fn event(
        state: &mut Self,
        _: &XxHotkeyV1,
        event: xx_hotkey_v1::Event,
        entry: &Arc<Entry>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let notice = match event {
            xx_hotkey_v1::Event::Bound => Notice::Bound,
            xx_hotkey_v1::Event::Denied { reason, message } => Notice::Denied(u32::from(reason), message),
            xx_hotkey_v1::Event::Revoked { message } => Notice::Revoked(message),
            xx_hotkey_v1::Event::Triggered { .. } => Notice::Triggered,
            xx_hotkey_v1::Event::Released { .. } => Notice::Released,
        };
        match notice {
            // Answers to a commit go to `bind`, which waits for them (and is gone once it stopped
            // waiting: the hotkey is then destroyed already).
            Notice::Bound | Notice::Denied(..) => {
                let _ = entry.answers.send((entry.index, notice));
            }
            notice => (state.sink)(entry, notice),
        }
    }
}

/// The connection and its manager.
pub(super) struct Client {
    connection: Connection,
    queue: QueueHandle<State>,
    manager: XxHotkeyManagerV1,
    hotkeys: Vec<XxHotkeyV1>,
    alive: Arc<AtomicBool>,
}

/// What becomes of a shortcut whose key the compositor already binds (denied `already_bound`, or
/// revoked since): refused, or handed to the rest of the plan (`Taken::HandOn`, only where that
/// asks the user nothing and knows the compositor's binds: Hyprland's backend).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Taken {
    Refuse,
    HandOn,
}

/// Why the compositor didn't take a shortcut (`globalShortcutReport.failed[].reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// It answered `denied`.
    Denied,
    /// It revoked the binding since, and the key hasn't changed.
    Revoked,
    /// The protocol has no name for the key.
    Unnamed,
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::Denied => "denied",
            Refusal::Revoked => "revoked",
            Refusal::Unnamed => "unnamed",
        }
    }
}

/// What `bind_set` did: the actions bound, the shortcuts the compositor refused (with why, and its
/// message), and the ones left for the next backend (with why).
#[derive(Debug, Default)]
pub(super) struct Outcome {
    pub bound: Vec<String>,
    pub refused: Vec<(Shortcut, Refusal, String)>,
    pub handed_on: Vec<(Shortcut, String)>,
}

impl Client {
    /// Bind the manager on `connection`; `Ok(None)` when the compositor doesn't advertise it.
    pub fn connect(connection: Connection, sink: Sink) -> Result<Option<Client>, String> {
        let (globals, mut events) = registry_queue_init::<State>(&connection).map_err(|e| e.to_string())?;
        let queue = events.handle();
        let manager = match globals.bind::<XxHotkeyManagerV1, _, _>(&queue, 1..=1, ()) {
            Ok(manager) => manager,
            Err(wayland_client::globals::BindError::NotPresent) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        manager.set_app_id(app_id().to_owned());
        connection.flush().map_err(|e| e.to_string())?;
        let alive = Arc::new(AtomicBool::new(true));
        let running = alive.clone();
        std::thread::Builder::new()
            .name("xx-hotkey".into())
            .spawn(move || {
                let mut state = State { sink };
                loop {
                    if let Err(error) = events.blocking_dispatch(&mut state) {
                        eprintln!("xx-hotkey-v1: connection closed ({error})");
                        running.store(false, Ordering::SeqCst);
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Some(Client { connection, queue, manager, hotkeys: Vec::new(), alive }))
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Destroy every hotkey: the compositor releases its trigger before any later request.
    pub fn release(&mut self) {
        for hotkey in self.hotkeys.drain(..) {
            hotkey.destroy();
        }
        let _ = self.connection.flush();
    }

    /// Replace the last set with `shortcuts`. `revoked` names shortcuts not to commit again, with
    /// the compositor's message (a revoked trigger: the spec leaves trying it again to the user).
    pub fn bind_set(
        &mut self,
        shortcuts: &[Shortcut],
        generation: u64,
        revoked: impl Fn(&Shortcut) -> Option<String>,
        taken: Taken,
        wait: Duration,
    ) -> Result<Outcome, String> {
        self.release();
        if !self.alive() {
            return Err("the compositor closed the xx-hotkey-v1 connection".into());
        }
        let (answers, replies) = mpsc::channel();
        let mut outcome = Outcome::default();
        // Per committed shortcut: its hotkey, until answered.
        let mut pending: Vec<(Shortcut, Option<XxHotkeyV1>)> = Vec::new();
        for shortcut in shortcuts {
            // No key: nothing to bind. (Handed on, the portal would ask for one in its dialog.)
            if shortcut.accelerator.is_empty() {
                continue;
            }
            if let Some(message) = revoked(shortcut) {
                match taken {
                    Taken::HandOn => outcome.handed_on.push((shortcut.clone(), format!("revoked: {message}"))),
                    Taken::Refuse => outcome.refused.push((shortcut.clone(), Refusal::Revoked, message)),
                }
                continue;
            }
            let Some(trigger) = trigger(&shortcut.accelerator) else {
                outcome.refused.push((shortcut.clone(), Refusal::Unnamed, String::new()));
                continue;
            };
            let entry = Arc::new(Entry {
                name: shortcut.name.clone(),
                accelerator: shortcut.accelerator.clone(),
                generation,
                answers: answers.clone(),
                index: pending.len(),
            });
            let hotkey = self.manager.create_hotkey(&self.queue, entry);
            hotkey.set_description(shortcut.description.clone());
            hotkey.set_key_trigger(trigger.keysym, Modifiers::from_bits_truncate(trigger.modifiers));
            hotkey.commit();
            pending.push((shortcut.clone(), Some(hotkey)));
        }
        drop(answers);
        self.connection.flush().map_err(|e| e.to_string())?;
        let deadline = Instant::now() + wait;
        let mut unanswered = pending.len();
        while unanswered > 0 {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else { break };
            let Ok((index, notice)) = replies.recv_timeout(left) else { break };
            let Some((shortcut, slot)) = pending.get_mut(index) else { continue };
            let Some(hotkey) = slot.take() else { continue };
            unanswered -= 1;
            match notice {
                Notice::Bound => {
                    outcome.bound.push(shortcut.name.clone());
                    self.hotkeys.push(hotkey);
                }
                Notice::Denied(reason, message) => {
                    hotkey.destroy();
                    let why = match (reason, message.trim()) {
                        (_, message) if !message.is_empty() => message.to_owned(),
                        (0, _) => "already bound".to_owned(),
                        _ => "not permitted".to_owned(),
                    };
                    if reason == 0 && taken == Taken::HandOn {
                        outcome.handed_on.push((shortcut.clone(), format!("denied: {why}")));
                    } else {
                        outcome.refused.push((shortcut.clone(), Refusal::Denied, why));
                    }
                }
                _ => {}
            }
        }
        // Never answered (a compositor that stalled or went away): take it back and hand it on.
        for (shortcut, slot) in pending {
            if let Some(hotkey) = slot {
                hotkey.destroy();
                outcome.handed_on.push((shortcut, "the compositor did not answer".into()));
            }
        }
        let _ = self.connection.flush();
        // Keep the order of the settings, for the report.
        let order = |name: &str| shortcuts.iter().position(|s| s.name == name);
        outcome.bound.sort_by_key(|name| order(name));
        outcome.refused.sort_by_key(|(s, _, _)| order(&s.name));
        outcome.handed_on.sort_by_key(|(s, _)| order(&s.name));
        Ok(outcome)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.release();
        self.manager.destroy();
        let _ = self.connection.flush();
    }
}

/// The process's client: `None` until asked for, `Some(None)` where the compositor doesn't
/// advertise the protocol (or no Wayland display answered).
static CLIENT: Mutex<Option<Option<Client>>> = Mutex::new(None);
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
/// Shortcuts the compositor revoked, as `(action, accelerator, message)`: failed until their key
/// changes (or Kimochi restarts), never committed again silently.
static REVOKED: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

/// Whether this session's compositor offers `xx-hotkey-v1`. `KIMOCHI_XX_HOTKEY=0` says no, to
/// compare with the other backends.
pub(super) fn advertised() -> bool {
    if std::env::var("KIMOCHI_XX_HOTKEY").as_deref() == Ok("0") {
        return false;
    }
    let mut client = CLIENT.lock().unwrap();
    // A connection the compositor closed (a protocol error, a restart) is opened again once.
    if matches!(client.as_ref(), Some(Some(c)) if !c.alive()) {
        *client = None;
    }
    client
        .get_or_insert_with(|| {
            let connection = match Connection::connect_to_env() {
                Ok(connection) => connection,
                Err(error) => {
                    eprintln!("xx-hotkey-v1: no Wayland display ({error})");
                    return None;
                }
            };
            match Client::connect(connection, Arc::new(notice)) {
                Ok(Some(client)) => {
                    eprintln!("xx-hotkey-v1: the compositor offers it; shortcuts bind through it");
                    Some(client)
                }
                Ok(None) => None,
                Err(error) => {
                    eprintln!("xx-hotkey-v1: {error}");
                    None
                }
            }
        })
        .is_some()
}

/// A press, or a revocation, on the dispatch thread.
fn notice(entry: &Entry, notice: Notice) {
    let Some(app) = APP.get() else { return };
    let run = Run { app: app.clone(), generation: entry.generation };
    if !run.current() {
        return;
    }
    match notice {
        Notice::Triggered => {
            run.record(json!({"check":"global-shortcut-activated","backend":ID,"action":entry.name}));
            run.dispatch(&entry.name);
        }
        Notice::Revoked(message) => {
            eprintln!("xx-hotkey-v1: {} ({}) revoked: {message}", entry.name, entry.accelerator);
            run.record(json!({"check":"global-shortcut-revoked","backend":ID,"action":entry.name,"message":message}));
            REVOKED.lock().unwrap().push((entry.name.clone(), entry.accelerator.clone(), message));
            // Bind the set again: this one is refused (on Hyprland, handed to its own backend).
            let app = app.clone();
            std::thread::spawn(move || {
                use tauri::Manager;
                let settings = app.state::<crate::state::Shared>().settings.clone();
                crate::hotkeys::apply(&app, &settings);
            });
        }
        _ => {}
    }
}

/// The compositor's message, when a shortcut's trigger was revoked and its key hasn't changed.
fn revoked(shortcut: &Shortcut) -> Option<String> {
    let revoked = REVOKED.lock().unwrap();
    revoked
        .iter()
        .find(|(name, accelerator, _)| *name == shortcut.name && *accelerator == shortcut.accelerator)
        .map(|(_, _, message)| message.clone())
}

/// A refused shortcut in `globalShortcutReport.failed`: `reason` says why, and `message` is the
/// compositor's own words (the spec's "intended for verbatim display"), maybe empty.
fn failure(shortcut: &Shortcut, why: Refusal, message: &str) -> Value {
    let error = match why {
        Refusal::Unnamed => format!("Kimochi can't name {} to the compositor", shortcut.accelerator),
        _ if message.is_empty() => "the compositor didn't allow it".to_owned(),
        _ => message.to_owned(),
    };
    json!({
        "name": shortcut.name,
        "accelerator": shortcut.accelerator,
        "error": error,
        "reason": why.as_str(),
        "message": message,
        "compositor": true,
    })
}

pub(super) struct XxHotkey;

impl Backend for XxHotkey {
    fn id(&self) -> &'static str {
        ID
    }
    fn bind(&self, run: &Run, shortcuts: &[Shortcut]) -> Result<Bound, String> {
        let _ = APP.set(run.app.clone());
        // A revoked key the user has since changed may be tried again.
        REVOKED.lock().unwrap().retain(|(name, accelerator, _)| {
            shortcuts.iter().any(|s| s.name == *name && s.accelerator == *accelerator)
        });
        // A crashed run's runtime binds would hold the keys (Hyprland denies a trigger a bind
        // holds); they are Kimochi's own, so take them back first.
        if crate::platform::linux::hyprland_binds::available() {
            crate::platform::linux::hyprland_binds::remove_leftovers();
        }
        // niri denies a key its config binds, Kimochi's own binds file included.
        if super::niri::remove_leftovers() {
            std::thread::sleep(Duration::from_secs(1));
        }
        let outcome = {
            let mut client = CLIENT.lock().unwrap();
            let Some(Some(client)) = client.as_mut() else {
                return Err("the compositor doesn't offer xx-hotkey-v1".into());
            };
            if !run.current() {
                return Err("superseded".into());
            }
            let taken = if super::hands_on_taken() { Taken::HandOn } else { Taken::Refuse };
            client.bind_set(shortcuts, run.generation, revoked, taken, ANSWER)?
        };
        eprintln!(
            "xx-hotkey-v1: bound {:?}; refused {:?}; handed on {:?}",
            outcome.bound,
            outcome
                .refused
                .iter()
                .map(|(s, why, message)| format!("{} ({}: {message})", s.name, why.as_str()))
                .collect::<Vec<_>>(),
            outcome.handed_on.iter().map(|(s, why)| format!("{} ({why})", s.name)).collect::<Vec<_>>()
        );
        let report = json!({
            "backend": ID,
            "pending": false,
            "registered": outcome.bound,
            "failed": outcome.refused.iter().map(|(s, why, message)| failure(s, *why, message)).collect::<Vec<Value>>(),
            "handedOn": outcome.handed_on.iter().map(|(s, why)| json!({"name":s.name,"accelerator":s.accelerator,"error":why})).collect::<Vec<Value>>(),
        });
        Ok(Bound {
            report,
            available: !outcome.bound.is_empty(),
            listen: None,
            handed_on: Some(outcome.handed_on.into_iter().map(|(s, _)| s).collect()),
        })
    }
    fn stop(&self) {
        if let Some(Some(client)) = CLIENT.lock().unwrap().as_mut() {
            client.release();
        }
    }
}

#[cfg(test)]
mod tests;
