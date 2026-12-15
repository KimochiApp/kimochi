//! DualSense controllers read straight from their HID reports on Windows (`gamepad::start`).
//!
//! Windows.Gaming.Input, which gilrs reads with, only understands the report a DualSense sends
//! before anything switches it to its full report: over Bluetooth, Steam Input (and other
//! remappers, and many games) switch the pad to report 0x31, which the pad's HID descriptor does
//! not describe, so Windows.Gaming.Input lists the controller and never sees a press. Windows.Gaming
//! .Input also delivers nothing while another app (the game) is in front. Reading the reports here
//! works in both of the pad's modes, over USB and Bluetooth, whichever window has focus, and beside
//! Steam: Windows lets several readers share a HID controller.
use super::{pick_active, RawEventLog, Tick, RAW_AXIS_SHOWN, RAW_BUTTON_EVENTS, STANDARD};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

pub const BACKEND: &str = "dualsense-hid";

/// `GUID_DEVINTERFACE_HID`.
const HID_INTERFACE: GUID = GUID::from_u128(0x4d1e55b2_f16f_11cf_88cb_001111000030);
const SONY: u16 = 0x054c;
/// DualSense and DualSense Edge: the same reports.
const PRODUCTS: [(u16, &str); 2] = [(0x0ce6, "DualSense"), (0x0df2, "DualSense Edge")];
/// How often the HID controllers are listed again, to find one that has connected.
const RESCAN: Duration = Duration::from_secs(1);

/// The pad's names for the buttons, by button index: the standard 17 (`STANDARD`), the Steam
/// Deck's six extras (never on a DualSense), then the touchpad click and the mic button.
const NAMES: [&str; 25] = [
    "Cross",
    "Circle",
    "Square",
    "Triangle",
    "L1",
    "R1",
    "L2",
    "R2",
    "Create",
    "Options",
    "L3",
    "R3",
    "DPadUp",
    "DPadDown",
    "DPadLeft",
    "DPadRight",
    "PS",
    "",
    "",
    "",
    "",
    "",
    "",
    "Touchpad",
    "Mic",
];
/// Where the touchpad click and the mic button go: after the Steam Deck's extras, which the
/// overlay already names by index 17 to 22 (ui/pad-layout.js).
const TOUCHPAD: usize = 23;
const MIC: usize = 24;
const STICKS: [(&str, &str); 4] =
    [("LX", "LeftStickX"), ("LY", "LeftStickY"), ("RX", "RightStickX"), ("RY", "RightStickY")];
const TRIGGERS: [(&str, &str); 2] = [("L2", "LeftZ"), ("R2", "RightZ")];

/// One input report, whichever form it came in.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct State {
    /// Left x, left y, right x, right y as the pad sends them: 0 to 255, 128 at rest, y down.
    sticks: [u8; 4],
    triggers: [u8; 2],
    /// Hat (low nibble), □ ✕ ○ △; L1 R1 L2 R2 Create Options L3 R3; PS, touchpad, mute.
    buttons: [u8; 3],
}

impl State {
    /// Reads an input report, its report id first, as `ReadFile` returns it. Windows pads every
    /// report to the longest the pad declares, so only the bus tells USB's 0x01 from Bluetooth's.
    fn parse(report: &[u8], bluetooth: bool) -> Option<State> {
        let at = |offset: usize, len: usize| report.get(offset..offset + len);
        match report.first()? {
            // USB and the full Bluetooth report (0x31, one byte longer at the front): sticks,
            // triggers, a counter, then the buttons.
            0x01 if !bluetooth => Self::full(at(1, 10)?),
            0x31 => Self::full(at(2, 10)?),
            // Bluetooth before anything asked for the full report: sticks, buttons, triggers.
            0x01 => {
                let short = at(1, 9)?;
                Some(State {
                    sticks: [short[0], short[1], short[2], short[3]],
                    // The rest of the byte is a counter: this report has no mic button.
                    buttons: [short[4], short[5], short[6] & 0x03],
                    triggers: [short[7], short[8]],
                })
            }
            _ => None,
        }
    }

    fn full(data: &[u8]) -> Option<State> {
        Some(State {
            sticks: [data[0], data[1], data[2], data[3]],
            triggers: [data[4], data[5]],
            buttons: [data[7], data[8], data[9]],
        })
    }

