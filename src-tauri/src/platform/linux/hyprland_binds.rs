//! Keys for Kimochi's portal shortcuts on Hyprland.
//!
//! Hyprland's shortcuts portal registers an application's actions but ignores the keys it asks
//! for: an action fires only when a bind in the Hyprland config dispatches `global` to it
//! (`bind = ALT, Z, global, Kimochi:dev.kimochi.app.triggerScan`). Without one, the Scan shortcut
//! went to the game. While Kimochi runs it adds those binds itself, at runtime only: nothing is
//! written to the config, they go when the shortcuts change or Kimochi quits, they come back
//! after Hyprland reloads its config, and a key combination the config already binds is left
//! alone and reported instead.
//!
//! The dictionary Shift is bound the same way (`Shift_L`/`Shift_R`, non-consuming), so the
//! overlay's words let clicks through to the game until Shift is held, as elsewhere (`shift.rs`).
use serde::Deserialize;
use std::sync::Mutex;

/// Starts the description of every bind Kimochi adds, so one left by a crashed run is known.
const MARK: &str = "Kimochi: ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Parser {
    /// `hyprland.conf`: `keyword bindd …`.
    Legacy,
    /// `hyprland.lua` (0.55 and later): `eval hl.bind(…)`.
    Lua,
}

/// Hyprland's modifiers with their mask bits, in the order Kimochi spells them.
const MODS: [(&str, u32); 4] = [("SUPER", 64), ("CTRL", 4), ("ALT", 8), ("SHIFT", 1)];

