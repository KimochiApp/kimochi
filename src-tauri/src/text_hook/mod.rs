//! The Text Hooker source: reads a game's text from inside it rather than off its pixels.
//!
//! The user picks a window as with a window source; Kimochi resolves the process behind it
//! (`process.rs`), makes sure a hooker is downloaded (`store.rs`; LunaHook first, Textractor
//! if LunaHook cannot be had or cannot attach), and runs the `kimochi-hookd` sidecar, which
//! injects the hook and reports text threads as JSON lines (`hookd/`, protocol in
//! COMMANDS.md). The sidecar runs as its own process so a crashing hook or an antivirus
//! quarantine never takes the app down.
//!
//! Of the threads the game produces, the dialogue one is chosen automatically: the thread
//! remembered for this game if one is, else the thread whose text is in the biggest block of
//! text on screen, read with the local OCR (`pick.rs`). The user can override the choice in
//! the source panel. Only the chosen thread's sentences reach the Log, as `texthook-line`
//! events taken in by the texthooker like clipboard or WebSocket text, after `clean.rs` has
//! taken out markup and applied the game's settings (Settings → Text Hooker).
//!
//! On Linux the same Windows helper and hookers hook Windows games running through Proton or
//! Wine: they run with the game's Wine, in its prefix (`wine.rs`).
//!
//! A game the Agent collection has a script for (`agent/`) is hooked by that script first: it
//! knows where the game's text is, emulated games' included. If it cannot hook the game, LunaHook
//! and Textractor follow as for any other game.
//!
//! A game shown through another app's window (gamescope, ShaderGlass) is hooked at its own process,
//! found under gamescope or chosen by the reader for that app (`through.rs`). The reader can choose
//! LunaHook for a game instead
//! (`textHookerGames.<exe>.engine`), and switch between the two while it is hooked.
pub mod agent;
pub mod clean;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "macos", test))]
mod macos;
pub mod pick;
pub mod process;
mod renpy;
mod rpgmaker;
pub mod store;
mod through;
mod translations;
mod unity;
pub mod wine;
mod witness;

use crate::language::Language;
use crate::state::Shared;
use crate::vc_runtime::{self, Redist};
use pick::{Candidate, OcrLine, Signature};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

/// Engines in the order they are tried, for a game with no Agent script.
const ENGINES: &[&str] = &["luna", "textractor"];

/// The engines to try, in order, for a game with `script` (or none), the reader's choice first
/// (`"agent"`, `"luna"`; none: Agent when there is a script).
fn engines_for(script: Option<&agent::Script>, choice: Option<&str>) -> Vec<&'static str> {
    match (script, choice) {
        (Some(_), Some("luna")) => vec!["luna", "textractor", agent::ENGINE],
        (Some(_), _) => vec![agent::ENGINE, "luna", "textractor"],
        (None, _) => ENGINES.to_vec(),
    }
}
fn target_engines(
    target: Option<&process::Target>,
    script: Option<&agent::Script>,
    choice: Option<&str>,
) -> Result<Vec<&'static str>, String> {
    if cfg!(windows) && target.is_some_and(|t| t.arm64) {
        if script.is_none() {
            return Err("this app runs as native ARM64, which text hooks cannot enter".into());
        }
        if choice.is_some_and(|c| c != agent::ENGINE) {
            return Err(
                "LunaHook and Textractor require an x86 or x64 game; use Agent scripts for native ARM64 games.".into(),
            );
        }
        return Ok(vec![agent::ENGINE]);
    }
    if cfg!(any(target_os = "macos", target_os = "linux")) && target.is_some_and(|t| t.wine.is_none()) {
        let os_label = if cfg!(target_os = "macos") { "Mac" } else { "Linux" };
        if script.is_none() {
            return Err(format!("No Agent script matches this native {os_label} game."));
        }
        if choice.is_some_and(|c| c != agent::ENGINE) {
            return Err(format!(
                "LunaHook and Textractor require a Windows game; use Agent scripts for native {os_label} games."
            ));
        }
        return Ok(vec![agent::ENGINE]);
    }
    Ok(engines_for(script, choice))
}

/// How long after a burst the next can carry on its line (a typewriter paused for effect).
const CARRY_ON: Duration = Duration::from_secs(5);
/// How soon after a row of the text box the next row can join it: this, and the time the row
/// takes to type out at ten characters a second.
const JOIN_BASE: Duration = Duration::from_millis(300);
const JOIN_PER_CHAR: Duration = Duration::from_millis(100);
/// Local OCR engines the thread choice can read the window with, best first after the one asked
/// for.
const OBSERVERS: &[&str] = &["oneocr", "ppocr", "meikiocr", "livetext"];
/// How long after a thread's newest text the screen is read, so the game has drawn it.
const PICK_DELAY: Duration = Duration::from_millis(700);
/// The fewest matched characters (scaled by the share of the thread they are) an automatic
/// choice accepts.
const PICK_MIN_MATCH: usize = 6;
/// How old an IL2CPP game must be before the hooker attaches to it.
const IL2CPP_STARTUP: Duration = Duration::from_secs(20);
/// Pieces in a row of a glyph or two after which a chosen thread is taken as drawing glyphs.
const GLYPHS: u32 = 3;
/// Lines from other engine threads, with the chosen one silent, after which the screen is read again.
const MISSED_LINES: u32 = 3;
/// Lines other threads send this close together are one click's: the same line in its several
/// forms (a row, the whole line, the box with the text before it), however many threads send it.
const MISS_GAP: Duration = Duration::from_millis(1500);
/// Pieces in a row in another language after which a chosen thread hands over to one in the language.
const FOREIGN_LINES: u32 = 3;
/// The least time between two readings that vouch for the chosen thread (`witness`): a reading
/// costs a few hundred milliseconds of CPU, and a game the screen cannot settle (a menu, an
/// unreadable font) would otherwise be read at every line another thread sends.
const WITNESS_GAP: Duration = Duration::from_secs(4);
/// Each reading that finds the chosen thread's line on screen doubles the gap before the next, up
/// to this: a thread that keeps showing the lines needs no reading at every click (SiglusEngine's
/// script-label threads send at every one). A chosen thread silent for `WITNESS_SILENT` is read
/// for at the shortest gap again: one that has stopped is found as quickly as before.
const WITNESS_MAX_GAP: Duration = Duration::from_secs(60);
const WITNESS_SILENT: Duration = Duration::from_secs(10);
/// Readings in a row that could not tell, with the chosen thread silent through them, after which
/// lines missed drop it without the screen's word (a game the screen cannot settle).
const WITNESS_UNSURE: u32 = 3;
/// How many of the last lines sent the screen may still show for the hook to be ahead of it.
const WITNESS_EARLIER: usize = 4;

#[derive(Debug, Clone)]
struct Thread {
    key: String,
    pid: u32,
    hookcode: String,
    name: String,
    ctx: u64,
    ctx2: u64,
    text: String,
    count: u64,
    /// Of those, pieces that held script codes (`clean::strip_codes`): a thread that mixes them in
    /// with the dialogue is a worse choice than one that sends the dialogue alone.
    noisy: u64,
    /// Pieces in a row of a character or two: a text object per glyph (Unity CatSystem draws its
    /// line one TextMeshPro object per character), not a line.
    glyphs: u32,
    recent: VecDeque<Instant>,
    last_at: Option<Instant>,
    /// Some text it carried read as the language being read (`pick::looks_japanese`; the name is
    /// from when that was always Japanese). Sticky: the hook menu lists the thread from then on,
    /// even while it carries other text.
    japanese: bool,
    /// Pieces in a row that did not read as the language: a multilingual game switched to another
    /// language draws that through the thread chosen for its line (`cleaner_thread`).
    foreign: u32,
    /// A Unity text box that keeps earlier sentences on screen: its text before the sentence now
    /// being shown (markup aside), so that sentence carrying on is the Log's line, not the box.
    box_start: String,
    /// Its latest text differs from the one before it: a line, not a label drawn again.
    fresh: bool,
}

impl Thread {
    fn signature(&self) -> Signature {
        Signature::new(&self.hookcode, self.ctx, self.ctx2)
    }
    fn recent_count(&self) -> usize {
        self.recent.iter().filter(|t| t.elapsed() < Duration::from_secs(5)).count()
    }
}

#[derive(Default)]
struct Session {
    generation: u64,
    source_id: String,
    exe: Option<PathBuf>,
    /// The game's processes, as found when hooking started.
    targets: Vec<process::Target>,
    pids: Vec<u32>,
    /// The engines to try, in order (`engines_for`).
    engines: Vec<&'static str>,
    /// The Agent script for the game, when the collection has one.
    agent: Option<&'static agent::Script>,
    engine: Option<&'static str>,
    phase: &'static str,
    detail: Option<String>,
    /// A page that helps with `detail` (how to update Wine, for a Wine too old for the helper).
    help_url: Option<&'static str>,
    /// The Visual C++ runtimes this game's helpers could not start without (Windows). Kept beside
    /// `detail`: Textractor or an Agent script can read the game while its voices still cannot be
    /// hooked for want of one.
    vc_missing: Vec<Redist>,
    download: Option<(u64, u64)>,
    threads: Vec<Thread>,
    selected: Option<String>,
    selected_by: Option<&'static str>,
    /// Lines other threads have sent since the chosen one last spoke, and the last of them.
    missed: u32,
    missed_text: String,
    /// When the last of them was counted, and the thread chosen when they were: lines missed are
    /// the chosen thread's, counted afresh for each choice and not at all while none is made.
    missed_at: Option<Instant>,
    missed_for: Option<String>,
    pick_note: Option<String>,
    /// The last line sent (`texthook-line`'s payload): a window that loads afterwards (the overlay,
    /// reloaded for another dictionary) shows it rather than nothing until the game's next line.
    shown_line: Option<Value>,
    /// The note is that the window could not be read (no OCR engine to read it with), not that
    /// nothing on it matched.
    pick_unread: bool,
    /// Why an earlier engine was given up for the one in use.
    fallback: Option<String>,
    pick_pending: bool,
    pick_running: bool,
    /// A reading of the window to vouch for the chosen thread is under way (`witness`), and when
    /// the last one started: one at a time, and no more often than `WITNESS_GAP`.
    witness_running: bool,
    witness_at: Option<Instant>,
    /// The gap before the next reading (`WITNESS_MAX_GAP`); none yet: `WITNESS_GAP`.
    witness_gap: Option<Duration>,
    /// The window has been read for the chosen thread: from then on, missed lines alone drop it
    /// only after `WITNESS_UNSURE` readings in a row could not tell (`unsure`).
    witness_reads: bool,
    unsure: u32,
    /// The thread the last reading found on screen, and when.
    vouched: Option<(String, Instant)>,
    /// The last few lines sent, newest first: the screen still showing one of them says the hook
    /// is ahead of it.
    sent: VecDeque<String>,
    /// Threads given up this session for missing lines: never taken back as the game's remembered
    /// thread, which would hand them the choice again as soon as they speak.
    dropped: Vec<String>,
    /// An RPG Maker game's actors' names, read the first time a line has a code in it
    /// (`rpgmaker::actor_names`).
    actor_names: Option<Vec<String>>,
    last_line: Option<String>,
    /// The id the last line was sent with: a line carried on in the next burst replaces it.
    last_id: Option<String>,
    /// The thread the last line came from, and when it was sent: a piece that carries on its
    /// sentence soon after is joined to it.
    last_key: Option<String>,
    last_sent: Option<Instant>,
    /// How long the last piece sent was (a row of the text box, when the game sends rows).
    last_piece_chars: usize,
    /// Lines sent this session, for their ids.
    lines: u64,
    observer_engine: Option<String>,
    /// Hooks the hooker found in the game but could not insert (`failed_hook`): the game took the
    /// hook, yet the code its text goes through could not be patched.
    hook_failures: Vec<String>,
    /// The Unity text requests (`unity.rs`), once the hooker could not hook a Unity game's text.
    unity: Vec<unity::Request>,
    /// When the text being handled was set in the game (Unix ms), for a source that says.
    text_at: Option<u64>,
    /// The whole text box the next line is a sentence of (`clean::new_sentence`), for the card.
    screen: Option<String>,
    #[cfg(target_os = "macos")]
    gadget: Option<PathBuf>,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    /// The code page the helper decodes ANSI text with, when it can be changed while it runs (a
    /// LunaHook helper whose `ready` said so); None for Textractor and an older helper.
    code_page: Option<u32>,
    /// The Line delay the helper waits with, when it can be changed while it runs (a LunaHook
    /// helper whose `ready` said so); None for Textractor and an older helper.
    flush_ms: Option<u32>,
}

struct Hook {
    app: tauri::AppHandle,
    session: Mutex<Session>,
}

static HOOK: OnceLock<Hook> = OnceLock::new();

fn hook() -> Option<&'static Hook> {
    HOOK.get()
}

pub fn install(app: &tauri::AppHandle) {
    let _ = HOOK.set(Hook { app: app.clone(), session: Mutex::new(Session { phase: "idle", ..Default::default() }) });
}

