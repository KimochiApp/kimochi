//! Nintendo Switch Pro Controllers read straight from their HID reports on macOS (`gamepad::start`).
//!
//! macOS's own controller service (`gamecontrollerd`) switches the pad to its full report, 0x30,
//! as soon as it connects, and the pad's HID descriptor does not describe what is in it. gilrs reads
//! the values the descriptor names, so it gets nothing over Bluetooth, where 0x30 is an opaque
//! block, and noise over USB, where the descriptor puts buttons 1 to 8 on the report's counter
//! byte. The bytes themselves are the same on both, and are read here. macOS lets several
//! readers share the pad, and nothing is ever written to it.
use super::slots::{active_slot, sources, Source};
use super::{
    by_letter, letter_order, RawEventLog, Tick, NINTENDO, NINTENDO_LAYOUT, RAW_AXIS_SHOWN, RAW_BUTTON_EVENTS, STANDARD,
};
use objc2_core_foundation::{kCFRunLoopDefaultMode, CFDictionary, CFNumber, CFRetained, CFRunLoop, CFString, CFType};
use objc2_io_kit::{
    kIOHIDOptionsTypeNone, kIOHIDProductIDKey, kIOHIDTransportKey, kIOHIDVendorIDKey, kIOReturnSuccess, IOHIDDevice,
    IOHIDManager, IOHIDReportType, IOReturn,
};
use serde_json::{json, Value};
use std::ffi::{c_void, CStr};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, MutexGuard};

pub const BACKEND: &str = "switch-hid";

const PRO_CONTROLLER: u16 = 0x2009;
/// What gilrs's mapping calls it. The pad's own name can be one its owner gave it.
const NAME: &str = "Nintendo Switch Pro Controller";

/// The pad's names for the buttons, by the index they bind as: `STANDARD`'s order, with the face
/// buttons by letter (`by_letter`).
const NAMES: [&str; STANDARD.len()] = [
    "A",
    "B",
    "X",
    "Y",
    "L",
    "R",
    "ZL",
    "ZR",
    "Minus",
    "Plus",
    "LStick",
    "RStick",
    "DPadUp",
    "DPadDown",
    "DPadLeft",
    "DPadRight",
    "Home",
];
const STICKS: [(&str, &str); 4] =
    [("LX", "LeftStickX"), ("LY", "LeftStickY"), ("RX", "RightStickX"), ("RY", "RightStickY")];

/// The middle of a stick axis, which sends 12 bits.
const MIDDLE: u16 = 0x800;
/// How far from its centre a stick gets, at least: pads differ, to about 1,700.
const REACH: f64 = 1400.0;
/// A stick this near the middle can be at rest: pads rest up to a few hundred away from it.
const REST_RANGE: u16 = 400;
/// It is at rest once it has stayed within `REST_JITTER` for `REST_REPORTS` reports in a row
/// (about a third of a second).
const REST_JITTER: u16 = 24;
const REST_REPORTS: u32 = 24;

/// One input report, whichever form it came in.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Report {
    /// By position, in `STANDARD`'s order.
    buttons: [bool; STANDARD.len()],
    /// Left x, left y, right x, right y: 12 bits, y up.
    sticks: [u16; 4],
    /// The full report, sent all the time. The simple one is sent only when something changes.
    full: bool,
}

impl Report {
    const REST: Report = Report { buttons: [false; STANDARD.len()], sticks: [MIDDLE; 4], full: false };

