//! Valve's own controllers read from their HID reports, beside Steam: the Steam Deck's built-in
//! one, the Steam Controller (2026) and the original Steam Controller (2015).
//!
//! Steam shows other programs only a virtual Xbox pad, with whatever its layout maps each button
//! to: a back button bound to Y arrives as Y, and an unbound one not at all. The reports carry
//! the buttons themselves. Every reader of a hidraw device gets its own copy of them.
//! Read-only: no grabs, feature/output reports, controller mode changes or input injection.
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

/// (byte, bit) of each button in a report, as Linux's hid-steam.c documents them: the 17 W3C
/// standard buttons in their order, then what only Valve's controllers have, as 17–22: the back
/// buttons L4, R4, L5, R5 and the left and right trackpad clicks (named in ui/pad-layout.js).
/// `NONE`: the controller has no such button.
type Buttons = [(usize, u8); 23];
const NONE: (usize, u8) = (0, 8);

const DECK: Buttons = [
    (8, 7),
    (8, 5),
    (8, 6),
    (8, 4),
    (8, 3),
    (8, 2),
    (8, 1),
    (8, 0),
    (9, 4),
    (9, 6),
    (10, 6),
    (11, 2),
    (9, 0),
    (9, 3),
    (9, 2),
    (9, 1),
    (9, 5),
    (13, 1),
    (13, 2),
    (9, 7),
    (10, 0),
    (10, 1),
    (10, 2),
];

/// The Steam Controller (2026). hid-steam.c and SDL (SDL_hidapi_steam_triton.c) agree on these.
const CONTROLLER_2026: Buttons = [
    (2, 0),
    (2, 1),
    (2, 2),
    (2, 3),
    (4, 3),
    (3, 1),
    (5, 3),
    (4, 7),
    (3, 6),
    (2, 6),
    (3, 7),
    (2, 5),
    (3, 5),
    (3, 2),
    (3, 4),
    (3, 3),
    (4, 0),
    (4, 1),
    (2, 7),
    (4, 2),
    (3, 0),
    (5, 2),
    (4, 6),
];

/// The original Steam Controller: one grip a side (L4 and R4), the left pad's edges as the D-pad
/// and the right pad's click in place of a right stick's, as hid-steam.c maps them.
const CONTROLLER_2015: Buttons = [
    (8, 7),
    (8, 5),
    (8, 6),
    (8, 4),
    (8, 3),
    (8, 2),
    (8, 1),
    (8, 0),
    (9, 4),
    (9, 6),
    (10, 6),
    (10, 2),
    (9, 0),
    (9, 3),
    (9, 2),
    (9, 1),
    (9, 5),
    (9, 7),
    (10, 0),
    NONE,
    NONE,
    (10, 1),
    NONE,
];

/// The 2026 controller's trigger counts as pressed from here (of 32767), before its full click.
const TRIGGER_PRESSED: i16 = 16384;

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub buttons: Vec<bool>,
    pub axes: Vec<f64>,
    /// The Steam or Quick Access button is down.
    pub system_menu: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    Deck,
    Controller2026,
    Controller2015,
}

/// What one report says.
#[derive(Debug, PartialEq)]
enum Report {
    State(Sample),
    /// A wireless receiver's controller switched off or went out of range.
    Disconnected,
    /// Battery, connection and other reports.
    Other,
}

fn bit(report: &[u8], (byte, bit): (usize, u8)) -> bool {
    bit < 8 && report[byte] & (1 << bit) != 0
}
fn word(report: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes([report[offset], report[offset + 1]])
}
/// Stick axes, positive up as gilrs and navigation have it.
fn axes(report: &[u8], offsets: [usize; 4]) -> Vec<f64> {
    offsets.into_iter().map(|offset| (f64::from(word(report, offset)) / 32767.0).clamp(-1.0, 1.0)).collect()
}
fn buttons(report: &[u8], map: &Buttons) -> Vec<bool> {
    map.iter().map(|at| bit(report, *at)).collect()
}

