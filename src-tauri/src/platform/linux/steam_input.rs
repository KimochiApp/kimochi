//! Modal Deck input ownership. Steam reads HID directly, bypassing X focus.
//! A separate session resumes Steam on EOF, heartbeat timeout or termination.
use std::io::Write;
use std::os::unix::{fs::MetadataExt, process::CommandExt};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

static LEASE: Mutex<Option<Lease>> = Mutex::new(None);
/// Steam may be stopped: from the first heartbeat of a lease until its watchdog has exited (it
/// resumes Steam on the way out). Game pause resumes the game only after this is false.
static STEAM_HELD: AtomicBool = AtomicBool::new(false);
/// Whether Kimochi may still have Steam's client stopped (game pause's resume order).
pub fn stopped() -> bool {
    STEAM_HELD.load(Ordering::SeqCst)
}
pub(super) static STOP: AtomicBool = AtomicBool::new(false);
const FLAG: &str = "--gamescope-input-watchdog";
/// The longest Steam stays stopped in one go while Kimochi has the controller.
const MAX_PAUSE: std::time::Duration = std::time::Duration::from_secs(180);

fn start_time(stat: &str) -> Option<&str> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)
}
/// `DISPLAY` from a process environment (`/proc/<pid>/environ`).
fn display_of(environ: &[u8]) -> Option<&[u8]> {
    environ.split(|byte| *byte == 0).find_map(|entry| entry.strip_prefix(b"DISPLAY="))
}
use crate::flatpak::procfs;
/// Sends `signal` to Steam's client (from the Flatpak, through the host).
fn signal(pid: u32, signal: libc::c_int) -> libc::c_int {
    procfs::kill(pid, signal)
}
fn identity(pid: u32) -> Option<String> {
    let path = procfs::dir().join(pid.to_string());
    if path.metadata().ok()?.uid() != unsafe { libc::geteuid() }
        || std::fs::read_to_string(path.join("comm")).ok()?.trim() != "steam"
    {
        return None;
    }
    // Only the Steam on this display: a copy of Kimochi under a nested Gamescope must not pause
    // the Steam outside it.
    let ours = crate::flatpak::host_display()?;
    if display_of(&procfs::read(pid, "environ").ok()?) != Some(ours.as_bytes()) {
        return None;
    }
    let stat = std::fs::read_to_string(path.join("stat")).ok()?;
    Some(start_time(&stat)?.to_owned())
}
/// Whether a process has a hidraw device open: Steam's client reads its controllers that way.
fn reads_hidraw(pid: u32) -> bool {
    procfs::open_files(pid).iter().any(|target| target.to_string_lossy().starts_with("/dev/hidraw"))
}
/// The hidraw devices this user's Steam client has open: the controllers it reads. Empty while
/// Steam is not running.
pub(super) fn open_controllers() -> Vec<std::path::PathBuf> {
    let Some((pid, _)) = steam() else { return Vec::new() };
    procfs::open_files(pid).into_iter().filter(|path| path.to_string_lossy().starts_with("/dev/hidraw")).collect()
}
fn threads(stat: &str) -> u32 {
    stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(17)?.parse().ok()).unwrap_or(0)
}
/// Which Steam to stop: the one reading the controllers, else the busiest. Steam's client runs
/// inside its runtime container under a launcher of the same name (SteamOS 3.8, `steamrt64`):
/// stopping the launcher leaves the client reading the controller, so its radial menus open and
/// a B that closes read-along still reaches the game.
fn pick(candidates: &[(u32, bool, u32)]) -> Option<u32> {
    candidates.iter().max_by_key(|(pid, hidraw, threads)| (*hidraw, *threads, std::cmp::Reverse(*pid))).map(|c| c.0)
}
fn steam() -> Option<(u32, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(procfs::dir()).ok()?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        // Do not take ownership of a process another tool has already stopped.
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(state) = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next()) else {
            continue;
        };
        if matches!(state, "T" | "t" | "Z" | "X") {
            continue;
        }
        if let Some(token) = identity(pid) {
            found.push((pid, token, reads_hidraw(pid), threads(&stat)));
        }
    }
    let candidates: Vec<_> = found.iter().map(|(pid, _, hidraw, threads)| (*pid, *hidraw, *threads)).collect();
    let chosen = pick(&candidates)?;
    found.into_iter().find(|(pid, ..)| *pid == chosen).map(|(pid, token, ..)| (pid, token))
}
pub(super) struct Lease {
    pub(super) child: Child,
    pub(super) pipe: Option<ChildStdin>,
}
pub(super) fn spawn_lease(args: &[&str]) -> Result<Lease, String> {
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command.arg(FLAG).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit());
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let pipe = child.stdin.take();
    Ok(Lease { child, pipe })
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(mut pipe) = self.pipe.take() {
            let _ = pipe.write_all(b"R");
        }
        // Reap without blocking GTK. Never kill the independent resume watchdog.
        let pid = self.child.id();
        std::thread::spawn(move || {
            unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), 0) };
            // The watchdog resumed Steam before it exited.
            if LEASE.lock().map(|lease| lease.is_none()).unwrap_or(true) {
                STEAM_HELD.store(false, Ordering::SeqCst);
            }
        });
    }
}
pub fn update(active: bool) -> Result<(), String> {
    // Stop order: the game first (game pause), then Steam's controller reader. Waited for before
    // the lease lock is taken, so nothing else waits behind it.
    if active && LEASE.lock().map(|lease| lease.is_none()).unwrap_or(false) {
        crate::game_pause::app::settle(std::time::Duration::from_millis(300));
    }
    let mut lease = LEASE.lock().map_err(|_| "Steam input lease lock poisoned")?;
    if !active {
        *lease = None;
        return Ok(());
    }
    if lease.as_mut().is_some_and(|lease| lease.child.try_wait().ok().flatten().is_some()) {
        *lease = None;
        return Err("Steam input watchdog expired; close and reopen controller navigation".into());
    }
    if lease.is_none() {
        let (pid, token) = steam().ok_or("Steam input: no same-user Steam process found")?;
        *lease = Some(spawn_lease(&[&pid.to_string(), &token, &crate::flatpak::own_pid().to_string()])?);
    }
    STEAM_HELD.store(true, Ordering::SeqCst);
    lease
        .as_mut()
        .and_then(|lease| lease.pipe.as_mut())
        .ok_or("Steam input watchdog pipe unavailable")?
        .write_all(b"A")
        .map_err(|e| e.to_string())
}
/// Whether Kimochi holds Steam paused now (diagnostics).
pub fn paused() -> bool {
    LEASE.lock().map(|lease| lease.is_some()).unwrap_or(false)
}
/// System buttons must reach Steam while still physically held, rather than
/// waiting for the normal B/confirm release delay.
pub fn handoff() {
    if let Ok(mut lease) = LEASE.lock() {
        if let Some(pipe) = lease.as_mut().and_then(|lease| lease.pipe.as_mut()) {
            let _ = pipe.write_all(b"H");
        }
        *lease = None;
    }
}
/// The shortest time Steam stays stopped after Kimochi lets go of the controller.
const RELEASE_SETTLE: std::time::Duration = std::time::Duration::from_millis(250);
/// How long every button must have been up before Steam reads the controller again.
const RELEASE_CLEAR: std::time::Duration = std::time::Duration::from_millis(60);
/// The longest a held button keeps Steam stopped after the release.
const RELEASE_LIMIT: std::time::Duration = std::time::Duration::from_millis(1500);
/// Whether to resume Steam, `since` Kimochi released the controller, with every button up for
/// `clear` (None while one is down). Where the Deck's controller cannot be read, nothing is
/// ever seen down, so this is the plain settle time.
fn resume_after_release(since: std::time::Duration, clear: Option<std::time::Duration>) -> bool {
    since >= RELEASE_LIMIT || (since >= RELEASE_SETTLE && clear.is_some_and(|clear| clear >= RELEASE_CLEAR))
}
extern "C" fn terminate(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}
pub(super) fn signals(name: &std::ffi::CStr) {
    unsafe {
        libc::prctl(libc::PR_SET_NAME, name.as_ptr());
        libc::signal(libc::SIGTERM, terminate as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, terminate as *const () as libc::sighandler_t);
        libc::signal(libc::SIGHUP, terminate as *const () as libc::sighandler_t);
    }
}
struct Resume {
    pid: u32,
    token: String,
}
impl Drop for Resume {
    fn drop(&mut self) {
        if identity(self.pid).as_deref() == Some(&self.token) {
            signal(self.pid, libc::SIGCONT);
            eprintln!("Gamescope input watchdog: resumed Steam PID {}", self.pid);
        }
    }
}
/// Runs before Tauri, single-instance registration or GTK initialization.
pub fn run_watchdog() -> bool {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) != Some(FLAG) {
        return false;
    }
    if args.get(2).map(String::as_str) == Some("claim") {
        if let Some(xid) = args.get(3).and_then(|value| value.parse::<u32>().ok()) {
            signals(c"kimochi-claim");
            super::input_guard::run_watchdog(xid);
        }
        return true;
    }
    if args.get(2).map(String::as_str) == Some("touch") {
        if super::gamescope::active() {
            signals(c"kimochi-touch");
            super::gamescope_touch::run_watchdog();
        }
        return true;
    }
    let Some(pid) = args.get(2).and_then(|value| value.parse::<u32>().ok()) else {
        return true;
    };
    let Some(token) = args.get(3) else {
        return true;
    };
    if !super::gamescope::active() || identity(pid).as_deref() != Some(token) {
        return true;
    }
    let Some(owner) = args.get(4).and_then(|value| value.parse::<u32>().ok()) else {
        return true;
    };
    signals(c"kimochi-input");
    let mut last_heartbeat = std::time::Instant::now();
    let mut paused = false;
    let mut paused_at = std::time::Instant::now();
    let mut resume = None;
    // Do not depend on GTK, the webview, or the parent's polling thread to let
    // the Steam/QAM buttons escape a modal input guard.
    let mut physical = super::steam_hid::Reader::new();
    loop {
        physical.poll();
        if STOP.load(Ordering::Relaxed)
            || physical.system_menu()
            || !super::gamescope_focus::owns_input(owner)
            || last_heartbeat.elapsed() >= std::time::Duration::from_millis(2500)
        {
            break;
        }
        // Steam's UI asserts and restarts once its thread has been stopped too long (12 minutes
        // of read-along did it on 2026-10-28; 5 did not). Let it run for a moment well before,
        // which resets that clock, and keep the controller.
        if paused && paused_at.elapsed() >= MAX_PAUSE {
            if identity(pid).as_deref() != Some(token) {
                break;
            }
            signal(pid, libc::SIGCONT);
            std::thread::sleep(std::time::Duration::from_millis(500));
            if signal(pid, libc::SIGSTOP) != 0 {
                break;
            }
            paused_at = std::time::Instant::now();
            eprintln!("Gamescope input watchdog: let Steam run for 500 ms after {} s paused", MAX_PAUSE.as_secs());
        }
        let mut poll = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        let ready = unsafe { libc::poll(&mut poll, 1, 100) };
        if ready < 0 {
            break;
        }
        if ready == 0 {
            continue;
        }
        let mut buffer = [0_u8; 32];
        let count = unsafe { libc::read(0, buffer.as_mut_ptr().cast(), buffer.len()) };
        if count <= 0 {
            break;
        }
        if buffer[..count as usize].contains(&b'H') {
            break;
        }
        if buffer[..count as usize].contains(&b'R') {
            // Let the physical B/confirm release settle before Steam reads HID again: the press
            // that chose a menu item is usually still down, and a resumed Steam would hand the
            // game that button as a new press.
            let released = std::time::Instant::now();
            let mut clear = None;
            loop {
                physical.poll();
                let held = physical.held();
                if physical.system_menu() || STOP.load(Ordering::Relaxed) {
                    break;
                }
                match held {
                    Some(true) => clear = None,
                    _ => clear = clear.or(Some(std::time::Instant::now())),
                }
                if resume_after_release(released.elapsed(), clear.map(|at: std::time::Instant| at.elapsed())) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            break;
        }
        if buffer[..count as usize].contains(&b'A') {
            last_heartbeat = std::time::Instant::now();
        }
        if !paused && buffer[..count as usize].contains(&b'A') {
            if identity(pid).as_deref() != Some(token) {
                break;
            }
            resume = Some(Resume { pid, token: token.clone() });
            if signal(pid, libc::SIGSTOP) != 0 {
                break;
            }
            paused = true;
            paused_at = std::time::Instant::now();
            if let Err(error) = super::controller_neutral::release() {
                eprintln!("Gamescope input watchdog: {error}; releasing input");
                break;
            }
            eprintln!("Gamescope input watchdog: paused Steam PID {pid}");
        }
    }
    drop(resume);
    true
}
#[cfg(test)]
mod tests {
    use super::start_time;
    #[test]
    fn steam_resumes_once_the_choosing_button_is_up_or_after_the_limit() {
        use super::{resume_after_release, RELEASE_LIMIT};
        let ms = std::time::Duration::from_millis;
        // Nothing held: the settle time alone.
        assert!(!resume_after_release(ms(100), Some(ms(100))));
        assert!(resume_after_release(ms(250), Some(ms(250))));
        // A still held past the settle time: Steam stays stopped,
        assert!(!resume_after_release(ms(400), None));
        // until it has been up for a moment,
        assert!(!resume_after_release(ms(620), Some(ms(20))));
        assert!(resume_after_release(ms(660), Some(ms(60))));
        // and never longer than the limit.
        assert!(resume_after_release(RELEASE_LIMIT, None));
    }
    #[test]
    fn the_steam_reading_the_controller_is_stopped_not_its_launcher() {
        use super::{pick, threads};
        // SteamOS 3.8: a one-thread launcher (1760) and the client in its container (1911).
        assert_eq!(pick(&[(1760, false, 1), (1911, true, 72)]), Some(1911));
        // Neither has a controller open (none connected): the client is still the busy one.
        assert_eq!(pick(&[(1760, false, 1), (1911, false, 72)]), Some(1911));
        // One Steam process, as before the container.
        assert_eq!(pick(&[(1760, true, 60)]), Some(1760));
        assert_eq!(pick(&[]), None);
        let suffix = (3..=22).map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(threads(&format!("123 (steam (x)) {suffix}")), 20);
    }
    #[test]
    fn stat_handles_spaces_and_parentheses_in_name() {
        let suffix = (3..=22).map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
        assert_eq!(start_time(&format!("123 (steam (test)) {suffix}")), Some("22"));
    }
    #[test]
    fn display_comes_from_the_environment_block() {
        use super::display_of;
        assert_eq!(
            display_of(b"HOME=/home/deck\0DISPLAY=:0\0GAMESCOPE_WAYLAND_DISPLAY=gamescope-0\0"),
            Some(&b":0"[..])
        );
        assert_eq!(display_of(b"WAYLAND_DISPLAY=wayland-0\0"), None);
        assert_eq!(display_of(b""), None);
    }
    #[test]
    fn malformed_stat_has_no_identity() {
        assert_eq!(start_time("invalid"), None);
        assert_eq!(start_time("123 (steam) S 1"), None);
    }
}