    /// Reads an input report, its report id first, as macOS passes it.
    fn parse(report: &[u8]) -> Option<Report> {
        let bit = |byte: u8, bit: u8| byte & (1 << bit) != 0;
        match report.first()? {
            // The full report, and the ones that carry the same start: a reply to a command
            // (0x21) and full reports with more after them. A counter, the battery, the buttons,
            // then each stick packed in three bytes.
            0x21 | 0x30..=0x33 => {
                let data = report.get(3..12)?;
                let [right, middle, left] = [data[0], data[1], data[2]];
                let stick = |at: usize| {
                    let [a, b, c] = [data[at], data[at + 1], data[at + 2]].map(u16::from);
                    [a | (b & 0x0f) << 8, b >> 4 | c << 4]
                };
                let ([lx, ly], [rx, ry]) = (stick(3), stick(6));
                Some(Report {
                    buttons: [
                        bit(right, 2),
                        bit(right, 3),
                        bit(right, 0),
                        bit(right, 1),
                        bit(left, 6),
                        bit(right, 6),
                        bit(left, 7),
                        bit(right, 7),
                        bit(middle, 0),
                        bit(middle, 1),
                        bit(middle, 3),
                        bit(middle, 2),
                        bit(left, 1),
                        bit(left, 0),
                        bit(left, 3),
                        bit(left, 2),
                        bit(middle, 4),
                    ],
                    sticks: [lx, ly, rx, ry],
                    full: true,
                })
            }
            // Bluetooth before anything asked for the full report: buttons, a hat, then 16 bits
            // an axis, y down.
            0x3f => {
                let data = report.get(1..12)?;
                let [face, system, hat] = [data[0], data[1], data[2]];
                let axis = |at: usize| u16::from_le_bytes([data[at], data[at + 1]]);
                let mut buttons = [false; STANDARD.len()];
                for (index, down) in buttons[..8].iter_mut().enumerate() {
                    *down = face & (1 << index) != 0;
                }
                for (index, down) in buttons[8..12].iter_mut().enumerate() {
                    *down = system & (1 << index) != 0;
                }
                // 0 is up, counting clockwise in eighths; 8 is released.
                buttons[12] = matches!(hat, 7 | 0 | 1);
                buttons[13] = matches!(hat, 3..=5);
                buttons[14] = matches!(hat, 5..=7);
                buttons[15] = matches!(hat, 1..=3);
                buttons[16] = bit(system, 4);
                Some(Report {
                    buttons,
                    sticks: [axis(3) >> 4, !axis(5) >> 4, axis(7) >> 4, !axis(9) >> 4],
                    full: false,
                })
            }
            _ => None,
        }
    }
}

/// Finds where one stick rests, from full reports: the pad keeps its calibration in its own memory,
/// and reading that means writing to it.
#[derive(Clone, Copy)]
struct Rest {
    centre: Option<[u16; 2]>,
    from: [u16; 2],
    still: u32,
}

impl Rest {
    const UNKNOWN: Rest = Rest { centre: None, from: [MIDDLE; 2], still: 0 };

    fn note(&mut self, stick: [u16; 2]) {
        if self.centre.is_some() {
            return;
        }
        let near = |to: [u16; 2], by: u16| stick.iter().zip(to).all(|(value, to)| value.abs_diff(to) <= by);
        if !near([MIDDLE; 2], REST_RANGE) {
            self.still = 0;
        } else if self.still > 0 && near(self.from, REST_JITTER) {
            self.still += 1;
        } else {
            self.from = stick;
            self.still = 1;
        }
        if self.still >= REST_REPORTS {
            self.centre = Some(stick);
        }
    }

    fn centre(&self) -> [u16; 2] {
        self.centre.unwrap_or([MIDDLE; 2])
    }
}

/// What the pad is doing now.
#[derive(Clone, Copy, PartialEq, Debug)]
struct State {
    /// By the index they bind as (`NAMES`).
    buttons: [bool; STANDARD.len()],
    /// Left x, left y, right x, right y: -1 to 1, y positive up as gilrs reports it.
    axes: [f64; 4],
}

impl State {
    fn new(report: &Report, rests: &[Rest; 2]) -> State {
        let [left, right] = if report.full { rests.map(|rest| rest.centre()) } else { [[MIDDLE; 2]; 2] };
        let centres = [left[0], left[1], right[0], right[1]];
        let axes =
            std::array::from_fn(|i| ((f64::from(report.sticks[i]) - f64::from(centres[i])) / REACH).clamp(-1.0, 1.0));
        let mut buttons = report.buttons;
        letter_order(&mut buttons);
        State { buttons, axes }
    }

