//! Which playback streams are the captured window's application's (Linux): pure rules over what
//! PipeWire says about a stream and what `/proc` says about the window's processes, so they are
//! tested everywhere. `linux_apps.rs` lists the streams and records the ones chosen here.
//!
//! What identifies a stream's process:
//! - A program that talks to PipeWire itself: the pid PipeWire read from its socket, a host pid
//!   even for a sandboxed program.
//! - One that plays through PulseAudio's protocol (Wine, browsers, most games): the socket is
//!   `pipewire-pulse`'s, so it is the pid the program says it has. In a Flatpak that is a pid of
//!   its own namespace (often 2 or 3), which only means something together with the app's id.

/// A playback stream (`Stream/Output/Audio`) as PipeWire describes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaybackStream {
    /// Its PipeWire node.
    pub node: u32,
    /// It plays through `pipewire-pulse`.
    pub pulse: bool,
    /// The pid at the other end of its client's socket (`pipewire.sec.pid`).
    pub socket_pid: Option<u32>,
    /// The pid the program gives itself (`application.process.id`).
    pub declared_pid: Option<u32>,
    /// The Flatpak it runs in (`pipewire.access.portal.app_id`).
    pub flatpak: Option<String>,
    /// Which running copy of it (`pipewire.access.portal.instance_id`).
    pub instance: Option<String>,
    /// `application.name`, `application.id`, `application.process.binary`, `node.name`.
    pub names: Vec<String>,
}

impl PlaybackStream {
    /// For logs: `firefox (node 79, pid 1234)`.
    pub fn describe(&self) -> String {
        let name = self.names.first().map_or("a stream", String::as_str);
        let pid = if self.pulse { self.declared_pid } else { self.socket_pid.or(self.declared_pid) };
        match pid {
            Some(pid) => format!("{name} (node {}, pid {pid})", self.node),
            None => format!("{name} (node {})", self.node),
        }
    }
}

/// A process of the application that has another pid inside its own namespace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sandboxed {
    /// Its pid there (the last of `/proc/<pid>/status`'s `NSpid`).
    pub pid: u32,
    /// Its program's name (`comm`).
    pub program: String,
    /// The Flatpak it runs in.
    pub flatpak: Option<String>,
    /// Which running copy of it.
    pub instance: Option<String>,
}

/// The captured window's application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Application {
    /// Its processes' host pids. Empty: the window's process is not known.
    pub pids: Vec<u32>,
    pub sandboxed: Vec<Sandboxed>,
    /// What the window system calls it (app id, class). Used only when `pids` is empty.
    pub names: Vec<String>,
}

impl Application {
    /// Whether there is anything to find its streams by.
    pub fn known(&self) -> bool {
        !self.pids.is_empty() || self.names.iter().any(|n| plain(n).is_some())
    }
}

/// A program's name without what differs between the window system and the sound server:
/// `Game.exe`, `org.mozilla.firefox`, `firefox.desktop`. None for one too short to tell apps apart.
fn plain(name: &str) -> Option<String> {
    let name = name.trim().to_lowercase();
    let name = name.strip_suffix(".desktop").or_else(|| name.strip_suffix(".exe")).unwrap_or(&name);
    // A reverse-DNS id is known by its last part.
    let dotted = name.split('.').count() >= 3 && !name.contains(' ');
    let name = if dotted { name.rsplit('.').next().unwrap_or(name) } else { name };
    (name.chars().count() >= 2).then(|| name.to_string())
}

/// Whether `stream` is one of `app`'s.
pub fn belongs(stream: &PlaybackStream, app: &Application) -> bool {
    if app.pids.is_empty() {
        let names: Vec<String> = app.names.iter().filter_map(|n| plain(n)).collect();
        return stream.names.iter().chain(&stream.flatpak).filter_map(|n| plain(n)).any(|n| names.contains(&n));
    }
    if !stream.pulse {
        if let Some(pid) = stream.socket_pid {
            return app.pids.contains(&pid);
        }
    }
    let Some(pid) = stream.declared_pid else { return false };
    if stream.flatpak.is_none() && stream.instance.is_none() && app.pids.contains(&pid) {
        return true;
    }
    app.sandboxed.iter().any(|s| {
        s.pid == pid
            && match (&s.flatpak, &stream.flatpak) {
                _ if s.instance.is_some() && stream.instance.is_some() => s.instance == stream.instance,
                (Some(ours), Some(theirs)) => ours == theirs,
                (None, None) => stream.names.contains(&s.program),
                _ => false,
            }
    })
}

/// The nodes of `app`'s streams, in order.
pub fn choose(streams: &[PlaybackStream], app: &Application) -> Vec<u32> {
    let mut nodes: Vec<u32> = streams.iter().filter(|s| belongs(s, app)).map(|s| s.node).collect();
    nodes.sort_unstable();
    nodes
}

/// A port of a node, with its channel (`FL`, `MONO`, …).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub id: u32,
    pub channel: String,
}

