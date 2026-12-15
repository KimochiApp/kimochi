//! Recording only the selected window's app (Linux, Windows; macOS names the app to
//! ScreenCaptureKit, see `requested_audio_target`). With a screen, or nothing, selected,
//! everything the computer plays is recorded.
//!
//! Finding an app's sound can fail (a portal window names no process, a game may play through
//! another program), so everything is recorded, as before, until the app has been heard from:
//! - **Linux**: one of its processes has a PipeWire playback stream (`kimochi_capture::audio::apps`).
//! - **Windows**: process loopback of the window's process tree, running beside the other
//!   recording, delivered something other than silence.
//!
//! From then on only the app is recorded, also while it is quiet and as its streams come and go,
//! until another source is selected. Each step is said in the log.
use crate::game_pause::backend::GameRef;
use kimochi_capture::audio::SystemAudio;
use kimochi_capture::SourceId;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// How often a window whose process is not known yet is asked for it again (a portal window is
/// linked to the compositor's some time after it is chosen).
const ASK_AGAIN: Duration = Duration::from_secs(2);

pub enum Next {
    Keep,
    /// The app has been heard from: record this instead.
    App(Box<SystemAudio>),
    /// The app's window is no longer the source: record everything again.
    Everything,
}

/// Whose sound to look for.
#[derive(Clone, Debug, Default, PartialEq)]
struct Window {
    game: GameRef,
    /// What the window system calls its app.
    #[cfg_attr(windows, allow(dead_code))]
    names: Vec<String>,
}

enum Of {
    /// The selected source's.
    Selection(Option<AppHandle>),
    /// This process's (`--check-audio`).
    Process(u32),
}

pub struct Follow {
    of: Of,
    /// The window source followed; none: everything is recorded.
    source: Option<String>,
    window: Option<Window>,
    asked: Option<Instant>,
    search: Search,
}

enum Search {
    Idle,
    Looking(Finder),
    /// The app is being recorded.
    Found(Finder),
    /// The app cannot be recorded alone; said already.
    Failed,
}

fn say(message: impl std::fmt::Display) {
    eprintln!("[sentence-audio] {message}");
}

impl Follow {
    pub fn new(app: Option<AppHandle>) -> Self {
        Self { of: Of::Selection(app), source: None, window: None, asked: None, search: Search::Idle }
    }

    pub fn process(pid: u32) -> Self {
        Self { of: Of::Process(pid), ..Self::new(None) }
    }

    fn selected(&self) -> Option<String> {
        match &self.of {
            Of::Process(pid) => Some(format!("process {pid}")),
            Of::Selection(app) => {
                let shared = app.as_ref()?.try_state::<crate::state::Shared>()?;
                let selection = shared.selection.lock().ok()?.clone()?;
                SourceId::parse(&selection).is_some_and(|id| id.is_window()).then_some(selection)
            }
        }
    }

    fn look_up(&self, source: &str) -> Window {
        match &self.of {
            Of::Process(pid) => Window { game: GameRef { pid: Some(*pid), ..Default::default() }, names: Vec::new() },
            Of::Selection(None) => Window::default(),
            Of::Selection(Some(app)) => selected_window(app, source),
        }
    }

    /// Called between drains of the recording.
    pub fn poll(&mut self) -> Next {
        let selected = self.selected();
        if selected != self.source {
            let recorded = matches!(self.search, Search::Found(_));
            *self = Self {
                of: std::mem::replace(&mut self.of, Of::Selection(None)),
                source: selected,
                window: None,
                asked: None,
                search: Search::Idle,
            };
            if recorded {
                return Next::Everything;
            }
        }
        let Some(source) = self.source.clone() else { return Next::Keep };
        if matches!(self.search, Search::Failed) {
            return Next::Keep;
        }
        let unknown = self.window.as_ref().is_none_or(|w| w.game.pid.is_none());
        let mut changed = false;
        if unknown && self.asked.is_none_or(|at| at.elapsed() >= ASK_AGAIN) {
            self.asked = Some(Instant::now());
            let window = self.look_up(&source);
            changed = self.window.as_ref() != Some(&window);
            self.window = Some(window);
        }
        let Some(window) = &self.window else { return Next::Keep };
        if matches!(self.search, Search::Idle) {
            self.search = match Finder::start(window) {
                Ok(Some(finder)) => Search::Looking(finder),
                Ok(None) => {
                    if changed {
                        say(format_args!("{source}: its process is not known; recording everything"));
                    }
                    return Next::Keep;
                }
                Err(e) => {
                    say(format_args!("{source}: cannot record its app alone ({e}); recording everything"));
                    Search::Failed
                }
            };
            changed = true;
        }
        match &mut self.search {
            Search::Found(finder) => {
                finder.look(&source, window, changed);
                Next::Keep
            }
            Search::Looking(finder) => {
                let heard = finder.look(&source, window, changed);
                if let Some(why) = finder.ended() {
                    say(format_args!("{source}: recording its app alone stopped ({why}); recording everything"));
                    self.search = Search::Failed;
                    return Next::Keep;
                }
                let Some(capture) = heard.then(|| finder.capture.take()).flatten() else { return Next::Keep };
                say(format_args!("{source}: recording its app alone"));
                if let Search::Looking(finder) = std::mem::replace(&mut self.search, Search::Failed) {
                    self.search = Search::Found(finder);
                }
                Next::App(Box::new(capture))
            }
            Search::Idle | Search::Failed => Next::Keep,
        }
    }
}