impl Hook {
    /// Whether the Log takes the hooked text: the reader's Text hooking switch (the Log's input
    /// is the hooked game). Off, the game stays hooked, so turning it back on is instant.
    fn reading_text(&self) -> bool {
        self.app.try_state::<Shared>().is_none_or(|service| {
            service
                .settings
                .get_path(&["superTexthooker", "inputSource"])
                .ok()
                .flatten()
                .is_none_or(|value| value == json!("hook"))
        })
    }

    fn lock(&self) -> MutexGuard<'_, Session> {
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn root(&self) -> Result<PathBuf, String> {
        Ok(self.app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("texthook"))
    }
    fn publish(&self, session: &Session) {
        let _ = self.app.emit("texthook-status", status_of(session));
    }
    /// The language being read (the `language` setting); Japanese before the app is up.
    fn language(&self) -> &'static Language {
        self.app
            .try_state::<Shared>()
            .map_or_else(|| crate::language::get("ja"), |service| crate::language::current(&service.settings))
    }
    /// The hooked game's settings, as they are now (Settings → Text Hooker).
    fn config(&self, session: &Session) -> clean::GameConfig {
        let settings = &self.app.state::<Shared>().inner().settings;
        let read = |path: &[&str]| settings.get_path(path).ok().flatten().unwrap_or(Value::Null);
        let defaults = read(&["textHookerDefaults"]);
        let game = session.exe.as_deref().map_or(Value::Null, |exe| read(&["textHookerGames", &game_key(exe)]));
        clean::GameConfig::from_settings(&defaults, &game, self.language())
    }
    /// Sends a line. One that `carries_on` the last line (the rest of a line still typing out when
    /// its burst ended) replaces it, in the Log and on the overlay. So does a piece that carries on
    /// the sentence the last line from this thread left unfinished, soon after it: games that send
    /// their text box a row at a time (SiglusEngine, at each line break and ruby) are joined back
    /// up, unless the game's settings say not to.
    fn line(&self, session: &mut Session, key: &str, text: &str, carries_on: bool) {
        // Text hooking turned off for now: the game stays hooked, but its lines go nowhere, and
        // the next line sent once it is back on starts afresh rather than carrying on one the Log
        // never had.
        if !self.reading_text() {
            session.last_key = None;
            session.last_line = None;
            session.last_id = None;
            session.shown_line = None;
            return;
        }
        let config = self.config(session);
        let Some(mut text) = config.clean(text) else {
            if !text.trim().is_empty() {
                crate::debug_report::trace(
                    &self.app,
                    json!({ "check": "texthook-dropped", "chars": text.chars().count() }),
                );
            }
            return;
        };
        if session.last_line.as_deref() == Some(text.as_str()) {
            return;
        }
        let mut carries_on = carries_on;
        // The next row comes once the row before has typed out: soon after a short row, later
        // after a long one, even at a slow text speed (ten characters a second). A line the reader
        // clicked on to comes later than that.
        let window = (JOIN_BASE + JOIN_PER_CHAR * session.last_piece_chars as u32).min(CARRY_ON);
        // Rows are joined for engines that hand over a row at a time, never for a Unity text box,
        // which is set whole, nor Ren'Py's say screen, whose lines come whole as they are shown.
        let recent = session.last_key.as_deref() == Some(key)
            && session.last_sent.is_some_and(|at| at.elapsed() < window)
            && !session.threads.iter().any(|t| {
                t.key == key
                    && (unity::is_unity(&t.hookcode) || renpy::is_renpy(&t.hookcode) || agent::is_agent(&t.hookcode))
            });
        let piece_chars = text.chars().count();
        if !carries_on && config.join_lines && recent {
            if let Some(before) = session.last_line.as_deref() {
                // A language that spaces its words has a space between the rows (they come trimmed),
                // unless a row broke a word with a hyphen.
                let joined = config.join_rows(before, &text);
                if clean::continues_in(before, &text, config.japanese)
                    && !before.ends_with(&text)
                    && joined.chars().count() <= config.max_chars
                {
                    crate::debug_report::trace(
                        &self.app,
                        json!({ "check": "texthook-joined", "before": before, "piece": text }),
                    );
                    text = joined;
                    carries_on = true;
                }
            }
        }
        let text = text.as_str();
        session.last_key = Some(key.to_string());
        session.last_sent = Some(Instant::now());
        session.last_piece_chars = piece_chars;
        session.last_line = Some(text.to_string());
        // A line carried on replaces the last one.
        if carries_on && session.last_id.is_some() {
            session.sent.pop_front();
        }
        session.sent.push_front(text.to_string());
        session.sent.truncate(WITNESS_EARLIER);
        let replaces = if carries_on { session.last_id.take() } else { None };
        // When the game set the text, if the source says (the Unity text, timed by the DLL on the
        // clock its voice clips are timed by); else now.
        let at = session.text_at.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        });
        // Each line has its own screenshot of the source, taken now, under the line's id (the
        // Log line's ingest id), as a scan's lines share their scan's.
        session.lines += 1;
        let id = format!("hook-{at}-{}", session.lines);
        crate::screenshots::taken(
            &self.app,
            crate::screenshots::Scan {
                id: id.clone(),
                text: text.to_string(),
                groups: Vec::new(),
                info: Some(json!({ "source_id": session.source_id, "capturedAt": at })),
                detached: false,
                picture: None,
            },
        );
        session.last_id = Some(id.clone());
        // The whole text box this line was added to, cleaned as the line is, for the card.
        let screen = session.screen.as_deref().and_then(|s| config.clean(s));
        let payload = json!({ "text": text, "key": key, "at": at, "id": id, "replaces": replaces, "screen": screen });
        let _ = self.app.emit("texthook-line", &payload);
        session.shown_line = Some(payload);
    }
}