    fn standard(&self) -> [bool; 17] {
        let [face, shoulders, system] = self.buttons;
        let hat = face & 0x0f;
        // 0 is up, counting clockwise in eighths; 8 is released.
        let up = matches!(hat, 7 | 0 | 1);
        let right = matches!(hat, 1..=3);
        let down = matches!(hat, 3..=5);
        let left = matches!(hat, 5..=7);
        let bit = |byte: u8, bit: u8| byte & (1 << bit) != 0;
        [
            bit(face, 5),
            bit(face, 6),
            bit(face, 4),
            bit(face, 7),
            bit(shoulders, 0),
            bit(shoulders, 1),
            bit(shoulders, 2),
            bit(shoulders, 3),
            bit(shoulders, 4),
            bit(shoulders, 5),
            bit(shoulders, 6),
            bit(shoulders, 7),
            up,
            down,
            left,
            right,
            bit(system, 0),
        ]
    }

    /// Every button by index: the standard 17, then the touchpad click and the mic button.
    fn pressed(&self) -> Vec<bool> {
        let system = self.buttons[2];
        let mut pressed = self.standard().to_vec();
        pressed.resize(NAMES.len(), false);
        pressed[TOUCHPAD] = system & 0x02 != 0;
        pressed[MIC] = system & 0x04 != 0;
        pressed
    }

    /// -1 to 1, y positive up as gilrs and XInput report it.
    fn axes(&self) -> [f64; 4] {
        let scale = |value: u8| ((f64::from(value) - 127.5) / 127.5).clamp(-1.0, 1.0);
        let [lx, ly, rx, ry] = self.sticks;
        [scale(lx), -scale(ly), scale(rx), -scale(ry)]
    }

    /// The same shape as gilrs's `raw_activity`, as the XInput reader gives it.
    fn raw_activity(&self) -> (Vec<Value>, Vec<Value>) {
        let buttons = self
            .pressed()
            .iter()
            .enumerate()
            .filter(|(_, pressed)| **pressed)
            .map(|(index, _)| json!({ "code": NAMES[index], "standard": index }))
            .collect();
        let half = |value: f64| (value * 2.0).round() / 2.0;
        let shown = |value: &f64| value.abs() >= f64::from(RAW_AXIS_SHOWN);
        let sticks = self.axes().into_iter().zip(STICKS);
        let triggers = self.triggers.map(|value| f64::from(value) / 255.0).into_iter().zip(TRIGGERS);
        let axes = sticks
            .chain(triggers)
            .filter(|(value, _)| shown(value))
            .map(|(value, (code, name))| json!({ "code": code, "name": name, "value": half(value) }))
            .collect();
        (buttons, axes)
    }
}

/// The lowest button down now that was not before.
fn newly_pressed(before: Option<&State>, now: &State) -> Option<usize> {
    let before = before.map(State::pressed).unwrap_or_else(|| vec![false; NAMES.len()]);
    now.pressed().iter().zip(before).position(|(now, before)| *now && !before)
}

/// Whether a HID interface path is a Bluetooth one (the HID-over-Bluetooth service's GUID).
fn is_bluetooth(path: &str) -> bool {
    path.to_ascii_lowercase().contains("{00001124-")
}

/// The model a HID interface path names, if it is a DualSense: USB paths carry `vid_054c&pid_0ce6`,
/// Bluetooth ones `vid&0002054c_pid&0ce6`.
fn model(path: &str) -> Option<&'static (u16, &'static str)> {
    let path = path.to_ascii_lowercase();
    let vid = path.contains(&format!("vid_{SONY:04x}")) || path.contains(&format!("vid&0002{SONY:04x}"));
    vid.then(|| {
        PRODUCTS
            .iter()
            .find(|(pid, _)| path.contains(&format!("pid_{pid:04x}")) || path.contains(&format!("pid&{pid:04x}")))
    })
    .flatten()
}