fn decode(model: Model, report: &[u8]) -> Report {
    match model {
        Model::Deck | Model::Controller2015 => {
            if report.len() != 64 || report[..2] != [1, 0] {
                return Report::Other;
            }
            match (model, report[2]) {
                (Model::Deck, 9) if report[3] == 64 => Report::State(Sample {
                    system_menu: bit(report, (9, 5)) || bit(report, (14, 2)),
                    buttons: buttons(report, &DECK),
                    axes: axes(report, [48, 50, 52, 54]),
                }),
                (Model::Controller2015, 1) => {
                    let mut axes = axes(report, [16, 18, 20, 22]);
                    // The left pad and the stick share two values: this bit says they are the pad's.
                    if bit(report, (10, 3)) {
                        axes[..2].fill(0.0);
                    }
                    Report::State(Sample {
                        system_menu: bit(report, (9, 5)),
                        buttons: buttons(report, &CONTROLLER_2015),
                        axes,
                    })
                }
                (Model::Controller2015, 3) if report[4] == 1 => Report::Disconnected,
                _ => Report::Other,
            }
        }
        // Numbered reports. 0x42 is the wired and receiver state, 0x45 Bluetooth's and 0x47 a newer
        // firmware's; they are the same up to the trackpads, past everything read here.
        Model::Controller2026 => match report {
            [0x42 | 0x45 | 0x47, ..] if report.len() >= 18 => {
                let mut buttons = buttons(report, &CONTROLLER_2026);
                buttons[6] |= word(report, 6) >= TRIGGER_PRESSED;
                buttons[7] |= word(report, 8) >= TRIGGER_PRESSED;
                Report::State(Sample {
                    system_menu: bit(report, (4, 0)) || bit(report, (2, 4)),
                    buttons,
                    axes: axes(report, [10, 12, 14, 16]),
                })
            }
            [0x46 | 0x79, 1, ..] => Report::Disconnected,
            _ => Report::Other,
        },
    }
}

/// The controller a hidraw device's `uevent` describes, if it is one read here. Never a keyboard,
/// mouse or receiver-management interface of the same product.
fn model_of(uevent: &str) -> Option<Model> {
    let field = |name: &str| uevent.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
    let mut id = field("HID_ID")?.split(':').map(|part| u32::from_str_radix(part, 16).ok());
    let (Some(Some(bus)), Some(Some(0x28de)), Some(Some(product))) = (id.next(), id.next(), id.next()) else {
        return None;
    };
    let interface = || field("HID_PHYS")?.rsplit_once("/input")?.1.parse::<u32>().ok();
    const USB: u32 = 3;
    match (bus, product) {
        (USB, 0x1205) => (interface()? == 2).then_some(Model::Deck),
        // By cable, one interface; over Bluetooth, one device.
        (_, 0x1302 | 0x1303) => Some(Model::Controller2026),
        // The Puck and a Steam Machine's receiver: one interface for each of four controllers.
        (USB, 0x1304 | 0x1305) => (2..=5).contains(&interface()?).then_some(Model::Controller2026),
        (USB, 0x1102) => (interface()? == 2).then_some(Model::Controller2015),
        (USB, 0x1142) => (1..=4).contains(&interface()?).then_some(Model::Controller2015),
        // The 2015 controller over Bluetooth packs its reports differently: Steam's pad serves it.
        _ => None,
    }
}

struct Device {
    /// `hidraw3`.
    node: OsString,
    model: Model,
    file: File,
    sample: Option<Sample>,
    received: Option<Instant>,
    /// The first state was recorded for the diagnostics log.
    noted: bool,
}

impl Device {
    /// How long a state holds without another report. The Deck sends hundreds a second; the
    /// others may send little while nothing changes, and normally say when they disconnect.
    fn patience(&self) -> Duration {
        match self.model {
            Model::Deck => Duration::from_millis(250),
            _ => Duration::from_secs(10),
        }
    }

    fn live(&self) -> Option<&Sample> {
        self.received.filter(|time| time.elapsed() < self.patience()).and(self.sample.as_ref())
    }

    /// Reads what has arrived; false once the device is gone.
    fn read(&mut self, record: bool) -> bool {
        let mut report = [0; 128];
        // Bound work even if reports arrive faster than this polling loop.
        for _ in 0..256 {
            match self.file.read(&mut report) {
                Ok(0) => return false,
                Ok(size) => match decode(self.model, &report[..size]) {
                    Report::State(sample) => {
                        self.sample = Some(sample);
                        self.received = Some(Instant::now());
                        if record && !std::mem::replace(&mut self.noted, true) {
                            note(&self.node, self.model, &format!("reading (report {:#04x})", report[0]));
                        }
                    }
                    Report::Disconnected => {
                        self.sample = None;
                        self.received = None;
                    }
                    Report::Other => {}
                },
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return false,
            }
        }
        true
    }
}

