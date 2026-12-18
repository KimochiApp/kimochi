//! Games shown through another app's window (#459): gamescope upscaling a game on Linux, or
//! ShaderGlass drawing one through its shaders. The window the reader captures belongs to that
//! app, not to the game, so hooking the window's process reaches none of the game's text.
//!
//! Two ways to the game's own process, tried in order whenever a window is resolved for hooking
//! (`texthook_targets`, `texthook_start`):
//!
//! - **Linked by the reader.** A game's record in `textHookerGames` can name the app whose window
//!   shows it (`hookWindow`, Settings → Text Hooker → the game → Advanced, or "Hook another
//!   process" on the source panel). Both sides are matched by program file name, lowercased
//!   (`process::program_name`), so a game moved to another folder, or seen through another drive
//!   letter or sandbox, still matches. Several games can be linked to one app: whichever of them
//!   is running is hooked, the most recently hooked first.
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
    /// Found under gamescope, rather than linked by the reader.
    pub auto: bool,
}

/// The programs (lowercased file names) of the games the reader linked to windows of program
/// `app`, the most recently hooked first. A game linked to itself is left out.
pub fn linked_games(games: &Value, app: &str) -> Vec<String> {
    let app = program_name(app);
    let Some(games) = games.as_object() else { return Vec::new() };
    let mut linked: Vec<(u64, String)> = games
        .iter()
        .filter(|(_, game)| game["hookWindow"].as_str().is_some_and(|w| program_name(w) == app))
        .map(|(key, game)| {
            let when = game["hookedAt"].as_u64().or_else(|| game["addedAt"].as_u64()).unwrap_or(0);
            (when, program_name(game["exe"].as_str().unwrap_or(key)))
        })
        .filter(|(_, name)| !name.is_empty() && *name != app)
        .collect();
    linked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut out: Vec<String> = Vec::new();
    for (_, name) in linked {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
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

/// The process to hook for a window owned by process `pid`, running program `app`: a game the
/// reader linked to `app` that is running, else for a gamescope window that cannot be hooked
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
    let wanted = linked_games(games, app);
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
    fn games_are_linked_to_an_app_by_program_name_newest_first() {
        let games = json!({
            "c:\\games\\a\\game.exe": { "exe": "C:\\Games\\A\\Game.exe", "hookWindow": "ShaderGlass.exe", "hookedAt": 10 },
            "/home/me/games/b/other.exe": { "exe": "/home/me/Games/B/Other.exe", "hookWindow": "shaderglass.exe", "hookedAt": 20 },
            "c:\\games\\c\\third.exe": { "exe": "C:\\Games\\C\\Third.exe", "hookWindow": "gamescope" },
            "c:\\shaderglass\\shaderglass.exe": { "exe": "C:\\ShaderGlass\\ShaderGlass.exe", "hookWindow": "ShaderGlass.exe" },
            "c:\\games\\d\\plain.exe": { "exe": "C:\\Games\\D\\Plain.exe" }
        });
        assert_eq!(linked_games(&games, "C:\\Tools\\ShaderGlass.exe"), vec!["other.exe", "game.exe"]);
        assert_eq!(linked_games(&games, "gamescope"), vec!["third.exe"]);
        assert!(linked_games(&games, "plain.exe").is_empty());
        assert!(linked_games(&Value::Null, "gamescope").is_empty());
    }

    #[test]
    fn a_linked_game_is_found_running_by_name_at_its_first_process() {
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
    fn a_linked_game_wins_over_the_window_and_over_gamescope_s_own_finding() {
        let games = json!({ "other": { "exe": "D:\\Other.exe", "hookWindow": "ShaderGlass.exe" } });
        // ShaderGlass on Windows can be hooked itself; the link still goes to the game.
        let (pid, via) = resolve(200, Some("ShaderGlass.exe"), &games, gamescope_tree, |_| true);
        assert_eq!((pid, via), (300, Some(Via { app: "ShaderGlass.exe".into(), auto: false })));
        let games = json!({ "other": { "exe": "D:\\Other.exe", "hookWindow": "gamescope" } });
        let (pid, via) = resolve(100, Some("gamescope"), &games, gamescope_tree, |p| p == 104);
        assert_eq!((pid, via.map(|v| v.auto)), (300, Some(false)));
    }

    #[test]
    fn other_windows_are_their_own_process_without_listing_any() {
        let unlisted = || -> Vec<Running> { panic!("processes listed for an ordinary window") };
        assert_eq!(resolve(300, Some("Other.exe"), &json!({}), unlisted, |_| true), (300, None));
        assert_eq!(resolve(300, None, &json!({}), unlisted, |_| true), (300, None));
        // A linked game that is not running: the window's own process.
        let games = json!({ "g": { "exe": "C:\\G\\Gone.exe", "hookWindow": "ShaderGlass.exe" } });
        assert_eq!(resolve(200, Some("ShaderGlass.exe"), &games, gamescope_tree, |_| true), (200, None));
    }
}