/// The links that bring a stream's `outputs` into the recording's stereo `inputs`: left channels
/// to the left, right ones to the right, the others (mono, centre, unnamed) to both. The recording
/// is the mean of the two sides, so a stereo or mono stream keeps its level.
pub fn wiring(outputs: &[Port], inputs: &[Port]) -> Vec<(u32, u32)> {
    let side = |channel: &str| match channel {
        "FL" | "SL" | "RL" | "FLC" | "FLW" | "TFL" | "TRL" | "TSL" | "RLC" => Some("FL"),
        "FR" | "SR" | "RR" | "FRC" | "FRW" | "TFR" | "TRR" | "TSR" | "RRC" => Some("FR"),
        _ => None,
    };
    outputs
        .iter()
        .flat_map(|out| {
            let to = side(&out.channel);
            inputs.iter().filter(move |i| to.is_none_or(|to| i.channel == to)).map(move |i| (out.id, i.id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native(node: u32, pid: u32) -> PlaybackStream {
        PlaybackStream { node, socket_pid: Some(pid), ..Default::default() }
    }
    /// Through pipewire-pulse (pid 2318 here).
    fn pulse(node: u32, pid: u32, name: &str) -> PlaybackStream {
        PlaybackStream {
            node,
            pulse: true,
            socket_pid: Some(2318),
            declared_pid: Some(pid),
            names: vec![name.into()],
            ..Default::default()
        }
    }
    fn app(pids: &[u32]) -> Application {
        Application { pids: pids.to_vec(), ..Default::default() }
    }
    fn named(name: &str) -> Application {
        Application { names: vec![name.into()], ..Default::default() }
    }

    #[test]
    fn every_stream_of_the_app_is_taken_and_nobody_elses() {
        let streams =
            [native(44, 501), native(40, 500), pulse(43, 500, "game"), pulse(50, 900, "spotify"), native(51, 901)];
        assert_eq!(choose(&streams, &app(&[500, 501])), vec![40, 43, 44]);
        assert!(choose(&streams, &app(&[777])).is_empty());
    }

    #[test]
    fn the_sound_servers_own_pid_is_never_the_app() {
        // All PulseAudio streams share pipewire-pulse's socket.
        assert!(!belongs(&pulse(43, 900, "spotify"), &app(&[2318])));
        // A native client is who its socket says, whatever it calls itself.
        let liar = PlaybackStream { declared_pid: Some(500), ..native(40, 900) };
        assert!(!belongs(&liar, &app(&[500])));
        assert!(!belongs(&PlaybackStream::default(), &app(&[500])), "nothing known: not the app's");
    }

    #[test]
    fn a_sandboxed_pulse_stream_is_matched_by_its_pid_inside_the_sandbox() {
        let steam = "com.valvesoftware.Steam";
        let game = Application {
            pids: vec![162_434],
            sandboxed: vec![Sandboxed { pid: 3, program: "game".into(), flatpak: Some(steam.into()), instance: None }],
            names: vec![],
        };
        let stream = |pid: u32, flatpak: Option<&str>| PlaybackStream {
            flatpak: flatpak.map(str::to_owned),
            ..pulse(79, pid, "game")
        };
        assert!(belongs(&stream(3, Some(steam)), &game));
        assert!(!belongs(&stream(4, Some(steam)), &game), "another program in the same Flatpak");
        assert!(!belongs(&stream(3, Some("org.mozilla.firefox")), &game), "every sandbox has a pid 3");
        assert!(!belongs(&stream(3, None), &game));
        // A pid inside a sandbox is never read as a host pid.
        assert!(!belongs(&stream(162_434, Some("org.mozilla.firefox")), &game));
        // PipeWire itself sees a sandboxed native client's host pid.
        assert!(belongs(&PlaybackStream { flatpak: Some(steam.into()), ..native(80, 162_434) }, &game));
    }

    #[test]
    fn two_running_copies_of_one_flatpak_are_told_apart() {
        let game = Application {
            pids: vec![162_434],
            sandboxed: vec![Sandboxed { pid: 3, instance: Some("11".into()), ..Default::default() }],
            names: vec![],
        };
        let copy = |id: &str| PlaybackStream { instance: Some(id.into()), ..pulse(70, 3, "paplay") };
        assert!(belongs(&copy("11"), &game));
        assert!(!belongs(&copy("12"), &game));
        assert!(!belongs(&copy("12"), &app(&[3])), "nor is its pid the host's");
    }

    #[test]
    fn another_kind_of_sandbox_also_needs_the_programs_name() {
        let game = Application {
            pids: vec![9000],
            sandboxed: vec![Sandboxed { pid: 7, program: "game".into(), ..Default::default() }],
            names: vec![],
        };
        assert!(belongs(&pulse(1, 7, "game"), &game));
        assert!(!belongs(&pulse(1, 7, "other"), &game));
    }

    #[test]
    fn names_stand_in_only_when_the_process_is_unknown() {
        assert!(belongs(&pulse(1, 5, "SiglusEngine.exe"), &named("siglusengine.exe")));
        assert!(belongs(&pulse(1, 5, "Firefox"), &named("org.mozilla.firefox")));
        assert!(belongs(&pulse(1, 5, "firefox"), &named("firefox.desktop")));
        assert!(!belongs(&pulse(1, 5, "Firefox Nightly"), &named("firefox")), "never a partial match");
        assert!(!belongs(&pulse(1, 5, ""), &named("")));
        let both = Application { names: vec!["firefox".into()], ..app(&[500]) };
        assert!(!belongs(&pulse(1, 5, "firefox"), &both), "another copy of a program whose process is known");
        assert!(named("firefox").known() && !named("").known() && app(&[1]).known());
    }

    #[test]
    fn channels_go_to_their_side_and_the_rest_to_both() {
        let ports = |list: &[(u32, &str)]| -> Vec<Port> {
            list.iter().map(|(id, c)| Port { id: *id, channel: (*c).into() }).collect()
        };
        let inputs = ports(&[(1, "FL"), (2, "FR")]);
        assert_eq!(wiring(&ports(&[(10, "FL"), (11, "FR")]), &inputs), vec![(10, 1), (11, 2)]);
        assert_eq!(wiring(&ports(&[(10, "MONO")]), &inputs), vec![(10, 1), (10, 2)]);
        assert_eq!(wiring(&ports(&[(10, "RL"), (11, "FC")]), &inputs), vec![(10, 1), (11, 1), (11, 2)]);
        assert!(wiring(&ports(&[(10, "FL")]), &[]).is_empty());
    }
}