    /// The same shape as gilrs's `raw_activity`.
    fn raw_activity(&self) -> (Vec<Value>, Vec<Value>) {
        let buttons = (0..NAMES.len())
            .filter(|index| self.buttons[*index])
            .map(|index| json!({ "code": NAMES[index], "standard": index }))
            .collect();
        let axes = self
            .axes
            .iter()
            .zip(STICKS)
            .filter(|(value, _)| value.abs() >= f64::from(RAW_AXIS_SHOWN))
            .map(|(value, (code, name))| json!({ "code": code, "name": name, "value": (value * 2.0).round() / 2.0 }))
            .collect();
        (buttons, axes)
    }
}

/// The lowest button down now that was not before.
fn newly_pressed(before: &[bool], now: &[bool]) -> Option<usize> {
    now.iter().zip(before).position(|(now, before)| *now && !before)
}

/// One connected pad, as the HID thread keeps it.
#[derive(Clone)]
struct Pad {
    /// Tells this connection from every other, for as long as Kimochi runs.
    id: u64,
    /// The `IOHIDDevice`'s address, only ever compared.
    device: usize,
    bluetooth: bool,
    report: Report,
    rests: [Rest; 2],
}

impl Pad {
    fn new(id: u64, device: usize, bluetooth: bool) -> Pad {
        Pad { id, device, bluetooth, report: Report::REST, rests: [Rest::UNKNOWN; 2] }
    }

    fn take(&mut self, bytes: &[u8]) {
        let Some(report) = Report::parse(bytes) else { return };
        if report.full {
            let [lx, ly, rx, ry] = report.sticks;
            self.rests[0].note([lx, ly]);
            self.rests[1].note([rx, ry]);
        }
        self.report = report;
    }

    fn state(&self) -> State {
        State::new(&self.report, &self.rests)
    }
}

/// The pads connected now, in the order they connected, and the id the next one gets.
#[derive(Default)]
struct Pads {
    list: Vec<Pad>,
    next: u64,
}

type Shared = Mutex<Pads>;

fn lock(pads: &Shared) -> MutexGuard<'_, Pads> {
    pads.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn key(name: &CStr) -> CFRetained<CFString> {
    CFString::from_str(name.to_str().unwrap_or_default())
}

unsafe extern "C-unwind" fn connected(context: *mut c_void, _: IOReturn, _: *mut c_void, device: NonNull<IOHIDDevice>) {
    // SAFETY: `context` is the `Shared` that `watch` keeps for as long as its run loop runs, and
    // IOKit passes a live device.
    let (pads, hid) = unsafe { (&*context.cast::<Shared>(), device.as_ref()) };
    let transport = hid.property(&key(kIOHIDTransportKey)).and_then(|value| value.downcast::<CFString>().ok());
    let bluetooth = transport.is_some_and(|transport| transport.to_string().starts_with("Bluetooth"));
    let mut pads = lock(pads);
    let (id, device) = (pads.next, device.as_ptr() as usize);
    pads.next += 1;
    pads.list.retain(|pad| pad.device != device);
    pads.list.push(Pad::new(id, device, bluetooth));
}

unsafe extern "C-unwind" fn removed(context: *mut c_void, _: IOReturn, _: *mut c_void, device: NonNull<IOHIDDevice>) {
    // SAFETY: as in `connected`.
    let pads = unsafe { &*context.cast::<Shared>() };
    lock(pads).list.retain(|pad| pad.device != device.as_ptr() as usize);
}

unsafe extern "C-unwind" fn reported(
    context: *mut c_void,
    result: IOReturn,
    device: *mut c_void,
    _: IOHIDReportType,
    _: u32,
    report: NonNull<u8>,
    len: isize,
) {
    if result != kIOReturnSuccess {
        return;
    }
    // SAFETY: as in `connected`; IOKit passes `len` readable bytes, the report id first.
    let (pads, bytes) = unsafe {
        (&*context.cast::<Shared>(), std::slice::from_raw_parts(report.as_ptr(), usize::try_from(len).unwrap_or(0)))
    };
    if let Some(pad) = lock(pads).list.iter_mut().find(|pad| pad.device == device as usize) {
        pad.take(bytes);
    }
}

