//! Games shown through another app's window (#459): gamescope upscaling a game on Linux, or
//! ShaderGlass drawing one through its shaders. The window the reader captures belongs to that
//! app, not to the game, so hooking the window's process reaches none of the game's text.
//!
//! Two ways to the game's own process, tried in order whenever a window is resolved for hooking
//! (`texthook_targets`, `texthook_start`):
//!
//! - **Chosen by the reader.** The record in `textHookerGames` of the window's own program can name
//!   another process to hook (`customHookProcess` on, `hookProcess` the program: Settings → Text
//!   Hooker → the app → Hooking → Custom hook process, or Hook on the source panel's Text menu).
//!   Both are matched by program file name, lowercased (`process::program_name`), so an app or a
//!   game moved to another folder, or seen through another drive letter or sandbox, still matches.
//! - **Found under gamescope.** gamescope starts the game itself, so a Windows game it runs is one
//!   of its descendants: the deepest one that can be hooked is taken, without any setting.
//!
//! Neither applies, or neither finds a running game: the window's own process, as before.
use super::process::{program_name, Running};
use serde_json::Value;

/// How a window's game was found when it is not the window's own process.
#[derive(Debug, Clone, PartialEq)]
pub struct Via {
    /// The program whose window was captured (`gamescope`, `ShaderGlass.exe`).
    pub app: String,
    /// Found under gamescope, rather than chosen by the reader.
    pub auto: bool,
}

/// The program (lowercased file name) the reader chose to hook for windows of program `app`: its
/// record's `hookProcess`, while Custom hook process is on. Of two records of the program (two
/// copies installed), the most recently hooked one's.
pub fn custom_process(games: &Value, app: &str) -> Option<String> {
    let app = program_name(app);
    let games = games.as_object()?;
    games
        .iter()
        .filter(|(key, game)| program_name(game["exe"].as_str().unwrap_or(key)) == app)
        .filter(|(_, game)| game["customHookProcess"].as_bool() == Some(true))
        .filter_map(|(_, game)| {
            let name = program_name(game["hookProcess"].as_str()?);
            let when = game["hookedAt"].as_u64().or_else(|| game["addedAt"].as_u64()).unwrap_or(0);
            (!name.is_empty() && name != app).then_some((when, name))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
        .map(|(_, name)| name)
}

/// The running process of the first game in `wanted` that is running, other than the window's
/// own (`window`). A program with several processes (a Chromium game's renderers) is taken at the
/// one whose parent runs another program: the one that started the rest.
pub fn linked_process(running: &[Running], wanted: &[String], window: u32) -> Option<u32> {
    let name_of = |pid: u32| running.iter().find(|r| r.pid == pid).map(|r| program_name(&r.name));
    wanted.iter().find_map(|want| {
        let matches: Vec<&Running> =
            running.iter().filter(|r| r.pid != window && program_name(&r.name) == *want).collect();
        matches.iter().find(|r| name_of(r.ppid).as_deref() != Some(want.as_str())).or(matches.first()).map(|r| r.pid)
    })
}

/// Every descendant of process `root`, nearest first (breadth first).
pub fn descendants(running: &[Running], root: u32) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let parent = out[i];
        for r in running {
            if r.ppid == parent && r.pid != parent && !out.contains(&r.pid) {
                out.push(r.pid);
            }
        }
        i += 1;
    }
    out.remove(0);
    out
}

/// An app that starts the game it shows, so the game is found among its descendants.
pub fn is_wrapper(app: &str) -> bool {
    program_name(app).starts_with("gamescope")
}