/// The modifier a key is itself. `j/binds` counts it in the bind's `modmask` (a bind added as
/// `Shift_L` is listed with modmask 1, measured on 0.57.2), but `hl.unbind` wants the key spelled
/// as it was added: `hl.unbind("SHIFT + Shift_L")` answers "ok" and removes nothing.
fn own_modifier(key: &str) -> u32 {
    match key.to_ascii_lowercase().as_str() {
        "shift_l" | "shift_r" => 1,
        "control_l" | "control_r" => 4,
        "alt_l" | "alt_r" | "meta_l" | "meta_r" => 8,
        "super_l" | "super_r" => 64,
        _ => 0,
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Combo {
    mods: Vec<&'static str>,
    key: String,
}

impl Combo {
    /// An Electron-style accelerator (`Alt+Z`, `CommandOrControl+Shift+Space`) in Hyprland's terms.
    /// `None` for anything Hyprland could not bind, or whose key is not a plain keysym name.
    fn parse(accelerator: &str) -> Option<Combo> {
        let mut parts: Vec<&str> = accelerator.split('+').map(str::trim).collect();
        let key = parts.pop().filter(|k| !k.is_empty())?;
        let mut mods = Vec::new();
        for part in parts {
            let modifier = match part {
                "CommandOrControl" | "CmdOrCtrl" | "Control" | "Ctrl" => "CTRL",
                "Shift" => "SHIFT",
                "Alt" | "Option" => "ALT",
                "Super" | "Meta" | "Command" | "Cmd" => "SUPER",
                _ => return None,
            };
            if !mods.contains(&modifier) {
                mods.push(modifier);
            }
        }
        // One spelling per combination: Lua's `hl.unbind` only finds a bind spelled as it was added.
        mods.sort_by_key(|m| MODS.iter().position(|(name, _)| name == m));
        let key = match key {
            "Space" => "space",
            "Enter" | "Return" => "Return",
            "Esc" | "Escape" => "Escape",
            "ScrollLock" => "Scroll_Lock",
            "PageUp" => "Prior",
            "PageDown" => "Next",
            other => {
                match other.strip_prefix("Num").filter(|d| d.len() == 1 && d.chars().all(|c| c.is_ascii_digit())) {
                    Some(digit) => return Some(Combo { mods, key: format!("KP_{digit}") }),
                    None => crate::platform::linux::shortcuts::keysym_name(other).unwrap_or(other),
                }
            }
        };
        // Spelled into a command (and Lua): keysym names only.
        key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_').then(|| Combo { mods, key: key.to_owned() })
    }
    /// The combination a bind in `j/binds` stands for, spelled as Kimochi spells it.
    fn of(bind: &Bind) -> Combo {
        let mask = bind.modmask & !own_modifier(&bind.key);
        let mods = MODS.iter().filter(|(_, bit)| mask & bit != 0).map(|(name, _)| *name).collect();
        Combo { mods, key: bind.key.clone() }
    }
    fn modmask(&self) -> u32 {
        MODS.iter().filter(|(name, _)| self.mods.contains(name)).map(|(_, bit)| bit).sum()
    }
    fn matches(&self, bind: &Bind) -> bool {
        bind.submap.is_empty()
            && bind.modmask & !own_modifier(&bind.key) == self.modmask()
            && bind.key.eq_ignore_ascii_case(&self.key)
    }
    /// Lua's spelling, `ALT + Z`.
    fn lua(&self) -> String {
        self.mods.iter().map(|m| m.to_string()).chain([self.key.clone()]).collect::<Vec<_>>().join(" + ")
    }
    /// `hyprland.conf`'s, `ALT, Z`.
    fn legacy(&self) -> String {
        format!("{}, {}", self.mods.join(" "), self.key)
    }
    fn label(&self) -> String {
        self.mods
            .iter()
            .map(|m| match *m {
                "CTRL" => "Ctrl",
                "SHIFT" => "Shift",
                "ALT" => "Alt",
                _ => "Super",
            })
            .map(str::to_owned)
            .chain([self.key.clone()])
            .collect::<Vec<_>>()
            .join("+")
    }
}

#[derive(Deserialize)]
struct Bind {
    modmask: u32,
    key: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    submap: String,
    #[serde(default)]
    dispatcher: String,
    #[serde(default)]
    arg: String,
}

impl Bind {
    /// Whether this bind (one the user wrote, not Kimochi) already fires `global`. A
    /// `hyprland.conf` bind says what it dispatches; a Lua one is opaque (`__lua`, and on 0.57
    /// `HL.Dispatcher(global)` with a number for its argument), so one whose description names
    /// Kimochi is taken at its word.
    fn fires(&self, global: &str) -> bool {
        (self.dispatcher == "global" && self.arg == global)
            || (self.lua() && self.description.to_ascii_lowercase().contains("kimochi"))
    }
    /// A bind from the Lua config, whose argument says nothing of what it does.
    fn lua(&self) -> bool {
        self.dispatcher == "__lua" || self.dispatcher.starts_with("HL.Dispatcher(")
    }
}

/// The binds Kimochi added, and the shortcuts it was asked to bind (kept to add them again after
/// Hyprland reloads its config, which drops every bind made at runtime).
static ADDED: Mutex<Vec<Combo>> = Mutex::new(Vec::new());
static WANTED: Mutex<Vec<Shortcut>> = Mutex::new(Vec::new());

/// One portal shortcut to give a key.
#[derive(Clone, Debug)]
pub struct Shortcut {
    /// The portal's shortcut id, `dev.kimochi.app.triggerScan`.
    pub id: String,
    /// Electron-style (`Alt+Z`), or a bare keysym (`Shift_L`).
    pub accelerator: String,
    pub description: String,
    /// Watches a key without taking it from the game (the dictionary Shift): non-consuming,
    /// transparent and whatever else is held. Optional, so never reported when it can't be bound.
    pub passive: bool,
}

fn send(command: String) -> Option<String> {
    super::hyprland::ipc_request_patient(command.as_bytes())
        .map(|reply| String::from_utf8_lossy(&reply).trim().to_owned())
}

/// `j/binds`, asked again if Hyprland is slow to answer: it stalls for over 100 ms while windows
/// go (189 ms measured on 0.57.2 as a Kimochi quit), and a launch that missed it bound nothing.
fn binds() -> Option<Vec<Bind>> {
    (0..3).find_map(|attempt| {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        super::hyprland::ipc_request_patient(b"j/binds")
            .and_then(|data| serde_json::from_slice::<Vec<Bind>>(&data).ok())
    })
}

/// The config language, once a command has shown it.
static PARSER: Mutex<Option<Parser>> = Mutex::new(None);

/// Send a command in this Hyprland's config language: the legacy parser takes `keyword`, the Lua
/// one takes `eval` and refuses `keyword` (0.55 and 0.56: "keyword can't work with non-legacy
/// parsers"; 0.57 dropped the legacy parser and with it `keyword`: "unknown request").
pub(super) fn command(legacy: String, lua: String) -> Option<String> {
    let known = *PARSER.lock().unwrap();
    let (reply, shown) = command_in(known, legacy, lua, send);
    if let Some(parser) = shown {
        *PARSER.lock().unwrap() = Some(parser);
    }
    reply
}

/// `command` with the socket passed in: the reply, and the config language it showed (if any).
fn command_in(
    known: Option<Parser>,
    legacy: String,
    lua: String,
    mut send: impl FnMut(String) -> Option<String>,
) -> (Option<String>, Option<Parser>) {
    if known == Some(Parser::Lua) {
        return (send(lua), None);
    }
    let Some(reply) = send(legacy) else { return (None, None) };
    if reply == "ok" {
        return (Some(reply), Some(Parser::Legacy));
    }
    if known == Some(Parser::Legacy) {
        return (Some(reply), None);
    }
    // Not known yet, and `keyword` did not work: a Lua config refuses it, in words that change
    // between versions, so try the Lua form before deciding.
    let Some(lua_reply) = send(lua) else { return (None, None) };
    if lua_reply == "ok" || reply.contains("non-legacy") {
        return (Some(lua_reply), Some(Parser::Lua));
    }
    eprintln!("Hyprland bind: `keyword` answered {reply:?}, `eval` answered {lua_reply:?}");
    (Some(reply), None)
}

fn add(combo: &Combo, global: &str, description: &str, passive: bool) -> Option<String> {
    let (flags, options) =
        if passive { ("nti", ", non_consuming = true, transparent = true, ignore_mods = true") } else { ("", "") };
    command(
        format!("keyword bind{flags}d {},{MARK}{description},global,{global}", combo.legacy()),
        format!(
            "eval hl.bind(\"{}\", hl.dsp.global(\"{global}\"), {{description = \"{MARK}{description}\"{options}}})",
            combo.lua()
        ),
    )
}

fn remove(combo: &Combo) {
    let _ = command(format!("keyword unbind {}", combo.legacy()), format!("eval hl.unbind(\"{}\")", combo.lua()));
}

/// Whether Kimochi can add binds here (Hyprland, with its socket).
pub fn available() -> bool {
    super::hyprland::ipc_available()
}

#[derive(Deserialize)]
struct Global {
    name: String,
}

/// Give each shortcut its key: a bind dispatching to the global shortcut Hyprland registered for
/// its id (`<app id>:<shortcut id>`, the app id as the portal identified Kimochi). Returns the
/// failures as `(shortcut id, reason)`; passive shortcuts are never among them.
pub fn bind(shortcuts: Vec<Shortcut>) -> Vec<(String, String)> {
    unbind();
    *WANTED.lock().unwrap() = shortcuts.clone();
    watch_reloads();
    apply(&shortcuts)
}

fn apply(shortcuts: &[Shortcut]) -> Vec<(String, String)> {
    let Some(existing) = binds() else {
        return shortcuts
            .iter()
            .filter(|s| !s.passive)
            .map(|s| (s.id.clone(), "Hyprland's socket did not answer".into()))
            .collect();
    };
    // A crashed run's binds still dispatch to this app; take them back rather than call them taken.
    remove_marked(&existing);
    let globals: Vec<Global> = super::hyprland::ipc_request_patient(b"j/globalshortcuts")
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    let mut failed = Vec::new();
    let mut added = ADDED.lock().unwrap();
    for shortcut in shortcuts {
        let (id, accelerator) = (&shortcut.id, &shortcut.accelerator);
        let mut fail = |reason: String| {
            if !shortcut.passive {
                failed.push((id.clone(), reason))
            }
        };
        let Some(combo) = Combo::parse(accelerator) else {
            fail(format!("{accelerator} can't be bound on Hyprland"));
            continue;
        };
        let Some(global) = globals.iter().rev().map(|g| &g.name).find(|n| {
            // Spelled into a command: an app id is reverse-DNS, nothing else is trusted.
            n.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c))
                && n.rsplit_once(':').is_some_and(|(_, tail)| tail == id)
        }) else {
            fail("Hyprland has not registered this shortcut".into());
            continue;
        };
        if let Some(bind) = existing.iter().find(|b| !b.description.starts_with(MARK) && combo.matches(b)) {
            if !bind.fires(global) {
                // A Lua bind says nothing of what it does: it may be the user's own for this
                // shortcut, which its first use shows (`shortcuts.rs` then drops the report).
                fail(if bind.lua() {
                    format!("{} is already bound in your Hyprland config; if that bind is Kimochi's, this goes once you use it", combo.label())
                } else {
                    format!("{} is already bound in your Hyprland config", combo.label())
                });
            }
            continue;
        }
        match add(&combo, global, &shortcut.description, shortcut.passive) {
            Some(reply) if reply == "ok" => added.push(combo),
            reply => fail(format!("Hyprland refused {}: {}", combo.label(), reply.unwrap_or_default())),
        }
    }
    eprintln!(
        "Hyprland shortcut binds: added {} ({:?} config), {} failed",
        added.len(),
        *PARSER.lock().unwrap(),
        failed.len()
    );
    failed
}

