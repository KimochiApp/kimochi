//! Full-screen games that raise their window above every ordinary one.
//!
//! A Mac app in full screen gets a Space of its own and its window stays on layer 0. A game in
//! CrossOver (or any Wine) that goes full screen from its **own** settings does neither: its
//! borderless window covers the display on the desktop it was on, and while the game is the
//! active application Wine's Mac driver puts it at `NSStatusWindowLevel + 1` (26), or just above
//! the shielding window when the game also changed the display's resolution
//! (`minimumLevelForActive:` in `winemac.drv/cocoa_window.m`). Once another application is
//! active it is back on layer 0.
//!
//! Two things followed from Kimochi knowing only layer 0 (#438). The game was never "the window
//! in front", so its text was hidden as if the reader had left it; and the overlay, at the level
//! every always-on-top window has, was drawn behind the game. Capture asks for a window by id, so
//! scans went on working.
//!
//! So a window above layer 0 counts as the one being read when it covers a display and belongs to
//! an ordinary application (`counts`), and while one does, Kimochi's always-on-top windows float
//! one level above it (`follow`). They go back as soon as it steps down: left up there for good
//! they would cover menus, notifications and the system's own panels.
use super::super::covers_display;
use super::{front_found, window_order};
use kimochi_capture::Rect;
use objc2::msg_send;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSRunningApplication, NSWindow};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// `CGWindowLevelForKey(kCGMaximumWindowLevelKey)`: the highest a window may be.
const HIGHEST: isize = 2_147_483_631;
/// `kCGDockWindowLevel`. Our always-on-top windows are below it; at and above it are the status
/// item, menus and other windows AppKit places for us, which stay where they are.
const DOCK: isize = 20;

/// Whether a window above layer 0 is a full-screen game rather than a menu or a panel: visible,
/// and covering one of `displays`.
pub fn counts(layer: u32, alpha: f64, bounds: Rect, displays: &[Rect]) -> bool {
    layer > 0 && alpha > 0.01 && displays.iter().any(|display| covers_display(bounds, *display))
}

/// Whether `pid` is an application with a Dock icon, as Wine makes every game's process. Screenshot
/// tools and other menu-bar utilities put full-screen windows above everything too, and are not:
/// nobody reads those, and nothing of ours may be drawn over them.
pub fn ordinary_app(pid: u32) -> bool {
    i32::try_from(pid).ok().and_then(NSRunningApplication::runningApplicationWithProcessIdentifier).is_some_and(|app| {
        let policy: NSApplicationActivationPolicy = unsafe { msg_send![&*app, activationPolicy] };
        policy == NSApplicationActivationPolicy::Regular
    })
}

/// The game Kimochi's windows float above, and the level they have for it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lift {
    pid: u32,
    level: isize,
}

static LIFT: Mutex<Option<Lift>> = Mutex::new(None);
/// A main-thread pass already queued, so the watch never stacks them.
static PENDING: AtomicBool = AtomicBool::new(false);
/// Our lifted windows, by address: the level each had, and the one it was given.
static LIFTED: Mutex<Option<HashMap<usize, Lifted>>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Lifted {
    own: isize,
    given: isize,
}

/// The lift that applies now. `front` is the frontmost application and the layer of its raised
/// full-screen window, if that is what is in front.
///
/// With Kimochi itself frontmost (the controller menu takes activation) a running game steps down
/// by itself, but a paused one cannot: its window stays where it was until it runs again, so the
/// game's window is asked rather than assumed (`layer_of`).
fn wanted(
    front: Option<(u32, Option<u32>)>,
    own_pid: u32,
    held: Option<Lift>,
    layer_of: impl Fn(u32) -> Option<u32>,
) -> Option<Lift> {
    let (pid, layer) = match front? {
        (pid, _) if pid == own_pid => {
            let pid = held?.pid;
            (pid, layer_of(pid))
        }
        front => front,
    };
    Some(Lift { pid, level: (layer? as isize + 1).min(HIGHEST) })
}

/// The level a window of ours should have, and what to remember about it; `None` to leave it
/// alone. A window whose level is no longer the one it was given was pinned, unpinned or placed
/// since, and what it has now is its own.
fn placed(level: isize, remembered: Option<Lifted>, lift: Option<isize>) -> Option<(isize, Option<Lifted>)> {
    let own = remembered.filter(|r| r.given == level).map_or(level, |r| r.own);
    if own <= 0 || own >= DOCK {
        return None;
    }
    Some(match lift {
        Some(given) if given > own => (given, Some(Lifted { own, given })),
        _ => (own, None),
    })
}

/// Keep Kimochi's always-on-top windows above a raised full-screen game, or put them back.
/// Called by the focus watch with what it just found in front. Answers the new level when it
/// changed (`Some(None)`: back to their own), for the evidence log.
pub fn follow(app: &tauri::AppHandle, front: Option<(u32, Option<u32>)>, own_pid: u32) -> Option<Option<isize>> {
    let (before, now) = {
        let mut lift = LIFT.lock().unwrap_or_else(|p| p.into_inner());
        let before = *lift;
        *lift = wanted(front, own_pid, before, |pid| front_found(pid).and_then(|found| found.raised));
        (before.map(|l| l.level), lift.map(|l| l.level))
    };
    // While lifted, every tick: a pin or a window built since is at its own level.
    if (now.is_some() || before.is_some()) && !PENDING.swap(true, Ordering::SeqCst) {
        let queued = app.run_on_main_thread(|| {
            PENDING.store(false, Ordering::SeqCst);
            place_windows();
        });
        if queued.is_err() {
            PENDING.store(false, Ordering::SeqCst);
        }
    }
    (before != now).then_some(now)
}

