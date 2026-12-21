//! The backend against a fake compositor: a `wayland-server` serving `xx_hotkey_manager_v1` the
//! way Hyprland 0.57 does (one binding per trigger, a denied commit answered `denied`), over a
//! socket pair, with nothing of the desktop involved.
use super::{trigger, Client, Entry, Notice, Refusal, Taken, Trigger};
use crate::platform::linux::shortcuts::Shortcut;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_server::{
    backend::ClientId, Client as ServerClient, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New,
};

#[allow(dead_code, non_upper_case_globals, non_camel_case_types, unused_imports, clippy::all)]
mod server {
    use wayland_server;
    use wayland_server::protocol::*;

    pub mod __interfaces {
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/xx-hotkey-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/xx-hotkey-v1.xml");
}
use server::{
    xx_hotkey_manager_v1::{self as manager, XxHotkeyManagerV1},
    xx_hotkey_v1::{self as hotkey, DenyReason, XxHotkeyV1},
};

const SCAN: Trigger = Trigger { keysym: 'z' as u32, modifiers: 4 };
const QUICK_SHOT: Trigger = Trigger { keysym: 0xffc4, modifiers: 1 };
const MENU: Trigger = Trigger { keysym: 0x20, modifiers: 3 };

struct Hotkey {
    resource: XxHotkeyV1,
    pending: Option<Trigger>,
    bound: Option<Trigger>,
    description: String,
}

/// The fake compositor's state.
#[derive(Default)]
struct Fake {
    /// Triggers it refuses (`not_permitted`), and triggers it never answers.
    refuse: Vec<Trigger>,
    silent: Vec<Trigger>,
    app_id: Option<String>,
    hotkeys: Vec<Hotkey>,
    /// Every commit, in order.
    commits: Vec<Trigger>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Snapshot {
    app_id: Option<String>,
    /// Live, bound hotkeys: trigger and description.
    bound: Vec<(Trigger, String)>,
    /// Live hotkey objects, bound or not.
    live: usize,
    commits: Vec<Trigger>,
}

enum Command {
    Fire(Trigger),
    Revoke(Trigger, &'static str),
    Snapshot(mpsc::Sender<Snapshot>),
}

impl GlobalDispatch<XxHotkeyManagerV1, ()> for Fake {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &ServerClient,
        resource: New<XxHotkeyManagerV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}

impl Dispatch<XxHotkeyManagerV1, ()> for Fake {
    fn request(
        state: &mut Self,
        _: &ServerClient,
        _: &XxHotkeyManagerV1,
        request: manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            manager::Request::SetAppId { app_id } => state.app_id = Some(app_id),
            manager::Request::CreateHotkey { id } => {
                let resource = init.init(id, ());
                state.hotkeys.push(Hotkey { resource, pending: None, bound: None, description: String::new() });
            }
            manager::Request::Destroy => {}
        }
    }
}

impl Dispatch<XxHotkeyV1, ()> for Fake {
    fn request(
        state: &mut Self,
        _: &ServerClient,
        resource: &XxHotkeyV1,
        request: hotkey::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let index = state.hotkeys.iter().position(|h| h.resource == *resource).expect("a live hotkey");
        match request {
            hotkey::Request::SetDescription { description } => state.hotkeys[index].description = description,
            hotkey::Request::SetKeyTrigger { keysym, modifiers } => {
                let modifiers = u32::from(modifiers.into_result().expect("known modifier bits"));
                state.hotkeys[index].pending = Some(Trigger { keysym, modifiers });
            }
            hotkey::Request::Commit => {
                let trigger = state.hotkeys[index].pending.expect("a trigger before commit");
                state.commits.push(trigger);
                if state.silent.contains(&trigger) {
                    return;
                }
                let taken = state.hotkeys.iter().enumerate().any(|(i, h)| i != index && h.bound == Some(trigger));
                if state.refuse.contains(&trigger) {
                    resource.denied(
                        DenyReason::NotPermitted,
                        "an unmodified key trigger must not be a key that produces text".into(),
                    );
                } else if taken {
                    resource.denied(DenyReason::AlreadyBound, String::new());
                } else {
                    state.hotkeys[index].bound = Some(trigger);
                    resource.bound();
                }
            }
            _ => {}
        }
    }
    fn destroyed(state: &mut Self, _: ClientId, resource: &XxHotkeyV1, _: &()) {
        state.hotkeys.retain(|h| h.resource != *resource);
    }
}

/// A fake compositor on its own thread, and the client end of its socket.
struct Compositor {
    commands: mpsc::Sender<Command>,
}

impl Compositor {
    fn start(advertise: bool, fake: Fake) -> (Compositor, UnixStream) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (commands, inbox) = mpsc::channel::<Command>();
        std::thread::spawn(move || {
            let mut display = Display::<Fake>::new().unwrap();
            if advertise {
                display.handle().create_global::<Fake, XxHotkeyManagerV1, ()>(1, ());
            }
            display.handle().insert_client(ours, Arc::new(())).unwrap();
            let mut fake = fake;
            loop {
                loop {
                    let command = match inbox.try_recv() {
                        Ok(command) => command,
                        Err(mpsc::TryRecvError::Empty) => break,
                        // The test is over.
                        Err(mpsc::TryRecvError::Disconnected) => return,
                    };
                    match command {
                        Command::Fire(trigger) => {
                            for h in fake.hotkeys.iter().filter(|h| h.bound == Some(trigger)) {
                                h.resource.triggered(1, 2);
                                h.resource.released(3, 4);
                            }
                        }
                        Command::Revoke(trigger, message) => {
                            for h in fake.hotkeys.iter_mut().filter(|h| h.bound == Some(trigger)) {
                                h.bound = None;
                                h.resource.revoked(message.into());
                            }
                        }
                        Command::Snapshot(reply) => {
                            let _ = reply.send(Snapshot {
                                app_id: fake.app_id.clone(),
                                bound: fake
                                    .hotkeys
                                    .iter()
                                    .filter_map(|h| Some((h.bound?, h.description.clone())))
                                    .collect(),
                                live: fake.hotkeys.len(),
                                commits: fake.commits.clone(),
                            });
                        }
                    }
                }
                let fd = display.backend().poll_fd().as_raw_fd();
                let mut poll = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
                unsafe { libc::poll(&mut poll, 1, 5) };
                let _ = display.dispatch_clients(&mut fake);
                let _ = display.flush_clients();
            }
        });
        (Compositor { commands }, theirs)
    }