#[cfg(windows)]
fn selected_window(app: &AppHandle, _source: &str) -> Window {
    Window { game: crate::game_pause::app::selected_game(app), names: Vec::new() }
}

/// The selected window's process where the compositor says, and its app's names where it cannot.
#[cfg(target_os = "linux")]
fn selected_window(app: &AppHandle, source: &str) -> Window {
    use crate::platform::{native, tracking};
    let mut game = crate::game_pause::app::selected_game(app);
    let portal = crate::game_pause::target::is_portal_window(source);
    if game.pid.is_none() && portal {
        game.pid = tracking::window_pid(source);
    }
    // Niri gives its XWayland bridge as the process of every X11 window, when the game's own
    // cannot be told (in Kimochi's Flatpak): no better than none.
    if game.pid.is_some_and(is_xwayland) {
        game.pid = None;
    }
    let mut names: Vec<String> = Vec::new();
    if let Some(record) =
        app.try_state::<crate::state::Shared>().and_then(|s| s.settings.get("lastSelectedSource").ok()?)
    {
        if record["sourceId"].as_str() == Some(source) && !portal {
            names.extend(record["appName"].as_str().map(str::to_owned));
        }
    }
    names.extend(native::window_app_id(source));
    if let Some(identity) = portal.then(|| tracking::identity(source)).flatten() {
        names.extend(["appId", "appName"].iter().filter_map(|k| identity[*k].as_str().map(str::to_owned)));
    }
    names.retain(|n| !n.trim().is_empty());
    names.dedup();
    // Proton windows are called `steam_app_<id>`: enough to find the game's processes by.
    game.steam_app_id = game.steam_app_id.or_else(|| names.iter().find_map(|n| steam_app(n)));
    Window { game, names }
}

#[cfg(any(target_os = "linux", test))]
fn steam_app(name: &str) -> Option<u32> {
    name.strip_prefix("steam_app_")?.parse().ok().filter(|id| *id != 0)
}

#[cfg(target_os = "linux")]
fn is_xwayland(pid: u32) -> bool {
    crate::flatpak::procfs::read_link(pid, "exe")
        .is_ok_and(|exe| exe.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("xwayland")))
}

#[cfg(windows)]
struct Finder {
    capture: Option<SystemAudio>,
}

#[cfg(windows)]
impl Finder {
    /// None while the window's process is not known.
    fn start(window: &Window) -> Result<Option<Self>, String> {
        let Some(pid) = window.game.pid else { return Ok(None) };
        let capture = SystemAudio::start_for_process(pid).map_err(|e| e.message)?;
        Ok(Some(Self { capture: Some(capture) }))
    }

    /// Whether the app has been heard.
    fn look(&mut self, source: &str, window: &Window, first: bool) -> bool {
        if first {
            let pid = window.game.pid.unwrap_or_default();
            say(format_args!("{source}: recording everything until its app (pid {pid}) makes a sound"));
        }
        self.capture.as_mut().is_some_and(SystemAudio::discard)
    }

    fn ended(&self) -> Option<String> {
        self.capture.as_ref()?.ended()
    }
}

#[cfg(target_os = "linux")]
struct Finder {
    capture: Option<SystemAudio>,
    streams: kimochi_capture::audio::AppStreams,
    revision: Option<u64>,
    recorded: Vec<u32>,
    /// The apps said in the log already, and whether as the window's.
    said: std::collections::HashSet<(Vec<String>, bool)>,
    /// Why its processes could not be told, last time.
    why: String,
}

#[cfg(target_os = "linux")]
impl Finder {
    /// None while nothing says whose window it is.
    fn start(window: &Window) -> Result<Option<Self>, String> {
        if window.game.pid.is_none() && window.game.steam_app_id.is_none() && window.names.is_empty() {
            return Ok(None);
        }
        let (capture, streams) = SystemAudio::start_for_app().map_err(|e| e.message)?;
        Ok(Some(Self {
            capture: Some(capture),
            streams,
            revision: None,
            recorded: Vec::new(),
            said: Default::default(),
            why: String::new(),
        }))
    }