/// For the diagnostics log: which of these controllers was found, and whether it could be read.
fn note(node: &OsStr, model: Model, status: &str) {
    crate::debug_report::record_now(serde_json::json!({
        "check": "steam-hid", "device": node.to_string_lossy(), "model": format!("{model:?}"), "status": status,
    }));
}

/// One connected controller, as `Reader::pads` lists them.
pub struct Pad {
    /// Tells controllers apart while they stay connected.
    pub key: String,
    /// The name Settings shows.
    pub name: &'static str,
    /// The `source` of its entry in the `gamepad` event.
    pub source: &'static str,
    pub sample: Sample,
}

pub struct Reader {
    devices: Vec<Device>,
    scan: Instant,
    /// Read outside Gaming Mode too, and keep the diagnostics log (`with_desktop`).
    desktop: bool,
    /// Devices already recorded as unreadable.
    refused: Vec<OsString>,
}

impl Reader {
    /// Gaming Mode only (the input watchdogs).
    pub fn new() -> Self {
        Self { devices: Vec::new(), scan: Instant::now(), desktop: false, refused: Vec::new() }
    }

    /// A reader that also works in Desktop Mode (the controller thread, `gamepad.rs`). There
    /// Steam's Desktop layout turns the buttons into keys and the trackpad into a mouse, and its
    /// virtual pad reports nothing while a desktop window has focus, so the controller's own
    /// report is the only place the back buttons can be read.
    pub fn with_desktop() -> Self {
        Self { desktop: true, ..Self::new() }
    }

    pub fn connected(&self) -> bool {
        self.devices.iter().any(|device| device.live().is_some())
    }

    /// The Steam or Quick Access button is down on any of them.
    pub fn system_menu(&self) -> bool {
        self.devices.iter().filter_map(Device::live).any(|sample| sample.system_menu)
    }

    /// Whether any button is down on any of them; None while none can be read.
    pub fn held(&self) -> Option<bool> {
        self.connected().then(|| self.devices.iter().filter_map(Device::live).any(|s| s.buttons.contains(&true)))
    }

    /// The controllers being read, the Deck's own first.
    pub fn pads(&self) -> Vec<Pad> {
        self.devices
            .iter()
            .filter_map(|device| {
                let sample = device.live()?.clone();
                let (name, source) = match device.model {
                    Model::Deck => ("Steam Deck physical controller", "steam-deck-hidraw"),
                    Model::Controller2026 => ("Steam Controller", "steam-controller-hidraw"),
                    Model::Controller2015 => ("Steam Controller (2015)", "steam-controller-hidraw"),
                };
                Some(Pad { key: device.node.to_string_lossy().into_owned(), name, source, sample })
            })
            .collect()
    }

    /// Reads what every controller has sent since the last call.
    pub fn poll(&mut self) {
        if Instant::now() >= self.scan {
            self.rescan(super::gamescope::active());
            // Sooner while there is nothing to read.
            self.scan = Instant::now() + Duration::from_secs(if self.devices.is_empty() { 1 } else { 3 });
        }
        let record = self.desktop;
        self.devices.retain_mut(|device| device.read(record));
    }

