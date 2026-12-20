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
use super::process::{program_name, Running, Target};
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

/// A Wine desktop can resolve to another PID. Keep the resolved image and PID together,
/// and deduplicate by the program name that the custom hook setting actually stores.
pub fn choices(
    running: &[Running],
    window: Option<u32>,
    source: Option<&Target>,
    target: impl Fn(u32) -> Option<Target>,
) -> Vec<Value> {
    let mut programs = std::collections::BTreeMap::new();
    let own = source.map(|t| program_name(&t.exe.to_string_lossy()));
    for r in running {
        if Some(r.pid) == window {
            continue;
        }
        let Some(t) = target(r.pid) else { continue };
        let path = t.exe.to_string_lossy();
        let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
        let key = program_name(name);
        if Some(t.pid) == window || source.is_some_and(|s| s.pid == t.pid) || own.as_ref() == Some(&key) {
            continue;
        }
        programs.entry(key).or_insert_with(|| {
            serde_json::json!({
                "pid": t.pid,
                "name": name,
                "exe": t.exe,
                "bits": t.bits,
                "wine": t.wine.is_some(),
            })
        });
    }
    programs.into_values().collect()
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
/// needed: listing them reads every process); `target` gives the resolved host PID.
pub fn resolve(
    pid: u32,
    app: Option<&str>,
    games: &Value,
    running: impl FnOnce() -> Vec<Running>,
    target: impl Fn(u32) -> Option<u32>,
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
    if wrapper && target(pid).is_none() {
        // Prefer a game in this tree. A Wine desktop searches the whole prefix, which may
        // also contain games started outside gamescope.
        let mut desktop = None;
        for child in descendants(&all, pid).into_iter().rev() {
            let Some(game) = target(child) else { continue };
            if game == child {
                return (game, via(true));
            }
            desktop.get_or_insert(game);
        }
        if let Some(game) = desktop {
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
        let hookable = |pid| (pid == 104).then_some(pid);
        let (pid, via) = resolve(100, Some("gamescope"), &json!({}), gamescope_tree, hookable);
        assert_eq!((pid, via), (104, Some(Via { app: "gamescope".into(), auto: true })));
        // Nothing hookable under it: the window's own process, and its own reason.
        assert_eq!(resolve(100, Some("gamescope"), &json!({}), gamescope_tree, |_| None), (100, None));
    }

    #[test]
    fn proton_desktop_and_game_are_one_choice_and_one_gamescope_target() {
        use super::super::wine::{is_game_program, Wine};

        let mut running = vec![
            r(19656, 1, "gamescope-wl"),
            r(19684, 19656, "gamescopereaper"),
            r(19757, 19684, "explorer.exe"),
            r(19792, 19684, "otomeki.exe"),
            r(19800, 19684, "start.exe"),
            r(19801, 19792, "kimochi-hookd-x64.exe"),
        ];
        let game = Target {
            pid: 19792,
            exe: "/games/otomeki.exe".into(),
            bits: 32,
            arm64: false,
            wine: Some(Wine {
                binary: "/bin/wine".into(),
                prefix: "/pfx".into(),
                env: vec![],
                image: r"Z:\games\otomeki.exe".into(),
                flatpak: None,
                namespace: None,
                host_pid: Some(19792),
                emulator: None,
            }),
        };
        for _ in 0..2 {
            running.reverse();
            let target = |pid| {
                let row = running.iter().find(|r| r.pid == pid)?;
                match pid {
                    19757 | 19792 => Some(game.clone()),
                    _ if is_game_program(&row.name) => {
                        Some(Target { pid, exe: row.name.clone().into(), ..game.clone() })
                    }
                    _ => None,
                }
            };
            assert!(choices(&running, Some(19792), Some(&game), target).is_empty());
            assert!(choices(&running, Some(19757), Some(&game), target).is_empty());
            let rows = choices(&running, Some(19656), None, target);
            assert_eq!(
                rows,
                vec![json!({
                    "pid": 19792, "name": "otomeki.exe", "exe": "/games/otomeki.exe", "bits": 32, "wine": true
                })]
            );
            let hook =
                |games| resolve(19656, Some("gamescope-wl"), games, || running.clone(), |p| target(p).map(|t| t.pid));
            assert_eq!(hook(&Value::Null), (19792, Some(Via { app: "gamescope-wl".into(), auto: true })));
            let saved = json!({ "gamescope-wl": { "customHookProcess": true, "hookProcess": rows[0]["name"] } });
            assert_eq!(hook(&saved), (19792, Some(Via { app: "gamescope-wl".into(), auto: false })));
        }
    }

    #[test]
    fn gamescope_prefers_its_own_game_to_a_desktops_prefix_wide_match() {
        let tree = || vec![r(1, 0, "gamescope"), r(2, 1, "game.exe"), r(3, 1, "explorer.exe"), r(4, 0, "other.exe")];
        let hook = |direct| {
            resolve(1, Some("gamescope"), &Value::Null, tree, |pid| match pid {
                2 => direct,
                3 => Some(4),
                _ => None,
            })
        };
        assert_eq!(hook(Some(2)).0, 2);
        assert_eq!(hook(None).0, 4);
    }

    #[test]
    fn the_chosen_process_wins_over_the_window_and_over_gamescope_s_own_finding() {
        let games =
            json!({ "sg": { "exe": "C:\\ShaderGlass.exe", "customHookProcess": true, "hookProcess": "Other.exe" } });
        // ShaderGlass on Windows can be hooked itself; the link still goes to the game.
        let (pid, via) = resolve(200, Some("ShaderGlass.exe"), &games, gamescope_tree, Some);
        assert_eq!((pid, via), (300, Some(Via { app: "ShaderGlass.exe".into(), auto: false })));
        let games = json!({ "/usr/bin/gamescope": { "customHookProcess": true, "hookProcess": "Other.exe" } });
        let (pid, via) = resolve(100, Some("gamescope"), &games, gamescope_tree, |p| (p == 104).then_some(p));
        assert_eq!((pid, via.map(|v| v.auto)), (300, Some(false)));
    }

    #[test]
    fn other_windows_are_their_own_process_without_listing_any() {
        let unlisted = || -> Vec<Running> { panic!("processes listed for an ordinary window") };
        assert_eq!(resolve(300, Some("Other.exe"), &json!({}), unlisted, Some), (300, None));
        assert_eq!(resolve(300, None, &json!({}), unlisted, Some), (300, None));
        // A chosen process that is not running: the window's own process.
        let games =
            json!({ "sg": { "exe": "C:\\ShaderGlass.exe", "customHookProcess": true, "hookProcess": "Gone.exe" } });
        assert_eq!(resolve(200, Some("ShaderGlass.exe"), &games, gamescope_tree, Some), (200, None));
    }
}