    /// Match the app's streams again when there are others (or the window's `changed`); whether
    /// any is being recorded.
    fn look(&mut self, source: &str, window: &Window, changed: bool) -> bool {
        use kimochi_capture::audio::apps;
        if let Some(capture) = &mut self.capture {
            capture.discard();
        }
        let revision = self.streams.revision();
        if !changed && self.revision == Some(revision) {
            return !self.recorded.is_empty();
        }
        self.revision = Some(revision);
        let streams = self.streams.list();
        let app = if streams.is_empty() { Ok(Default::default()) } else { application(window) };
        let app = app.unwrap_or_else(|why| {
            if std::mem::replace(&mut self.why, why.clone()) != why {
                say(format_args!("{source}: its processes are not known ({why}); going by its name"));
            }
            apps::Application { names: window.names.clone(), ..Default::default() }
        });
        let nodes = apps::choose(&streams, &app);
        if changed && nodes.is_empty() {
            say(format_args!(
                "{source}: no sound from its app yet (pid {:?}, names {:?}); recording everything until there is",
                window.game.pid, window.names
            ));
        }
        // Each app's streams once: a game can open one for every sound it makes.
        for stream in &streams {
            let own = nodes.contains(&stream.node);
            if self.said.insert((stream.names.clone(), own)) {
                let what = if own { "its app's" } else { "another app's" };
                say(format_args!("{source}: {} is {what}", stream.describe()));
            }
        }
        if nodes != self.recorded {
            self.streams.record(nodes.clone());
            self.recorded = nodes;
        }
        !self.recorded.is_empty()
    }

    fn ended(&self) -> Option<String> {
        self.capture.as_ref()?.ended()
    }
}

/// The app's processes as they are now, or why they cannot be told.
#[cfg(target_os = "linux")]
fn application(window: &Window) -> Result<kimochi_capture::audio::apps::Application, String> {
    use crate::flatpak::procfs;
    let pids = crate::game_pause::app_pids(&window.game).map_err(|e| e.detail)?;
    let text = |pid: u32, name: &str| std::fs::read_to_string(procfs::dir().join(format!("{pid}/{name}"))).ok();
    let sandboxed = pids
        .iter()
        .filter_map(|pid| {
            let flatpak = text(*pid, "cgroup").as_deref().and_then(flatpak_of);
            Some(kimochi_capture::audio::apps::Sandboxed {
                pid: inner_pid(&text(*pid, "status")?)?,
                program: text(*pid, "comm")?.trim().to_string(),
                flatpak: flatpak.as_ref().map(|(id, _)| id.clone()),
                instance: flatpak.map(|(_, instance)| instance),
            })
        })
        .collect();
    Ok(kimochi_capture::audio::apps::Application { pids, sandboxed, names: window.names.clone() })
}

/// A process's pid in its own namespace, from `/proc/<pid>/status`, when that is not the host's.
#[cfg(any(target_os = "linux", test))]
fn inner_pid(status: &str) -> Option<u32> {
    let pids = status.lines().find_map(|l| l.strip_prefix("NSpid:"))?;
    let pids: Vec<u32> = pids.split_whitespace().filter_map(|p| p.parse().ok()).collect();
    (pids.len() > 1).then(|| pids.last().copied()).flatten()
}

/// The Flatpak a process runs in and which running copy of it, from `/proc/<pid>/cgroup`: its systemd scope is
/// `app-flatpak-<app id>-<instance>.scope`, the id escaped as systemd does (`-` is `\x2d`).
#[cfg(any(target_os = "linux", test))]
fn flatpak_of(cgroup: &str) -> Option<(String, String)> {
    let scope = cgroup.lines().flat_map(|l| l.split('/')).find_map(|part| part.strip_prefix("app-flatpak-"))?;
    let (id, instance) = scope.strip_suffix(".scope")?.rsplit_once('-')?;
    Some((id.replace("\\x2d", "-"), instance.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandboxed_process_is_read_from_proc() {
        assert_eq!(inner_pid("Name:\tgame\nNSpid:\t162434\t3\n"), Some(3));
        assert_eq!(inner_pid("Name:\tgame\nNSpid:\t162434\n"), None, "not in a namespace of its own");
        let cgroup =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-dev.kimochi.app-4095201679.scope\n";
        assert_eq!(flatpak_of(cgroup), Some(("dev.kimochi.app".into(), "4095201679".into())));
        assert_eq!(
            flatpak_of(r"0::/app.slice/app-flatpak-org.foo\x2dbar.Game-12.scope").map(|f| f.0).as_deref(),
            Some("org.foo-bar.Game")
        );
        assert_eq!(flatpak_of("0::/user.slice/app-firefox-12.scope"), None);
    }

    #[test]
    fn proton_names_its_windows_by_app_id() {
        assert_eq!(steam_app("steam_app_413150"), Some(413_150));
        assert_eq!(steam_app("steam_app_0"), None);
        assert_eq!(steam_app("firefox"), None);
    }

    #[test]
    fn without_a_window_everything_is_recorded() {
        let mut follow = Follow::new(None);
        assert!(matches!(follow.poll(), Next::Keep));
        assert!(matches!(follow.search, Search::Idle));
    }
}