fn status_of(session: &Session) -> Value {
    let mut threads: Vec<&Thread> = session.threads.iter().filter(|t| !t.text.is_empty()).collect();
    // Engine hooks first, then in the order the hooker found them. Not by the latest text: with
    // several threads busy, every line reordered the open menu under the pointer.
    threads.sort_by_key(|t| pick::is_generic(&t.hookcode, &t.name));
    let manifest = store::manifest();
    json!({
        "supported": cfg!(any(windows, target_os = "linux", target_os = "macos")),
        "phase": session.phase,
        "detail": session.detail,
        "helpUrl": session.help_url,
        "vcRedist": session.vc_missing.iter().map(|redist| redist.describe()).collect::<Vec<_>>(),
        "sourceId": session.source_id,
        "exe": session.exe.as_ref().map(|e| e.to_string_lossy()),
        "pids": session.pids,
        "engine": session.engine.and_then(|id| match id {
            agent::ENGINE => Some(agent::engine_status(session.targets.first())),
            _ => manifest.engines.get(id).map(|e| json!({ "id": id, "name": e.name, "version": e.version })),
        }),
        "engines": session.engines,
        // Without its download size: the status goes out at every line (its progress is `download`).
        "agent": session.agent.map(|script| agent::describe(script, None, session.targets.first())),
        "download": session.download.map(|(done, total)| json!({ "done": done, "total": total })),
        "selected": session.selected,
        "selectedBy": session.selected_by,
        "pickNote": session.pick_note,
        "pickUnread": session.pick_unread,
        "line": session.shown_line,
        "fallback": session.fallback,
        "hookFailures": session.hook_failures,
        "unityText": !session.unity.is_empty(),
        "threads": threads.iter().map(|t| json!({
            "key": t.key,
            "name": pick::display_name(&t.hookcode, &t.name),
            "hookcode": t.hookcode,
            "preview": t.text.chars().rev().take(160).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
            "count": t.count,
            "japanese": t.japanese,
            "generic": pick::is_generic(&t.hookcode, &t.name),
            "selected": session.selected.as_deref() == Some(t.key.as_str()),
        })).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------- memory

/// The thread chosen per game, by exe path: `<local data>/texthook/games.json`.
fn memory_path(hook: &Hook) -> Option<PathBuf> {
    hook.root().ok().map(|r| r.join("games.json"))
}
fn game_key(exe: &std::path::Path) -> String {
    exe.to_string_lossy().to_lowercase()
}
fn remembered(hook: &Hook, exe: &std::path::Path) -> Option<Signature> {
    let text = std::fs::read_to_string(memory_path(hook)?).ok()?;
    let games: BTreeMap<String, Signature> = serde_json::from_str(&text).ok()?;
    games.get(&game_key(exe)).cloned()
}
fn remember(hook: &Hook, exe: &std::path::Path, signature: Option<Signature>) {
    let Some(path) = memory_path(hook) else { return };
    let mut games: BTreeMap<String, Signature> =
        std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    match signature {
        Some(s) => games.insert(game_key(exe), s),
        None => games.remove(&game_key(exe)),
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(&games).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Where a game's icon is kept, taken from its window while it was hooked.
fn icon_path(hook: &Hook, exe: &std::path::Path) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    game_key(exe).hash(&mut hasher);
    hook.root().ok().map(|r| r.join("icons").join(format!("{:016x}.png", hasher.finish())))
}
fn save_icon(hook: &Hook, pid: u32, exe: &std::path::Path) {
    let Some(path) = icon_path(hook, exe) else { return };
    let name = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let identity = crate::platform::AppIdentity { name, pid: Some(pid) };
    let png = crate::platform::with_pool(|| crate::platform::app_icon_png(&identity, 128));
    if let (Some(png), Some(parent)) = (png, path.parent()) {
        let _ = std::fs::create_dir_all(parent);
        let _ = std::fs::write(&path, png);
    }
}

// ---------------------------------------------------------------------------- sidecar

pub(crate) fn hookd_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let name = "kimochi-hookd-x64.exe";
    let bundled = app.path().resource_dir().map(|d| d.join("hookd").join(name)).ok();
    let development = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/hookd").join(name);
    bundled
        .into_iter()
        .chain([development])
        .find(|p| p.is_file())
        .ok_or_else(|| "The text hook helper is missing from this build of Kimochi.".into())
}

/// The 32-bit helper beside the 64-bit one at `x64`: in `x86/` in Linux builds (with its own
/// `bcryptprimitives.dll` stand-in for old Wine; prepare-hookd.mjs), beside it on Windows.
fn helper_x86(x64: &Path) -> PathBuf {
    let nested = x64.with_file_name("x86").join("kimochi-hookd-x86.exe");
    if nested.is_file() {
        nested
    } else {
        x64.with_file_name("kimochi-hookd-x86.exe")
    }
}

fn send(session: &mut Session, command: Value) -> Result<(), String> {
    let stdin = session.stdin.as_mut().ok_or("the hook helper is not running")?;
    writeln!(stdin, "{command}").and_then(|_| stdin.flush()).map_err(|e| format!("the hook helper stopped: {e}"))
}

/// Takes a running Agent injector child out of `session` (and unloads macOS Gadget) so the caller
/// can wait for clean detach before attaching another engine without holding the session lock.
fn take_agent_child(session: &mut Session) -> Option<Child> {
    #[cfg(target_os = "macos")]
    agent::gadget::stop(session);
    if session.engine == Some(agent::ENGINE) {
        session.child.take()
    } else {
        None
    }
}

fn stop_child(session: &mut Session) {
    if let Some(child) = take_agent_child(session) {
        std::thread::spawn(move || agent::stop_child_process(child));
    }
    // Closing stdin asks the helper to detach from every game and exit; it is killed only if
    // it does not.
    session.stdin = None;
    if let Some(mut child) = session.child.take() {
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

/// What a hook helper that lacks its Visual C++ runtime means for the reader.
const HELPER_CANNOT_START: &str = "Kimochi's game helper can't start";

/// Notes that the helper for `pid`'s game could not start without `redist`, for the source panel to
/// offer it, and says so as the reason.
fn lacks_runtime(hook: &Hook, pid: u32, redist: Redist) -> String {
    let mut session = hook.lock();
    if session.pids.contains(&pid) && !session.vc_missing.contains(&redist) {
        session.vc_missing.push(redist);
        hook.publish(&session);
        crate::debug_report::trace(&hook.app, json!({ "check": "texthook-vc-runtime", "missing": redist.arch() }));
    }
    redist.reason(HELPER_CANNOT_START)
}

/// Whether `engine` can hook these Windows games with the Visual C++ runtimes installed. The 64-bit
/// helper runs either engine; LunaHook's 32-bit games are entered by the 32-bit one, Textractor's by
/// its own 32-bit program (which has its own copy of the runtime).
fn check_runtime(hook: &Hook, engine: &str, targets: &[process::Target]) -> Result<(), String> {
    let Some(first) = targets.iter().find(|t| cfg!(windows) && t.wine.is_none()) else { return Ok(()) };
    let x64 = hookd_path(&hook.app)?;
    if let Some(redist) = vc_runtime::missing_for(&x64, Redist::X64) {
        return Err(lacks_runtime(hook, first.pid, redist));
    }
    if engine == "luna" {
        if let Some(target) = targets.iter().find(|t| t.bits == 32) {
            if let Some(redist) = vc_runtime::missing_for(&helper_x86(&x64), Redist::X86) {
                let reason = lacks_runtime(hook, target.pid, redist);
                // A game of both kinds of process can still be read through its 64-bit ones.
                if targets.iter().all(|t| t.bits == 32) {
                    return Err(reason);
                }
            }
        }
    }
    Ok(())
}

/// Starts the helper for `engine`, waits for it to say it is ready, and attaches to `targets`.
fn launch(
    hook: &'static Hook,
    generation: u64,
    engine: &'static str,
    dir: &std::path::Path,
    targets: &[process::Target],
) -> Result<(), String> {
    // The helper waits on the game's Wine server, which a game pause stops: never while paused.
    if !crate::game_pause::app::defer_while_paused("text hook helper start", Duration::from_secs(30)) {
        return Err("busy: the game is paused".into());
    }
    let exe = hookd_path(&hook.app)?;
    let mut command = Command::new(&exe);
    command.arg(engine).arg("--dir").arg(dir);
    // Under Wine the helper runs in the game's prefix, so it sees the game as Windows would, and
    // takes the hooker's folder as a Windows path; both copied where the game can reach them,
    // for a game in a sandbox that does not see Kimochi's folders.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Some(wine) = targets.first().and_then(|t| t.wine.as_ref()) {
        command = wine::command(wine, &wine::reachable(wine, &exe)?);
        command.arg(engine).arg("--dir").arg(wine::windows_path(&wine::reachable_dir(wine, dir)?));
    }
    if engine == "luna" {
        let flush_ms = hook.config(&hook.lock()).flush_ms;
        command.args(["--flush-ms", &flush_ms.to_string()]);
        // The language's ANSI code page for a game's multibyte text (932 for Japanese, as
        // always); a helper from before languages ignores it and stays on 932.
        command.args(["--codepage", &crate::language::hook_code_page(hook.language()).to_string()]);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start the hook helper: {e}"))?;
    let stdout = child.stdout.take().ok_or("no output from the hook helper")?;
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    std::thread::spawn(move || read_events(hook, generation, engine, BufReader::new(stdout), ready_tx));
    {
        let mut session = hook.lock();
        if session.generation != generation {
            let _ = child.kill();
            return Err("cancelled".into());
        }
        session.stdin = child.stdin.take();
        session.child = Some(child);
        session.engine = Some(engine);
        session.phase = "attaching";
        session.detail = None;
        hook.publish(&session);
    }
    match ready_rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => return Err("the hook helper did not start".into()),
    }
    // Attaching injects into the game and waits for it there: never into a paused game.
    if targets.iter().any(|t| crate::game_pause::app::holds_pid(t.pid))
        && !crate::game_pause::app::resume_before_activating("attaching the text hook")
    {
        return Err("busy: the game is paused".into());
    }
    let mut session = hook.lock();
    for target in targets {
        send(&mut session, json!({ "cmd": "attach", "pid": target.pid, "bits": target.bits }))?;
    }
    Ok(())
}

fn read_events(
    hook: &'static Hook,
    generation: u64,
    engine: &'static str,
    stdout: impl BufRead,
    ready: std::sync::mpsc::Sender<Result<(), String>>,
) {
    let mut attach_errors = 0usize;
    for line in stdout.lines() {
        let Ok(line) = line else { break };
        let Ok(event) = serde_json::from_str::<Value>(&line) else { continue };
        let mut session = hook.lock();
        if session.generation != generation {
            return;
        }
        let str_of = |k: &str| event[k].as_str().unwrap_or_default().to_string();
        match event["event"].as_str().unwrap_or_default() {
            "ready" => {
                session.code_page = event["codepage"].as_u64().and_then(|c| u32::try_from(c).ok());
                session.flush_ms = event["flushMs"].as_u64().and_then(|ms| u32::try_from(ms).ok());
                let _ = ready.send(Ok(()));
            }
            "error" => {
                let _ = ready.send(Err(str_of("text")));
                session.detail = Some(str_of("text"));
            }
            "attached" => {
                session.phase = "hooked";
                session.detail = None;
                // The reader's own hook codes for this game, each time it is hooked.
                if let Some(pid) = event["pid"].as_u64() {
                    for code in hook.config(&session).hook_codes {
                        let _ = send(&mut session, json!({ "cmd": "insert", "pid": pid, "code": code }));
                    }
                }
            }
            "attach_error" => {
                attach_errors += 1;
                let mut reason = str_of("text");
                // The 32-bit helper, run by the 64-bit one, found no Visual C++ runtime.
                if vc_runtime::says_missing(&reason) {
                    reason = Redist::X86.reason(HELPER_CANNOT_START);
                    if !session.vc_missing.contains(&Redist::X86) {
                        session.vc_missing.push(Redist::X86);
                    }
                }
                session.detail = Some(reason.clone());
                if attach_errors >= session.pids.len().max(1) && session.phase != "hooked" {
                    // Nothing attached: hand over to the next engine.
                    drop(session);
                    fall_back(hook, generation, engine, reason);
                    return;
                }
            }
            "thread" => {
                let key = str_of("key");
                if !session.threads.iter().any(|t| t.key == key) {
                    let hex = |k: &str| u64::from_str_radix(event[k].as_str().unwrap_or("0"), 16).unwrap_or(0);
                    session.threads.push(Thread {
                        key,
                        pid: event["pid"].as_u64().unwrap_or(0) as u32,
                        hookcode: str_of("hookcode"),
                        name: str_of("name"),
                        ctx: hex("ctx"),
                        ctx2: hex("ctx2"),
                        text: String::new(),
                        count: 0,
                        noisy: 0,
                        glyphs: 0,
                        recent: VecDeque::new(),
                        last_at: None,
                        japanese: false,
                        foreign: 0,
                        box_start: String::new(),
                        fresh: false,
                    });
                }
                continue;
            }
            "info" => {
                let Some(code) = failed_hook(event["text"].as_str().unwrap_or_default()) else { continue };
                if session.hook_failures.contains(&code) || session.hook_failures.len() >= 32 {
                    continue;
                }
                crate::debug_report::trace(&hook.app, json!({ "check": "texthook-hook-failed", "hookcode": code }));
                if unity::is_unity_failure(&code) && session.unity.is_empty() {
                    read_unity_text(hook, &mut session, false);
                }
                session.hook_failures.push(code);
            }
            "thread_removed" => {
                let key = str_of("key");
                session.threads.retain(|t| t.key != key);
                if session.selected.as_deref() == Some(key.as_str()) {
                    session.selected = None;
                    session.selected_by = None;
                }
            }
            "text" => {
                on_text(hook, &mut session, &str_of("key"), &str_of("text"));
            }
            "disconnected" => {
                let pid = event["pid"].as_u64().unwrap_or(0) as u32;
                session.threads.retain(|t| t.pid != pid);
                session.pids.retain(|p| *p != pid);
                session.targets.retain(|p| p.pid != pid);
                if session.pids.is_empty() {
                    session.phase = "ended";
                    session.detail = Some("The game has closed.".into());
                    stop_child(&mut session);
                }
            }
            _ => continue,
        }
        hook.publish(&session);
        let disconnected = event["event"] == "disconnected";
        drop(session);
        if disconnected {
            refresh_voice_hook();
        }
    }
    let _ = ready.send(Err("the hook helper exited".into()));
    let mut session = hook.lock();
    if session.generation == generation && session.phase != "ended" && session.phase != "idle" {
        session.phase = "failed";
        session.detail.get_or_insert_with(|| "The hook helper stopped.".into());
        session.child = None;
        session.stdin = None;
        hook.publish(&session);
    }
}

/// The hook code in a hooker's message that it could not insert a hook it found, as LunaHook says
/// it (`钩子注入失败 <code>`, or its English `Failed to insert hook <code>`): the hooker reached
/// the game but could not patch the code there, which a fresh start of the game often gets past
/// (the patch needs free memory near that code). `None` for any other message.
fn failed_hook(message: &str) -> Option<String> {
    let rest = message
        .strip_prefix("钩子注入失败")
        .or_else(|| {
            let lower = message.to_ascii_lowercase();
            ["failed to insert hook", "hook insert failed", "insert hook failed"]
                .iter()
                .find(|p| lower.starts_with(*p))
                .map(|p| &message[p.len()..])
        })?
        .trim_matches(|c: char| c.is_whitespace() || c == ':' || c == '：');
    Some(rest.split_whitespace().next().unwrap_or("").to_string())
}

/// The voice hook DLL reads this Unity game's text (`unity.rs`), or this Ren'Py game's dialogue
/// (`renpy.rs`). With `then_hooker`, the text hooker starts once the DLL is watching the text (or
/// has said it cannot), so that the DLL's breakpoint is in before the hooker patches the same
/// function: a hooker that patches it after copies the breakpoint along, which the DLL follows; one
/// that patched it first leaves the DLL out.
fn read_unity_text(hook: &'static Hook, session: &mut Session, then_hooker: bool) {
    let mut then_hooker = then_hooker;
    for target in session.targets.clone() {
        let start_hooker = std::mem::take(&mut then_hooker);
        let generation = session.generation;
        let request = match unity::request(target.pid) {
            Ok(r) => r,
            Err(e) => {
                // With no request made, `texthook_start` starts the hooker itself.
                crate::debug_report::trace(
                    &hook.app,
                    json!({ "check": "texthook-unity-text", "ok": false, "error": e }),
                );
                continue;
            }
        };
        session.unity.push(request);
        crate::debug_report::trace(&hook.app, json!({ "check": "texthook-unity-text", "ok": true, "pid": target.pid }));
        let app = hook.app.clone();
        std::thread::spawn(move || {
            // Usually in already, for sentence audio; loading it again is harmless.
            let injected = inject_voice_dll(&app, &target);
            if start_hooker {
                if injected.is_ok() {
                    let watching = unity::wait_for_watch(
                        &crate::sentence_audio::voice_hook::base_dir(),
                        target.pid,
                        Duration::from_secs(10),
                    );
                    crate::debug_report::trace(&app, json!({ "check": "texthook-unity-text", "watch": watching }));
                }
                std::thread::spawn(move || run(hook, generation, ENGINES[0]));
            }
            if let Err(e) = injected {
                crate::debug_report::trace(&app, json!({ "check": "texthook-unity-text", "ok": false, "error": e }));
                return;
            }
            unity::follow(hook, generation, target.pid);
        });
    }
}

fn on_text(hook: &'static Hook, session: &mut Session, key: &str, text: &str) {
    let language = hook.language();
    let Some(index) = session.threads.iter().position(|t| t.key == key) else { return };
    // An RPG Maker message's actor codes as the actors' names.
    if text.contains('\\') && session.actor_names.is_none() {
        session.actor_names = Some(session.exe.as_deref().map(rpgmaker::actor_names).unwrap_or_default());
    }
    let named = rpgmaker::with_names(text, session.actor_names.as_deref().unwrap_or_default());
    let text = named.as_str();
    // A line sent with its translations (a multilingual release) is the line in the language being
    // read; a line drawn several times over (CatSystem2) is the line once.
    let own = translations::in_language(text, language);
    // The engine's labels alone (a scene's name as it changes): nothing the game shows, nothing
    // to choose a thread by or give a voice to.
    if own.trim().is_empty() && !text.trim().is_empty() {
        return;
    }
    // Ruby tags (Mahoyo's `<rしんぼう>辛抱</r>`) out before frames are read: typed out, the word then
    // appears whole like any word with furigana.
    let collapsed = pick::collapse_repeated_sentences(&clean::strip_ruby_tags(&own), language);
    let text = collapsed.as_str();
    // A burst can hold more than one line typed out (clicking quickly): each is its own line. One
    // that pauses while typing for longer than the hooker waits comes in pieces: a piece that
    // carries on the line the last one ended on finishes that line.
    // The whole text box, when the line is a sentence the game added to what it already shows,
    // and where in it the line starts (a new box: none).
    let mut screen = None;
    let mut box_start: Option<String> = None;
    let (lines, carries_on) = {
        let thread = &session.threads[index];
        let recent = thread.last_at.is_some_and(|at| at.elapsed() < CARRY_ON);
        // Ren'Py's say screen sends a line as it is shown, whole: shown further after a pause in it
        // (`{w}`, `{p}`) or by an `extend`, it is the same line, which it replaces however late.
        if renpy::is_renpy(&thread.hookcode) {
            (vec![text.to_string()], renpy::carries_on(&thread.text, text))
        // An Agent script sends the game's line whole, as the game shows it (its rows joined).
        } else if agent::is_agent(&thread.hookcode) {
            (vec![text.to_string()], false)
        // A Unity text object's text arrives settled, the whole text box (`unity::Settle`): one line,
        // never frames of a typewriter to take apart.
        } else if unity::is_unity(&thread.hookcode) {
            // One that extends the object's last carries it on, however late: a typewriter paused
            // for longer than it takes to settle (live Unity: 9 s between the pieces).
            // A sentence added under a finished one (a text box the game fills a sentence a
            // click, keeping the ones before it on screen) is a line of its own, with its own
            // voice; the card shows the whole box (`screen`).
            if let Some(added) = clean::new_sentence(&thread.text, text) {
                screen = Some(text.to_string());
                box_start = Some(clean::strip_markup(&thread.text, false));
                (vec![added], false)
            } else {
                let carries_on =
                    !thread.text.is_empty() && text != thread.text && text.starts_with(thread.text.as_str());
                // The sentence carrying on is in a box with earlier ones: the line is that sentence.
                let plain = clean::strip_markup(text, false);
                match plain
                    .strip_prefix(thread.box_start.as_str())
                    .filter(|_| carries_on && !thread.box_start.is_empty())
                {
                    Some(rest) => {
                        screen = Some(text.to_string());
                        (vec![rest.trim().to_string()], true)
                    }
                    None => {
                        if !carries_on {
                            box_start = Some(String::new());
                        }
                        (vec![text.to_string()], carries_on)
                    }
                }
            }
        } else {
            match recent.then(|| pick::typewriter_lines_after(&thread.text, text)).flatten() {
                Some(lines) => (lines, true),
                None => (pick::typewriter_lines(text), false),
            }
        }
    };
    {
        let thread = &mut session.threads[index];
        // A text box keeps its whole text: the next sentence added is told by what is shown.
        let text_now = screen.clone().unwrap_or_else(|| lines.last().cloned().unwrap_or_default());
        thread.fresh = text_now != thread.text;
        thread.text = text_now;
        if let Some(start) = box_start {
            thread.box_start = start;
        }
        thread.japanese |= pick::looks_japanese(&thread.text, language);
        let normalized = pick::normalize(&thread.text);
        thread.foreign = if normalized.is_empty() || pick::reads_as(&normalized, language) {
            0
        } else {
            thread.foreign.saturating_add(1)
        };
        thread.count += 1;
        thread.noisy += u64::from(clean::has_codes(text));
        thread.glyphs = if pick::normalize(text).chars().count() <= 2 { thread.glyphs.saturating_add(1) } else { 0 };
        thread.last_at = Some(Instant::now());
        thread.recent.push_back(Instant::now());
        while thread.recent.len() > 32 {
            thread.recent.pop_front();
        }
    }
    // Ren'Py's say screen is the game's dialogue as shown (`renpy.rs`): it takes over from whatever
    // was chosen before it spoke (a hooker thread read off the title screen, or remembered), unless
    // the reader chose by hand.
    if renpy::is_dialogue(&session.threads[index].hookcode)
        && session.selected.as_deref() != Some(key)
        && session.selected_by != Some("manual")
    {
        crate::debug_report::trace(
            &hook.app,
            json!({ "check": "texthook-reselected", "from": session.selected, "to": key }),
        );
        if let Some(exe) = session.exe.clone() {
            remember(hook, &exe, Some(session.threads[index].signature()));
        }
        session.selected = Some(key.to_string());
        session.selected_by = Some("auto");
        session.pick_note = None;
        hook.publish(session);
    }
    if let Some(better) = cleaner_thread(session, index, language) {
        crate::debug_report::trace(
            &hook.app,
            json!({ "check": "texthook-reselected", "from": session.selected, "to": better }),
        );
        let thread = session.threads.iter().find(|t| t.key == better).cloned();
        if let Some(thread) = thread {
            if let Some(exe) = session.exe.clone() {
                remember(hook, &exe, Some(thread.signature()));
            }
            // The line already sent stays; the next rows of it come from the new thread.
            if session.last_key == session.selected {
                session.last_key = Some(better.clone());
            }
            session.selected = Some(better);
            session.selected_by = Some("auto");
            hook.publish(session);
        }
        if session.selected.as_deref() != Some(key) {
            return;
        }
    }
    if session.selected.as_deref() == Some(key) {
        crate::debug_report::trace(
            &hook.app,
            json!({ "check": "texthook-burst", "text": text, "lines": lines, "carriesOn": carries_on }),
        );
        session.missed = 0;
        session.unsure = 0;
        session.screen = screen.clone();
        for (i, line) in lines.iter().enumerate() {
            hook.line(session, key, line, carries_on && i == 0);
        }
        session.screen = None;
        return;
    }
    // Another engine thread sending a line while the chosen one says nothing: each line once, however
    // many threads send it and however many pieces it is typed out in.
    // Markup aside (a TextMeshPro typewriter colours what it has shown: `<color=#ffffffff>…`), and
    // not the hooker's TextMeshPro setter while the DLL reads the same text objects: it sends each
    // line before the object settles, which is no line the chosen object missed.
    // Nor the line the chosen thread has just shown, sent again by the others (SiglusEngine sends
    // each line through several threads, some with the box's earlier text around it): counted as
    // missed, the chosen thread was dropped every few lines.
    {
        let spoken = &session.threads[index];
        let shown = pick::normalize(&clean::strip_markup(text, false));
        let dll_reads = dll_reads_lines(session);
        let chosen_thread = session.threads.iter().find(|t| session.selected.as_deref() == Some(t.key.as_str()));
        let chosen_dialogue = chosen_thread.is_some_and(|t| renpy::is_dialogue(&t.hookcode));
        let chosen = chosen_thread.map(|t| pick::normalize(&clean::strip_markup(&t.text, false))).unwrap_or_default();
        if pick::another_line(&session.missed_text, &shown, PICK_MIN_MATCH * pick::letter_scale(language), language)
            && !pick::same_line(&chosen, &shown)
            && !pick::is_generic(&spoken.hookcode, &spoken.name)
            // A speaker's nameplate comes with every line: no line the chosen thread missed.
            && !pick::is_nameplate(&spoken.text)
            && !(dll_reads && unity::is_hooker_tmp_setter(&spoken.hookcode))
            // Ren'Py's say screen misses no line: the others' are its labels, errors and lines to come.
            && !chosen_dialogue
        {
            // One click's lines count once: SiglusEngine sends a line through several threads in
            // several forms, often before the chosen thread's, which made three "missed" lines of
            // every click and dropped a good thread while its line came in.
            count_missed(session, Instant::now());
            session.missed_text = shown;
            // The first suspicion: the screen says at once whether the chosen thread is fine.
            witness_soon(hook, session);
        }
    }
    // A thread chosen automatically that has said one thing only and nothing since (a menu drawn
    // once, the largest text on screen when it was read), while this one keeps speaking; or one
    // that has missed the last few lines other threads sent (a hook that starts a thread per line,
    // as Majiro's does beside the one that keeps going): the screen is read again. A thread taken
    // back from an earlier run too, once it misses lines: SiglusEngine starts threads per scene
    // (the context in their key), and the one remembered may be the last scene's.
    // Lines missed count for nothing while the screen is being read about them, or soon after it
    // showed the chosen thread's line (`witness_check`): SiglusEngine sends each line through
    // several threads, a row at a time, and those came to three "missed" lines within a burst,
    // dropping a thread whose line was on screen at every line.
    let auto = session.selected_by == Some("auto");
    let saved = session.selected_by == Some("saved");
    // The hooker's TextMeshPro setter, chosen before the DLL read any line (a game drawing a glyph
    // per object, whose setter the game calls for lines ahead of the one shown): once the DLL
    // reads lines, the screen chooses again, from the DLL's (`pick_candidates`).
    let hooker_left = (auto || saved)
        && dll_reads_lines(session)
        && session
            .threads
            .iter()
            .any(|t| session.selected.as_deref() == Some(t.key.as_str()) && unity::is_hooker_tmp_setter(&t.hookcode));
    let vouched = session.witness_running
        || session
            .vouched
            .as_ref()
            .is_some_and(|(key, at)| session.selected.as_ref() == Some(key) && at.elapsed() < WITNESS_GAP);
    if (auto && session.threads[index].count >= 3) || ((auto || saved) && session.missed >= MISSED_LINES) || hooker_left
    {
        let stale = hooker_left
            || session.threads.iter().find(|t| session.selected.as_deref() == Some(t.key.as_str())).is_some_and(|t| {
                // Never Ren'Py's say screen, which speaks only when a line is shown: a reader on its
                // first line for a while is no menu drawn once, whatever the hooker sends meanwhile.
                (auto
                    && t.count <= 1
                    && !renpy::is_dialogue(&t.hookcode)
                    && t.last_at.is_some_and(|at| at.elapsed() > Duration::from_secs(10)))
                    || (session.missed >= MISSED_LINES && !vouched && unwitnessed(session))
            });
        if stale {
            session.missed = 0;
            crate::debug_report::trace(&hook.app, json!({ "check": "texthook-repick", "from": session.selected }));
            if let Some(gone) = session.selected.clone() {
                session.dropped.push(gone);
            }
            if saved {
                if let Some(exe) = session.exe.clone() {
                    remember(hook, &exe, None);
                }
            }
            session.selected = None;
            session.selected_by = None;
            hook.publish(session);
        }
    }
    if session.selected.is_some() {
        return;
    }
    // A thread chosen for this game before is taken back as soon as it speaks; not the hooker's
    // TextMeshPro setter while the DLL reads the game's text objects themselves (the screen
    // chooses one of those instead).
    let saved = session.exe.as_deref().and_then(|exe| remembered(hook, exe));
    let dll_reads = dll_reads_lines(session);
    if unity::remembers_by_signature(&session.threads[index].hookcode)
        && saved.as_ref() == Some(&session.threads[index].signature())
        && !session.dropped.iter().any(|k| k == key)
        // A nameplate remembered by mistake (an earlier version could hand it the choice) is left
        // for the screen to choose past.
        && !pick::is_nameplate(&session.threads[index].text)
        && !(dll_reads && unity::is_hooker_tmp_setter(&session.threads[index].hookcode))
    {
        session.selected = Some(key.to_string());
        session.selected_by = Some("saved");
        session.pick_note = None;
        for (i, line) in lines.iter().enumerate() {
            hook.line(session, key, line, carries_on && i == 0);
        }
        return;
    }
    session.pick_pending = true;
    if !session.pick_running {
        session.pick_running = true;
        let generation = session.generation;
        std::thread::spawn(move || pick_loop(hook, generation));
    }
}

/// A thread to take over from the chosen one, now that thread `index` has spoken: the chosen one
/// (picked automatically or remembered, never by hand) keeps mixing script codes in with its
/// text, and another engine thread that has never sent one sends most of that same text.
/// SiglusEngine sends its dialogue through several threads, one of them with the script's asset
/// names, its speakers' names and its ruby readings in it; when the screen is read they show the
/// same line, and which is chosen is down to chance.
fn cleaner_thread(session: &Session, index: usize, language: &Language) -> Option<String> {
    // Never to the hooker's TextMeshPro setter while one of the DLL's text objects holds a line
    // (`dll_reads_lines`): it mixes every object's text with layout's (`m`, `mm`, `mmm`).
    let better = taking_over(session, index, language)?;
    let hooker =
        session.threads.iter().find(|t| t.key == better).is_some_and(|t| unity::is_hooker_tmp_setter(&t.hookcode));
    (!(hooker && dll_reads_lines(session))).then_some(better)
}

fn taking_over(session: &Session, index: usize, language: &Language) -> Option<String> {
    let selected = session.selected.as_deref()?;
    if session.selected_by == Some("manual") {
        return None;
    }
    let chosen = session.threads.iter().find(|t| t.key == selected)?;
    // Never from Ren'Py's say screen: it is the line as shown; a run of short lines (`え？`) is no
    // glyph-per-object game, and the hooker's threads there carry its labels and lines to come.
    if renpy::is_dialogue(&chosen.hookcode) {
        return None;
    }
    // A text object that showed the line once and has shown a glyph at a time since: a thread
    // showing whole lines takes over.
    let spoken = &session.threads[index];
    if chosen.glyphs >= GLYPHS
        && spoken.key != selected
        && spoken.count >= 3
        && spoken.glyphs == 0
        && !pick::is_generic(&spoken.hookcode, &spoken.name)
    {
        let text = pick::normalize(&spoken.text);
        if text.chars().count() >= PICK_MIN_MATCH * pick::letter_scale(language) && pick::reads_as(&text, language) {
            return Some(spoken.key.clone());
        }
    }
    // A multilingual game showing another language (Senren＊Banka set to English): the thread
    // chosen for the line draws the translation, while an engine thread that sends every language
    // at once (kept to the one being read, `translations`) has the line in the language. It takes
    // over when it speaks along with the chosen thread's lines in the other language (either first).
    if chosen.foreign >= FOREIGN_LINES {
        let along = |t: &Thread| t.last_at.is_some_and(|at| at.elapsed() < Duration::from_secs(2));
        let others: Vec<&Thread> = if spoken.key == selected { session.threads.iter().collect() } else { vec![spoken] };
        let better = along(chosen).then(|| {
            others.into_iter().find(|t| {
                let text = pick::normalize(&t.text);
                t.key != selected
                    && along(t)
                    && t.foreign == 0
                    && t.count >= 2
                    && t.glyphs == 0
                    && !pick::is_generic(&t.hookcode, &t.name)
                    && text.chars().count() >= PICK_MIN_MATCH * pick::letter_scale(language)
                    && pick::reads_as(&text, language)
            })
        });
        if let Some(Some(better)) = better {
            return Some(better.key.clone());
        }
    }
    // A Unity text object showing what the chosen hooker thread has: the object is set when the
    // line is shown, the hooker's string functions whenever the game handles the string.
    if !unity::is_unity(&chosen.hookcode) && !chosen.text.is_empty() {
        let text = pick::normalize(&chosen.text);
        if let Some(unity) = session
            .threads
            .iter()
            .find(|t| unity::is_unity(&t.hookcode) && t.count >= 2 && pick::normalize(&t.text) == text)
        {
            return Some(unity.key.clone());
        }
    }
    if chosen.noisy < 2 || chosen.noisy * 5 < chosen.count {
        return None;
    }
    let shown = pick::normalize(&clean::strip_codes(&chosen.text));
    let spoken = &session.threads[index];
    let others: Vec<&Thread> = if spoken.key == selected { session.threads.iter().collect() } else { vec![spoken] };
    others
        .into_iter()
        .filter(|t| t.key != selected && t.noisy == 0 && t.count >= 3 && !pick::is_generic(&t.hookcode, &t.name))
        .find(|t| {
            let text = pick::normalize(&t.text);
            let length = text.chars().count();
            length >= 4 * pick::letter_scale(language)
                && pick::reads_as(&text, language)
                && 10 * length >= 7 * shown.chars().count()
                && shown.contains(&text)
        })
        .map(|t| t.key.clone())
}

/// Reads the window while no thread is chosen and threads keep producing text.
fn pick_loop(hook: &'static Hook, generation: u64) {
    loop {
        std::thread::sleep(PICK_DELAY);
        let (source_id, observer_engine, candidates) = {
            let mut session = hook.lock();
            if session.generation != generation || session.selected.is_some() || !session.pick_pending {
                if session.generation == generation {
                    session.pick_running = false;
                }
                return;
            }
            // Text hooking off for now: the window is not read until it is back on.
            if !hook.reading_text() {
                continue;
            }
            session.pick_pending = false;
            // A Unity text object that has said one thing only is likely a label (a button, a
            // menu): it says the same thing again and again, and is never sent twice.
            // And the hooker's thread with the same text as a Unity text object is left to the
            // object: the object is set when the line is shown, the hooker's string functions
            // whenever the game handles the string.
            let candidates = pick_candidates(&session);
            (session.source_id.clone(), session.observer_engine.clone(), candidates)
        };
        let outcome = read_screen(hook, &source_id, observer_engine.as_deref()).map(|blocks| {
            let list = as_candidates(&candidates);
            let scored = pick::score(&list, &blocks, hook.language());
            let chosen = pick::chosen(&scored, PICK_MIN_MATCH as f64, hook.language()).map(|s| s.key.clone());
            // Nothing in the language on screen: the game may show a translation of the line.
            chosen.or_else(|| {
                let spoken: Vec<pick::Spoken> = candidates
                    .iter()
                    .filter_map(|t| {
                        Some(pick::Spoken {
                            key: &t.key,
                            hookcode: &t.hookcode,
                            name: &t.name,
                            text: &t.text,
                            at: t.last_at?,
                        })
                    })
                    .collect();
                pick::translated_screen(&spoken, &blocks, hook.language()).map(String::from)
            })
        });
        let mut session = hook.lock();
        if session.generation != generation || session.selected.is_some() {
            continue;
        }
        match outcome {
            Ok(chosen) => match chosen {
                Some(key) => {
                    let thread = session.threads.iter().find(|t| t.key == key).cloned();
                    if let Some(thread) = thread {
                        session.selected = Some(key.clone());
                        session.selected_by = Some("auto");
                        session.pick_note = None;
                        // A generic thread won only because nothing better showed the line yet:
                        // the screen is read again next time, not this one taken back.
                        if let Some(exe) =
                            session.exe.clone().filter(|_| !pick::is_generic(&thread.hookcode, &thread.name))
                        {
                            remember(hook, &exe, Some(thread.signature()));
                        }
                        hook.line(&mut session, &key, &thread.text, false);
                    }
                }
                _ => {
                    session.pick_unread = false;
                    session.pick_note =
                        Some("No hooked text matches the screen yet. Advance the game, or choose a thread.".into())
                }
            },
            Err(e) => {
                session.pick_unread = true;
                session.pick_note = Some(format!("Could not read the window to choose a thread: {e}"))
            }
        }
        hook.publish(&session);
    }
}

/// Whether lines missed may drop the chosen thread without the screen's word: the window has not
/// been read for it (no OCR, or not yet), or the last `WITNESS_UNSURE` readings could not tell
/// while it stayed silent. Otherwise only a reading showing another thread's line moves the choice.
fn unwitnessed(session: &Session) -> bool {
    !session.witness_reads || session.unsure >= WITNESS_UNSURE
}

/// Has the window read to vouch for the chosen thread (`witness`), once it is drawn: the chosen
/// thread was chosen automatically or remembered (never one the reader chose), has gone quiet,
/// and another thread has just sent a fresh line.
fn witness_soon(hook: &'static Hook, session: &mut Session) {
    let silent = session
        .threads
        .iter()
        .find(|t| session.selected.as_deref() == Some(t.key.as_str()))
        .is_none_or(|t| t.last_at.is_none_or(|at| at.elapsed() >= WITNESS_SILENT));
    let gap = if silent { WITNESS_GAP } else { session.witness_gap.unwrap_or(WITNESS_GAP) };
    if !matches!(session.selected_by, Some("auto" | "saved"))
        || session.witness_running
        || session.witness_at.is_some_and(|at| at.elapsed() < gap)
        || !hook.reading_text()
    {
        return;
    }
    session.witness_running = true;
    session.witness_at = Some(Instant::now());
    let generation = session.generation;
    std::thread::spawn(move || witness_check(hook, generation));
}

fn witness_check(hook: &'static Hook, generation: u64) {
    std::thread::sleep(PICK_DELAY);
    let snapshot = {
        let mut session = hook.lock();
        let chosen = session.selected.clone().and_then(|key| {
            let thread = session.threads.iter().find(|t| t.key == key)?;
            // The line the chosen thread last showed, its rows joined: its own last piece can be
            // the line's last row alone (SiglusEngine sends a row at a time), `」`, which no screen
            // shows on its own, and the line went to another thread that had it whole.
            let shown = session.last_line.clone().filter(|_| session.last_key.as_deref() == Some(key.as_str()));
            Some((key.clone(), thread.count, shown.unwrap_or_else(|| thread.text.clone())))
        });
        match chosen {
            Some(chosen) if session.generation == generation => {
                let others: Vec<Thread> = pick_candidates(&session).into_iter().filter(|t| t.key != chosen.0).collect();
                // The lines sent before the chosen thread's last: the newest is its last.
                let earlier: Vec<String> = session.sent.iter().skip(1).cloned().collect();
                Some((chosen, others, earlier, session.source_id.clone(), session.observer_engine.clone()))
            }
            _ => {
                if session.generation == generation {
                    session.witness_running = false;
                }
                None
            }
        }
    };
    let Some(((key, count, text), others, earlier, source_id, engine)) = snapshot else { return };
    let started = Instant::now();
    let language = hook.language();
    let read = read_lines(hook, &source_id, engine.as_deref()).map(|lines| {
        let title = window_title(&source_id).unwrap_or_default();
        let blocks = witness::dialogue_blocks(&lines, &title, language);
        let others: Vec<witness::Other> = others
            .iter()
            .map(|t| witness::Other {
                key: &t.key,
                text: &t.text,
                generic: pick::is_generic(&t.hookcode, &t.name),
                fresh: t.fresh,
                count: t.count,
            })
            .collect();
        let earlier: Vec<&str> = earlier.iter().map(String::as_str).collect();
        witness::judge(&text, &earlier, &others, &blocks, language)
    });
    let ms = started.elapsed().as_millis() as u64;
    let mut session = hook.lock();
    if session.generation != generation {
        return;
    }
    session.witness_running = false;
    // The choice changed, or the chosen thread spoke, while the screen was read: the reading is of
    // a state that has passed.
    let current = session.selected.as_deref() == Some(key.as_str())
        && session.threads.iter().any(|t| t.key == key && t.count == count);
    let verdict = match read {
        Ok(verdict) => verdict,
        Err(e) => {
            crate::debug_report::trace(&hook.app, json!({ "check": "texthook-witness", "error": e, "ms": ms }));
            return;
        }
    };
    crate::debug_report::trace(
        &hook.app,
        json!({
            "check": "texthook-witness",
            "verdict": verdict.name(),
            "chosen": key,
            "other": match &verdict { witness::Verdict::Other(k) => Some(k.as_str()), _ => None },
            "current": current,
            "ms": ms,
        }),
    );
    session.witness_reads = true;
    if !current {
        return;
    }
    match verdict {
        // The chosen thread's line is what the game shows: the other thread's line was not (lines
        // ahead of the screen, a backlog), and is no line the chosen thread missed.
        witness::Verdict::Shown | witness::Verdict::Within => {
            session.missed = 0;
            session.unsure = 0;
            session.vouched = Some((key, Instant::now()));
            session.witness_gap = Some((session.witness_gap.unwrap_or(WITNESS_GAP) * 2).min(WITNESS_MAX_GAP));
        }
        // Another thread has the line on screen, the chosen one does not: it takes over now, with
        // that line, rather than after more lines are lost.
        witness::Verdict::Other(better) => {
            let Some(thread) = session.threads.iter().find(|t| t.key == better).cloned() else { return };
            if let Some(exe) = session.exe.clone().filter(|_| !pick::is_generic(&thread.hookcode, &thread.name)) {
                remember(hook, &exe, Some(thread.signature()));
            }
            session.dropped.push(key);
            session.selected = Some(better.clone());
            session.selected_by = Some("auto");
            session.missed = 0;
            session.unsure = 0;
            session.witness_gap = None;
            session.pick_note = None;
            hook.line(&mut session, &better, &thread.text, false);
            hook.publish(&session);
        }
        // Lines ahead of the screen, text nobody sent, or nothing to go by: the choice's own rules
        // carry on.
        witness::Verdict::Earlier | witness::Verdict::Unhooked | witness::Verdict::Unclear => {
            session.unsure = session.unsure.saturating_add(1);
        }
    }
}

/// The window's title, as the source list names it: OCR reads the title bar along with the game.
fn window_title(source_id: &str) -> Option<String> {
    crate::sources::catalog()
        .ok()?
        .into_iter()
        .find(|s| s["id"].as_str() == Some(source_id))
        .and_then(|s| s["name"].as_str().map(String::from))
}

/// Whether the DLL reads the game's Unity text objects and one of them holds a line: then the
/// hooker's own hook on TextMeshPro's setter, which mixes every object's text, is left alone
/// (`unity::is_hooker_tmp_setter`). Where every object holds a character (Unity CatSystem draws
/// its line one TextMeshPro object per glyph), the hooker's setter is the one with whole lines.
fn dll_reads_lines(session: &Session) -> bool {
    !session.unity.is_empty()
        && session.threads.iter().any(|t| {
            unity::is_unity(&t.hookcode)
                && t.count >= 2
                && pick::normalize(&clean::strip_markup(&t.text, false)).chars().count() > 2
        })
}

/// The threads the screen may choose from.
fn pick_candidates(session: &Session) -> Vec<Thread> {
    // A Unity text object that has said one thing only is likely a label (a button, a
    // menu): it says the same thing again and again, and is never sent twice.
    // And the hooker's thread with the same text as a Unity text object is left to the
    // object: the object is set when the line is shown, the hooker's string functions
    // whenever the game handles the string.
    let unity_texts: Vec<&str> = session
        .threads
        .iter()
        .filter(|t| unity::is_unity(&t.hookcode) && t.count >= 2)
        .map(|t| t.text.as_str())
        .collect();
    let dll_reads = dll_reads_lines(session);
    session
        .threads
        .iter()
        .filter(|t| !t.text.is_empty() && (!unity::is_unity(&t.hookcode) || t.count >= 2))
        .filter(|t| unity::is_unity(&t.hookcode) || !unity_texts.contains(&t.text.as_str()))
        // The DLL reading the game's text objects' lines, the hooker's hook on the same setter is
        // never the better (`dll_reads_lines`).
        .filter(|t| !dll_reads || !unity::is_hooker_tmp_setter(&t.hookcode))
        .cloned()
        .collect()
}

fn as_candidates(threads: &[Thread]) -> Vec<Candidate<'_>> {
    threads
        .iter()
        .map(|t| Candidate {
            key: &t.key,
            hookcode: &t.hookcode,
            name: &t.name,
            text: &t.text,
            recent: t.recent_count(),
            count: t.count,
            noise: t.noisy as f64 / t.count.max(1) as f64,
        })
        .collect()
}

/// A line another thread sent, counted against the chosen thread (`another_click`). Nothing is
/// counted while no thread is chosen; and lines counted against an earlier choice (or while none
/// was made) never count against a thread chosen since: carried over, the thread the screen chose
/// again was dropped at once, its line's first row lost each time.
fn count_missed(session: &mut Session, now: Instant) {
    if session.missed_for != session.selected {
        session.missed = 0;
        session.missed_at = None;
        session.missed_for = session.selected.clone();
        session.unsure = 0;
        session.witness_gap = None;
    }
    if session.selected.is_some() && another_click(session.missed_at, now) {
        session.missed = session.missed.saturating_add(1);
        session.missed_at = Some(now);
    }
}

/// Whether a line another thread sent at `now` is from a later click than the last line counted
/// as missed (`MISS_GAP`).
fn another_click(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|at| now.saturating_duration_since(at) >= MISS_GAP)
}

fn read_screen(hook: &Hook, source_id: &str, engine: Option<&str>) -> Result<Vec<pick::Block>, String> {
    read_lines(hook, source_id, engine).map(|lines| pick::blocks(&lines))
}

/// The lines the local OCR reads in the window now.
fn read_lines(hook: &Hook, source_id: &str, engine: Option<&str>) -> Result<Vec<OcrLine>, String> {
    use kimochi_capture::TextObserver;
    let service = hook.app.state::<Shared>().inner().clone();
    let frame = crate::sources::capture_whole(&service, source_id)?;
    // A panic during an earlier read leaves the engines usable; it must not end every read after.
    let mut observer = service.observer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // The engine the page asked for (the Auto OCR watcher), else whichever local engine this
    // computer has: a hint from a page that has not loaded its capabilities yet may name an
    // engine that does not exist here.
    // Only engines that read the language; Screen AI last for a language other than Japanese,
    // which no engine of `OBSERVERS` may read off macOS and Windows.
    let language = hook.language();
    let others = (!language.is_japanese()).then_some("screenai");
    let mut tried = Vec::new();
    let mut read = None;
    for name in engine.into_iter().chain(OBSERVERS.iter().copied()).chain(others) {
        if tried.contains(&name) || !crate::language::engine_supports(name, &language.code) {
            continue;
        }
        tried.push(name);
        observer.select(name);
        if !observer.status().supported {
            continue;
        }
        match observer.observe(&frame, Duration::from_secs(5)) {
            Ok(found) => {
                read = Some(found);
                break;
            }
            Err(e) if matches!(e.code, "unsupported" | "unavailable" | "stalled") => continue,
            Err(e) => return Err(e.message),
        }
    }
    if let Some(read) = read {
        return Ok(read
            .lines
            .iter()
            .map(|l| OcrLine { text: l.text.clone(), x: l.x, y: l.y, width: l.width, height: l.height })
            .collect());
    }
    drop(observer);
    // No engine on this computer can read the window, as on a fresh install (no model downloaded):
    // Google Lens, where the reader's own scans already go to it, rather than never choosing.
    if service.settings.get_or::<String>("ocrMode", String::new()) == "googlelens" {
        let image = crate::state::Image::captured(frame, json!({}));
        return crate::google_lens::recognize_image(&image, language).map(|read| lens_lines(&read));
    }
    Err(NO_LOCAL_OCR.into())
}

/// Why the window could not be read to choose a thread, and what to do about it.
const NO_LOCAL_OCR: &str = "no OCR engine on this computer can read the window. Download one in Settings → OCR \
     (MeikiOCR reads games well), or choose the thread yourself";

/// The lines of a Google Lens reading (`google_lens::value_from_response`), as boxes in frame pixels.
fn lens_lines(read: &Value) -> Vec<OcrLine> {
    let annotations = read["textAnnotations"].as_array().map_or(&[][..], Vec::as_slice);
    annotations
        .iter()
        .filter(|a| a["granularity"] == "line")
        .filter_map(|a| {
            let text = a["description"].as_str()?.to_string();
            let points: Vec<(f64, f64)> = a["boundingPoly"]["vertices"]
                .as_array()?
                .iter()
                .filter_map(|v| Some((v["x"].as_f64()?, v["y"].as_f64()?)))
                .collect();
            let (x0, y0) = points.iter().fold((f64::MAX, f64::MAX), |(x, y), p| (x.min(p.0), y.min(p.1)));
            let (x1, y1) = points.iter().fold((f64::MIN, f64::MIN), |(x, y), p| (x.max(p.0), y.max(p.1)));
            (!points.is_empty()).then_some(OcrLine { text, x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
        })
        .collect()
}

/// Moves to the next engine after `failed` could not be installed, started or attached.
fn fall_back(hook: &'static Hook, generation: u64, failed: &'static str, reason: String) {
    let mut session = hook.lock();
    if session.generation != generation {
        return;
    }
    let next = session.engines.iter().skip_while(|e| **e != failed).nth(1).copied();
    let prev_agent = take_agent_child(&mut session);
    stop_child(&mut session);
    session.threads.clear();
    match next {
        Some(engine) => {
            let name = |id: &str| match id {
                agent::ENGINE => {
                    session.agent.map_or("Agent".to_string(), |s| format!("The Agent script for {}", s.title))
                }
                _ => store::manifest().engines.get(id).map_or(id.to_string(), |e| e.name.clone()),
            };
            session.fallback = Some(format!("{} could not hook this game: {reason}", name(failed)));
            session.detail = session.fallback.clone();
            let start_unity = cfg!(windows)
                && failed == agent::ENGINE
                && engine == ENGINES[0]
                && session.unity.is_empty()
                && session.targets.iter().any(|t| {
                    !t.arm64 && t.wine.is_none() && (unity::is_mono_game(&t.exe) || renpy::is_renpy_game(&t.exe))
                });
            hook.publish(&session);
            drop(session);
            std::thread::spawn(move || {
                if let Some(child) = prev_agent {
                    agent::stop_child_process(child);
                }
                if start_unity {
                    let mut session = hook.lock();
                    if session.generation != generation {
                        return;
                    }
                    read_unity_text(hook, &mut session, true);
                    if !session.unity.is_empty() {
                        return;
                    }
                }
                run(hook, generation, engine);
            });
        }
        None => {
            session.phase = "failed";
            session.detail = Some(reason);
            hook.publish(&session);
            drop(session);
            if let Some(child) = prev_agent {
                std::thread::spawn(move || agent::stop_child_process(child));
            }
        }
    }
}

/// Installs `engine` if needed and launches it on the session's targets.
fn run(hook: &'static Hook, generation: u64, engine: &'static str) {
    if engine == agent::ENGINE {
        return agent::run(hook, generation);
    }
    let targets: Vec<process::Target> = {
        let session = hook.lock();
        if session.generation != generation {
            return;
        }
        session.targets.clone()
    };
    let result = (|| {
        check_runtime(hook, engine, &targets)?;
        let root = hook.root()?;
        let dir = match store::installed(&root, engine) {
            Some(dir) => dir,
            None => {
                {
                    let mut session = hook.lock();
                    session.phase = "downloading";
                    session.engine = Some(engine);
                    hook.publish(&session);
                }
                let fetch = store::HttpFetch::new()?;
                store::install(&fetch, &root, engine, &|done, total| {
                    let mut session = hook.lock();
                    if session.generation == generation {
                        session.download = Some((done, total));
                        hook.publish(&session);
                    }
                })?
            }
        };
        {
            let mut session = hook.lock();
            session.download = None;
        }
        launch(hook, generation, engine, &dir, &targets)
    })();
    if let Err(reason) = result {
        if reason != "cancelled" {
            fall_back(hook, generation, engine, reason);
        }
    }
}

// ---------------------------------------------------------------------------- commands

/// The process behind a window source: in its id, or for a window shared through the Wayland
/// portal (which names none) the one KWin or Hyprland linked the stream to. A portal window is
/// linked once its first frames arrive, so it becomes hookable then.
fn window_pid(source_id: &str) -> Option<u32> {
    let id = kimochi_capture::SourceId::parse(source_id).filter(|s| s.is_window())?;
    if let Some(pid) = id.pid() {
        return Some(pid);
    }
    #[cfg(target_os = "linux")]
    if source_id.starts_with("portal:window:") {
        return crate::platform::tracking::linked_pid(source_id);
    }
    None
}

/// The reader's records of each game (`textHookerGames`, ui/hook-games.ts).
fn hook_games() -> Value {
    hook()
        .and_then(|hook| hook.app.try_state::<Shared>())
        .and_then(|service| service.settings.get_path(&["textHookerGames"]).ok().flatten())
        .unwrap_or(Value::Null)
}

/// The process to hook for window source `source_id`: the window's own, or the game it shows when
/// that is another (`through.rs`), with how that was found.
fn hook_pid(source_id: &str, games: &Value) -> Option<(u32, Option<through::Via>)> {
    let pid = window_pid(source_id)?;
    // Off Linux only a custom hook process can lead elsewhere (gamescope is Linux's): with none, the
    // program is not looked up at all.
    let custom = games.as_object().is_some_and(|g| g.values().any(|game| game["customHookProcess"] == true));
    if !custom && !cfg!(target_os = "linux") {
        return Some((pid, None));
    }
    let app = process::program(pid);
    #[cfg(target_os = "linux")]
    let running = linux::process_tree;
    #[cfg(not(target_os = "linux"))]
    let running = process::running;
    Some(through::resolve(pid, app.as_deref(), games, running, |p| process::target(p).ok().map(|t| t.pid)))
}

/// Which of these window sources can be hooked, and why not when one cannot.
#[tauri::command]
pub async fn texthook_targets(source_ids: Vec<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let games = hook_games();
        let mut out = serde_json::Map::new();
        // Window titles, for matching games to Agent scripts: the source list, read once.
        let titles: BTreeMap<String, String> = crate::sources::catalog()
            .map(|all| {
                all.into_iter()
                    .filter_map(|s| Some((s["id"].as_str()?.to_string(), s["name"].as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        for id in source_ids {
            let found = hook_pid(&id, &games);
            let via = found.as_ref().and_then(|(_, via)| via.clone());
            let value = match found.map(|(pid, _)| process::target(pid)) {
                Some(Ok(target)) => {
                    let script = agent_script(&target, titles.get(&id).map(String::as_str));
                    let emulator = agent::index::emulator_platform(&target.exe).is_some();
                    if cfg!(windows) && target.arm64 && script.is_none() {
                        let mut value = json!({
                            "hookable": false,
                            "reason": "this app runs as native ARM64, which text hooks cannot enter",
                        });
                        if emulator {
                            value["emulator"] = json!(true);
                        }
                        out.insert(id, value);
                        continue;
                    }
                    if cfg!(any(target_os = "macos", target_os = "linux")) && target.wine.is_none() && script.is_none()
                    {
                        let os_label = if cfg!(target_os = "macos") { "Mac" } else { "Linux" };
                        let mut value = json!({
                            "hookable": false,
                            "reason": format!("No Agent script matches this native {os_label} game."),
                        });
                        if emulator {
                            value["emulator"] = json!(true);
                        }
                        out.insert(id, value);
                        continue;
                    }
                    let mut value = json!({ "hookable": true, "bits": target.bits, "exe": target.exe });
                    if let Some(via) = &via {
                        value["via"] = json!({ "app": via.app, "auto": via.auto });
                    }
                    if emulator {
                        value["emulator"] = json!(true);
                    }
                    if let Some(script) = script {
                        value["agent"] =
                            agent::describe(script, hook().and_then(|h| h.root().ok()).as_deref(), Some(&target));
                    }
                    value
                }
                Some(Err(reason)) => json!({ "hookable": false, "reason": reason }),
                None => json!({ "hookable": false, "reason": "Only app windows can be hooked." }),
            };
            out.insert(id, value);
        }
        Value::Object(out)
    })
    .await
    .map_err(|e| e.to_string())
}

/// The processes that can be hooked, for the reader to choose the one a window shows when that is
/// not the window's own (Custom hook process, Settings → Text Hooker → a game → Hooking, or Hook on
/// the source panel): each program once, by name. With `source_id`, that window's program too
/// (`window`, its file name, and `windowExe`, its path: the record the choice is kept in).
#[tauri::command]
pub async fn texthook_processes(source_id: Option<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let window_pid = source_id.as_deref().and_then(window_pid);
        let window = window_pid.and_then(process::program);
        let source = window_pid.and_then(|pid| process::target(pid).ok());
        let window_exe = source
            .as_ref()
            .map(|t| t.exe.clone())
            .or_else(|| window_pid.and_then(process::exe_path))
            .map(|p| p.to_string_lossy().into_owned());
        let processes =
            through::choices(&process::running(), window_pid, source.as_ref(), |pid| process::target(pid).ok());
        json!({ "window": window, "windowExe": window_exe, "processes": processes })
    })
    .await
    .map_err(|e| e.to_string())
}

/// The Agent script for the game in `target` (its window titled `title`): the reader's own when
/// they turned their scripts on, else the collection's unless they turned Agent scripts off
/// (Settings → Text Hooker).
fn agent_script(target: &process::Target, title: Option<&str>) -> Option<&'static agent::Script> {
    let hook = hook()?;
    let service = hook.app.try_state::<Shared>()?;
    let collection = service.settings.get_path(&["textHookerAgentScripts"]).ok().flatten() != Some(json!(false));
    let custom = service.settings.get_path(&["textHookerCustomScripts"]).ok().flatten() == Some(json!(true));
    let folder = custom.then(|| custom_scripts_dir(&hook.app)).flatten();
    if !collection && folder.is_none() {
        return None;
    }
    let language = crate::language::current(&service.settings);
    agent::script_for(target, title, &language.code, agent::Sources { collection, custom: folder.as_deref() })
}

/// The reader's own Agent scripts folder (`agent/custom.rs`).
pub fn custom_scripts_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join(agent::custom::FOLDER))
}

/// The reader's scripts folder and what is in it, for Settings: made (with the example) if it is
/// not there yet, and shown in the file manager with `reveal`.
#[tauri::command]
#[allow(deprecated)] // the shell plugin's `open` is the opener the app already uses
pub fn texthook_custom_scripts(app: tauri::AppHandle, reveal: Option<bool>) -> Result<Value, String> {
    let dir = custom_scripts_dir(&app).ok_or("no data folder")?;
    agent::custom::ensure(&dir)?;
    if reveal.unwrap_or(false) {
        use tauri_plugin_shell::ShellExt;
        app.shell()
            .open(dir.to_string_lossy().to_string(), None)
            .map_err(|e| format!("Could not open the folder: {e}"))?;
    }
    Ok(json!({ "dir": dir, "scripts": agent::custom::scan(&dir) }))
}

/// The engine the reader chose for the game at `exe` (`"agent"`, `"luna"`), if any.
fn chosen_engine(hook: &Hook, exe: &Path) -> Option<String> {
    let service = hook.app.try_state::<Shared>()?;
    let value = service.settings.get_path(&["textHookerGames", &game_key(exe), "engine"]).ok().flatten()?;
    value.as_str().map(str::to_string)
}

/// A session in this phase is hooking its game, or has: starting it again would only interrupt it.
fn keeps_going(phase: &str) -> bool {
    matches!(phase, "starting" | "downloading" | "attaching" | "hooked")
}

/// Hooks the game behind window source `source_id`; replaces any earlier session, unless it is
/// one hooking the same game.
#[tauri::command]
pub async fn texthook_start(
    source_id: String,
    observer_engine: Option<String>,
    engine: Option<String>,
) -> Result<Value, String> {
    let hook = hook().ok_or("text hooking is not available")?;
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return Err("Text Hooker works on Windows, macOS and Linux.".into());
    }
    let (pid, via) = {
        let source_id = source_id.clone();
        tauri::async_runtime::spawn_blocking(move || hook_pid(&source_id, &hook_games()))
            .await
            .map_err(|e| e.to_string())?
            .ok_or("Choose an app window to hook.")?
    };
    if let Some(via) = &via {
        crate::debug_report::trace(
            &hook.app,
            json!({ "check": "texthook-through", "source": source_id, "app": via.app, "auto": via.auto, "pid": pid }),
        );
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let helper = hookd_path(&hook.app);
    let found = tauri::async_runtime::spawn_blocking(move || {
        // Listing a Wine game's processes asks a helper inside its prefix: not while paused.
        if !crate::game_pause::app::defer_while_paused("text hook process listing", Duration::from_secs(30)) {
            return Err("The game is paused; try again once it runs.".into());
        }
        let found = process::game_processes(pid);
        if found.is_empty() {
            return Err(process::target(pid).err().unwrap_or_else(|| "This app cannot be hooked.".into()));
        }
        // Under Wine the hooker addresses the game by the prefix's process id, which only a
        // program inside the prefix can see.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if found[0].wine.is_some() {
            return wine::windows_targets(&helper?, &found[0]);
        }
        Ok(found)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|found| found);
    let targets = match found {
        Ok(targets) => targets,
        Err(reason) => {
            crate::debug_report::trace(
                &hook.app,
                json!({ "check": "texthook-start-failed", "source": source_id, "pid": pid, "reason": reason }),
            );
            // The game's card waits on a session for its window: one that failed, with why, rather
            // than none (which reads as still starting).
            let mut session = hook.lock();
            stop_child(&mut session);
            let generation = session.generation + 1;
            *session = Session {
                generation,
                source_id,
                phase: "failed",
                help_url: wine::needs_newer_wine(&reason).then_some(wine::WINE_UPDATE_URL),
                detail: Some(reason.clone()),
                ..Default::default()
            };
            hook.publish(&session);
            drop(session);
            refresh_voice_hook();
            return Err(reason);
        }
    };
    // The game's Agent script, and the engines to try: the one asked for, else the one the reader
    // chose for this game, else Agent when there is a script.
    let title = window_title(&source_id);
    let script = targets.first().and_then(|t| agent_script(t, title.as_deref()));
    let choice = engine.or_else(|| targets.first().and_then(|t| chosen_engine(hook, &t.exe)));
    let engines = target_engines(targets.first(), script, choice.as_deref())?;
    let generation = {
        let mut session = hook.lock();
        // The same game, already being hooked or hooked (the game started with Hook automatically
        // on, and the reader turned Text hooking on too): that session goes on. Stopping it while
        // it attaches leaves the hooker's DLL in the game with no host, which then never reconnects.
        let pids: Vec<u32> = targets.iter().map(|t| t.pid).collect();
        if session.source_id == source_id
            && session.pids == pids
            && keeps_going(session.phase)
            && session.engines.first() == engines.first()
        {
            session.observer_engine = observer_engine.or(session.observer_engine.take());
            return Ok(status_of(&session));
        }
        stop_child(&mut session);
        let generation = session.generation + 1;
        *session = Session {
            generation,
            source_id,
            exe: targets.first().map(|t| t.exe.clone()),
            pids: targets.iter().map(|t| t.pid).collect(),
            targets: targets.clone(),
            phase: "starting",
            observer_engine,
            engines: engines.clone(),
            agent: script,
            ..Default::default()
        };
        // A Unity (Mono) game's text is read by the voice hook DLL too, from the start: the
        // hooker reaches it, when it can, through string functions that run at all times for
        // all sorts of strings, which tell little of when a line is shown (`unity.rs`). A Ren'Py
        // game's dialogue likewise, from the say screen (`renpy.rs`); the hooker still runs, for
        // the game's other text and for a Ren'Py the DLL cannot read.
        // Not while an Agent script reads the game's text: it would add threads of its own.
        if cfg!(windows)
            && engines[0] != agent::ENGINE
            && targets
                .iter()
                .any(|t| !t.arm64 && t.wine.is_none() && (unity::is_mono_game(&t.exe) || renpy::is_renpy_game(&t.exe)))
        {
            read_unity_text(hook, &mut session, true);
        }
        hook.publish(&session);
        generation
    };
    refresh_voice_hook();
    if let Some(target) = targets.first() {
        // The window's own process: under Wine the target's id is the prefix's.
        let exe = target.exe.clone();
        std::thread::spawn(move || save_icon(hook, pid, &exe));
    }
    // A Unity game's hooker starts once the DLL is watching its text (`read_unity_text`).
    if hook.lock().unity.is_empty() {
        // An IL2CPP game the hooker attaches to while it starts up hangs (LunaHook, live): a game
        // started moments ago (Hook automatically) is given until `IL2CPP_STARTUP` to start first.
        let starting = targets
            .first()
            .filter(|t| t.wine.is_none() && unity::is_il2cpp_game(&t.exe))
            .and_then(|t| process::age(t.pid))
            .and_then(|age| IL2CPP_STARTUP.checked_sub(age));
        std::thread::spawn(move || {
            if let Some(wait) = starting {
                std::thread::sleep(wait);
                if hook.lock().generation != generation {
                    return;
                }
            }
            run(hook, generation, engines[0])
        });
    }
    Ok(status_of(&hook.lock()))
}

/// Hooks the game being hooked again with `engine` (`"agent"` or `"luna"`) first: the reader
/// switching between the game's Agent script and LunaHook. Its window and processes stay as they
/// were found; the threads start afresh.
#[tauri::command]
pub fn texthook_engine(engine: String) -> Result<Value, String> {
    if !matches!(engine.as_str(), "agent" | "luna") {
        return Err(format!("Unknown text hooker engine: {engine}."));
    }
    let hook = hook().ok_or("text hooking is not available")?;
    // Agent asked for: the script is looked for again, so one just added or changed is the one run.
    let fresh = if engine == agent::ENGINE {
        let (source_id, target) = {
            let session = hook.lock();
            (session.source_id.clone(), session.targets.first().cloned())
        };
        target.and_then(|t| agent_script(&t, window_title(&source_id).as_deref()))
    } else {
        None
    };
    let mut session = hook.lock();
    if session.targets.is_empty() || matches!(session.phase, "idle" | "ended") {
        return Err("No game is hooked.".into());
    }
    if fresh.is_some() {
        session.agent = fresh;
    }
    if engine == agent::ENGINE && session.agent.is_none() {
        return Err("This game has no Agent script.".into());
    }
    let engines = target_engines(session.targets.first(), session.agent, Some(engine.as_str()))?;
    let prev_agent = take_agent_child(&mut session);
    stop_child(&mut session);
    let generation = session.generation + 1;
    let previous = std::mem::take(&mut *session);
    *session = Session {
        generation,
        source_id: previous.source_id,
        exe: previous.exe,
        pids: previous.pids,
        targets: previous.targets,
        observer_engine: previous.observer_engine,
        agent: previous.agent,
        vc_missing: previous.vc_missing,
        engines: engines.clone(),
        phase: "starting",
        ..Default::default()
    };
    let start_unity = cfg!(windows)
        && engines[0] != agent::ENGINE
        && session
            .targets
            .iter()
            .any(|t| !t.arm64 && t.wine.is_none() && (unity::is_mono_game(&t.exe) || renpy::is_renpy_game(&t.exe)));
    hook.publish(&session);
    let status = status_of(&session);
    drop(session);
    crate::debug_report::trace(&hook.app, json!({ "check": "texthook-engine-switch", "engine": engine }));
    std::thread::spawn(move || {
        if let Some(child) = prev_agent {
            agent::stop_child_process(child);
        }
        if start_unity {
            let mut session = hook.lock();
            if session.generation != generation {
                return;
            }
            read_unity_text(hook, &mut session, true);
            if !session.unity.is_empty() {
                return;
            }
        }
        run(hook, generation, engines[0]);
    });
    Ok(status)
}

/// Looks again for the Visual C++ runtimes the game's helpers could not start without. With all of
/// them there, what they kept from working is tried again: the voice hook, and the game's hook if it
/// failed or fell back to another engine for want of one.
#[tauri::command]
pub async fn texthook_recheck_runtime() -> Result<Value, String> {
    let hook = hook().ok_or("text hooking is not available")?;
    let (generation, missing) = {
        let session = hook.lock();
        (session.generation, session.vc_missing.clone())
    };
    let x64 = hookd_path(&hook.app)?;
    let still = tauri::async_runtime::spawn_blocking(move || {
        let helper = |redist| if redist == Redist::X86 { helper_x86(&x64) } else { x64.clone() };
        missing.into_iter().filter(|r| vc_runtime::missing_for(&helper(*r), *r).is_some()).collect::<Vec<_>>()
    })
    .await
    .map_err(|e| e.to_string())?;
    let again = {
        let mut session = hook.lock();
        if session.generation != generation {
            return Ok(status_of(&session));
        }
        session.vc_missing = still;
        hook.publish(&session);
        if !session.vc_missing.is_empty() {
            return Ok(status_of(&session));
        }
        let held_back =
            session.phase == "failed" || session.fallback.as_deref().is_some_and(|why| Redist::named_in(why).is_some());
        held_back.then(|| session.engines.first().copied()).flatten()
    };
    let status = match again {
        Some(engine) => texthook_engine(engine.to_string())?,
        None => texthook_status(),
    };
    refresh_voice_hook();
    Ok(status)
}

/// Detaches from the game and stops the helper.
#[tauri::command]
pub fn texthook_stop() -> Result<Value, String> {
    let hook = hook().ok_or("text hooking is not available")?;
    let mut session = hook.lock();
    stop_child(&mut session);
    let generation = session.generation + 1;
    *session = Session { generation, phase: "idle", ..Default::default() };
    hook.publish(&session);
    let status = status_of(&session);
    drop(session);
    refresh_voice_hook();
    Ok(status)
}

#[tauri::command]
pub fn texthook_status() -> Value {
    match hook() {
        Some(hook) => status_of(&hook.lock()),
        None => json!({ "supported": false, "phase": "idle", "threads": [] }),
    }
}

/// Chooses thread `key` by hand and remembers it for this game; `None` forgets the choice and
/// goes back to choosing automatically.
#[tauri::command]
pub fn texthook_select(key: Option<String>) -> Result<Value, String> {
    let hook = hook().ok_or("text hooking is not available")?;
    let mut session = hook.lock();
    let exe = session.exe.clone();
    match key {
        Some(key) => {
            let thread = session.threads.iter().find(|t| t.key == key).cloned().ok_or("That thread has gone.")?;
            session.selected = Some(key.clone());
            session.selected_by = Some("manual");
            session.pick_note = None;
            if let Some(exe) = &exe {
                remember(hook, exe, Some(thread.signature()));
            }
            hook.line(&mut session, &key, &thread.text, false);
        }
        None => {
            session.selected = None;
            session.selected_by = None;
            session.last_line = None;
            session.shown_line = None;
            if let Some(exe) = &exe {
                remember(hook, exe, None);
            }
            session.pick_pending = true;
            if !session.pick_running {
                session.pick_running = true;
                let generation = session.generation;
                std::thread::spawn(move || pick_loop(hook, generation));
            }
        }
    }
    hook.publish(&session);
    Ok(status_of(&session))
}

/// Inserts hook code `code` into the hooked game now (the page also keeps it for the game).
#[tauri::command]
pub fn texthook_insert(code: String) -> Result<(), String> {
    let hook = hook().ok_or("text hooking is not available")?;
    let code = code.trim();
    if code.is_empty() {
        return Err("Enter a hook code.".into());
    }
    let mut session = hook.lock();
    if session.phase != "hooked" {
        return Err("No game is hooked.".into());
    }
    for pid in session.pids.clone() {
        send(&mut session, json!({ "cmd": "insert", "pid": pid, "code": code }))?;
    }
    Ok(())
}

/// The icon kept for the game at `exe`, as a data URI; null when there is none.
#[tauri::command]
pub fn texthook_game_icon(exe: String) -> Option<String> {
    use base64::Engine as _;
    let png = std::fs::read(icon_path(hook()?, std::path::Path::new(&exe))?).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))
}