/// Keeps `pads` current on this thread, which never returns while the pads can be watched.
fn watch(pads: Arc<Shared>) {
    let manager = IOHIDManager::new(None, kIOHIDOptionsTypeNone);
    let (vendor, product) = (CFNumber::new_i32(NINTENDO.into()), CFNumber::new_i32(PRO_CONTROLLER.into()));
    let matching = CFDictionary::<CFString, CFType>::from_slices(
        &[&*key(kIOHIDVendorIDKey), &*key(kIOHIDProductIDKey)],
        &[vendor.as_ref(), product.as_ref()],
    );
    let Some(run_loop) = CFRunLoop::current() else { return };
    let context = Arc::as_ptr(&pads).cast_mut().cast::<c_void>();
    // SAFETY: the dictionary holds the types these keys take, the callbacks match their
    // signatures and run on this thread's run loop, and `pads` outlives that loop.
    let opened = unsafe {
        manager.set_device_matching(Some(matching.as_opaque()));
        manager.register_device_matching_callback(Some(connected), context);
        manager.register_device_removal_callback(Some(removed), context);
        manager.register_input_report_callback(Some(reported), context);
        manager.schedule_with_run_loop(&run_loop, kCFRunLoopDefaultMode.unwrap());
        manager.open(kIOHIDOptionsTypeNone)
    };
    if opened != kIOReturnSuccess {
        // No pads are found then, and gilrs keeps them.
        crate::debug_report::record_now(json!({
            "check": "gamepad-backend",
            "level": "ERROR",
            "target": BACKEND,
            "message": format!("IOHIDManagerOpen: {opened:#x}"),
        }));
    }
    CFRunLoop::run();
}

pub struct Reader {
    shared: Arc<Shared>,
    /// Each pad's buttons at the last tick, by id, to find presses.
    seen: Vec<(u64, [bool; STANDARD.len()])>,
    /// The pads whose first press was recorded.
    first_press: Vec<u64>,
    /// The pad a button was last pressed on: the active one while no primary is chosen.
    last_pressed: Option<u64>,
    traced: u32,
}

impl Reader {
    pub fn start() -> Reader {
        let shared = Arc::new(Shared::default());
        let pads = shared.clone();
        let _ = std::thread::Builder::new().name("switch-hid".into()).spawn(move || watch(pads));
        Reader { shared, seen: Vec::new(), first_press: Vec::new(), last_pressed: None, traced: 0 }
    }

    /// Whether a Switch Pro Controller is being read.
    pub fn connected(&self) -> bool {
        !lock(&self.shared).list.is_empty()
    }

    /// Whether a gilrs event is from a pad read here. Those are noise: over USB they never stop,
    /// and would keep taking the reading from the controller really in use.
    pub fn reads(&self, gilrs: &gilrs::Gilrs, event: &gilrs::Event) -> bool {
        super::pad_ids(&gilrs.gamepad(event.id)) == (Some(NINTENDO), Some(PRO_CONTROLLER)) && self.connected()
    }