/// The process to hook for a window owned by process `pid`, running program `app`: the process
/// the reader chose for `app`, while it runs, else for a gamescope window that cannot be hooked
/// itself the game under it, else `pid`. `running` lists the processes (asked for only when
/// needed: listing them reads every process); `hookable` says whether one can be hooked.
pub fn resolve(
    pid: u32,
    app: Option<&str>,
    games: &Value,
    running: impl FnOnce() -> Vec<Running>,
    hookable: impl Fn(u32) -> bool,
) -> (u32, Option<Via>) {
    let Some(app) = app else { return (pid, None) };
    let wanted: Vec<String> = custom_process(games, app).into_iter().collect();
    let wrapper = is_wrapper(app);
    if wanted.is_empty() && !wrapper {
        return (pid, None);
    }
    let all = running();
    let via = |auto| Some(Via { app: app.to_string(), auto });
    if let Some(game) = linked_process(&all, &wanted, pid) {
        return (game, via(false));
    }
    if wrapper && !hookable(pid) {
        // The deepest first: a launcher's game is under the launcher.
        if let Some(game) = descendants(&all, pid).into_iter().rev().find(|p| hookable(*p)) {
            return (game, via(true));
        }
    }
    (pid, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn r(pid: u32, ppid: u32, name: &str) -> Running {
        Running { pid, ppid, name: name.into() }
    }

    /// gamescope running a Proton game: Steam's reaper, Proton, Wine's own programs, the game.
    fn gamescope_tree() -> Vec<Running> {
        vec![
            r(1, 0, "systemd"),
            r(100, 1, "gamescope"),
            r(101, 100, "reaper"),
            r(102, 101, "python3"),
            r(103, 102, "steam.exe"),
            r(104, 103, "Game.exe"),
            r(105, 1, "wineserver"),
            r(200, 1, "ShaderGlass.exe"),
            r(300, 1, "Other.exe"),
        ]
    }

    #[test]
    fn the_process_chosen_for_an_app_is_found_by_program_name() {
        let games = json!({
            "c:\\tools\\shaderglass.exe": { "exe": "C:\\Tools\\ShaderGlass.exe", "customHookProcess": true, "hookProcess": "Game.exe", "hookedAt": 10 },
            "d:\\shaderglass\\shaderglass.exe": { "exe": "D:\\ShaderGlass\\ShaderGlass.exe", "customHookProcess": true, "hookProcess": "C:\\Games\\Other.exe", "hookedAt": 20 },
            "/usr/bin/gamescope": { "exe": "/usr/bin/gamescope", "customHookProcess": false, "hookProcess": "Third.exe" },
            "c:\\games\\self.exe": { "exe": "C:\\Games\\Self.exe", "customHookProcess": true, "hookProcess": "self.exe" },
            "c:\\games\\empty.exe": { "exe": "C:\\Games\\Empty.exe", "customHookProcess": true, "hookProcess": " " }
        });
        // The most recently hooked of two copies, by file name whatever the path.
        assert_eq!(custom_process(&games, "shaderglass.exe").as_deref(), Some("other.exe"));
        // Switched off, kept for later: not used.
        assert_eq!(custom_process(&games, "gamescope"), None);
        assert_eq!(custom_process(&games, "Self.exe"), None);
        assert_eq!(custom_process(&games, "Empty.exe"), None);
        assert_eq!(custom_process(&games, "plain.exe"), None);
        assert_eq!(custom_process(&Value::Null, "gamescope"), None);
    }

    #[test]
    fn a_chosen_process_is_found_running_by_name_at_its_first_process() {
        let mut running = gamescope_tree();
        // A Chromium game: its renderers run the same program under it.
        running.push(r(400, 1, "Electron Game.exe"));
        running.push(r(401, 400, "Electron Game.exe"));
        let wanted = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(linked_process(&running, &wanted(&["missing.exe", "game.exe"]), 200), Some(104));
        assert_eq!(linked_process(&running, &wanted(&["electron game.exe"]), 200), Some(400));
        // Not the window's own process.
        assert_eq!(linked_process(&running, &wanted(&["shaderglass.exe"]), 200), None);
        assert_eq!(linked_process(&running, &wanted(&[]), 200), None);
    }

    #[test]
    fn descendants_come_nearest_first() {
        assert_eq!(descendants(&gamescope_tree(), 100), vec![101, 102, 103, 104]);
        assert!(descendants(&gamescope_tree(), 300).is_empty());
    }

    #[test]
    fn a_gamescope_window_hooks_the_game_under_it() {
        let hookable = |pid| pid == 104;
        let (pid, via) = resolve(100, Some("gamescope"), &json!({}), gamescope_tree, hookable);
        assert_eq!((pid, via), (104, Some(Via { app: "gamescope".into(), auto: true })));
        // Nothing hookable under it: the window's own process, and its own reason.
        assert_eq!(resolve(100, Some("gamescope"), &json!({}), gamescope_tree, |_| false), (100, None));
    }

    #[test]
    fn the_chosen_process_wins_over_the_window_and_over_gamescope_s_own_finding() {
        let games =
            json!({ "sg": { "exe": "C:\\ShaderGlass.exe", "customHookProcess": true, "hookProcess": "Other.exe" } });
        // ShaderGlass on Windows can be hooked itself; the link still goes to the game.
        let (pid, via) = resolve(200, Some("ShaderGlass.exe"), &games, gamescope_tree, |_| true);
        assert_eq!((pid, via), (300, Some(Via { app: "ShaderGlass.exe".into(), auto: false })));
        let games = json!({ "/usr/bin/gamescope": { "customHookProcess": true, "hookProcess": "Other.exe" } });
        let (pid, via) = resolve(100, Some("gamescope"), &games, gamescope_tree, |p| p == 104);
        assert_eq!((pid, via.map(|v| v.auto)), (300, Some(false)));
    }

    #[test]
    fn other_windows_are_their_own_process_without_listing_any() {
        let unlisted = || -> Vec<Running> { panic!("processes listed for an ordinary window") };
        assert_eq!(resolve(300, Some("Other.exe"), &json!({}), unlisted, |_| true), (300, None));
        assert_eq!(resolve(300, None, &json!({}), unlisted, |_| true), (300, None));
        // A chosen process that is not running: the window's own process.
        let games =
            json!({ "sg": { "exe": "C:\\ShaderGlass.exe", "customHookProcess": true, "hookProcess": "Gone.exe" } });
        assert_eq!(resolve(200, Some("ShaderGlass.exe"), &games, gamescope_tree, |_| true), (200, None));
    }
}