/// What is kept natively for the game at `exe`: the hook code of the thread remembered for it.
#[tauri::command]
pub fn texthook_game(exe: String) -> Value {
    let thread = hook().and_then(|hook| remembered(hook, std::path::Path::new(&exe)));
    json!({ "thread": thread.map(|s| s.hookcode) })
}

/// Forgets the thread remembered for the game at `exe`, and with `all` its icon too.
#[tauri::command]
pub fn texthook_forget(exe: String, all: bool) -> Result<(), String> {
    let hook = hook().ok_or("text hooking is not available")?;
    let exe = std::path::Path::new(&exe);
    remember(hook, exe, None);
    if all {
        if let Some(path) = icon_path(hook, exe) {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}

/// Stops the helper when the app quits, so the game is detached cleanly.
pub fn shutdown() {
    if let Some(hook) = hook() {
        stop_child(&mut hook.lock());
    }
}

/// The language changed: a running LunaHook helper decodes the game's ANSI text with the new
/// language's code page from the next line (`language::hook_code_page`).
pub fn language_changed() {
    let Some(hook) = hook() else { return };
    let page = crate::language::hook_code_page(hook.language());
    let mut session = hook.lock();
    if session.code_page.is_some_and(|current| current != page)
        && send(&mut session, json!({ "cmd": "codepage", "codepage": page })).is_ok()
    {
        session.code_page = Some(page);
    }
}

/// The Text Hooker's settings changed: a running LunaHook helper waits with the hooked game's
/// Line delay from now on, rather than from the next time the game is hooked.
pub fn settings_changed() {
    let Some(hook) = hook() else { return };
    let mut session = hook.lock();
    let Some(current) = session.flush_ms else { return };
    let wanted = hook.config(&session).flush_ms;
    if wanted != current && send(&mut session, json!({ "cmd": "flush", "ms": wanted })).is_ok() {
        session.flush_ms = Some(wanted);
    }
}

/// Update sentence audio when the selected text-hook game or its settings change.
pub fn refresh_voice_hook() {
    let Some(hook) = hook() else {
        return;
    };
    let targets = hook.lock().targets.clone();
    let Some(service) = hook.app.try_state::<std::sync::Arc<crate::sentence_audio::SentenceAudio>>() else {
        return;
    };
    let config = service.config();
    // Windows games, natively or (on Linux) through Wine or Proton.
    // The voice DLL crashes 32-bit games under macOS Wine WoW64. Keep macOS on
    // ScreenCaptureKit until that injector is validated; text hooking is independent.
    let enabled = ((cfg!(windows) && targets.iter().any(|t| !t.arm64))
        || (cfg!(target_os = "linux") && targets.iter().any(|t| t.wine.is_some())))
        && config.enabled
        && config.voice_hook
        && hook.reading_text();
    if enabled {
        let mut bases: Vec<PathBuf> = Vec::new();
        for target in &targets {
            let found = match &target.wine {
                Some(wine) => crate::sentence_audio::voice_hook::prefix_bases(&wine::seen(wine, &wine.prefix)),
                None => vec![crate::sentence_audio::voice_hook::base_dir()],
            };
            for base in found {
                if !bases.contains(&base) {
                    bases.push(base);
                }
            }
        }
        service.hook_targets(targets.iter().map(|t| t.pid).collect(), bases);
    } else {
        service.hook_targets(Vec::new(), Vec::new());
    }
    if !enabled {
        return;
    }
    // A Chromium-based game: its browser process alone (its sandboxed children refuse the DLL).
    for target in process::voice_targets(&targets, process::is_chromium_dir) {
        if !service.hook_attempt(target.pid) {
            continue;
        }
        let app = hook.app.clone();
        let service = service.inner().clone();
        std::thread::spawn(move || {
            if let Err(e) = inject_voice_dll(&app, &target) {
                // Worth another try once the runtime is installed (`texthook_recheck_runtime`).
                if Redist::named_in(&e).is_some() {
                    service.hook_again(target.pid);
                }
                service.hook_failed(e);
            }
        });
    }
}

/// Injects the voice hook DLL into `target`, from a staged copy (so a rebuild or an update can
/// replace the app's own while the game runs). Loading it into a game that has it is harmless.
fn inject_voice_dll(app: &tauri::AppHandle, target: &process::Target) -> Result<(), String> {
    // Injection runs inside the game (and, under Wine, through its Wine server): not while paused.
    if !crate::game_pause::app::defer_while_paused("voice hook injection", Duration::from_secs(60)) {
        return Err("The game stayed paused; the voice hook will be tried again later.".into());
    }
    if crate::game_pause::app::holds_pid(target.pid)
        && !crate::game_pause::app::resume_before_activating("injecting the voice hook")
    {
        return Err("The game is paused; the voice hook will be tried again later.".into());
    }
    let x64 = hookd_path(app)?;
    let helper = if target.bits == 32 { helper_x86(&x64) } else { x64.clone() };
    let dll =
        x64.with_file_name(if target.bits == 32 { "kimochi-voicehook-x86.dll" } else { "kimochi-voicehook-x64.dll" });
    if !dll.is_file() {
        return Err("The voice hook DLL is missing from this build; using system audio.".into());
    }
    #[cfg(windows)]
    let redist = Redist::for_bits(target.bits);
    #[cfg(windows)]
    let lacks = || match hook() {
        Some(hook) => lacks_runtime(hook, target.pid, redist),
        None => redist.reason(HELPER_CANNOT_START),
    };
    #[cfg(windows)]
    if vc_runtime::missing_for(&helper, redist).is_some() {
        return Err(lacks());
    }
    let prepare = |e: String| format!("The voice hook DLL could not be prepared; using system audio: {e}");
    // Under Wine the helper injects from inside the game's prefix, and the DLL is staged in the
    // prefix so that the game (inside Steam's runtime container, for Proton) can load it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let mut command = {
        let wine = target.wine.as_ref().ok_or("Audio hooking reads Windows games running through Proton or Wine.")?;
        let user = std::env::var("USER").ok();
        let (base, windows_base) =
            crate::sentence_audio::voice_hook::prefix_home(&wine::seen(wine, &wine.prefix), user.as_deref())
                .ok_or_else(|| prepare("the game's Wine prefix has no user folder".into()))?;
        let staged = crate::sentence_audio::voice_hook::staged_dll(&dll, &base).map_err(prepare)?;
        let path = crate::sentence_audio::voice_hook::windows_under(&staged, &base, &windows_base)
            .ok_or_else(|| prepare("the staged copy is outside the prefix".into()))?;
        let mut command = wine::command(wine, &wine::reachable(wine, &helper).map_err(prepare)?);
        command.args(["inject", "--pid", &target.pid.to_string(), "--dll", &path]);
        command
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let mut command = {
        let dll = crate::sentence_audio::voice_hook::staged_dll(&dll, &crate::sentence_audio::voice_hook::base_dir())
            .map_err(prepare)?;
        let mut command = Command::new(helper);
        command.args(["inject", "--pid", &target.pid.to_string(), "--dll"]).arg(dll);
        command
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if vc_runtime::ended_without_dll(output.status) {
        return Err(lacks());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    // The helper says `injected` when it did: under Flatpak the exit status is `flatpak enter`'s,
    // 0 whatever the helper did (or when Wine could not start it).
    if output.status.success() && stdout.contains(r#""event":"injected""#) {
        Ok(())
    } else {
        let said = if stdout.trim().is_empty() {
            String::from_utf8_lossy(&output.stderr).trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        Err(format!("Voice hook failed; using system audio: {said}"))
    }
}

#[cfg(test)]
mod tests {
    use super::{another_click, count_missed, failed_hook, unwitnessed, Session, MISS_GAP, WITNESS_UNSURE};
    use std::time::{Duration, Instant};

    #[cfg(target_os = "linux")]
    #[test]
    fn native_games_never_fall_back_to_windows_hook_dlls() {
        let native =
            super::process::Target { pid: 1, exe: "/opt/PPSSPPSDL".into(), bits: 64, arm64: false, wine: None };
        let script = &super::agent::index::index().scripts[0];
        assert_eq!(super::target_engines(Some(&native), Some(script), None).unwrap(), vec!["agent"]);
        assert!(super::target_engines(Some(&native), Some(script), Some("luna")).is_err());
        assert!(super::target_engines(Some(&native), None, None).is_err());
    }

    #[test]
    fn one_clicks_lines_from_other_threads_are_one_missed_line() {
        let t = Instant::now();
        assert!(another_click(None, t));
        // The same line's other forms, from other threads, moments later.
        assert!(!another_click(Some(t), t + Duration::from_millis(300)));
        assert!(!another_click(Some(t), t + MISS_GAP - Duration::from_millis(1)));
        // The next click's line.
        assert!(another_click(Some(t), t + MISS_GAP));
    }

    #[test]
    fn a_thread_the_screen_can_vouch_for_is_not_dropped_blind() {
        let mut session = Session::default();
        // No reading yet (or no OCR): missed lines decide, as before.
        assert!(unwitnessed(&session));
        session.witness_reads = true;
        assert!(!unwitnessed(&session));
        // Readings that could not tell, the thread silent through them all.
        session.unsure = WITNESS_UNSURE - 1;
        assert!(!unwitnessed(&session));
        session.unsure = WITNESS_UNSURE;
        assert!(unwitnessed(&session));
    }

    #[test]
    fn lines_are_missed_by_the_thread_chosen_when_they_came() {
        let t = Instant::now();
        let click = |n: u32| t + MISS_GAP * n;
        let mut session = Session::default();
        // No thread chosen: nothing is missed.
        count_missed(&mut session, click(0));
        count_missed(&mut session, click(1));
        assert_eq!(session.missed, 0);
        session.selected = Some("a".into());
        count_missed(&mut session, click(2));
        count_missed(&mut session, click(3));
        assert_eq!(session.missed, 2);
        // Chosen again (or another chosen): it starts with none missed.
        session.selected = Some("b".into());
        count_missed(&mut session, click(4));
        assert_eq!(session.missed, 1);
    }

    #[test]
    fn a_hook_the_hooker_could_not_insert_is_told_apart() {
        assert_eq!(
            failed_hook("钩子注入失败 EXHMXF2@Unity.TextMeshPro:TMPro:TMP_Text:set_text:1:JIT:UNITY").as_deref(),
            Some("EXHMXF2@Unity.TextMeshPro:TMPro:TMP_Text:set_text:1:JIT:UNITY")
        );
        assert_eq!(
            failed_hook("Failed to insert hook: HQXF1@mscorlib:System:String:Substring").as_deref(),
            Some("HQXF1@mscorlib:System:String:Substring")
        );
        assert_eq!(failed_hook("MH_ERROR_MEMORY_ALLOC"), None);
        assert_eq!(failed_hook("注入钩子: String:String: 000001DCD4B56610"), None);
        assert_eq!(failed_hook("移除钩子: String:String:"), None);
    }
}

/// Choose a native Mac game and opt into loading Agent at launch.
#[tauri::command]
pub async fn texthook_launch(app: tauri::AppHandle, window: tauri::WebviewWindow) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    {
        use tauri_plugin_dialog::DialogExt;
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog().file().set_title("Launch native Mac game through Kimochi").set_parent(&window).pick_file(
            move |path| {
                let _ = tx.send(path);
            },
        );
        let Some(path) = rx.await.map_err(|e| e.to_string())? else {
            return Ok(json!({"launched":false}));
        };
        let path = path.into_path().map_err(|e| e.to_string())?;
        tauri::async_runtime::spawn_blocking(move || agent::gadget::launch_game(path))
            .await
            .map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, window);
        Err("Native game launch is available on macOS only.".into())
    }
}