    fn snapshot(&self) -> Snapshot {
        let (reply, answer) = mpsc::channel();
        self.commands.send(Command::Snapshot(reply)).unwrap();
        answer.recv_timeout(Duration::from_secs(2)).unwrap()
    }

    /// The compositor's state once it satisfies `done` (requests reach it asynchronously).
    fn eventually(&self, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let start = Instant::now();
        loop {
            let snapshot = self.snapshot();
            if done(&snapshot) || start.elapsed() > Duration::from_secs(2) {
                return snapshot;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

type Heard = mpsc::Receiver<(String, u64, Notice)>;

/// A client on `socket`, with what reaches its sink.
fn client(socket: UnixStream) -> (Option<Client>, Heard) {
    let (tell, heard) = mpsc::channel();
    let tell = Mutex::new(tell);
    let sink = Arc::new(move |entry: &Entry, notice: Notice| {
        let _ = tell.lock().unwrap().send((entry.name.clone(), entry.generation, notice));
    });
    let connection = wayland_client::Connection::from_socket(socket).unwrap();
    (Client::connect(connection, sink).unwrap(), heard)
}

fn shortcut(name: &str, accelerator: &str) -> Shortcut {
    Shortcut { name: name.into(), accelerator: accelerator.into(), description: format!("{name} description") }
}

fn wait() -> Duration {
    Duration::from_secs(2)
}

fn names(outcome: &[(Shortcut, String)]) -> Vec<(&str, &str)> {
    outcome.iter().map(|(s, why)| (s.name.as_str(), why.as_str())).collect()
}

fn refused(outcome: &[(Shortcut, Refusal, String)]) -> Vec<(&str, Refusal, &str)> {
    outcome.iter().map(|(s, why, message)| (s.name.as_str(), *why, message.as_str())).collect()
}

#[test]
fn accelerators_become_triggers() {
    assert_eq!(trigger("Alt+Z"), Some(SCAN));
    assert_eq!(trigger("Shift+F7"), Some(QUICK_SHOT));
    assert_eq!(trigger("CommandOrControl+Shift+Space"), Some(MENU));
    assert_eq!(trigger("Shift+F8"), Some(Trigger { keysym: 0xffc5, modifiers: 1 }));
    assert_eq!(trigger("Super+Alt+Ctrl+Shift+F24"), Some(Trigger { keysym: 0xffd5, modifiers: 15 }));
    // Unshifted, and the punctuation Settings records.
    assert_eq!(trigger("Control+8"), Some(Trigger { keysym: '8' as u32, modifiers: 2 }));
    assert_eq!(trigger("Alt+/"), Some(Trigger { keysym: '/' as u32, modifiers: 4 }));
    assert_eq!(trigger("Alt+`"), Some(Trigger { keysym: '`' as u32, modifiers: 4 }));
    // Keys on their own.
    assert_eq!(trigger("Insert"), Some(Trigger { keysym: 0xff63, modifiers: 0 }));
    assert_eq!(trigger("Pause"), Some(Trigger { keysym: 0xff13, modifiers: 0 }));
    assert_eq!(trigger("Ctrl+PageDown"), Some(Trigger { keysym: 0xff56, modifiers: 2 }));
    assert_eq!(trigger("Alt+Up"), Some(Trigger { keysym: 0xff52, modifiers: 4 }));
    // Whatever else Settings records where the compositor decides (#477): bare text keys too,
    // for the compositor to refuse.
    assert_eq!(trigger("A"), Some(Trigger { keysym: 'a' as u32, modifiers: 0 }));
    assert_eq!(trigger("Shift+ScrollLock"), Some(Trigger { keysym: 0xff14, modifiers: 1 }));
    assert_eq!(trigger("F35"), Some(Trigger { keysym: 0xffe0, modifiers: 0 }));
    assert_eq!(trigger("PrintScreen"), Some(Trigger { keysym: 0xff61, modifiers: 0 }));
    assert_eq!(trigger("ContextMenu"), Some(Trigger { keysym: 0xff67, modifiers: 0 }));
    // A media Pause key (XF86AudioPause), and Play.
    assert_eq!(trigger("MediaPause"), Some(Trigger { keysym: 0x1008ff31, modifiers: 0 }));
    assert_eq!(trigger("Ctrl+MediaPlayPause"), Some(Trigger { keysym: 0x1008ff14, modifiers: 2 }));
    assert_eq!(trigger("AudioVolumeUp"), Some(Trigger { keysym: 0x1008ff13, modifiers: 0 }));
    // Keypad keys: a digit is its first level (KP_End for 1), which fires whatever Num Lock is.
    assert_eq!(trigger("Num1"), Some(Trigger { keysym: 0xff9c, modifiers: 0 }));
    assert_eq!(trigger("Alt+Num0"), Some(Trigger { keysym: 0xff9e, modifiers: 4 }));
    assert_eq!(trigger("Alt+Plus"), Some(Trigger { keysym: 0xffab, modifiers: 4 }));
    assert_eq!(trigger("NumpadSubtract"), Some(Trigger { keysym: 0xffad, modifiers: 0 }));
    assert_eq!(trigger("NumpadEnter"), Some(Trigger { keysym: 0xff8d, modifiers: 0 }));
    // What the protocol can't name: no key, mouse buttons, AltGr, an unknown modifier or key.
    for accelerator in ["", "MouseBack", "MouseMiddle", "AltGr+Z", "Hyper+Z", "F36", "Num10", "Unidentified", "Alt+"] {
        assert_eq!(trigger(accelerator), None, "{accelerator}");
    }
}

#[test]
fn absent_from_the_registry_means_no_client() {
    let (_compositor, socket) = Compositor::start(false, Fake::default());
    let (client, _) = client(socket);
    assert!(client.is_none());
}

#[test]
fn binds_what_it_can_and_reports_what_the_compositor_refused() {
    let text_key = Trigger { keysym: 'x' as u32, modifiers: 4 };
    let (compositor, socket) = Compositor::start(true, Fake { refuse: vec![text_key], ..Fake::default() });
    let (client, _) = client(socket);
    let mut client = client.expect("advertised");
    let set = [
        shortcut("triggerScan", "Alt+Z"),
        shortcut("quickShot", "Shift+F7"),
        shortcut("openControllerMenu", "CommandOrControl+Shift+Space"),
        shortcut("toggleOverlay", "Alt+X"),
        shortcut("history", "MouseBack"),
        shortcut("settings", ""),
    ];
    let outcome = client.bind_set(&set, 7, |_| None, Taken::Refuse, wait()).unwrap();
    assert_eq!(outcome.bound, ["triggerScan", "quickShot", "openControllerMenu"]);
    // Refused, with the compositor's message: never handed to the portal, whose dialog would
    // ask for them again (#477). A shortcut with no key isn't offered at all.
    assert_eq!(
        refused(&outcome.refused),
        [
            ("toggleOverlay", Refusal::Denied, "an unmodified key trigger must not be a key that produces text"),
            ("history", Refusal::Unnamed, ""),
        ]
    );
    assert!(outcome.handed_on.is_empty());
    let seen = compositor.eventually(|s| s.live == 3);
    assert_eq!(seen.app_id.as_deref(), Some("Kimochi"));
    assert_eq!(
        seen.bound,
        [
            (SCAN, "triggerScan description".to_owned()),
            (QUICK_SHOT, "quickShot description".to_owned()),
            (MENU, "openControllerMenu description".to_owned()),
        ]
    );
    // The denied hotkey was destroyed, not left behind.
    assert_eq!(seen.live, 3);
}

#[test]
fn a_second_shortcut_on_a_taken_key_is_refused() {
    let (compositor, socket) = Compositor::start(true, Fake::default());
    let mut client = client(socket).0.unwrap();
    let outcome = client
        .bind_set(
            &[shortcut("triggerScan", "Alt+Z"), shortcut("quickShot", "Alt+Z")],
            1,
            |_| None,
            Taken::Refuse,
            wait(),
        )
        .unwrap();
    assert_eq!(outcome.bound, ["triggerScan"]);
    assert_eq!(refused(&outcome.refused), [("quickShot", Refusal::Denied, "already bound")]);
    assert!(outcome.handed_on.is_empty());
    assert_eq!(compositor.eventually(|s| s.live == 1).bound.len(), 1);
}

#[test]
fn presses_and_revocations_reach_the_sink() {
    let (compositor, socket) = Compositor::start(true, Fake::default());
    let (client, heard) = client(socket);
    let mut client = client.unwrap();
    client
        .bind_set(
            &[shortcut("triggerScan", "Alt+Z"), shortcut("quickShot", "Shift+F7")],
            4,
            |_| None,
            Taken::Refuse,
            wait(),
        )
        .unwrap();
    compositor.commands.send(Command::Fire(SCAN)).unwrap();
    let recv = || heard.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(recv(), ("triggerScan".into(), 4, Notice::Triggered));
    assert_eq!(recv(), ("triggerScan".into(), 4, Notice::Released));
    compositor
        .commands
        .send(Command::Revoke(QUICK_SHOT, "the trigger is now reserved by a compositor keybind"))
        .unwrap();
    assert_eq!(
        recv(),
        ("quickShot".into(), 4, Notice::Revoked("the trigger is now reserved by a compositor keybind".into()))
    );
}

#[test]
fn a_new_set_replaces_the_last_without_clashing_with_it() {
    let (compositor, socket) = Compositor::start(true, Fake::default());
    let (client, heard) = client(socket);
    let mut client = client.unwrap();
    client
        .bind_set(
            &[shortcut("triggerScan", "Alt+Z"), shortcut("quickShot", "Shift+F7")],
            1,
            |_| None,
            Taken::Refuse,
            wait(),
        )
        .unwrap();
    // The same key again, and Quick Shot moved: the old hotkeys go before the new commits, so
    // the fake's one-binding-per-trigger rule never sees Alt+Z twice.
    let outcome = client
        .bind_set(
            &[shortcut("triggerScan", "Alt+Z"), shortcut("quickShot", "Shift+F8")],
            2,
            |_| None,
            Taken::Refuse,
            wait(),
        )
        .unwrap();
    assert_eq!(outcome.bound, ["triggerScan", "quickShot"]);
    assert!(outcome.handed_on.is_empty());
    let seen = compositor.eventually(|s| s.live == 2);
    assert_eq!(
        seen.bound.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        [SCAN, Trigger { keysym: 0xffc5, modifiers: 1 }]
    );
    // Presses now carry the new set's generation.
    compositor.commands.send(Command::Fire(SCAN)).unwrap();
    assert_eq!(heard.recv_timeout(Duration::from_secs(2)).unwrap(), ("triggerScan".into(), 2, Notice::Triggered));
    // Stopping (suspend while a key is recorded, a backend change, quit) releases every key.
    client.release();
    assert_eq!(compositor.eventually(|s| s.live == 0).live, 0);
}

#[test]
fn a_revoked_trigger_is_refused_without_being_committed() {
    let (compositor, socket) = Compositor::start(true, Fake::default());
    let mut client = client(socket).0.unwrap();
    let revoked = |s: &Shortcut| (s.name == "quickShot").then(|| "This shortcut is now bound by niri".to_owned());
    let outcome = client
        .bind_set(
            &[shortcut("triggerScan", "Alt+Z"), shortcut("quickShot", "Shift+F7")],
            1,
            revoked,
            Taken::Refuse,
            wait(),
        )
        .unwrap();
    assert_eq!(outcome.bound, ["triggerScan"]);
    assert_eq!(refused(&outcome.refused), [("quickShot", Refusal::Revoked, "This shortcut is now bound by niri")]);
    assert!(outcome.handed_on.is_empty());
    assert_eq!(compositor.eventually(|s| s.live == 1).commits, [SCAN]);
}

#[test]
fn an_unanswered_commit_is_taken_back_and_handed_on() {
    let (compositor, socket) = Compositor::start(true, Fake { silent: vec![QUICK_SHOT], ..Fake::default() });
    let mut client = client(socket).0.unwrap();
    let outcome = client
        .bind_set(
            &[shortcut("triggerScan", "Alt+Z"), shortcut("quickShot", "Shift+F7")],
            1,
            |_| None,
            Taken::Refuse,
            Duration::from_millis(300),
        )
        .unwrap();
    assert_eq!(outcome.bound, ["triggerScan"]);
    assert_eq!(names(&outcome.handed_on), [("quickShot", "the compositor did not answer")]);
    assert_eq!(compositor.eventually(|s| s.live == 1).live, 1);
}

#[test]
fn a_closed_connection_fails_the_bind_so_the_usual_plan_takes_over() {
    let (compositor, socket) = Compositor::start(true, Fake::default());
    let mut client = client(socket).0.unwrap();
    assert!(client.alive());
    // The compositor goes away (its socket closes, as after a protocol error or a crash).
    drop(compositor);
    let start = Instant::now();
    while client.alive() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!client.alive());
    assert!(client.bind_set(&[shortcut("triggerScan", "Alt+Z")], 1, |_| None, Taken::Refuse, wait()).is_err());
}

#[test]
fn on_hyprland_a_taken_key_goes_to_its_backend_but_a_text_key_is_refused() {
    let text_key = Trigger { keysym: 'x' as u32, modifiers: 0 };
    let (_compositor, socket) = Compositor::start(true, Fake { refuse: vec![text_key], ..Fake::default() });
    let mut client = client(socket).0.unwrap();
    let revoked = |s: &Shortcut| (s.name == "menuPause").then(|| "now reserved by a compositor keybind".to_owned());
    let outcome = client
        .bind_set(
            &[
                shortcut("triggerScan", "Alt+Z"),
                shortcut("quickShot", "Alt+Z"),
                shortcut("toggleOverlay", "X"),
                shortcut("menuPause", "Pause"),
            ],
            1,
            revoked,
            Taken::HandOn,
            wait(),
        )
        .unwrap();
    assert_eq!(outcome.bound, ["triggerScan"]);
    // Already bound, or revoked: Hyprland's backend may give it to Kimochi (the user's own bind).
    assert_eq!(
        names(&outcome.handed_on),
        [("quickShot", "denied: already bound"), ("menuPause", "revoked: now reserved by a compositor keybind")]
    );
    // A key the compositor won't allow at all is refused, never bound some other way.
    assert_eq!(
        refused(&outcome.refused),
        [("toggleOverlay", Refusal::Denied, "an unmodified key trigger must not be a key that produces text")]
    );
}