/// The present HID interfaces' paths.
fn hid_paths() -> Vec<String> {
    let mut len = 0u32;
    // SAFETY: `len` is a valid out pointer and the GUID outlives the call.
    let sized = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut len,
            &HID_INTERFACE,
            PCWSTR::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if sized != CR_SUCCESS || len == 0 {
        return Vec::new();
    }
    let mut buffer = vec![0u16; len as usize];
    // SAFETY: `buffer` holds the `len` characters the size call asked for.
    let listed = unsafe {
        CM_Get_Device_Interface_ListW(&HID_INTERFACE, PCWSTR::null(), &mut buffer, CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
    };
    if listed != CR_SUCCESS {
        return Vec::new();
    }
    buffer.split(|c| *c == 0).filter(|path| !path.is_empty()).map(String::from_utf16_lossy).collect()
}

/// One DualSense, read by its own thread: `ReadFile` waits for the next report.
struct Pad {
    path: String,
    /// Product id and name.
    model: &'static (u16, &'static str),
    /// The last report read, none before the first.
    latest: Arc<Mutex<Option<State>>>,
    /// Cleared when reading fails: the pad went away.
    alive: Arc<AtomicBool>,
    /// The state the last tick saw, to find presses.
    seen: Option<State>,
    first_press: bool,
}

impl Pad {
    fn open(path: String, model: &'static (u16, &'static str)) -> Option<Pad> {
        let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated path that outlives the call.
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .ok()?;
        let bluetooth = is_bluetooth(&path);
        let latest = Arc::new(Mutex::new(None));
        let alive = Arc::new(AtomicBool::new(true));
        let (into, flag) = (latest.clone(), alive.clone());
        // A HANDLE is a pointer: send its value.
        let raw = handle.0 as isize;
        std::thread::Builder::new()
            .name("dualsense-hid".into())
            .spawn(move || {
                let handle = HANDLE(raw as *mut _);
                let mut report = [0u8; 128];
                loop {
                    let mut read = 0u32;
                    // SAFETY: `report` and `read` outlive this synchronous read.
                    if unsafe { ReadFile(handle, Some(&mut report), Some(&mut read), None) }.is_err() {
                        break;
                    }
                    if let Some(state) = State::parse(&report[..read as usize], bluetooth) {
                        *into.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);
                    }
                }
                flag.store(false, Ordering::SeqCst);
                // SAFETY: this thread is the handle's only owner.
                let _ = unsafe { CloseHandle(handle) };
            })
            .ok()?;
        Some(Pad { path, model, latest, alive, seen: None, first_press: false })
    }

    fn name(&self) -> String {
        format!("{} Wireless Controller", self.model.1)
    }

    fn state(&self) -> State {
        self.latest.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or(State {
            sticks: [128; 4],
            buttons: [8, 0, 0],
            ..State::default()
        })
    }
}

/// Keep the positions Settings uses for the primary controller. Replace each Windows.Gaming.Input
/// copy in place, at most once per HID pad. A pad only visible through HID goes at the end.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Gilrs(usize),
    Hid(usize),
}

fn sources(gilrs: impl Iterator<Item = (Option<u16>, Option<u16>)>, products: &[u16]) -> Vec<Source> {
    let mut used = vec![false; products.len()];
    let mut slots = Vec::new();
    for (index, ids) in gilrs.enumerate() {
        let hid = products.iter().enumerate().position(|(i, &product)| !used[i] && ids == (Some(SONY), Some(product)));
        slots.push(if let Some(i) = hid {
            used[i] = true;
            Source::Hid(i)
        } else {
            Source::Gilrs(index)
        });
    }
    slots.extend((0..used.len()).filter(|&i| !used[i]).map(Source::Hid));
    slots
}

fn active_slot(slots: &[Source], preferred: Option<usize>, last: Option<Source>) -> Option<usize> {
    let index = last.and_then(|source| slots.iter().position(|s| *s == source));
    pick_active(preferred, slots.len(), index)
}

#[derive(Default)]
pub struct Reader {
    pads: Vec<Pad>,
    scanned: Option<Instant>,
    /// The path a button was last pressed on: the active pad while no primary is chosen.
    last_pressed: Option<String>,
    traced: u32,
}