/// `place_windows` for a window about to be shown, only while there is a game to be above.
pub fn place_if_lifted() {
    if LIFT.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
        place_windows();
    }
}

/// Give each of our always-on-top windows the level it should have now. Main thread only.
fn place_windows() {
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    let lift = LIFT.lock().unwrap_or_else(|p| p.into_inner()).map(|l| l.level);
    let mut lifted = LIFTED.lock().unwrap_or_else(|p| p.into_inner());
    let before = lifted.take().unwrap_or_default();
    let mut after = HashMap::new();
    let mut moves = Vec::new();
    for window in NSApplication::sharedApplication(mtm).windows().iter() {
        let key = &*window as *const NSWindow as usize;
        let level = window.level();
        let Some((target, remember)) = placed(level, before.get(&key).copied(), lift) else { continue };
        after.extend(remember.map(|r| (key, r)));
        if target != level {
            moves.push((window, target));
        }
    }
    if !moves.is_empty() {
        // A window lands in front of its new level, so from the back forward: the pop-up stays
        // above the overlay.
        let order = window_order();
        moves.sort_by_key(|(window, _)| {
            let number = window.windowNumber();
            std::cmp::Reverse(order.iter().position(|n| *n == number).unwrap_or(usize::MAX))
        });
        for (window, target) in &moves {
            window.setLevel(*target);
        }
    }
    *lifted = (!after.is_empty()).then_some(after);
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect { x: 0., y: 0., width: 1728., height: 1117. };
    /// Wine's two levels for a full-screen window, and tao's for an always-on-top one.
    const WINE: u32 = 26;
    const WINE_CAPTURED: u32 = 2_147_483_629;
    const ON_TOP: isize = 5;
    const OWN: u32 = 1;
    const GAME: u32 = 2;

    #[test]
    fn only_a_visible_window_filling_a_display_counts_as_a_raised_game() {
        assert!(counts(WINE, 1., SCREEN, &[SCREEN]));
        assert!(counts(WINE_CAPTURED, 1., SCREEN, &[SCREEN]));
        assert!(!counts(0, 1., SCREEN, &[SCREEN]), "layer 0 is an ordinary window");
        assert!(!counts(WINE, 0., SCREEN, &[SCREEN]));
        assert!(!counts(WINE, 1., Rect { width: 512., ..SCREEN }, &[SCREEN]), "a panel or menu");
        assert!(!counts(WINE, 1., SCREEN, &[]));
    }

    #[test]
    fn the_lift_is_one_above_the_game_and_ends_with_it() {
        let never = |_: u32| -> Option<u32> { panic!("only asked while Kimochi is frontmost") };
        let lift = wanted(Some((GAME, Some(WINE))), OWN, None, never);
        assert_eq!(lift, Some(Lift { pid: GAME, level: 27 }));
        assert_eq!(wanted(Some((GAME, None)), OWN, lift, never), None, "windowed again");
        assert_eq!(wanted(Some((3, None)), OWN, lift, never), None, "another application");
        assert_eq!(wanted(None, OWN, lift, never), None, "no application in front");
        let captured = wanted(Some((GAME, Some(WINE_CAPTURED))), OWN, None, never).unwrap();
        assert!(captured.level > WINE_CAPTURED as isize && captured.level <= HIGHEST);
        assert_eq!(wanted(Some((GAME, Some(u32::MAX))), OWN, None, never).unwrap().level, HIGHEST);
    }

    #[test]
    fn with_kimochi_frontmost_a_paused_game_keeps_the_lift_and_a_running_one_ends_it() {
        let held = Some(Lift { pid: GAME, level: 27 });
        assert_eq!(wanted(Some((OWN, None)), OWN, held, |pid| (pid == GAME).then_some(WINE)), held);
        assert_eq!(wanted(Some((OWN, None)), OWN, held, |_| None), None);
        assert_eq!(wanted(Some((OWN, None)), OWN, None, |_| Some(WINE)), None);
    }

    #[test]
    fn on_top_windows_are_lifted_and_put_back_at_their_own_level() {
        let up = placed(ON_TOP, None, Some(27)).unwrap();
        assert_eq!(up, (27, Some(Lifted { own: ON_TOP, given: 27 })));
        assert_eq!(placed(27, up.1, Some(27)), Some(up), "a second pass changes nothing");
        assert_eq!(placed(27, up.1, Some(28)), Some((28, Some(Lifted { own: ON_TOP, given: 28 }))));
        assert_eq!(placed(27, up.1, None), Some((ON_TOP, None)));
    }

    #[test]
    fn ordinary_windows_and_appkits_own_stay_where_they_are() {
        assert_eq!(placed(0, None, Some(27)), None, "the main window, not pinned");
        assert_eq!(placed(25, None, Some(27)), None, "the menu-bar item");
        assert_eq!(placed(101, None, Some(27)), None, "an open menu");
        let remembered = Some(Lifted { own: ON_TOP, given: 27 });
        assert_eq!(placed(0, remembered, Some(27)), None, "unpinned while lifted");
        assert_eq!(placed(ON_TOP, remembered, Some(27)), Some((27, remembered)), "pinned again while lifted");
        assert_eq!(placed(ON_TOP, None, Some(1)), Some((ON_TOP, None)), "never lowered");
    }
}