    pub fn read(
        &mut self,
        gilrs: &gilrs::Gilrs,
        raw: &mut RawEventLog,
        preferred: Option<usize>,
        logged: &mut Option<Vec<String>>,
    ) -> Tick {
        let hid = lock(&self.shared).list.clone();
        let states: Vec<State> = hid.iter().map(Pad::state).collect();
        let pads: Vec<_> = gilrs.gamepads().collect();
        let slots =
            sources(pads.iter().map(|(_, pad)| super::pad_ids(pad)), NINTENDO, &vec![PRO_CONTROLLER; hid.len()]);
        let mut pending: Vec<(usize, Value, bool)> = Vec::new();
        for (index, &source) in slots.iter().enumerate() {
            let Source::Hid(i) = source else { continue };
            let (id, now) = (hid[i].id, states[i].buttons);
            let before = self.seen.iter().find(|(seen, _)| *seen == id).map_or([false; STANDARD.len()], |(_, b)| *b);
            if let Some(button) = newly_pressed(&before, &now) {
                self.last_pressed = Some(id);
                raw.last_pressed = None;
                if !self.first_press.contains(&id) {
                    self.first_press.push(id);
                    let record = json!({
                        "check": "gamepad-first-press",
                        "pad": index,
                        "name": NAME,
                        "button": format!("{:?}", STANDARD[by_letter(button)]),
                        "code": NAMES[button],
                        "standardIndex": button,
                        "mapping": "Driver",
                    });
                    pending.push((index, record, true));
                }
            }
            if before != now && crate::debug_report::verbose() {
                crate::debug_report::count("gamepad-button-event");
                if self.traced < RAW_BUTTON_EVENTS {
                    self.traced += 1;
                    let record = json!({
                        "check": "gamepad-raw",
                        "event": "ButtonsChanged",
                        "pad": index,
                        "name": NAME,
                        "standardPressed": (0..now.len()).filter(|i| now[*i]).collect::<Vec<_>>(),
                        "last": self.traced == RAW_BUTTON_EVENTS,
                    });
                    pending.push((index, record, false));
                }
            }
        }
        self.seen = hid.iter().zip(&states).map(|(pad, state)| (pad.id, state.buttons)).collect();
        // A press on another controller takes over from the last one here.
        let last_gilrs = raw
            .last_pressed
            .and_then(|id| pads.iter().position(|(pad, _)| *pad == id))
            .map(Source::Gilrs)
            .filter(|source| slots.contains(source));
        if last_gilrs.is_some() {
            self.last_pressed = None;
        }
        let last_hid = self.last_pressed.and_then(|id| hid.iter().position(|pad| pad.id == id)).map(Source::Hid);
        let active = active_slot(&slots, preferred, last_gilrs.or(last_hid));
        let selected = active.map(|index| slots[index]);
        let mut tick = Tick::empty(match selected {
            Some(Source::Gilrs(_)) => super::BACKEND,
            _ => BACKEND,
        });
        let names = slots
            .iter()
            .map(|source| match *source {
                Source::Gilrs(i) => pads[i].1.name().to_owned(),
                Source::Hid(_) => NAME.to_owned(),
            })
            .collect();
        super::log_pads(logged, names, tick.backend, || {
            slots
                .iter()
                .enumerate()
                .map(|(index, source)| match *source {
                    Source::Gilrs(i) => super::describe_pad(index, &pads[i].1),
                    Source::Hid(i) => json!({ "index": index, "name": NAME, "connected": true,
                        "bus": if hid[i].bluetooth { "bluetooth" } else { "usb" } }),
                })
                .collect()
        });
        tick.devices = slots
            .iter()
            .enumerate()
            .map(|(index, source)| match *source {
                Source::Gilrs(i) => super::gilrs_device(index, &pads[i].1, raw),
                Source::Hid(i) => {
                    let (buttons, axes) = states[i].raw_activity();
                    json!({
                        "index": index,
                        "id": NAME,
                        "layout": NINTENDO_LAYOUT,
                        "connected": true,
                        "mapping": "standard",
                        "buttons": NAMES.len(),
                        "axes": 4,
                        "timestamp": 0,
                        "name": NAME,
                        "mappingSource": "Driver",
                        "vendor": format!("{NINTENDO:04x}"),
                        "product": format!("{PRO_CONTROLLER:04x}"),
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
        tick.active = active;
        let mut active_gilrs = None;
        match selected {
            Some(Source::Gilrs(i)) => {
                super::read_gilrs_state(&mut tick, &pads[i].1);
                active_gilrs = Some(pads[i].0);
            }
            Some(Source::Hid(i)) => {
                tick.buttons = states[i].buttons.to_vec();
                tick.axes = states[i].axes.to_vec();
            }
            None => {}
        }
        raw.flush(Some(active_gilrs));
        tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gilrs::Button;

    /// A full report with these button bytes and 12-bit stick values.
    fn full(counter: u8, buttons: [u8; 3], sticks: [u16; 4]) -> Vec<u8> {
        let mut report = vec![0x30, counter, 0x8e];
        report.extend(buttons);
        for [x, y] in [[sticks[0], sticks[1]], [sticks[2], sticks[3]]] {
            report.extend([x as u8, (x >> 8) as u8 | (y << 4) as u8, (y >> 4) as u8]);
        }
        report.resize(64, 0);
        report
    }

    fn pressed(report: &[u8]) -> Vec<Button> {
        let buttons = Report::parse(report).unwrap().buttons;
        STANDARD.into_iter().zip(buttons).filter(|(_, down)| *down).map(|(button, _)| button).collect()
    }

    #[test]
    fn reads_every_button_of_the_full_report() {
        use Button::*;
        let expected: [(usize, u8, Button); 17] = [
            (0, 0x01, West),
            (0, 0x02, North),
            (0, 0x04, South),
            (0, 0x08, East),
            (0, 0x40, RightTrigger),
            (0, 0x80, RightTrigger2),
            (1, 0x01, Select),
            (1, 0x02, Start),
            (1, 0x04, RightThumb),
            (1, 0x08, LeftThumb),
            (1, 0x10, Mode),
            (2, 0x01, DPadDown),
            (2, 0x02, DPadUp),
            (2, 0x04, DPadRight),
            (2, 0x08, DPadLeft),
            (2, 0x40, LeftTrigger),
            (2, 0x80, LeftTrigger2),
        ];
        for (byte, bits, button) in expected {
            let mut buttons = [0; 3];
            buttons[byte] = bits;
            assert_eq!(pressed(&full(0, buttons, [MIDDLE; 4])), [button]);
        }
        // Side buttons, Capture and the charging grip's bit are not standard buttons.
        assert_eq!(pressed(&full(0, [0x30, 0xe0, 0x30], [MIDDLE; 4])), []);
    }

    #[test]
    fn the_counter_and_battery_are_not_buttons() {
        // The report in the bug: gilrs lit a different set of buttons for every counter value.
        for counter in 0..=255 {
            let mut report = full(counter, [0; 3], [MIDDLE; 4]);
            report[2] = counter;
            assert_eq!(pressed(&report), []);
        }
    }

    #[test]
    fn reads_the_simple_bluetooth_report() {
        use Button::*;
        let simple = |face: u8, system: u8, hat: u8| [0x3f, face, system, hat, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80];
        assert_eq!(pressed(&simple(0, 0, 8)), []);
        assert_eq!(
            pressed(&simple(0xff, 0, 8)),
            [South, East, West, North, LeftTrigger, RightTrigger, LeftTrigger2, RightTrigger2]
        );
        assert_eq!(pressed(&simple(0, 0x3f, 8)), [Select, Start, LeftThumb, RightThumb, Mode]);
        let hats: [&[Button]; 8] = [
            &[DPadUp],
            &[DPadUp, DPadRight],
            &[DPadRight],
            &[DPadDown, DPadRight],
            &[DPadDown],
            &[DPadDown, DPadLeft],
            &[DPadLeft],
            &[DPadUp, DPadLeft],
        ];
        for (hat, buttons) in (0..).zip(hats) {
            assert_eq!(pressed(&simple(0, 0, hat)), buttons);
        }
        // Left stick up and right: y counts down in this report.
        let mut pad = Pad::new(0, 0, true);
        pad.take(&[0x3f, 0, 0, 8, 0xff, 0xff, 0, 0, 0, 0x80, 0, 0x80]);
        let [lx, ly, rx, ry] = pad.state().axes;
        assert_eq!((lx, ly), (1.0, 1.0));
        assert!(rx.abs() < 0.01 && ry.abs() < 0.01);
    }

    #[test]
    fn unpacks_the_sticks_and_scales_them() {
        let sticks = [0x123, 0x456, 0x789, 0xabc];
        assert_eq!(Report::parse(&full(0, [0; 3], sticks)).unwrap().sticks, sticks);
        let mut pad = Pad::new(0, 0, false);
        pad.take(&full(0, [0; 3], [MIDDLE + 1500, MIDDLE - 1500, MIDDLE, MIDDLE + 700]));
        assert_eq!(pad.state().axes, [1.0, -1.0, 0.0, 0.5]);
    }

    #[test]
    fn learns_where_a_stick_rests_only_while_it_is_still() {
        let mut pad = Pad::new(0, 0, false);
        // Passing the middle is not resting, nor is being held far from it.
        for step in 0..60 {
            pad.take(&full(0, [0; 3], [1700 + step * 12, MIDDLE, 3400, MIDDLE]));
        }
        assert!(pad.rests.iter().all(|rest| rest.centre.is_none()));
        // Let go: both rest off the middle, with some jitter.
        for step in 0..REST_REPORTS as u16 {
            pad.take(&full(0, [0; 3], [2200 + step % 3, 1900, 1950, 2150]));
        }
        assert!(pad.state().axes.iter().all(|value| value.abs() < 0.01));
        // And it stays there once known.
        for _ in 0..100 {
            pad.take(&full(0, [0; 3], [2300, 1900, 1950, 2150]));
        }
        assert!(pad.state().axes[0] > 0.05);
    }

    #[test]
    fn a_command_reply_reads_like_the_full_report_and_others_are_ignored() {
        let mut reply = full(0, [0x08, 0, 0], [MIDDLE; 4]);
        reply[0] = 0x21;
        assert_eq!(pressed(&reply), [Button::East]);
        assert_eq!(Report::parse(&[0x81, 1, 0, 3]), None);
        assert_eq!(Report::parse(&[]), None);
        assert_eq!(Report::parse(&[0x30, 1, 2, 3]), None);
        assert_eq!(Report::parse(&[0x3f, 1, 2]), None);
        // An unreadable report leaves the last state alone.
        let mut pad = Pad::new(0, 0, false);
        pad.take(&reply);
        pad.take(&[0x81, 1]);
        assert!(pad.state().buttons[0]);
    }

    #[test]
    fn each_face_button_binds_and_reads_as_the_letter_printed_on_it() {
        // The full report's bits: Y, X, B, A.
        for (bits, name, index) in [(0x08, "A", 0), (0x04, "B", 1), (0x02, "X", 2), (0x01, "Y", 3)] {
            let mut pad = Pad::new(0, 0, false);
            pad.take(&full(0, [bits, 0, 0], [MIDDLE; 4]));
            assert_eq!(newly_pressed(&[false; 17], &pad.state().buttons), Some(index));
            assert_eq!(pad.state().raw_activity().0, [json!({ "code": name, "standard": index })]);
        }
    }

    #[test]
    fn switching_to_the_full_report_does_not_repeat_a_held_press() {
        let mut pad = Pad::new(0, 0, true);
        pad.take(&[0x3f, 0x02, 0, 8, 0, 0x80, 0, 0x80, 0, 0x80, 0, 0x80]);
        let before = pad.state().buttons;
        assert_eq!(newly_pressed(&[false; 17], &before), Some(0));
        pad.take(&full(7, [0x08, 0, 0], [MIDDLE; 4]));
        assert_eq!(newly_pressed(&before, &pad.state().buttons), None);
    }

    #[test]
    fn replaces_the_gilrs_copy_and_keeps_other_controllers() {
        use Source::{Gilrs, Hid};
        let xbox = (Some(0x045e), Some(0x0b13));
        let pro = (Some(NINTENDO), Some(PRO_CONTROLLER));
        let slots = sources([xbox, pro].into_iter(), NINTENDO, &[PRO_CONTROLLER]);
        assert_eq!(slots, [Gilrs(0), Hid(0)]);
        assert_eq!(active_slot(&slots, None, Some(Gilrs(0))), Some(0));
        assert_eq!(active_slot(&slots, None, Some(Hid(0))), Some(1));
        assert_eq!(active_slot(&slots, Some(0), Some(Hid(0))), Some(0));
        // Seen here before gilrs lists it.
        assert_eq!(sources([xbox].into_iter(), NINTENDO, &[PRO_CONTROLLER]), [Gilrs(0), Hid(0)]);
    }
}