    /// Opens the controllers that have connected; in Gaming Mode (`gaming`) Steam always runs.
    fn rescan(&mut self, gaming: bool) {
        if !gaming && !self.desktop {
            self.devices.clear();
            return;
        }
        let mut found = Vec::new();
        for entry in fs::read_dir("/sys/class/hidraw").into_iter().flatten().flatten() {
            let model = fs::read_to_string(entry.path().join("device/uevent")).ok().as_deref().and_then(model_of);
            found.extend(model.map(|model| (entry.file_name(), model)));
        }
        if !gaming {
            // While anything has a Steam Controller's hidraw device open, Linux's own driver takes
            // that controller's gamepad away from every other program (hid-steam.c). Steam
            // opening it has already done so; without Steam, opening it here would take the
            // controller from the game, and gilrs reads the back buttons from Linux's gamepad.
            let deck = crate::steam_library::is_steam_deck();
            let others = found.iter().any(|(_, model)| *model != Model::Deck);
            let steam = if others { super::steam_input::open_controllers() } else { Vec::new() };
            found.retain(|(node, model)| match model {
                Model::Deck => deck,
                _ => steam.contains(&Path::new("/dev").join(node)),
            });
        }
        self.devices.retain(|device| found.iter().any(|(node, model)| *node == device.node && *model == device.model));
        self.refused.retain(|refused| found.iter().any(|(node, _)| node == refused));
        for (node, model) in found {
            if self.devices.iter().any(|device| device.node == node) {
                continue;
            }
            let path = Path::new("/dev").join(&node);
            match OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path) {
                Ok(file) => self.devices.push(Device { node, model, file, sample: None, received: None, noted: false }),
                Err(error) => {
                    if self.desktop && !self.refused.contains(&node) {
                        note(&node, model, &format!("cannot be opened: {error}"));
                        self.refused.push(node);
                    }
                }
            }
        }
        self.devices.sort_by(|a, b| (a.model != Model::Deck, &a.node).cmp(&(b.model != Model::Deck, &b.node)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(model: Model, report: &[u8]) -> Sample {
        match decode(model, report) {
            Report::State(sample) => sample,
            other => panic!("{model:?}: not a state: {other:?}"),
        }
    }
    fn report(model: Model) -> Vec<u8> {
        let mut r = vec![0; if model == Model::Controller2026 { 46 } else { 64 }];
        match model {
            Model::Deck => r[..4].copy_from_slice(&[1, 0, 9, 64]),
            Model::Controller2015 => r[..4].copy_from_slice(&[1, 0, 1, 60]),
            Model::Controller2026 => r[0] = 0x45,
        }
        r
    }

    #[test]
    fn steam_and_quick_access_request_system_handoff() {
        for (model, at) in [
            (Model::Deck, (9, 5)),
            (Model::Deck, (14, 2)),
            (Model::Controller2026, (4, 0)),
            (Model::Controller2026, (2, 4)),
            (Model::Controller2015, (9, 5)),
        ] {
            let mut r = report(model);
            assert!(!state(model, &r).system_menu);
            r[at.0] |= 1 << at.1;
            assert!(state(model, &r).system_menu, "{model:?} {at:?}");
        }
        // Quick Access is not one of the buttons that can be bound.
        let mut r = report(Model::Controller2026);
        r[2] = 1 << 4;
        assert!(!state(Model::Controller2026, &r).buttons.contains(&true));
    }

    #[test]
    fn rejects_truncated_and_other_report_types() {
        for model in [Model::Deck, Model::Controller2015] {
            for length in 0..64 {
                assert_eq!(decode(model, &report(model)[..length]), Report::Other);
            }
        }
        for length in 0..18 {
            assert_eq!(decode(Model::Controller2026, &report(Model::Controller2026)[..length]), Report::Other);
        }
        assert_eq!(decode(Model::Deck, &report(Model::Controller2015)), Report::Other);
        assert_eq!(decode(Model::Controller2015, &report(Model::Deck)), Report::Other);
        let mut r = report(Model::Deck);
        r[3] = 63;
        assert_eq!(decode(Model::Deck, &r), Report::Other);
        let mut battery = report(Model::Controller2026);
        battery[0] = 0x43;
        assert_eq!(decode(Model::Controller2026, &battery), Report::Other);
    }

    #[test]
    fn a_receiver_says_when_its_controller_is_gone() {
        assert_eq!(decode(Model::Controller2026, &[0x79, 1]), Report::Disconnected);
        assert_eq!(decode(Model::Controller2026, &[0x46, 1]), Report::Disconnected);
        assert_eq!(decode(Model::Controller2026, &[0x79, 2]), Report::Other);
        let mut r = report(Model::Controller2015);
        (r[2], r[4]) = (3, 1);
        assert_eq!(decode(Model::Controller2015, &r), Report::Disconnected);
        r[4] = 2;
        assert_eq!(decode(Model::Controller2015, &r), Report::Other);
    }

    #[test]
    fn physical_buttons_match_standard_order_and_release() {
        for (model, map) in
            [(Model::Deck, DECK), (Model::Controller2026, CONTROLLER_2026), (Model::Controller2015, CONTROLLER_2015)]
        {
            for (index, &(offset, bit)) in map.iter().enumerate().filter(|(_, at)| **at != NONE) {
                let mut r = report(model);
                r[offset] |= 1 << bit;
                let buttons = state(model, &r).buttons;
                assert_eq!(buttons.len(), 23);
                assert_eq!(buttons.iter().position(|b| *b), Some(index), "{model:?}");
                assert_eq!(buttons.iter().filter(|b| **b).count(), 1, "{model:?} {index}");
            }
            assert!(!state(model, &report(model)).buttons.contains(&true));
        }
    }

    /// The 2026 controller's back buttons by the masks SDL names them with, in each state report.
    #[test]
    fn the_steam_controllers_back_buttons_are_themselves() {
        for id in [0x42, 0x45, 0x47] {
            for (mask, index) in [(0x0002_0000_u32, 17), (0x80, 18), (0x0004_0000, 19), (0x100, 20)] {
                let mut r = report(Model::Controller2026);
                r[0] = id;
                r[2..6].copy_from_slice(&mask.to_le_bytes());
                assert_eq!(state(Model::Controller2026, &r).buttons.iter().position(|b| *b), Some(index));
            }
        }
    }

    #[test]
    fn a_half_pulled_trigger_is_pressed() {
        let mut r = report(Model::Controller2026);
        r[6..8].copy_from_slice(&20000_i16.to_le_bytes());
        r[8..10].copy_from_slice(&9000_i16.to_le_bytes());
        let buttons = state(Model::Controller2026, &r).buttons;
        assert!(buttons[6] && !buttons[7]);
    }

    #[test]
    fn sticks_preserve_up_and_bound_signed_extremes() {
        for (model, first) in [(Model::Deck, 48), (Model::Controller2026, 10), (Model::Controller2015, 16)] {
            let mut r = report(model);
            for (offset, value) in [(0, i16::MIN), (2, i16::MAX), (4, 0), (6, -16384)] {
                r[first + offset..first + offset + 2].copy_from_slice(&value.to_le_bytes());
            }
            let axes = state(model, &r).axes;
            assert_eq!(axes[..3], [-1.0, 1.0, 0.0], "{model:?}");
            assert!((axes[3] + 0.5).abs() < 0.001);
        }
    }

    #[test]
    fn a_touch_on_the_2015_left_pad_is_not_the_stick() {
        let mut r = report(Model::Controller2015);
        r[16..18].copy_from_slice(&30000_i16.to_le_bytes());
        assert!(state(Model::Controller2015, &r).axes[0] > 0.9);
        r[10] = 1 << 3;
        assert_eq!(state(Model::Controller2015, &r).axes[0], 0.0);
    }

    #[test]
    fn only_controller_interfaces_are_read() {
        let uevent = |id: &str, phys: &str| format!("DRIVER=hid-steam\nHID_ID={id}\nHID_NAME=Valve\nHID_PHYS={phys}\n");
        let model = |id: &str, phys: &str| model_of(&uevent(id, phys));
        let usb = "usb-0000:04:00.4-3/input";
        assert_eq!(model("0003:000028DE:00001205", &format!("{usb}2")), Some(Model::Deck));
        assert_eq!(model("0003:000028DE:00001205", &format!("{usb}0")), None);
        assert_eq!(model("0005:000028DE:00001303", "aa:bb:cc:dd:ee:ff"), Some(Model::Controller2026));
        assert_eq!(model("0003:000028DE:00001302", &format!("{usb}0")), Some(Model::Controller2026));
        assert_eq!(model("0003:000028DE:00001304", &format!("{usb}5")), Some(Model::Controller2026));
        assert_eq!(model("0003:000028DE:00001304", &format!("{usb}6")), None);
        assert_eq!(model("0003:000028DE:00001142", &format!("{usb}1")), Some(Model::Controller2015));
        assert_eq!(model("0003:000028DE:00001142", &format!("{usb}0")), None);
        assert_eq!(model("0003:0000054C:00000CE6", &format!("{usb}2")), None);
        assert_eq!(model_of("DRIVER=hid-generic\n"), None);
    }

    /// Prints what a connected controller sends for ten seconds, real or made by
    /// scripts/steam-deck/virtual-steam-controller.py, and expects its four back buttons:
    /// `cargo test --bin kimochi -- --ignored --nocapture reads_a_connected_controller`.
    #[test]
    #[ignore = "needs a connected Steam Controller or Steam Deck whose back buttons are pressed"]
    fn reads_a_connected_controller() {
        let mut reader = Reader::new();
        let end = Instant::now() + Duration::from_secs(10);
        let (mut seen, mut last) = (std::collections::BTreeSet::new(), Vec::new());
        while Instant::now() < end && !(17..21).all(|index| seen.contains(&index)) {
            reader.rescan(true);
            reader.devices.retain_mut(|device| device.read(false));
            for pad in reader.pads() {
                let held: Vec<usize> = (0..23).filter(|index| pad.sample.buttons[*index]).collect();
                seen.extend(held.iter().copied());
                if held != last {
                    println!("{} ({}): {held:?} {:.2?}", pad.name, pad.key, pad.sample.axes);
                    last = held;
                }
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        assert!((17..21).all(|index| seen.contains(&index)), "back buttons seen: {seen:?}");
    }
}