impl Reader {
    /// Lists the HID controllers again once `RESCAN` has passed, opening each new DualSense and
    /// forgetting the ones whose reading stopped.
    pub fn rescan(&mut self) {
        self.pads.retain(|pad| pad.alive.load(Ordering::SeqCst));
        if self.scanned.is_some_and(|at| at.elapsed() < RESCAN) {
            return;
        }
        self.scanned = Some(Instant::now());
        for path in hid_paths() {
            let Some(model) = model(&path) else { continue };
            if self.pads.iter().any(|pad| pad.path.eq_ignore_ascii_case(&path)) {
                continue;
            }
            if let Some(pad) = Pad::open(path, model) {
                self.pads.push(pad);
            }
        }
        self.pads.sort_by(|a, b| a.path.cmp(&b.path));
    }

    /// Whether a DualSense is being read.
    pub fn connected(&self) -> bool {
        !self.pads.is_empty()
    }

    pub fn read(
        &mut self,
        gilrs: Option<&gilrs::Gilrs>,
        raw: &mut RawEventLog,
        preferred: Option<usize>,
        logged: &mut Option<Vec<String>>,
    ) -> Tick {
        let pads: Vec<_> = gilrs.into_iter().flat_map(|g| g.gamepads()).collect();
        let products: Vec<_> = self.pads.iter().map(|p| p.model.0).collect();
        let slots = sources(pads.iter().map(|(_, p)| (p.vendor_id(), p.product_id())), &products);
        let mut pending: Vec<(usize, Value, bool)> = Vec::new();
        let states: Vec<State> = self.pads.iter().map(Pad::state).collect();
        for (index, &source) in slots.iter().enumerate() {
            let Source::Hid(i) = source else { continue };
            let (pad, state) = (&mut self.pads[i], &states[i]);
            let before = pad.seen.replace(*state);
            if let Some(button) = newly_pressed(before.as_ref(), state) {
                self.last_pressed = Some(pad.path.clone());
                raw.last_pressed = None;
                if !std::mem::replace(&mut pad.first_press, true) {
                    pending.push((
                        index,
                        json!({
                            "check": "gamepad-first-press",
                            "pad": index,
                            "name": pad.name(),
                            "button": STANDARD.get(button).map_or(NAMES[button].to_owned(), |b| format!("{b:?}")),
                            "code": NAMES[button],
                            "standardIndex": button,
                            "mapping": "Driver",
                        }),
                        true,
                    ));
                }
            }
            let changed = before.is_none_or(|before| before.pressed() != state.pressed());
            if changed && crate::debug_report::verbose() {
                crate::debug_report::count("gamepad-button-event");
                if self.traced < RAW_BUTTON_EVENTS {
                    self.traced += 1;
                    let held = state.pressed();
                    pending.push((
                        index,
                        json!({
                            "check": "gamepad-raw",
                            "event": "ButtonsChanged",
                            "pad": index,
                            "name": pad.name(),
                            "standardPressed": (0..held.len()).filter(|i| held[*i]).collect::<Vec<_>>(),
                            "last": self.traced == RAW_BUTTON_EVENTS,
                        }),
                        false,
                    ));
                }
            }
        }
        // A mirrored WGI event must not steal activity from the HID reader.
        let last_gilrs = raw
            .last_pressed
            .and_then(|id| pads.iter().position(|(pad, _)| *pad == id))
            .map(Source::Gilrs)
            .filter(|source| slots.contains(source));
        if last_gilrs.is_some() {
            self.last_pressed = None;
        }
        let last_hid =
            self.last_pressed.as_ref().and_then(|path| self.pads.iter().position(|p| &p.path == path)).map(Source::Hid);
        let active = active_slot(&slots, preferred, last_gilrs.or(last_hid));
        let selected = active.map(|index| slots[index]);
        let backend = match selected {
            Some(Source::Gilrs(_)) => super::BACKEND,
            _ => BACKEND,
        };
        let names = slots
            .iter()
            .map(|source| match *source {
                Source::Gilrs(i) => pads[i].1.name().to_owned(),
                Source::Hid(i) => self.pads[i].name(),
            })
            .collect();
        super::log_pads(logged, names, backend, || {
            slots
                .iter()
                .enumerate()
                .map(|(index, source)| match *source {
                    Source::Gilrs(i) => super::describe_pad(index, &pads[i].1),
                    Source::Hid(i) => {
                        let pad = &self.pads[i];
                        json!({ "index": index, "name": pad.name(), "connected": true,
                        "bus": if is_bluetooth(&pad.path) { "bluetooth" } else { "usb" } })
                    }
                })
                .collect()
        });
        let devices = slots
            .iter()
            .enumerate()
            .map(|(index, source)| match *source {
                Source::Gilrs(i) => super::gilrs_device(index, &pads[i].1, raw),
                Source::Hid(i) => {
                    let pad = &self.pads[i];
                    let name = pad.name();
                    let (buttons, axes) = states[i].raw_activity();
                    json!({
                        "index": index,
                        "id": name,
                        "connected": true,
                        "mapping": "standard",
                        "buttons": NAMES.len(),
                        "axes": 4,
                        "timestamp": 0,
                        "name": name,
                        "mappingSource": "Driver",
                        "vendor": format!("{SONY:04x}"),
                        "product": format!("{:04x}", pad.model.0),
                        "rawButtons": buttons,
                        "rawAxes": axes,
                    })
                }
            })
            .collect();
        for (index, mut record, always) in pending {
            record["active"] = json!(active == Some(index));
            if always {
                crate::debug_report::record_now(record);
            } else {
                crate::debug_report::trace_now(record);
            }
        }
        let mut tick = Tick::empty(backend);
        tick.devices = devices;
        tick.active = active;
        let active_gilrs = match selected {
            Some(Source::Gilrs(i)) => {
                super::read_gilrs_state(&mut tick, &pads[i].1);
                Some(pads[i].0)
            }
            Some(Source::Hid(i)) => {
                tick.buttons = states[i].pressed();
                tick.axes = states[i].axes().to_vec();
                None
            }
            None => None,
        };
        raw.flush(Some(active_gilrs));
        tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gilrs::Button;

    #[test]
    fn mixed_controllers_keep_the_primary_and_follow_presses_without_one() {
        use Source::{Gilrs, Hid};
        let ds4 = (Some(SONY), Some(0x09cc));
        let ds5 = (Some(SONY), Some(0x0ce6));
        // The same primary before and after WGI notices the new HID controller.
        for wgi in [vec![ds4], vec![ds4, ds5]] {
            let slots = sources(wgi.into_iter(), &[0x0ce6]);
            assert_eq!(slots, [Gilrs(0), Hid(0)]);
            assert_eq!(active_slot(&slots, Some(0), Some(Hid(0))), Some(0));
            assert_eq!(active_slot(&slots, Some(1), Some(Gilrs(0))), Some(1));
            assert_eq!(active_slot(&slots, None, Some(Hid(0))), Some(1));
            assert_eq!(active_slot(&slots, None, Some(Gilrs(0))), Some(0));
        }
        // Replacing a DualSense listed first must not renumber the DS4 either.
        let slots = sources([ds5, ds4].into_iter(), &[0x0ce6]);
        assert_eq!(slots, [Hid(0), Gilrs(1)]);
        assert_eq!(active_slot(&slots, Some(1), Some(Hid(0))), Some(1));
        assert_eq!(sources([ds4].into_iter(), &[]), [Gilrs(0)]);
    }

    #[test]
    fn matches_each_hid_pad_once_and_keeps_unmatched_controllers() {
        use Source::{Gilrs, Hid};
        let ds5 = (Some(SONY), Some(0x0ce6));
        let edge = (Some(SONY), Some(0x0df2));
        let other = (Some(0x045e), Some(0x0ce6));
        let wgi = [other, ds5, edge, ds5, (None, None)];
        assert_eq!(sources(wgi.into_iter(), &[0x0df2, 0x0ce6]), [Gilrs(0), Hid(1), Hid(0), Gilrs(3), Gilrs(4)]);
        assert_eq!(sources([ds5].into_iter(), &[0x0ce6, 0x0ce6]), [Hid(0), Hid(1)]);
    }

    #[test]
    fn switching_to_full_bluetooth_does_not_repeat_a_held_press() {
        let mut short = [0; 78];
        short[..10].copy_from_slice(&[1, 128, 128, 128, 128, 0x28, 0, 0xfc, 0, 0]);
        let before = State::parse(&short, true).unwrap();
        let mut full = [0; 78];
        full[..12].copy_from_slice(&[0x31, 0x01, 128, 128, 128, 128, 0, 0, 32, 0x28, 0, 0]);
        let after = State::parse(&full, true).unwrap();
        assert_eq!(newly_pressed(Some(&before), &after), None);
        for (bit, index) in [(2, TOUCHPAD), (4, MIC)] {
            full[11] = bit;
            let now = State::parse(&full, true).unwrap();
            assert_eq!(newly_pressed(Some(&after), &now), Some(index));
            assert_eq!(newly_pressed(Some(&now), &after), None);
            assert_eq!(State::parse(&full[1..], false).unwrap(), now);
        }
    }

    fn pressed(state: State) -> Vec<Button> {
        state.standard().iter().zip(STANDARD).filter(|(down, _)| **down).map(|(_, button)| button).collect()
    }

    #[test]
    fn reads_the_full_bluetooth_report() {
        let mut report = [0u8; 78];
        report[0] = 0x31;
        report[2..8].copy_from_slice(&[0, 255, 128, 128, 10, 200]);
        report[9] = 0x20 | 0x08; // ✕, hat released
        report[10] = 0x01 | 0x20; // L1, Options
        report[11] = 0x01; // PS
        let state = State::parse(&report, true).unwrap();
        assert_eq!(state.triggers, [10, 200]);
        assert_eq!(pressed(state), [Button::South, Button::LeftTrigger, Button::Start, Button::Mode]);
        let axes = state.axes();
        assert_eq!((axes[0], axes[1]), (-1.0, -1.0));
    }

    #[test]
    fn reads_the_usb_report() {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        report[1..5].copy_from_slice(&[128, 0, 128, 128]);
        report[8] = 0x80 | 0x02; // △, hat right
        let state = State::parse(&report, false).unwrap();
        assert_eq!(pressed(state), [Button::North, Button::DPadRight]);
        assert_eq!(state.axes()[1], 1.0);
    }

    #[test]
    fn reads_the_short_bluetooth_report() {
        // Padded with zeros to the 0x31 report's length, as Windows returns it.
        let mut report = [0u8; 78];
        report[..10].copy_from_slice(&[0x01, 128, 128, 128, 128, 0x40 | 0x05, 0x02, 0x00, 0, 255]);
        let state = State::parse(&report, true).unwrap();
        assert_eq!(state.triggers, [0, 255]);
        assert_eq!(pressed(state), [Button::East, Button::RightTrigger, Button::DPadDown, Button::DPadLeft]);
    }

    #[test]
    fn touchpad_and_mic_follow_the_deck_extras() {
        let mut report = [0u8; 78];
        report[0] = 0x31;
        report[9] = 0x08;
        report[11] = 0x02 | 0x04;
        let state = State::parse(&report, true).unwrap();
        let held: Vec<usize> = (0..NAMES.len()).filter(|i| state.pressed()[*i]).collect();
        assert_eq!(held, [TOUCHPAD, MIC]);
        assert_eq!(newly_pressed(None, &state), Some(TOUCHPAD));
        // The short report's counter bits are not read as the mic.
        let mut short = [0u8; 78];
        short[..10].copy_from_slice(&[0x01, 128, 128, 128, 128, 0x08, 0, 0xfc, 0, 0]);
        assert!(!State::parse(&short, true).unwrap().pressed().contains(&true));
    }

    #[test]
    fn other_reports_are_ignored() {
        assert_eq!(State::parse(&[0x05, 1, 2, 3], true), None);
        assert_eq!(State::parse(&[], false), None);
        assert_eq!(State::parse(&[0x31, 0, 1], true), None);
    }

    #[test]
    fn finds_dualsense_paths_over_usb_and_bluetooth() {
        let bt = r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&0002054c_pid&0ce6#9&2d4f8894&1&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        let usb = r"\\?\HID#VID_054C&PID_0DF2&MI_03#7&1#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        let ds4 = r"\\?\HID#VID_054C&PID_09CC&MI_03#7&1#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(model(bt), Some(&(0x0ce6, "DualSense")));
        assert_eq!(model(usb), Some(&(0x0df2, "DualSense Edge")));
        assert_eq!(model(ds4), None);
        assert!(is_bluetooth(bt));
        assert!(!is_bluetooth(usb));
    }
}