fn remove_marked(existing: &[Bind]) {
    for bind in existing.iter().filter(|b| b.description.starts_with(MARK)) {
        remove(&Combo::of(bind));
    }
}

/// Take back the binds a crashed run left (`MARK`), and any this run still holds, before keys are
/// bound another way (`xx-hotkey-v1`, which Hyprland denies a key a bind holds).
pub fn remove_leftovers() {
    unbind();
    if let Some(existing) = binds() {
        remove_marked(&existing);
    }
}

/// Whether Kimochi's own binds hold both Shift keys (`Shift_L`, `Shift_R`), so the portal's
/// dictionary Shift fires with no bind of the user's: Shift is readable before its first press.
pub fn shift_bound() -> bool {
    let added = ADDED.lock().unwrap();
    ["shift_l", "shift_r"].iter().all(|key| added.iter().any(|c| c.key.eq_ignore_ascii_case(key)))
}

/// Remove every bind Kimochi added, and stop adding them back after reloads.
pub fn unbind() {
    WANTED.lock().unwrap().clear();
    let added = std::mem::take(&mut *ADDED.lock().unwrap());
    for combo in added {
        remove(&combo);
    }
}

/// Add the binds (and the title bar rule, `hyprland_windows`) again whenever Hyprland reloads its
/// config (`hyprctl reload`, a saved config, Omarchy changing theme): a reload drops every bind and
/// rule made at runtime. One thread, on Hyprland's event socket, for the life of the process.
pub(super) fn watch_reloads() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| loop {
            if let Some(stream) = super::hyprland::events() {
                use std::io::BufRead;
                for line in std::io::BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    if !line.starts_with("configreloaded>>") {
                        continue;
                    }
                    super::hyprland_windows::apply();
                    let wanted = WANTED.lock().unwrap().clone();
                    if wanted.is_empty() {
                        continue;
                    }
                    // The reload already dropped them; unbinding now would take the config's own.
                    ADDED.lock().unwrap().clear();
                    let failed = apply(&wanted);
                    eprintln!("Hyprland config reloaded: shortcut binds added again ({} failed)", failed.len());
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Hyprland socket that answers `keyword` and `eval` as the given version and config would.
    fn hyprland(keyword: &'static str, eval: &'static str) -> impl FnMut(String) -> Option<String> {
        move |command: String| Some(if command.starts_with("keyword ") { keyword } else { eval }.to_owned())
    }

    #[test]
    fn the_config_language_is_learned_from_the_replies() {
        let ask = |known, keyword, eval| {
            command_in(known, "keyword bind".into(), "eval hl.bind()".into(), hyprland(keyword, eval))
        };
        let ok = || Some("ok".to_owned());
        let lua_only = "eval is only supported with the lua config manager";
        // hyprland.conf (any version up to 0.56): `keyword` works, `eval` is never sent.
        let mut sent = Vec::new();
        let reply = command_in(None, "keyword bind".into(), "eval hl.bind()".into(), |c| {
            sent.push(c);
            Some("ok".into())
        });
        assert_eq!((reply, sent), ((ok(), Some(Parser::Legacy)), vec!["keyword bind".to_owned()]));
        // hyprland.lua on 0.55/0.56, and on 0.57, which has no `keyword` at all.
        assert_eq!(ask(None, "keyword can't work with non-legacy parsers. Use eval.", "ok"), (ok(), Some(Parser::Lua)));
        assert_eq!(ask(None, "unknown request", "ok"), (ok(), Some(Parser::Lua)));
        // 0.56's words still settle it when the Lua command itself fails.
        assert_eq!(
            ask(None, "keyword can't work with non-legacy parsers. Use eval.", "hl.bind: bad key"),
            (Some("hl.bind: bad key".into()), Some(Parser::Lua))
        );
        // A legacy config refusing one bind is not taken for Lua: the reply is `keyword`'s, nothing learned.
        assert_eq!(ask(None, "Invalid dispatcher", lua_only), (Some("Invalid dispatcher".into()), None));
        assert_eq!(ask(None, "Invalid dispatcher", "unknown request"), (Some("Invalid dispatcher".into()), None));
        // Once known, one form is sent and nothing is relearned.
        assert_eq!(ask(Some(Parser::Legacy), "Invalid dispatcher", "ok"), (Some("Invalid dispatcher".into()), None));
        assert_eq!(ask(Some(Parser::Lua), "ok", "ok"), (ok(), None));
        // No socket: no reply.
        assert_eq!(command_in(None, "keyword bind".into(), "eval".into(), |_| None), (None, None));
    }

    #[test]
    fn accelerators_become_hyprland_combinations() {
        let scan = Combo::parse("Alt+Z").unwrap();
        assert_eq!((scan.lua(), scan.legacy(), scan.modmask()), ("ALT + Z".into(), "ALT, Z".into(), 8));
        let menu = Combo::parse("CommandOrControl+Shift+Space").unwrap();
        assert_eq!(
            (menu.lua(), menu.modmask(), menu.label()),
            ("CTRL + SHIFT + space".into(), 5, "Ctrl+Shift+space".into())
        );
        assert_eq!(Combo::parse("Insert").unwrap().legacy(), ", Insert");
        assert_eq!(Combo::parse("Shift+F9").unwrap().modmask(), 1);
        // Never spelled into a command: quotes, separators, unknown modifiers.
        assert!(Combo::parse("Alt+\"").is_none());
        assert!(Combo::parse("Alt+,").is_none());
        assert!(Combo::parse("Hyper+Z").is_none());
        assert!(Combo::parse("").is_none());
        // Keys recorded where the compositor decides (#477), by their keysym names.
        assert_eq!(Combo::parse("MediaPause").unwrap().legacy(), ", XF86AudioPause");
        assert_eq!(Combo::parse("Alt+NumpadSubtract").unwrap().lua(), "ALT + KP_Subtract");
        assert_eq!(Combo::parse("Ctrl+Num5").unwrap().lua(), "CTRL + KP_5");
        assert_eq!(Combo::parse("PrintScreen").unwrap().lua(), "Print");
    }

    #[test]
    fn a_leftover_bind_is_spelled_as_it_was_added() {
        // Lua's `hl.unbind("SHIFT + CTRL + 8")` leaves a bind added as `CTRL + SHIFT + 8`.
        for accelerator in ["Shift+Control+8", "Control+Shift+8", "Shift+Alt+Super+Z"] {
            let added = Combo::parse(accelerator).unwrap();
            let bind: Bind =
                serde_json::from_value(serde_json::json!({"modmask":added.modmask(),"key":added.key})).unwrap();
            assert_eq!(Combo::of(&bind).lua(), added.lua(), "{accelerator}");
        }
        assert_eq!(Combo::parse("Shift+Control+8").unwrap().lua(), "CTRL + SHIFT + 8");
    }

    #[test]
    fn a_leftover_modifier_key_is_spelled_without_its_own_modifier() {
        // Hyprland lists the dictionary Shift (added as `Shift_L`) with modmask 1.
        let bind = |modmask: u32, key: &str| {
            serde_json::from_value::<Bind>(serde_json::json!({"modmask":modmask,"key":key})).unwrap()
        };
        assert_eq!(Combo::of(&bind(1, "Shift_L")).lua(), "Shift_L");
        assert_eq!(Combo::of(&bind(1, "Shift_R")).lua(), "Shift_R");
        assert_eq!(Combo::of(&bind(5, "Control_L")).lua(), "SHIFT + Control_L");
        assert_eq!(Combo::of(&bind(1, "F8")).lua(), "SHIFT + F8");
        // And a user's own Shift_L bind is seen as taking the dictionary Shift.
        assert!(Combo::parse("Shift_L").unwrap().matches(&bind(1, "Shift_L")));
    }

    #[test]
    fn the_users_own_kimochi_bind_is_not_a_conflict() {
        let bind = |v: serde_json::Value| serde_json::from_value::<Bind>(v).unwrap();
        let global = "Kimochi:dev.kimochi.app.triggerScan";
        assert!(bind(serde_json::json!({"modmask":5,"key":"8","dispatcher":"global","arg":global})).fires(global));
        assert!(!bind(serde_json::json!({"modmask":5,"key":"8","dispatcher":"exec","arg":"foot"})).fires(global));
        assert!(bind(
            serde_json::json!({"modmask":5,"key":"8","dispatcher":"__lua","arg":"265","description":"Kimochi scan"})
        )
        .fires(global));
        assert!(!bind(
            serde_json::json!({"modmask":5,"key":"8","dispatcher":"__lua","arg":"12","description":"Screenshot"})
        )
        .fires(global));
        // Hyprland 0.57 names a Lua bind's dispatcher, still with an opaque argument.
        let lua = |description: &str| {
            bind(
                serde_json::json!({"modmask":5,"key":"0","dispatcher":"HL.Dispatcher(global)","arg":"316","description":description}),
            )
        };
        assert!(lua("Kimochi controls").fires(global));
        assert!(!lua("Screenshot").fires(global));
    }

    #[test]
    fn a_taken_combination_is_matched_by_mask_and_key() {
        let bind: Bind =
            serde_json::from_value(serde_json::json!({"modmask":8,"key":"z","description":"","submap":""})).unwrap();
        assert!(Combo::parse("Alt+Z").unwrap().matches(&bind));
        assert!(!Combo::parse("Alt+Shift+Z").unwrap().matches(&bind));
        let submap: Bind =
            serde_json::from_value(serde_json::json!({"modmask":8,"key":"Z","submap":"resize"})).unwrap();
        assert!(!Combo::parse("Alt+Z").unwrap().matches(&submap));
    }
}
