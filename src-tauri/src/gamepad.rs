//! Native gamepad polling.
//!
//! This lives in Rust rather than the webview on purpose: the whole point of the
//! feature is to fire while a *game* holds focus, and the overlay that would host a
//! browser gamepad module is deliberately unfocused and click-through — exactly the
//! condition where WebKit is least likely to report devices. Keeping it here also
//! guarantees a single owner, so one button press cannot fire two scans.
use crate::actions;
use crate::state::Shared;
use gilrs::{Button, Gilrs};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

/// W3C "standard" gamepad mapping order, so `gamepadButton` indices stored by the
/// Electron build keep pointing at the same physical buttons. A Nintendo-style pad's face
/// buttons go by their letter instead (`by_letter`).
const STANDARD: [Button; 17] = [
    Button::South,
    Button::East,
    Button::West,
    Button::North,
    Button::LeftTrigger,
    Button::RightTrigger,
    Button::LeftTrigger2,
    Button::RightTrigger2,
    Button::Select,
    Button::Start,
    Button::LeftThumb,
    Button::RightThumb,
    Button::DPadUp,
    Button::DPadDown,
    Button::DPadLeft,
    Button::DPadRight,
    Button::Mode,
];

#[cfg(windows)]
#[path = "gamepad_xinput.rs"]
mod xinput;

#[cfg(windows)]
#[path = "gamepad_dualsense.rs"]
mod dualsense;

#[cfg(target_os = "macos")]
#[path = "gamepad_switch.rs"]
mod switch_pro;

#[cfg(any(windows, target_os = "macos"))]
#[path = "gamepad_slots.rs"]
mod slots;

/// What one tick read from the controllers, whichever backend read them.
struct Tick {
    backend: &'static str,
    /// The `gamepads` of the `gamepad` event.
    devices: Vec<Value>,
    active: Option<usize>,
    /// The active controller's standard buttons and stick axes.
    buttons: Vec<bool>,
    axes: Vec<f64>,
}

impl Tick {
    /// No controller.
    fn empty(backend: &'static str) -> Self {
        Self { backend, devices: Vec::new(), active: None, buttons: vec![false; STANDARD.len()], axes: vec![0.0; 4] }
    }
}

fn new_gilrs() -> Option<Gilrs> {
    Gilrs::new()
        .inspect_err(|e| {
            crate::debug_report::record_now(json!({
                "check": "gamepad",
                "status": "unavailable",
                "detail": e.to_string(),
            }));
        })
        .ok()
}

/// How often, while gilrs reads the controllers, the poll asks whether an XInput controller has
/// connected: asking an empty XInput slot costs far more than reading a controller.
#[cfg(windows)]
const XINPUT_PROBE: Duration = Duration::from_secs(1);

pub fn start(app: &tauri::AppHandle, service: &Shared) {
    // gilrs reports a controller it cannot read (Windows.Gaming.Input's id or reading failing)
    // only through `log`, then skips it: without this a pad that is listed but never presses
    // leaves nothing behind.
    install_gilrs_log();
    let app = app.clone();
    let service = service.clone();
    std::thread::spawn(move || {
        // Windows reads an XInput controller (an Xbox pad, or anything presenting itself as one)
        // through XInput whenever one is connected, and any other controller through gilrs:
        // Windows.Gaming.Input, which gilrs reads with, can list a controller and then deliver none
        // of its presses, and delivers nothing at all while another app (the game) is in front.
        #[cfg(windows)]
        let mut xinput = xinput::any_connected().then(xinput::Reader::default);
        #[cfg(windows)]
        let mut gilrs = if xinput.is_some() { None } else { new_gilrs() };
        #[cfg(windows)]
        let mut xinput_probed = Instant::now();
        // A DualSense is read from its HID reports while no XInput controller is connected
        // (gamepad_dualsense.rs): Windows.Gaming.Input sees none of its presses once Steam Input
        // has switched it to its full Bluetooth report.
        #[cfg(windows)]
        let mut dualsense = dualsense::Reader::default();
        // A Switch Pro Controller is read from its HID reports (gamepad_switch.rs): gilrs reads
        // nothing from one over Bluetooth and noise over USB.
        #[cfg(target_os = "macos")]
        let mut switch_pro = switch_pro::Reader::start();
        // Without gilrs there is nothing to read. (On Windows the poll runs anyway: an XInput
        // controller can still connect.)
        #[cfg(not(windows))]
        let Some(gilrs) = new_gilrs() else {
            return;
        };
        #[cfg(not(windows))]
        let mut gilrs = Some(gilrs);
        #[cfg(target_os = "linux")]
        let mut direct = crate::platform::steam_hid::Reader::with_desktop();
        #[cfg(target_os = "linux")]
        let mut previous_system_menu = false;
        // Gaming Mode: which controller is in use, one read directly or another (`InUse`).
        #[cfg(target_os = "linux")]
        let mut in_use = InUse::default();
        // Whether a controller read directly drove the controller menu while it was open: only
        // then does losing it end the menu. Any other controller (a desktop pad under Bazzite's
        // Game Mode) never shows up in that reader at all.
        #[cfg(target_os = "linux")]
        let mut direct_drove_nav = false;
        // When a controller was last read directly, so a moment without its reports is not
        // taken for the controller going away (`ends_direct_navigation`).
        #[cfg(target_os = "linux")]
        let mut direct_seen: Option<Instant> = None;
        let mut previous: Vec<bool> = vec![false; STANDARD.len()];
        // The stick positions last sent in a `controller-nav` event.
        let mut reported = [(0.0, 0.0); 2];
        // The last `gamepad` event and when it went out, so an unchanged state is not resent
        // every tick to every window.
        let mut broadcast: Option<(Value, Instant)> = None;
        let mut last_tick = Instant::now();
        // The controllers last recorded as connected, so the diagnostics log names each change.
        let mut logged_pads: Option<Vec<String>> = None;
        let mut raw = RawEventLog::default();
        // The controller menu open now: when it opened, the presses it received and from
        // which controller, recorded when it closes (`controller-nav-closed`).
        let mut nav_session: Option<NavSession> = None;
        loop {
            // An XInput controller connecting hands the reading to XInput, and the last one
            // leaving hands it back to gilrs. Only one backend runs at a time: dropping gilrs
            // stops its Windows.Gaming.Input thread.
            #[cfg(windows)]
            let switch = match xinput.as_ref() {
                Some(reader) => reader.emptied(),
                None if xinput_probed.elapsed() >= XINPUT_PROBE => {
                    xinput_probed = Instant::now();
                    xinput::any_connected()
                }
                None => false,
            };
            #[cfg(windows)]
            if switch {
                if xinput.is_some() {
                    xinput = None;
                    gilrs = new_gilrs();
                    xinput_probed = Instant::now();
                } else {
                    gilrs = None;
                    xinput = Some(xinput::Reader::default());
                }
                raw = RawEventLog::default();
                logged_pads = None;
            }
            // Keep gilrs for the other controllers. Its event queue cannot wake the poll for
            // HID input, so use the XInput polling interval while a DualSense is present.
            #[cfg(windows)]
            if xinput.is_none() {
                dualsense.rescan();
            }
            let timeout = IDLE_TICK;
            #[cfg(windows)]
            let timeout = if dualsense.connected() { POLL_TICK } else { timeout };
            #[cfg(target_os = "macos")]
            let timeout = if switch_pro.connected() { POLL_TICK } else { timeout };
            if let Some(gilrs) = gilrs.as_mut() {
                // Wake as soon as input arrives rather than on a fixed frame, so a stick sweeping
                // the controller menu is reported the moment it moves. The timeout keeps hotplug
                // and settings current while nothing is pressed; MIN_TICK lets a burst of events
                // settle into one tick instead of one tick each.
                if let Some(event) = gilrs.next_event_blocking(Some(timeout)) {
                    #[cfg(target_os = "macos")]
                    let read_here = switch_pro.reads(gilrs, &event);
                    #[cfg(not(target_os = "macos"))]
                    let read_here = false;
                    if !read_here {
                        raw.note(gilrs, &event);
                    }
                }
                let since = last_tick.elapsed();
                if since < MIN_TICK {
                    std::thread::sleep(MIN_TICK - since);
                }
                last_tick = Instant::now();
                // Drain the queue so connect/disconnect and button state stay current.
                while let Some(event) = gilrs.next_event() {
                    #[cfg(target_os = "macos")]
                    if switch_pro.reads(gilrs, &event) {
                        continue;
                    }
                    raw.note(gilrs, &event);
                }
            } else {
                // XInput has no events to wait for: it is asked, as often as a controller reports.
                std::thread::sleep(POLL_TICK);
            }
            if !service.settings.get_or("gamepadSettings.enabled", true) {
                BUTTONS_HELD.store(false, Ordering::SeqCst);
                LOOKUP_HELD.store(false, Ordering::SeqCst);
                raw.flush(None);
                hand_back_when_released(&app);
                continue;
            }
            let preferred: Option<usize> = service.settings.get_or("gamepadSettings.preferredGamepadIndex", None);
            let tick = match gilrs.as_ref() {
                #[cfg(windows)]
                _ if xinput.is_none() && dualsense.connected() => {
                    dualsense.read(gilrs.as_ref(), &mut raw, preferred, &mut logged_pads)
                }
                #[cfg(target_os = "macos")]
                Some(gilrs) if switch_pro.connected() => switch_pro.read(gilrs, &mut raw, preferred, &mut logged_pads),
                Some(gilrs) => read_gilrs(gilrs, &mut raw, preferred, &mut logged_pads),
                #[cfg(windows)]
                None => match xinput.as_mut() {
                    Some(xinput) => xinput.read(preferred, &mut logged_pads),
                    None => Tick::empty(BACKEND),
                },
                #[cfg(not(windows))]
                None => Tick::empty(BACKEND),
            };
            let Tick { backend, devices, active, buttons, axes } = tick;
            // The buttons of every controller read directly, active or not: the lookup button is
            // read there too.
            #[allow(unused_mut)]
            let mut physical: Vec<Vec<bool>> = Vec::new();
            #[cfg(target_os = "linux")]
            let (devices, active, buttons, axes) = {
                direct.poll();
                let mut devices = devices;
                let mut pads = direct.pads();
                let first = devices.len();
                for pad in &pads {
                    // The standard 17, then the back buttons and trackpad clicks (steam_hid.rs).
                    devices.push(json!({"index": devices.len(), "id": pad.name, "connected": true,
                        "mapping": "standard", "buttons": pad.sample.buttons.len(),
                        "axes": 4, "timestamp": 0, "source": pad.source}));
                    physical.push(pad.sample.buttons.clone());
                }
                let gaming = crate::platform::gamescope::active();
                let chosen = if !gaming {
                    None
                } else if let Some(index) = preferred.filter(|index| *index < devices.len()) {
                    index.checked_sub(first)
                } else {
                    let states: Vec<_> = pads
                        .iter()
                        .map(|pad| (pad.key.as_str(), pad.sample.buttons.as_slice(), pad.sample.axes.as_slice()))
                        .collect();
                    in_use.pick(&states, &buttons, Instant::now())
                };
                DIRECT_LIVE.store(chosen.is_some(), Ordering::SeqCst);
                if let Some(chosen) = chosen {
                    let sample = pads.swap_remove(chosen).sample;
                    (devices, Some(first + chosen), sample.buttons, sample.axes)
                } else if !gaming && !physical.is_empty() {
                    // Desktop Mode: Steam's layout already turns the standard buttons into keys
                    // and the mouse for a desktop window, or into its virtual pad (read above) for
                    // a game, so reading them here too would act on presses twice. Only what the
                    // pad lacks is added: the back buttons and the trackpad clicks.
                    let buttons = physical.iter().fold(buttons, |buttons, pad| with_extras(buttons, pad));
                    (devices, active, buttons, axes)
                } else {
                    (devices, active, buttons, axes)
                }
            };
            #[cfg(target_os = "linux")]
            if direct.connected() {
                direct_seen = Some(Instant::now());
            }
            #[cfg(target_os = "linux")]
            if crate::platform::gamescope::active() {
                let system_menu = direct.system_menu();
                if system_menu && !previous_system_menu {
                    crate::platform::gamescope::yield_to_steam(&app);
                    set_navigation(&app, false, false);
                }
                previous_system_menu = system_menu;
            }
            BUTTONS_HELD.store(buttons.contains(&true), Ordering::SeqCst);
            let lookup: Option<usize> = service.settings.get_or("gamepadSettings.lookupButton", None);
            LOOKUP_HELD.store(!navigating() && lookup_button_held(lookup, &buttons, &physical), Ordering::SeqCst);
            hand_back_when_released(&app);
            let active_name =
                active.and_then(|index| devices.get(index)).and_then(|pad| pad["id"].as_str()).map(str::to_owned);
            match (navigating(), nav_session.take()) {
                (true, session) => nav_session = Some(session.unwrap_or_else(NavSession::start)),
                (false, Some(session)) => crate::debug_report::record_now(session.closed()),
                (false, None) => {}
            }
            // `overlayNavigation`: the overlay's controller menu or reading has the controller, so
            // a focused panel must not act on the same presses (ui/panel-controller.js). Opening
            // it brings Kimochi to the front, and the Log window can be the one with focus.
            let state = json!({
                "gamepads": devices,
                "activeGamepadIndex": active,
                "buttonStates": buttons,
                "axisStates": axes.iter().map(|value| broadcast_axis(*value)).collect::<Vec<_>>(),
                "overlayNavigation": navigating(),
                "backend": backend,
            });
            #[cfg(target_os = "linux")]
            let state = {
                let mut state = state;
                if crate::platform::gamescope::active() {
                    state["controlsInputOwner"] = json!(crate::platform::gamescope::controls_routed());
                }
                state
            };
            // Every change goes out, and the unchanged state now and then, so a window opened
            // since still learns what is connected.
            let stale = broadcast.as_ref().is_none_or(|(last, at)| {
                let since = at.elapsed();
                since >= RESEND_UNCHANGED
                    || (*last != state && (since >= STICK_TICK || last["buttonStates"] != state["buttonStates"]))
            });
            if stale {
                let _ = app.emit("gamepad", &state);
                broadcast = Some((state, Instant::now()));
            }
            // While the controller menu is open the controller drives the menu instead: the
            // overlay gets every change and nothing is dispatched, the menu's own chord
            // included (the overlay sees it pressed and closes itself).
            if navigating() {
                #[cfg(target_os = "linux")]
                {
                    direct_drove_nav |= direct_controller_live();
                    let unread = direct_seen.map_or(Duration::ZERO, |seen| seen.elapsed());
                    let ended = crate::platform::gamescope::active()
                        .then(|| ends_direct_navigation(direct_drove_nav, unread, direct.system_menu()))
                        .flatten();
                    if let Some(reason) = ended {
                        direct_drove_nav = false;
                        crate::platform::steam_input::handoff();
                        set_navigation(&app, false, false);
                        let _ = app.emit("controller-nav-cancel", json!({ "reason": reason }));
                        previous = buttons;
                        continue;
                    }
                }
                let sticks = [stick(axes[0], axes[1]), stick(axes[2], axes[3])];
                if let Some(payload) = nav_report(&previous, &buttons, &mut reported, sticks) {
                    if let Some(session) = nav_session.as_mut() {
                        session.note(&payload, active_name.as_deref());
                    }
                    let _ = app.emit("controller-nav", payload);
                }
                previous = buttons;
                continue;
            }
            reported = [(0.0, 0.0); 2];
            #[cfg(target_os = "linux")]
            {
                direct_drove_nav = false;
            }
            // Rising edge only: holding a button must not repeat the action. While Settings
            // records a binding the press is still emitted above, so it can be assigned, but
            // it does not fire whatever the button is bound to now.
            let rising = rising_edges(&buttons, &previous);
            // Pause game: B (the controller's Back, `controllerButtons.back`) pressed alone on the
            // paused game resumes it. Only here, with nothing of Kimochi's using the controller: the
            // press that closes the menu or reading began while it had the controller.
            if crate::game_pause::app::manual_pause_now() && !crate::hotkeys::suspended() {
                let back: Option<usize> = service.settings.get_or("controllerButtons.back", Some(1));
                let alone = buttons.iter().filter(|down| **down).count() == 1;
                if back.is_some_and(|back| rising.get(back) == Some(&true)) && alone {
                    crate::hotkeys::pause_escape(&app);
                    previous = buttons;
                    continue;
                }
            }
            if rising.contains(&true) && !crate::hotkeys::suspended() {
                dispatch_for_buttons(&app, &service, &buttons, &rising);
            }
            previous = buttons;
        }
    });
}

/// The gilrs backend this build reads controllers with.
const BACKEND: &str = if cfg!(windows) {
    "windows-gaming-input"
} else if cfg!(target_os = "macos") {
    "iokit"
} else {
    "evdev"
};

/// Records the connected controllers when they change. Always on disk, not only in the Debug
/// panel: which pads, and how each is read, is the first question for "listed but no button
/// lights up".
fn log_pads(logged: &mut Option<Vec<String>>, names: Vec<String>, backend: &str, pads: impl FnOnce() -> Vec<Value>) {
    if logged.as_ref() != Some(&names) {
        crate::debug_report::record_now(json!({
            "check": "gamepad",
            "connected": names,
            "backend": backend,
            "pads": pads(),
        }));
        *logged = Some(names);
    }
}

/// One tick as gilrs has it, after its events were drained into `raw`.
fn read_gilrs(
    gilrs: &Gilrs,
    raw: &mut RawEventLog,
    preferred: Option<usize>,
    logged: &mut Option<Vec<String>>,
) -> Tick {
    let pads: Vec<_> = gilrs.gamepads().collect();
    let names: Vec<String> =
        pads.iter().filter(|(_, pad)| pad.is_connected()).map(|(_, pad)| pad.name().to_owned()).collect();
    log_pads(logged, names, BACKEND, || {
        pads.iter().enumerate().map(|(index, (_, pad))| describe_pad(index, pad)).collect()
    });
    let devices: Vec<_> = pads.iter().enumerate().map(|(index, (_, pad))| gilrs_device(index, pad, raw)).collect();
    let last_pressed = raw.last_pressed.and_then(|id| pads.iter().position(|(pad, _)| *pad == id));
    let active = pick_active(preferred, pads.len(), last_pressed);
    raw.flush(Some(active.and_then(|index| pads.get(index)).map(|(id, _)| *id)));
    let mut tick = Tick::empty(BACKEND);
    if let Some((_, pad)) = active.and_then(|index| pads.get(index)) {
        read_gilrs_state(&mut tick, pad);
    }
    tick.devices = devices;
    tick.active = active;
    tick
}

fn gilrs_device(index: usize, pad: &gilrs::Gamepad, raw: &RawEventLog) -> Value {
    let mut device = json!({
        "index": index,
        "id": pad.name(),
        "connected": pad.is_connected(),
        // gilrs normalises to a standard layout, which is what the
        // stored button indices assume.
        "mapping": "standard",
        "buttons": if has_back_buttons(pad_ids(pad)) { BACK_BUTTONS.end } else { STANDARD.len() },
        "axes": 4,
        "timestamp": 0,
    });
    if nintendo_layout(pad_ids(pad)) {
        device["layout"] = json!(NINTENDO_LAYOUT);
    }
    if let (Some(device), Some(raw)) = (device.as_object_mut(), raw_activity(pad, &raw.rests).as_object()) {
        device.extend(raw.clone());
    }
    device
}

fn read_gilrs_state(tick: &mut Tick, pad: &gilrs::Gamepad) {
    tick.buttons = STANDARD.iter().map(|button| pad.is_pressed(*button)).collect();
    let ids = pad_ids(pad);
    if has_back_buttons(ids) {
        tick.buttons.resize(BACK_BUTTONS.end, false);
    }
    for (code, _) in pad.state().buttons().filter(|(_, data)| data.is_pressed()) {
        if let Some(index) = back_button(ids, code.into_u32()) {
            tick.buttons.resize(BACK_BUTTONS.end, false);
            tick.buttons[index] = true;
        }
    }
    if nintendo_layout(ids) {
        letter_order(&mut tick.buttons);
    }
    tick.axes = vec![
        f64::from(pad.value(gilrs::Axis::LeftStickX)),
        f64::from(pad.value(gilrs::Axis::LeftStickY)),
        f64::from(pad.value(gilrs::Axis::RightStickX)),
        f64::from(pad.value(gilrs::Axis::RightStickY)),
    ];
}

/// One controller as gilrs sees it, for the diagnostics log. The uuid and ids name the model,
/// never the person.
fn describe_pad(index: usize, pad: &gilrs::Gamepad) -> Value {
    json!({
        "index": index,
        "name": pad.name(),
        "osName": pad.os_name(),
        "connected": pad.is_connected(),
        "vendor": pad.vendor_id().map(|id| format!("{id:04x}")),
        "product": pad.product_id().map(|id| format!("{id:04x}")),
        "uuid": pad.uuid().iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
        "mapping": format!("{:?}", pad.mapping_source()),
        "power": format!("{:?}", pad.power_info()),
    })
}

/// The controller the poll reads, by position among the connected ones: the primary chosen in
/// Settings while it is connected, else the one a button was last pressed on, else the first.
///
/// Following the last press is what makes "listed but nothing lights up" go away when the first
/// controller in the list is a silent one: the virtual pad of Steam Input, DS4Windows or ViGEm
/// beside the real controller, a receiver, a wheel, or a keyboard that also reports a gamepad.
fn pick_active(preferred: Option<usize>, count: usize, last_pressed: Option<usize>) -> Option<usize> {
    preferred
        .filter(|index| *index < count)
        .or(last_pressed.filter(|index| *index < count))
        .or((count > 0).then_some(0))
}

/// Closer than this to where it rests (`axis_rest`), an axis is not shown as input.
const RAW_AXIS_SHOWN: f32 = 0.5;

/// What a controller is sending right now, whatever the standard layout makes of it: every button
/// held by its raw code (with the standard index it reads as, or none), and every axis pushed half
/// way from where it rests, rounded to a half so a resting stick does not resend the state. Settings shows it
/// under the button test, so a press that never reaches the standard buttons is still seen.
fn raw_activity(
    pad: &gilrs::Gamepad,
    rests: &std::collections::HashMap<(gilrs::GamepadId, gilrs::ev::Code), f32>,
) -> Value {
    use gilrs::ev::AxisOrBtn;
    let mut buttons: Vec<Value> = pad
        .state()
        .buttons()
        .filter(|(_, data)| data.is_pressed())
        .map(|(code, _)| {
            let standard = match pad.axis_or_btn_name(code) {
                Some(AxisOrBtn::Btn(button)) => button_index(pad, button, code),
                _ => back_button(pad_ids(pad), code.into_u32()),
            };
            json!({ "code": code.to_string(), "standard": standard })
        })
        .collect();
    let mut axes: Vec<Value> = pad
        .state()
        .axes()
        .filter(|(code, data)| away_from_rest(data.value(), rests.get(&(pad.id(), *code)).copied().unwrap_or(0.0)))
        .map(|(code, data)| {
            let name = match pad.axis_or_btn_name(code) {
                Some(AxisOrBtn::Axis(axis)) => Some(format!("{axis:?}")),
                Some(AxisOrBtn::Btn(button)) => Some(format!("{button:?}")),
                None => None,
            };
            json!({ "code": code.to_string(), "name": name, "value": (data.value() * 2.0).round() / 2.0 })
        })
        .collect();
    // The state is a hash map: a stable order keeps an unchanged state from looking changed.
    let by_code = |a: &Value, b: &Value| a["code"].as_str().cmp(&b["code"].as_str());
    buttons.sort_by(by_code);
    axes.sort_by(by_code);
    json!({
        "name": pad.name(),
        "mappingSource": format!("{:?}", pad.mapping_source()),
        "vendor": pad.vendor_id().map(|id| format!("{id:04x}")),
        "product": pad.product_id().map(|id| format!("{id:04x}")),
        "rawButtons": buttons,
        "rawAxes": axes,
    })
}

/// How many raw button and axis events verbose logging records one by one per run; after that
/// `vitals` only counts them.
const RAW_BUTTON_EVENTS: u32 = 40;
const RAW_AXIS_EVENTS: u32 = 10;

/// What gilrs itself delivers, before the standard layout. A pad whose presses arrive as
/// `Unknown` buttons (a mapping gilrs lacks) reads as never pressed; a pad that sends nothing at
/// all points at the backend or at something holding the controller (Steam Input, remappers).
///
/// Always: which controller was pressed last (it becomes the active one while no primary is
/// chosen), and, once per controller, its first press and its first press the standard layout
/// cannot name. Verbose: the first raw events one by one.
#[derive(Default)]
struct RawEventLog {
    buttons: u32,
    axes: u32,
    /// The controller a button Kimochi knows (`button_index`) was last pressed on.
    last_pressed: Option<gilrs::GamepadId>,
    /// When a controller with back buttons was last pressed (`echoes`).
    back_buttons_used: Option<Instant>,
    /// Records waiting for the tick to pick the controller it reads, so `active` says whether the
    /// one pressed is that one: `(controller, record, always)`, verbose traces when not `always`.
    pending: Vec<(gilrs::GamepadId, Value, bool)>,
    /// Where each axis rests (`axis_rest`), so a trigger resting at an end is not input.
    rests: std::collections::HashMap<(gilrs::GamepadId, gilrs::ev::Code), f32>,
    first_press: Vec<gilrs::GamepadId>,
    first_unmapped: Vec<gilrs::GamepadId>,
}

/// A button press as gilrs reports it: the button it was mapped to (`Unknown` when the layout has
/// no name for it) and its raw code. Axis-only D-pads and analog triggers arrive here too, turned
/// into presses by gilrs's filters and mapping.
fn pressed_button(event: &gilrs::EventType) -> Option<(Button, gilrs::ev::Code)> {
    match *event {
        gilrs::EventType::ButtonPressed(button, code) => Some((button, code)),
        _ => None,
    }
}

/// Whether a press on this pad is Steam's virtual one repeating a controller with back buttons,
/// used just now: the controller itself stays the one read, or its back buttons would only ever
/// be what Steam's layout maps them to.
fn echoes(ids: (Option<u16>, Option<u16>), back_buttons_used: Option<Instant>, now: Instant) -> bool {
    is_steam_pad(ids) && back_buttons_used.is_some_and(|at| now.saturating_duration_since(at) < STEAM_ECHO)
}

/// Where an axis rests, from the first value seen for it: a centred stick near 0, a trigger or
/// pedal at an end (gilrs scales an axis whose minimum is 0 to rest at -1).
fn axis_rest(first: f32) -> f32 {
    if first.is_finite() && first.abs() >= 0.75 {
        first.signum()
    } else {
        0.0
    }
}

/// Whether an axis is pushed far enough from its rest to show as input.
fn away_from_rest(value: f32, rest: f32) -> bool {
    value.is_finite() && (value - rest).abs() >= RAW_AXIS_SHOWN
}

impl RawEventLog {
    /// Writes what `note` held back, saying for each whether its controller is the one read this
    /// tick (`None`: nothing is read, gamepad input is off).
    fn flush(&mut self, active: Option<Option<gilrs::GamepadId>>) {
        for (id, mut value, always) in self.pending.drain(..) {
            value["active"] = match active {
                Some(active) => json!(active == Some(id)),
                None => Value::Null,
            };
            if always {
                crate::debug_report::record_now(value);
            } else {
                crate::debug_report::trace_now(value);
            }
        }
    }

    fn note(&mut self, gilrs: &Gilrs, event: &gilrs::Event) {
        use gilrs::EventType;
        if let Some((button, code)) = pressed_button(&event.event) {
            let pad = gilrs.gamepad(event.id);
            let ids = pad_ids(&pad);
            let index = button_index(&pad, button, code);
            let now = Instant::now();
            if index.is_some() && has_back_buttons(ids) {
                self.back_buttons_used = Some(now);
            }
            // Not a press the layout cannot name: a virtual pad and the real one behind it both
            // see every press, and an unmapped twin could win and nothing would fire.
            if index.is_some() && !echoes(ids, self.back_buttons_used, now) {
                self.last_pressed = Some(event.id);
            }
            let unmapped = index.is_none();
            let first = !self.first_press.contains(&event.id);
            let first_unmapped = unmapped && !self.first_unmapped.contains(&event.id);
            if first || first_unmapped {
                if first {
                    self.first_press.push(event.id);
                }
                if first_unmapped {
                    self.first_unmapped.push(event.id);
                }
                // On disk without verbose logging: whether presses arrive at all, on which
                // controller, and whether the standard layout can name them.
                // `active` is filled in once this tick has picked the controller it reads.
                self.pending.push((
                    event.id,
                    json!({
                        "check": if first { "gamepad-first-press" } else { "gamepad-unmapped-press" },
                        "pad": usize::from(event.id),
                        "name": pad.name(),
                        "button": format!("{button:?}"),
                        "code": code.to_string(),
                        "standardIndex": index,
                        "mapping": format!("{:?}", pad.mapping_source()),
                    }),
                    true,
                ));
            }
        }
        if let gilrs::EventType::AxisChanged(_, value, code) = event.event {
            self.rests.entry((event.id, code)).or_insert_with(|| axis_rest(value));
        }
        if !crate::debug_report::verbose() {
            return;
        }
        let (kind, detail) = match event.event {
            EventType::ButtonPressed(button, code)
            | EventType::ButtonRepeated(button, code)
            | EventType::ButtonReleased(button, code) => {
                ("button", json!({ "button": format!("{button:?}"), "code": code.to_string() }))
            }
            EventType::ButtonChanged(button, value, code) => {
                ("button", json!({ "button": format!("{button:?}"), "value": value, "code": code.to_string() }))
            }
            EventType::AxisChanged(axis, value, code) => {
                ("axis", json!({ "axis": format!("{axis:?}"), "value": value, "code": code.to_string() }))
            }
            _ => {
                crate::debug_report::count("gamepad-other-event");
                crate::debug_report::trace_now(json!({
                    "check": "gamepad-raw", "event": format!("{:?}", event.event), "pad": usize::from(event.id),
                }));
                return;
            }
        };
        let (budget, limit) = if kind == "button" {
            crate::debug_report::count("gamepad-button-event");
            (&mut self.buttons, RAW_BUTTON_EVENTS)
        } else {
            crate::debug_report::count("gamepad-axis-event");
            (&mut self.axes, RAW_AXIS_EVENTS)
        };
        if *budget >= limit {
            return;
        }
        *budget += 1;
        let pad = gilrs.gamepad(event.id);
        let ids = pad_ids(&pad);
        let name = format!("{:?}", event.event);
        let mut value = json!({
            "check": "gamepad-raw",
            "event": name.split('(').next().unwrap_or_default(),
            "pad": usize::from(event.id),
            "name": pad.name(),
            // What the standard layout reads right after it: empty while a button is down means
            // the press never reaches the buttons Kimochi binds.
            "standardPressed": STANDARD.iter().enumerate().filter(|(_, b)| pad.is_pressed(**b)).map(|(i, _)| lettered(ids, i)).collect::<Vec<_>>(),
        });
        if let (Some(target), Some(extra)) = (value.as_object_mut(), detail.as_object()) {
            target.extend(extra.clone());
        }
        if *budget == limit {
            value["last"] = json!(true);
        }
        // `active` (false: the controller pressed is not the one read) once the tick has picked.
        self.pending.push((event.id, value, false));
    }
}

/// Forwards gilrs's own warnings and errors to the diagnostics log; everything else is dropped.
struct GilrsLog;

impl log::Log for GilrsLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn && metadata.target().starts_with("gilrs")
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            crate::debug_report::record_now(json!({
                "check": "gamepad-backend",
                "level": record.level().as_str(),
                "target": record.target(),
                "message": record.args().to_string(),
            }));
        }
    }
    fn flush(&self) {}
}

fn install_gilrs_log() {
    static LOGGER: GilrsLog = GilrsLog;
    // Nothing else in Kimochi installs a `log` logger; if something ever does, it keeps its place.
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

/// Ordinary controls own controller actions while focused; overlay navigation is separate.
static PANEL_FOCUS: Mutex<Option<String>> = Mutex::new(None);
static PANEL_FOCUS_REVISION: AtomicU64 = AtomicU64::new(0);

/// The buttons newly down in `buttons`. One the last reading did not have (the Deck's back
/// grips, after a reading from the standard 17-button pad) was up then: left out, its press
/// was never an edge, and a shortcut on L4 could be lost.
fn rising_edges(buttons: &[bool], previous: &[bool]) -> Vec<bool> {
    buttons.iter().enumerate().map(|(index, now)| *now && !previous.get(index).copied().unwrap_or(false)).collect()
}

fn update_panel_focus(owner: &mut Option<String>, label: &str, focused: bool) -> bool {
    if focused {
        if owner.as_deref() == Some(label) {
            return false;
        }
        *owner = Some(label.to_owned());
        true
    } else if owner.as_deref() == Some(label) {
        *owner = None;
        true
    } else {
        false
    }
}

pub fn panel_focus(label: &str, focused: bool) {
    if !matches!(label, "log" | "settings" | "diagnostics" | "dictionary" | "welcome") {
        return;
    }
    let mut owner = PANEL_FOCUS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if update_panel_focus(&mut owner, label, focused) {
        PANEL_FOCUS_REVISION.fetch_add(1, Ordering::SeqCst);
    }
}

/// Whether one of Kimochi's ordinary windows (main, Settings, Diagnostics, Dictionary,
/// onboarding) has the keyboard. Never the overlay or the pop-up.
pub fn panel_focused() -> bool {
    #[cfg(target_os = "linux")]
    if crate::platform::gamescope::managed() && !crate::platform::gamescope::controls_routed() {
        return false;
    }
    PANEL_FOCUS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).is_some()
}

fn panel_action_allowed(name: &str, focused: bool) -> bool {
    !focused || name == "openControllerMenu"
}

fn delayed_scan_allowed(queued: u64, current: u64, focused: bool, navigation: bool, suspended: bool) -> bool {
    queued == current && !focused && !navigation && !suspended
}

/// The longest the poll waits for input before looking again anyway.
const IDLE_TICK: Duration = Duration::from_millis(16);
/// The shortest gap between ticks: input is picked up within this, at most 250 times a second.
const MIN_TICK: Duration = Duration::from_millis(4);
/// The gap between ticks without gilrs (XInput): a wired Xbox controller reports about this often.
/// Whether the controller in use is one read directly, right now (Linux).
#[cfg(target_os = "linux")]
static DIRECT_LIVE: AtomicBool = AtomicBool::new(false);

/// Whether the controller in use is one Kimochi reads itself (a Steam Deck's or a Steam
/// Controller), so pausing Steam's controller reader does not cut off its own input
/// (platform/linux/gamescope.rs).
#[cfg(target_os = "linux")]
pub fn direct_controller_live() -> bool {
    DIRECT_LIVE.load(Ordering::SeqCst)
}

/// How long the Deck's own controller can go unread before open navigation takes it as gone.
/// Its reports pause for up to about a second when the game is brought forward from Kimochi's
/// main window (Steam resuming and taking the controller back), which is exactly when the crop
/// editor takes it: a shorter wait closed the editor before it was drawn.
const DIRECT_GONE: Duration = Duration::from_secs(3);

/// Why open controller navigation in Gaming Mode ends now, if it does: Steam's system button is
/// held, or a controller read directly drove it and none has been read for `DIRECT_GONE`. A machine
/// without one (Bazzite on a desktop) reads its controller elsewhere and must
/// keep the menu open.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn ends_direct_navigation(drove: bool, unread: Duration, system_menu: bool) -> Option<&'static str> {
    if system_menu {
        Some("Steam system button held")
    } else if drove && unread >= DIRECT_GONE {
        Some("controller stopped reporting")
    } else {
        None
    }
}

/// How soon after a controller was last used a press on Steam's virtual pad, or on any pad gilrs
/// reads, is still taken for Steam echoing that use, not another controller being picked up.
const STEAM_ECHO: Duration = Duration::from_millis(250);

/// Pushed this far, a stick counts as its controller being used (`InUse`).
const STICK_USED: f64 = 0.5;

/// Gaming Mode: which controller the poll reads. The ones read directly (`steam_hid.rs`: a Steam
/// Deck's own, a Steam Controller) are followed as they are used; a press on the pad gilrs reads,
/// any other controller through Steam's virtual pad or its own device, while they are untouched
/// hands the reading to that pad until one of them is used again (#458). Without this the Deck,
/// reporting all the time, was always the one read, so nothing pressed on another controller
/// could be bound or fire a shortcut.
///
/// Steam's virtual pad also mirrors the presses of the ones read directly, through whatever the
/// game's layout maps them to, so a press on the pad within `STEAM_ECHO` of their use is theirs.
#[derive(Default)]
struct InUse {
    /// The pad gilrs reads, rather than `current`.
    external: bool,
    /// The one read directly that was used last.
    current: Option<String>,
    /// The ones in use at the last tick.
    used: Vec<String>,
    used_at: Option<Instant>,
    pad_previous: Vec<bool>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl InUse {
    /// Which of `direct` (key, buttons, axes) this tick reads, or None for the other pad
    /// (`pad_buttons`). The first one until something is pressed.
    fn pick(&mut self, direct: &[(&str, &[bool], &[f64])], pad_buttons: &[bool], now: Instant) -> Option<usize> {
        let used: Vec<&str> = direct
            .iter()
            .filter(|(_, buttons, axes)| buttons.contains(&true) || axes.iter().any(|v| v.abs() >= STICK_USED))
            .map(|(key, ..)| *key)
            .collect();
        // One just picked up, else the one already read, else any in use.
        let chosen = used
            .iter()
            .find(|key| !self.used.iter().any(|before| before == *key))
            .or_else(|| used.iter().find(|key| self.current.as_deref() == Some(**key)))
            .or(used.first());
        let pad_pressed = rising_edges(pad_buttons, &self.pad_previous).contains(&true);
        self.pad_previous = pad_buttons.to_vec();
        if let Some(key) = chosen {
            self.current = Some((*key).to_owned());
            self.used_at = Some(now);
            self.external = false;
        } else if pad_pressed && self.used_at.is_none_or(|at| now.saturating_duration_since(at) >= STEAM_ECHO) {
            self.external = true;
        }
        self.used = used.into_iter().map(str::to_owned).collect();
        if self.external || direct.is_empty() {
            return None;
        }
        Some(direct.iter().position(|(key, ..)| self.current.as_deref() == Some(*key)).unwrap_or(0))
    }
}

/// Where a controller's back buttons go: L4, R4, L5, R5 after the standard 17, as the Steam
/// Deck's do (`steam_hid.rs`, ui/pad-layout.js).
const BACK_BUTTONS: std::ops::Range<usize> = 17..21;
const VALVE: u16 = 0x28de;
const MICROSOFT: u16 = 0x045e;
const SONY: u16 = 0x054c;
const NINTENDO: u16 = 0x057e;

/// The pad Steam Input shows games in place of the real controller.
fn is_steam_pad(ids: (Option<u16>, Option<u16>)) -> bool {
    ids == (Some(VALVE), Some(0x11ff))
}

/// Whether this model has back buttons: Xbox Elite, DualSense Edge, Switch 2, and Valve's own as
/// Linux's driver reads them while Steam is not running.
fn has_back_buttons(ids: (Option<u16>, Option<u16>)) -> bool {
    cfg!(target_os = "linux")
        && matches!(
            ids,
            (Some(MICROSOFT), Some(0x02e3 | 0x0b00 | 0x0b05 | 0x0b22))
                | (Some(SONY), Some(0x0df2))
                | (Some(NINTENDO), Some(0x2066..=0x2069))
                | (Some(VALVE), Some(0x1102 | 0x1142 | 0x1205 | 0x1302..=0x1305))
        )
}

/// The index of a back button by the code Linux gives it. Drivers since 6.17 use the grip codes;
/// before that xpad (Xbox Elite), and hid-playstation still (DualSense Edge), use their own
/// choice of the "trigger happy" ones, which other pads use for anything.
fn back_button(ids: (Option<u16>, Option<u16>), code: u32) -> Option<usize> {
    if !cfg!(target_os = "linux") || code >> 16 != 1 {
        return None;
    }
    match (ids, code & 0xffff) {
        (_, 0x224) => Some(17),
        (_, 0x225) => Some(18),
        (_, 0x226) => Some(19),
        (_, 0x227) => Some(20),
        // Upper right, lower right, upper left, lower left.
        ((Some(MICROSOFT), _), 0x2c4) => Some(18),
        ((Some(MICROSOFT), _), 0x2c5) => Some(20),
        ((Some(MICROSOFT), _), 0x2c6) => Some(17),
        ((Some(MICROSOFT), _), 0x2c7) => Some(19),
        ((Some(SONY), Some(0x0df2)), 0x2c2) => Some(17),
        ((Some(SONY), Some(0x0df2)), 0x2c3) => Some(18),
        _ => None,
    }
}

fn pad_ids(pad: &gilrs::Gamepad) -> (Option<u16>, Option<u16>) {
    (pad.vendor_id(), pad.product_id())
}

/// The `layout` a `gamepad` device carries when its face buttons go by letter
/// (ui/pad-layout.js names the rest of its buttons from it).
const NINTENDO_LAYOUT: &str = "nintendo";

/// Whether the pad prints its letters the Nintendo way: A on the right and B below, X on top and Y
/// on the left. Only pads whose mappings are known to go by position, which `by_letter` undoes. A
/// single Joy-Con (held sideways) and the N64, Mega Drive and GameCube pads have no such diamond.
fn nintendo_layout(ids: (Option<u16>, Option<u16>)) -> bool {
    matches!(
        ids,
        // Wii U Pro, Joy-Con pair, Switch Pro, Joy-Con grip, SNES, Switch 2 Joy-Con pair, Switch 2 Pro.
        (Some(NINTENDO), Some(0x0330 | 0x2008 | 0x2009 | 0x200e | 0x2017 | 0x2068 | 0x2069))
            // Licensed Switch pads: Hori, PDP, then PowerA's two vendor ids.
            | (Some(0x0f0d), Some(0x00c1 | 0x00f6))
            | (Some(0x0e6f), Some(0x0180 | 0x0181 | 0x0184 | 0x0187..=0x0189))
            | (Some(0x20d6), Some(0xa711..=0xa714))
            | (Some(0x62dd), Some(0xa715 | 0xa716))
    )
}

/// A button's index on a Nintendo-style pad, from its index by position, and back: A and B trade
/// places, and so do X and Y. Index 0 is then the button marked A on every pad with letters, so
/// Select is A, Back is B, and a shortcut on X stays on X with an Xbox pad.
fn by_letter(index: usize) -> usize {
    if index < 4 {
        index ^ 1
    } else {
        index
    }
}

/// `by_letter` over a whole reading.
fn letter_order(buttons: &mut [bool]) {
    buttons.swap(0, 1);
    buttons.swap(2, 3);
}

/// The index a standard button binds as on this pad.
fn lettered(ids: (Option<u16>, Option<u16>), index: usize) -> usize {
    if nintendo_layout(ids) {
        by_letter(index)
    } else {
        index
    }
}

/// The index a press binds as: a standard button, else a back button.
fn button_index(pad: &gilrs::Gamepad, button: Button, code: gilrs::ev::Code) -> Option<usize> {
    let ids = pad_ids(pad);
    STANDARD
        .iter()
        .position(|b| *b == button)
        .map(|index| lettered(ids, index))
        .or_else(|| back_button(ids, code.into_u32()))
}

/// One opening of the controller menu, for the diagnostics log: a report of a menu that
/// opened but never answered shows no presses, and names the controller that was read.
struct NavSession {
    opened: Instant,
    presses: usize,
    moves: usize,
    pads: Vec<String>,
}

impl NavSession {
    fn start() -> Self {
        Self { opened: Instant::now(), presses: 0, moves: 0, pads: Vec::new() }
    }
    fn note(&mut self, report: &Value, pad: Option<&str>) {
        let pressed = report["pressed"].as_array().map_or(0, Vec::len);
        self.presses += pressed;
        if pressed == 0 {
            self.moves += 1;
        }
        if let Some(pad) = pad.filter(|pad| !self.pads.iter().any(|seen| seen == pad)) {
            self.pads.push(pad.to_owned());
        }
    }
    fn closed(self) -> Value {
        json!({
            "check": "controller-nav-closed",
            "openMs": self.opened.elapsed().as_millis() as u64,
            "presses": self.presses,
            "stickMoves": self.moves,
            "pads": self.pads,
        })
    }
}

const POLL_TICK: Duration = Duration::from_millis(8);
/// How often an unchanged `gamepad` state is sent again.
const RESEND_UNCHANGED: Duration = Duration::from_millis(500);
/// Stick movement alone goes out at most this often; a button change goes out at once.
const STICK_TICK: Duration = Duration::from_millis(16);
/// Below this a stick is at rest in `gamepad` events: the Deck's sticks jitter around zero
/// in every report (about 230 a second), which otherwise woke every window each time.
const BROADCAST_DEADZONE: f64 = 0.08;

/// A stick axis as windows see it: at rest inside the dead zone, else in steps of 0.02.
fn broadcast_axis(value: f64) -> f64 {
    if !value.is_finite() || value.abs() < BROADCAST_DEADZONE {
        0.0
    } else {
        (value * 50.0).round() / 50.0
    }
}

/// Controller navigation: the overlay's radial menu is open and the controller drives it.
static NAV: AtomicBool = AtomicBool::new(false);
/// The application that was in front when the menu took activation, to hand it back.
static NAV_RETURN: Mutex<Option<u32>> = Mutex::new(None);

/// Whether any button on the active controller was down at the last poll.
static BUTTONS_HELD: AtomicBool = AtomicBool::new(false);

/// Whether the lookup button (`gamepadSettings.lookupButton`) is held: the pointer poll then
/// reads it as the lookup key held (`overlayLookupKey`, Shift by default), so a reader with only a
/// controller (a Steam Deck's trackpad and buttons) looks words up by holding it and moving the
/// pointer. Never while the controller menu has the controller.
static LOOKUP_HELD: AtomicBool = AtomicBool::new(false);

pub fn lookup_held() -> bool {
    LOOKUP_HELD.load(Ordering::Relaxed)
}

/// The active controller's buttons with what only a controller read directly has (the back
/// buttons and trackpad clicks, `steam_hid.rs`), so they can be bound in Desktop Mode too.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn with_extras(mut buttons: Vec<bool>, direct: &[bool]) -> Vec<bool> {
    buttons.resize(buttons.len().max(direct.len()), false);
    for (index, down) in direct.iter().enumerate().skip(STANDARD.len()) {
        buttons[index] |= *down;
    }
    buttons
}

/// The lookup button is down on the active controller or on any read directly: a Steam Deck's
/// and a Steam Controller's back buttons may be only there.
fn lookup_button_held(button: Option<usize>, active: &[bool], direct: &[Vec<bool>]) -> bool {
    let Some(button) = button else { return false };
    let down = |states: &[bool]| states.get(button).copied().unwrap_or(false);
    down(active) || direct.iter().any(|states| down(states))
}
#[cfg(target_os = "windows")]
pub fn buttons_held() -> bool {
    BUTTONS_HELD.load(Ordering::SeqCst)
}
/// The application to reactivate once every button is up, and when navigation ended.
static PENDING_RETURN: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
/// The longest the game waits for its focus back while a button stays down.
const RETURN_WAIT_LIMIT: Duration = Duration::from_millis(1500);

fn pending_return() -> std::sync::MutexGuard<'static, Option<(u32, Instant)>> {
    PENDING_RETURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn reactivate(app: &tauri::AppHandle, pid: u32) {
    if !crate::game_pause::paused() {
        activate(app, pid);
        return;
    }
    // Paused by the reader (Pause game): the game is to stay paused, so it is not resumed to take its focus
    // back; Kimochi keeps the focus until the pause ends (`hand_back_after_pause`).
    if crate::game_pause::app::manual_pause_now() {
        *paused_return() = Some(pid);
        log(app, json!({ "check": "controller-nav", "handBack": "deferred: the reader paused the game", "pid": pid }));
        return;
    }
    let app = app.clone();
    // A paused game is resumed before it is activated, never after: activating a stopped app
    // waits on it (macOS Accessibility, Windows' foreground hand-off). Off the main thread.
    std::thread::spawn(move || {
        if !crate::game_pause::app::resume_before_activating("handing focus back to the game") {
            log(
                &app,
                json!({ "check": "controller-nav", "handBack": "skipped: the game is still paused", "pid": pid }),
            );
            return;
        }
        activate(&app, pid);
    });
}

#[cfg(not(target_os = "windows"))]
fn activate(app: &tauri::AppHandle, pid: u32) {
    let _ = app.run_on_main_thread(move || {
        let _ = crate::platform::activate_process(pid);
    });
}

/// The game a hand-back is under way for, or did not reach: still the one to return to if the
/// controls open again meanwhile, with the overlay in front.
#[cfg(target_os = "windows")]
static UNRETURNED: Mutex<Option<u32>> = Mutex::new(None);

#[cfg(target_os = "windows")]
fn unreturned() -> std::sync::MutexGuard<'static, Option<u32>> {
    UNRETURNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// When the foreground is looked at after a hand-back, each from the one before: the game is
/// activated again if the overlay still has it, or took it back.
#[cfg(target_os = "windows")]
const RETURN_CHECKS: [Duration; 4] =
    [Duration::from_millis(100), Duration::from_millis(150), Duration::from_millis(300), Duration::from_millis(600)];

/// Windows can refuse a foreground change, and the overlay left in front keeps the controller and
/// the keyboard from the game until the reader clicks it. So the hand-back is checked, and tried
/// again for as long as the overlay (or nothing) is in front: never over another application or
/// Kimochi's own ordinary windows, which the reader opened, nor once the controls are open again.
#[cfg(target_os = "windows")]
fn activate(app: &tauri::AppHandle, pid: u32) {
    *unreturned() = Some(pid);
    let attempt = move |app: &tauri::AppHandle| {
        let _ = app.run_on_main_thread(move || {
            if !navigating() {
                let _ = crate::platform::activate_process(pid);
            }
        });
    };
    attempt(app);
    let app = app.clone();
    std::thread::spawn(move || {
        let mut tries = 1;
        for (index, wait) in RETURN_CHECKS.iter().enumerate() {
            std::thread::sleep(*wait);
            // Opened again: that open has taken the game over from here.
            if navigating() {
                return;
            }
            if crate::platform::overlay_in_front() {
                // The mouse on a pop-up took it, and gives it back by itself.
                if crate::platform::hover_leased() {
                    break;
                }
                if index + 1 < RETURN_CHECKS.len() {
                    attempt(&app);
                    tries += 1;
                }
            } else if crate::platform::frontmost_pid() != Some(pid) {
                break;
            }
        }
        let returned = crate::platform::frontmost_pid() == Some(pid);
        if !crate::platform::overlay_in_front() {
            unreturned().take();
        }
        // The usual case says nothing.
        if !returned || tries > 1 {
            crate::debug_report::record_now(json!({
                "check": "controller-nav-return", "returned": returned, "tries": tries,
                "overlayInFront": crate::platform::overlay_in_front(),
            }));
        }
    });
}

/// The application to hand focus back to when the controls open with no other one in front: with
/// the overlay there (`overlay`), the game it was not handed back to, else the source's. With one
/// of Kimochi's ordinary windows in front, none: the reader was there, not in the game.
#[cfg(any(target_os = "windows", test))]
fn return_without_front(overlay: bool, unreturned: Option<u32>, source: Option<u32>, ours: u32) -> Option<u32> {
    if !overlay {
        return None;
    }
    unreturned.or(source).filter(|pid| *pid != ours)
}

/// The game the menu would have handed focus back to while the reader had it paused: it gets it
/// once that pause ends and the game runs again.
static PAUSED_RETURN: Mutex<Option<u32>> = Mutex::new(None);

fn paused_return() -> std::sync::MutexGuard<'static, Option<u32>> {
    PAUSED_RETURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Pause game ended and the game runs again: give it the focus the menu kept while it was paused,
/// unless the reader has gone to another application since (only while Kimochi is in front).
pub fn hand_back_after_pause(app: &tauri::AppHandle) {
    let Some(pid) = paused_return().take() else { return };
    if crate::platform::frontmost_pid() != Some(crate::flatpak::own_pid()) {
        log(app, json!({ "check": "controller-nav", "handBack": "skipped: Kimochi is not in front", "pid": pid }));
        return;
    }
    reactivate(app, pid);
}

/// Give the game its focus back once the button that closed the menu is up. Handed back while
/// B or A is still down, the game would see that button released and act on it.
fn hand_back_when_released(app: &tauri::AppHandle) {
    let mut pending = pending_return();
    let Some((pid, since)) = *pending else { return };
    // On macOS the menu's keys are global shortcuts, which a game reading the keyboard
    // directly (OpenEmu) still sees: the key that closed the menu waits too.
    #[cfg(target_os = "macos")]
    let held = BUTTONS_HELD.load(Ordering::SeqCst) || crate::platform::menu_keys_held();
    #[cfg(not(target_os = "macos"))]
    let held = BUTTONS_HELD.load(Ordering::SeqCst);
    if held && since.elapsed() < RETURN_WAIT_LIMIT {
        return;
    }
    *pending = None;
    reactivate(app, pid);
}

/// Whether any controller button was down at the last poll (game pause waits for it to come up).
pub fn any_button_held() -> bool {
    BUTTONS_HELD.load(Ordering::SeqCst)
}

/// The application controller navigation will hand focus back to (the game, while the menu has it).
pub fn returning_to() -> Option<u32> {
    *NAV_RETURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Orders game pause's navigation hold against navigation ending. The hold is sent from the main
/// thread once Kimochi has activation (`set_navigation`), so a close handled before that turn must
/// win: each open gets a generation, and its hold is sent only while that open is still the
/// current one. Both run under one lock, so a hold can never arrive after its release.
pub(crate) struct NavPauseGate(Mutex<(u64, bool)>);

impl NavPauseGate {
    pub(crate) const fn new() -> Self {
        NavPauseGate(Mutex::new((0, false)))
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, (u64, bool)> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    /// Navigation opened: the generation its hold must carry.
    pub(crate) fn open(&self) -> u64 {
        let mut state = self.lock();
        state.0 += 1;
        state.1 = true;
        state.0
    }
    /// Sends the hold (`send`) if navigation is still the open of `generation`.
    pub(crate) fn take(&self, generation: u64, send: impl FnOnce()) {
        let state = self.lock();
        if state.1 && state.0 == generation {
            send();
        }
    }
    /// Navigation ended: sends the release (`send`); holds of earlier opens are dropped.
    pub(crate) fn close(&self, send: impl FnOnce()) {
        let mut state = self.lock();
        state.0 += 1;
        state.1 = false;
        send();
    }
}

static NAV_PAUSE: NavPauseGate = NavPauseGate::new();

pub fn navigating() -> bool {
    NAV.load(Ordering::SeqCst)
}

/// Turn controller navigation on or off; the `controller_nav` command. Idempotent both ways.
///
/// On: gamepad input is reported as `controller-nav` instead of dispatching, the arrows,
/// Return and Escape arrive as `controller-key`, and — with `take_focus` — Kimochi takes
/// activation from the game so the game stops reading the same controller, with the overlay
/// made key so the keys land there. The application that was in front is remembered.
///
/// Off: all of that is undone, and the remembered application is reactivated, once no
/// controller button is down, so it never sees the release of the button that closed the menu.
///
/// Returns the remembered process id. Activation is scheduled on the main thread rather
/// than waited for, so this is safe to call from anywhere, including that thread.
pub fn set_navigation(app: &tauri::AppHandle, active: bool, take_focus: bool) -> Option<u32> {
    let mut remembered = NAV_RETURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let was = NAV.swap(active, Ordering::SeqCst);
    if active {
        // Game pause's hold for this open (sent once Kimochi has activation, below).
        let generation = NAV_PAUSE.open();
        // Reopened before the game got its focus back: it is still the one to return to.
        if let Some((pid, _)) = pending_return().take() {
            remembered.get_or_insert(pid);
        }
        // No global keys in Gaming Mode either: the overlay reads only the controller there
        // (ui/overlay.js `padOnly`), and Steam types the D-pad as arrow keys too, so a grab on
        // them took the overlay's keyboard focus at every press. The blur cancelled Hachidori's
        // lookup in flight, and the word showed nothing.
        let local_keys = {
            #[cfg(target_os = "linux")]
            {
                (!take_focus && crate::platform::gnome::eligible_popup_session())
                    || crate::platform::gamescope::active()
            }
            #[cfg(not(target_os = "linux"))]
            {
                false
            }
        };
        // Taking activation stops games that read controllers only in the foreground.
        // Keyboard navigation takes it too: Windows' low-level hook keeps the menu's keys out
        // of the game, but macOS's global shortcuts don't stop a game that reads the keyboard
        // directly (OpenEmu). (Linux decides for itself, through its callers.)
        if take_focus {
            let ours = crate::flatpak::own_pid();
            if let Some(pid) = crate::platform::frontmost_pid().filter(|pid| *pid != ours) {
                *remembered = Some(pid);
            }
            #[cfg(target_os = "windows")]
            {
                let late = unreturned().take();
                if remembered.is_none() {
                    let selection = app.state::<Shared>().selection.lock().unwrap().clone();
                    let source =
                        selection.as_deref().and_then(kimochi_capture::SourceId::parse).and_then(|id| id.pid());
                    *remembered = return_without_front(crate::platform::overlay_in_front(), late, source, ours);
                }
            }
            let handle = app.clone();
            // The overlay is what takes focus, never the main window: the menu is drawn
            // over the game, and the reader's other windows stay behind it.
            // The overlay is made key first: it is on every Space, so the activation that
            // follows finds a window of ours on the Space being shown and stays there, where
            // activating with the main window as the only candidate switched to its Space.
            let _ = app.run_on_main_thread(move || {
                let overlay = handle.get_webview_window("overlay");
                if let Some(overlay) = overlay.as_ref() {
                    let _ = crate::platform::promote_to_key(overlay);
                }
                let _ = crate::platform::activate_self(overlay.as_ref());
                if let Some(overlay) = overlay {
                    let _ = crate::platform::promote_to_key(&overlay);
                }
                // Only now, with the overlay in front: activation must never wait on a game that is
                // already suspended (Windows' foreground hand-off talks to its input thread).
                NAV_PAUSE.take(generation, || {
                    crate::game_pause::send(crate::game_pause::Input::Hold(crate::game_pause::Reason::Navigation))
                });
                #[cfg(target_os = "macos")]
                {
                    let service = handle.state::<Shared>().inner().clone();
                    crate::record(&handle, &service, json!({ "check": "controller-nav-focus", "activation": crate::platform::last_self_activation() }));
                }
            });
        }
        if !take_focus {
            NAV_PAUSE.take(generation, || {
                crate::game_pause::send(crate::game_pause::Input::Hold(crate::game_pause::Reason::Navigation))
            });
        }
        let previous = *remembered;
        // Never with NAV_RETURN held: from a background thread, registering waits for the
        // main thread, which may itself be waiting for NAV_RETURN here (a deadlock that
        // froze Gaming Mode with the overlay holding Gamescope's input).
        drop(remembered);
        if !was && !local_keys {
            if let Err(e) = crate::hotkeys::set_nav_keys(app, true) {
                log(app, json!({ "check": "controller-nav", "keys": "failed", "detail": e }));
            }
        }
        return previous;
    }
    let previous = remembered.take();
    drop(remembered);
    NAV_PAUSE
        .close(|| crate::game_pause::send(crate::game_pause::Input::Release(crate::game_pause::Reason::Navigation)));
    if was {
        let _ = crate::hotkeys::set_nav_keys(app, false);
    }
    if let Some(pid) = previous {
        #[cfg(target_os = "macos")]
        let held = BUTTONS_HELD.load(Ordering::SeqCst) || crate::platform::menu_keys_held();
        #[cfg(not(target_os = "macos"))]
        let held = BUTTONS_HELD.load(Ordering::SeqCst);
        if held {
            *pending_return() = Some((pid, Instant::now()));
        } else {
            reactivate(app, pid);
        }
    }
    previous
}

/// Controller navigation belongs to the game and to Kimochi, and to nothing else.
///
/// While it is on, the arrows, Return and Escape are global shortcuts, which swallow those
/// keys in every application. So the moment some other application comes to the front — the
/// reader switched away — navigation ends on its own: the keys are given back, the app it
/// would have returned to is forgotten (they went somewhere else on purpose), and the overlay
/// is told with `controller-nav-cancel` so it closes the menu or read-along mode.
///
/// `front` is the frontmost application's pid, `source` the pid owning the selected window.
pub fn release_if_elsewhere(app: &tauri::AppHandle, front: Option<u32>, source: Option<u32>) {
    // The reader went somewhere else while the game waited for a button to come up: leave
    // them there.
    // The game itself in front is no such move: Kimochi's own activation may still be on its way.
    if let Some(front) = front.filter(|front| *front != crate::flatpak::own_pid()) {
        pending_return().take_if(|(pid, _)| *pid != front);
    }
    if !navigating() {
        return;
    }
    // Gamescope never makes Kimochi the active window on its X display while the game keeps
    // the base layer, so this would end every controller menu a moment after it opened.
    // Losing input there is handled by platform/linux/gamescope.rs (Steam's buttons, focus).
    #[cfg(target_os = "linux")]
    if crate::platform::gamescope::active() {
        return;
    }
    let Some(front) = front else { return };
    let returning_to = *NAV_RETURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if front == crate::flatpak::own_pid() || Some(front) == returning_to || Some(front) == source {
        return;
    }
    NAV_RETURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    set_navigation(app, false, false);
    log(
        app,
        json!({ "check": "controller-nav", "cancelled": "another application came to the front", "frontmost": front }),
    );
    let _ = app.emit(
        "controller-nav-cancel",
        json!({ "reason": "another application came to the front", "frontmost": front }),
    );
}

fn log(app: &tauri::AppHandle, entry: Value) {
    app.state::<Shared>().inner().log(entry);
}

/// Inside this radius a stick reads as centred; worn sticks rarely rest at exactly zero.
const DEADZONE: f64 = 0.25;
/// The smallest stick movement worth an event.
const STICK_STEP: f64 = 0.02;

/// A stick position in [-1, 1] on both axes, rounded to two places, with a radial deadzone.
/// `y` is positive *up*, as gilrs reports it — the opposite of screen coordinates.
fn stick(x: f64, y: f64) -> (f64, f64) {
    if x.hypot(y) < DEADZONE {
        return (0.0, 0.0);
    }
    let round = |v: f64| (v.clamp(-1.0, 1.0) * 100.0).round() / 100.0;
    (round(x), round(y))
}

/// The `controller-nav` payload for this tick, or `None` when nothing worth reporting
/// changed: no button edge, and neither stick moved by `STICK_STEP` since it was last
/// reported (a stick returning to centre is always reported). `reported` holds the stick
/// positions last sent and is updated when this returns a payload.
fn nav_report(
    previous: &[bool],
    buttons: &[bool],
    reported: &mut [(f64, f64); 2],
    sticks: [(f64, f64); 2],
) -> Option<Value> {
    let indices = |test: &dyn Fn(bool, bool) -> bool| -> Vec<usize> {
        buttons
            .iter()
            .zip(previous)
            .enumerate()
            .filter(|(_, (now, before))| test(**now, **before))
            .map(|(index, _)| index)
            .collect()
    };
    let pressed = indices(&|now, before| now && !before);
    let released = indices(&|now, before| !now && before);
    let moved = sticks.iter().zip(reported.iter()).any(|(now, last)| {
        let centred = *now == (0.0, 0.0) && *last != (0.0, 0.0);
        centred || (now.0 - last.0).abs() >= STICK_STEP || (now.1 - last.1).abs() >= STICK_STEP
    });
    if pressed.is_empty() && released.is_empty() && !moved {
        return None;
    }
    *reported = sticks;
    let held = indices(&|now, _| now);
    let [(x, y), (rx, ry)] = sticks;
    Some(json!({
        "pressed": pressed,
        "released": released,
        "held": held,
        "stick": { "x": x, "y": y },
        "rstick": { "x": rx, "y": ry },
    }))
}

/// Which binding a tick's presses fire: among the chords that are fully held and include a
/// button pressed this tick, the one with the most buttons, so LS + RS beats a binding on
/// LS alone. Ties go to the earliest binding, which callers list in `HOTKEY_ACTIONS` order.
fn chord_to_fire<'a>(bindings: &[(&'a str, Vec<usize>)], held: &[bool], rising: &[bool]) -> Option<&'a str> {
    let is = |states: &[bool], index: &usize| states.get(*index).copied().unwrap_or(false);
    let mut best: Option<(&str, usize)> = None;
    for (name, chord) in bindings {
        if chord.is_empty() || !chord.iter().all(|b| is(held, b)) || !chord.iter().any(|b| is(rising, b)) {
            continue;
        }
        if best.is_none_or(|(_, size)| chord.len() > size) {
            best = Some((name, chord.len()));
        }
    }
    best.map(|(name, _)| name)
}

fn dispatch_for_buttons(app: &tauri::AppHandle, service: &Shared, held: &[bool], rising: &[bool]) {
    let focused = panel_focused();
    let hotkeys = crate::settings::merged_hotkeys(&service.settings);
    let bindings: Vec<(&str, Vec<usize>)> = actions::HOTKEY_ACTIONS
        .iter()
        .filter_map(|name| {
            if !panel_action_allowed(name, focused) {
                return None;
            }
            let definition = hotkeys.get(*name)?;
            if definition.get("enabled") == Some(&Value::Bool(false)) {
                return None;
            }
            Some((*name, crate::settings::gamepad_chord(definition)))
        })
        .collect();
    let pressed: Vec<usize> = rising.iter().enumerate().filter(|(_, r)| **r).map(|(i, _)| i).collect();
    // Verbose only: a debug report then says what each press did, and why a scan didn't follow.
    let trace = |outcome: &str| {
        crate::debug_report::trace(
            app,
            json!({
                "check": "gamepad-press", "pressed": pressed, "panelFocused": focused, "outcome": outcome,
            }),
        );
    };
    if let Some(name) = chord_to_fire(&bindings, held, rising) {
        trace(name);
        actions::dispatch(app, service, name);
        return;
    }
    let enabled = service.settings.get_or("autoScanSettings.enabled", false);
    let auto: Option<usize> = service.settings.get_or("autoScanSettings.gamepadButton", None);
    let Some(index) = auto.filter(|index| rising.get(*index).copied().unwrap_or(false)) else {
        trace("none");
        return;
    };
    // The controller works Kimochi's own window while one is in front (usePanelController).
    if focused {
        trace("auto-scan skipped: a Kimochi window has focus");
        return;
    }
    // The switch gates the button; with it off a saved button does nothing.
    if !enabled {
        trace("auto-scan skipped: switched off");
        return;
    }
    let delay = service.settings.get_or::<f64>("autoScanSettings.scanDelay", 500.0).clamp(0.0, 10_000.0);
    trace("auto-scan queued");
    let revision = PANEL_FOCUS_REVISION.load(Ordering::SeqCst);
    let app = app.clone();
    let service = service.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(delay as u64));
        let (current, focused, navigation, suspended) =
            (PANEL_FOCUS_REVISION.load(Ordering::SeqCst), panel_focused(), navigating(), crate::hotkeys::suspended());
        if !delayed_scan_allowed(revision, current, focused, navigation, suspended) {
            crate::debug_report::trace(
                &app,
                json!({
                    "check": "gamepad-press", "pressed": [index], "outcome": "auto-scan cancelled",
                    "focusChanged": revision != current, "panelFocused": focused,
                    "navigating": navigation, "suspended": suspended,
                }),
            );
            return;
        }
        actions::dispatch(&app, &service, "triggerScan");
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_navigation_hold_never_lands_after_its_release() {
        use super::NavPauseGate;
        let gate = NavPauseGate::new();
        let sent = std::cell::RefCell::new(Vec::new());
        // Open, then closed before the main thread got to send the hold: no hold at all.
        let first = gate.open();
        gate.close(|| sent.borrow_mut().push("release"));
        gate.take(first, || sent.borrow_mut().push("hold"));
        assert_eq!(*sent.borrow(), ["release"]);
        // Opened again quickly: only the newest open's hold counts.
        let second = gate.open();
        let third = gate.open();
        gate.take(second, || sent.borrow_mut().push("stale hold"));
        gate.take(third, || sent.borrow_mut().push("hold"));
        gate.close(|| sent.borrow_mut().push("release"));
        assert_eq!(*sent.borrow(), ["release", "hold", "release"]);
    }

    #[test]
    fn a_controller_menu_session_counts_presses_and_names_each_controller_once() {
        let mut session = super::NavSession::start();
        session.note(&serde_json::json!({"pressed": [0, 12]}), Some("Steam Virtual Gamepad"));
        session.note(&serde_json::json!({"pressed": [], "stick": {"x": 1.0}}), Some("Steam Virtual Gamepad"));
        session.note(&serde_json::json!({"pressed": [1]}), None);
        let record = session.closed();
        assert_eq!(record["check"], "controller-nav-closed");
        assert_eq!(record["presses"], 3);
        assert_eq!(record["stickMoves"], 1);
        assert_eq!(record["pads"], serde_json::json!(["Steam Virtual Gamepad"]));
    }

    /// #165: on Bazzite's Game Mode or a Steam Machine there is no Deck controller to read,
    /// so the menu must stay open; on a Deck, losing its controller or Steam's button ends it.
    #[test]
    fn only_the_decks_own_controller_going_away_ends_gaming_mode_navigation() {
        use super::{ends_direct_navigation as ends, DIRECT_GONE};
        use std::time::Duration;
        let gone = DIRECT_GONE + Duration::from_millis(1);
        assert_eq!(ends(false, gone, false), None, "no Deck controller ever: keep the menu open");
        assert_eq!(ends(true, Duration::ZERO, false), None, "Deck controller still there");
        assert!(ends(true, gone, false).is_some(), "Deck controller drove the menu and went away");
        assert!(ends(true, Duration::ZERO, true).is_some(), "Steam's system button");
        assert!(ends(false, gone, true).is_some());
    }

    /// Bringing the game forward from the main window pauses the Deck controller's reports for a
    /// moment (Steam Deck, 1.0.0): the crop editor taking the controller then must stay open.
    #[test]
    fn a_pause_in_the_deck_controllers_reports_keeps_navigation_open() {
        use super::ends_direct_navigation as ends;
        use std::time::Duration;
        assert_eq!(ends(true, Duration::from_millis(300), false), None);
        assert_eq!(ends(true, Duration::from_millis(1200), false), None);
    }

    /// #458: a Steam Deck docked with a Bluetooth controller. The Deck reports all the time, so
    /// the other controller is read once it is pressed with the Deck untouched, until the Deck is
    /// used again; Steam's virtual pad echoing a Deck press never moves the reading.
    #[test]
    fn gaming_mode_reads_another_controller_pressed_while_the_deck_is_untouched() {
        use super::{InUse, STEAM_ECHO};
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let idle = vec![false; 23];
        let rest = [0.0; 4];
        let mut in_use = InUse::default();
        let mut external =
            |deck: &[bool], axes: &[f64], pad: &[bool], now| in_use.pick(&[("deck", deck, axes)], pad, now).is_none();
        assert!(!external(&idle, &rest, &states(&[]), at(0)), "nothing pressed: the Deck");
        assert!(external(&idle, &rest, &states(&[0]), at(10)), "A on the other pad");
        assert!(external(&idle, &rest, &states(&[0]), at(20)), "held");
        assert!(external(&idle, &rest, &states(&[]), at(30)), "released: still that pad");
        let mut deck_a = idle.clone();
        deck_a[0] = true;
        assert!(!external(&deck_a, &rest, &states(&[]), at(40)), "the Deck pressed again");
        // Steam's virtual pad repeating the Deck's press a moment after it was let go.
        assert!(!external(&idle, &rest, &states(&[0]), at(60)));
        assert!(!external(&idle, &rest, &states(&[]), at(80)));
        let later = 40 + STEAM_ECHO.as_millis() as u64;
        assert!(external(&idle, &rest, &states(&[13]), at(later)), "the other pad after the echo");
        let pushed = [0.0, 0.0, 0.8, 0.0];
        assert!(!external(&idle, &pushed, &states(&[]), at(later + 10)), "a Deck stick pushed");
    }

    #[test]
    fn a_back_grip_or_trackpad_click_keeps_the_deck_read() {
        use super::InUse;
        let mut r4 = vec![false; 23];
        r4[18] = true;
        // A layout mapping R4 to A on Steam's virtual pad: the pad's A comes with the grip held.
        assert_eq!(InUse::default().pick(&[("deck", &r4, &[0.0; 4])], &states(&[0]), Instant::now()), Some(0));
    }

    /// A Steam Controller beside the Deck: whichever is used is read, by its own report, and what
    /// Steam's virtual pad makes of its back buttons is never taken for another controller.
    #[test]
    fn a_steam_controller_and_the_deck_are_each_read_when_used() {
        use super::InUse;
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let (idle, rest) = (vec![false; 23], [0.0; 4]);
        let pressed = |index: usize| {
            let mut buttons = vec![false; 23];
            buttons[index] = true;
            buttons
        };
        let mut in_use = InUse::default();
        let mut pick = |deck: &[bool], controller: &[bool], pad: &[bool], now| {
            in_use.pick(&[("hidraw2", deck, &rest), ("hidraw5", controller, &rest)], pad, now)
        };
        assert_eq!(pick(&idle, &idle, &states(&[]), at(0)), Some(0));
        assert_eq!(pick(&idle, &pressed(20), &states(&[]), at(10)), Some(1), "R5 on the Steam Controller");
        assert_eq!(pick(&idle, &pressed(20), &states(&[0]), at(20)), Some(1), "Steam's A for it");
        assert_eq!(pick(&idle, &idle, &states(&[]), at(30)), Some(1), "released: still that one");
        assert_eq!(pick(&pressed(0), &idle, &states(&[]), at(40)), Some(0), "A on the Deck");
        assert_eq!(pick(&pressed(0), &pressed(1), &states(&[]), at(50)), Some(1), "picked up while the Deck is held");
        assert_eq!(pick(&pressed(0), &pressed(1), &states(&[]), at(60)), Some(1));
        // The Steam Controller switched off: the Deck again.
        assert_eq!(in_use.pick(&[("hidraw2", &idle, &rest)], &states(&[]), at(70)), Some(0));
        assert_eq!(in_use.pick(&[], &states(&[]), at(80)), None);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn linux_back_button_codes_are_named_by_side_and_height() {
        use super::back_button;
        let key = |code: u32| (1 << 16) | code;
        let elite = (Some(0x045e), Some(0x0b00));
        let edge = (Some(0x054c), Some(0x0df2));
        let other = (Some(0x2dc8), Some(0x3106));
        let read = |ids, codes: &[u32]| codes.iter().map(|code| back_button(ids, key(*code))).collect::<Vec<_>>();
        assert_eq!(read(other, &[0x224, 0x225, 0x226, 0x227]), [Some(17), Some(18), Some(19), Some(20)]);
        assert_eq!(read(elite, &[0x2c4, 0x2c5, 0x2c6, 0x2c7]), [Some(18), Some(20), Some(17), Some(19)]);
        assert_eq!(read(edge, &[0x2c0, 0x2c1, 0x2c2, 0x2c3]), [None, None, Some(17), Some(18)]);
        // Unknown pads use those codes for anything, and an axis (type 3) is never a button.
        assert_eq!(read(other, &[0x2c4, 0x130]), [None, None]);
        assert_eq!(back_button(other, (3 << 16) | 0x224), None);
    }

    #[test]
    fn steams_pad_repeating_a_controller_with_back_buttons_is_not_followed() {
        use super::{echoes, STEAM_ECHO};
        let steam = (Some(0x28de), Some(0x11ff));
        let now = Instant::now();
        assert!(echoes(steam, Some(now), now));
        assert!(!echoes(steam, Some(now), now + STEAM_ECHO));
        assert!(!echoes(steam, None, now));
        assert!(!echoes((Some(0x045e), Some(0x0b00)), Some(now), now), "a real controller always counts");
    }

    #[test]
    fn resting_stick_jitter_is_not_broadcast() {
        assert_eq!(broadcast_axis(0.0025), 0.0);
        assert_eq!(broadcast_axis(-0.07), 0.0);
        assert_eq!(broadcast_axis(0.501), 0.5);
        assert_eq!(broadcast_axis(-1.0), -1.0);
        assert_eq!(broadcast_axis(f64::NAN), 0.0);
    }
    use super::*;

    #[test]
    fn a_back_grip_pressed_after_a_standard_pad_reading_is_still_an_edge() {
        let mut deck = vec![false; 23];
        deck[17] = true;
        // The last reading had only the 17 standard buttons: L4 (17) is newly down.
        assert!(rising_edges(&deck, &[false; 17])[17]);
        assert_eq!(rising_edges(&deck, &[false; 17]).len(), 23);
        // Held since the last reading: not an edge.
        assert!(!rising_edges(&deck, &deck)[17]);
        assert_eq!(rising_edges(&[true, false], &[false, false, true]), [true, false]);
    }
    #[test]
    fn opening_with_the_overlay_in_front_still_knows_the_game_to_return_to() {
        assert_eq!(return_without_front(true, Some(7), Some(8), 1), Some(7), "the hand-back that did not arrive");
        assert_eq!(return_without_front(true, None, Some(8), 1), Some(8), "else the source's game");
        assert_eq!(return_without_front(true, None, Some(1), 1), None, "never Kimochi itself");
        assert_eq!(return_without_front(true, None, None, 1), None, "a display source names no game");
        assert_eq!(return_without_front(false, Some(7), Some(8), 1), None, "an ordinary Kimochi window is in front");
    }

    #[test]
    fn panel_focus_transfer_ignores_late_blur_from_previous_window() {
        let mut owner = None;
        assert!(update_panel_focus(&mut owner, "log", true));
        assert!(update_panel_focus(&mut owner, "dictionary", true));
        assert!(!update_panel_focus(&mut owner, "log", false));
        assert_eq!(owner.as_deref(), Some("dictionary"));
        assert!(update_panel_focus(&mut owner, "dictionary", false));
        assert!(owner.is_none());
    }

    #[test]
    fn focused_controls_suppress_scan_bindings_but_preserve_menu_chord() {
        let bindings = [("triggerScan", vec![0]), ("openControllerMenu", vec![10, 11])];
        let allowed: Vec<_> = bindings.into_iter().filter(|(name, _)| panel_action_allowed(name, true)).collect();
        assert_eq!(chord_to_fire(&allowed, &states(&[0]), &states(&[0])), None);
        assert_eq!(chord_to_fire(&allowed, &states(&[10, 11]), &states(&[11])), Some("openControllerMenu"));
        assert!(panel_action_allowed("triggerScan", false));
    }

    #[test]
    fn queued_scan_is_cancelled_when_controls_acquire_then_release_focus() {
        assert!(delayed_scan_allowed(1, 1, false, false, false));
        assert!(!delayed_scan_allowed(1, 3, false, false, false));
        assert!(!delayed_scan_allowed(1, 1, true, false, false));
        assert!(!delayed_scan_allowed(1, 1, false, true, false));
        assert!(!delayed_scan_allowed(1, 1, false, false, true));
    }

    #[test]
    fn the_lookup_button_is_read_from_either_controller() {
        let grip = vec![false; 23].into_iter().enumerate().map(|(i, _)| i == 17).collect::<Vec<_>>();
        assert!(lookup_button_held(Some(17), &states(&[]), std::slice::from_ref(&grip)));
        assert!(!lookup_button_held(Some(17), &states(&[]), &[]));
        assert!(lookup_button_held(Some(5), &states(&[5]), &[]));
        assert!(!lookup_button_held(None, &states(&[5]), std::slice::from_ref(&grip)));
        assert!(!lookup_button_held(Some(40), &states(&[5]), std::slice::from_ref(&grip)));
    }

    #[test]
    fn desktop_mode_adds_only_the_decks_own_buttons() {
        let mut deck = vec![false; 23];
        deck[0] = true; // A: Steam's layout reports it (or types a key); not read twice.
        deck[18] = true; // R4
        let buttons = with_extras(states(&[2]), &deck);
        assert_eq!(buttons.len(), 23);
        assert!(!buttons[0] && buttons[2] && buttons[18]);
        // No pad connected: the standard part is empty, the grips still read.
        let buttons = with_extras(Vec::new(), &deck);
        assert_eq!(buttons.iter().position(|b| *b), Some(18));
    }

    #[test]
    fn the_controller_pressed_last_is_read_unless_a_primary_is_chosen() {
        // Nothing pressed yet: the first one, as before.
        assert_eq!(pick_active(None, 2, None), Some(0));
        // A virtual pad listed first stays silent; the real one, second, was pressed.
        assert_eq!(pick_active(None, 2, Some(1)), Some(1));
        // A chosen primary wins while it is connected...
        assert_eq!(pick_active(Some(0), 2, Some(1)), Some(0));
        // ...and when it is gone the last pressed (or the first) takes over.
        assert_eq!(pick_active(Some(3), 2, Some(1)), Some(1));
        assert_eq!(pick_active(Some(3), 2, None), Some(0));
        // The pressed one was unplugged since.
        assert_eq!(pick_active(None, 1, Some(1)), Some(0));
        assert_eq!(pick_active(None, 0, Some(0)), None);
        assert_eq!(pick_active(Some(0), 0, None), None);
    }

    #[test]
    fn only_a_press_makes_its_controller_the_one_read() {
        use gilrs::EventType;
        assert!(pressed_button(&EventType::Connected).is_none());
        assert!(pressed_button(&EventType::Disconnected).is_none());
    }

    #[test]
    fn an_axis_at_rest_is_not_input_wherever_it_rests() {
        // A trigger or pedal, scaled to rest at -1.
        let trigger = axis_rest(-1.0);
        assert_eq!(trigger, -1.0);
        assert!(!away_from_rest(-1.0, trigger));
        assert!(!away_from_rest(-0.6, trigger));
        assert!(away_from_rest(0.0, trigger));
        assert!(away_from_rest(1.0, trigger));
        // A stick, first seen as it starts to move.
        let stick = axis_rest(0.12);
        assert_eq!(stick, 0.0);
        assert!(!away_from_rest(0.3, stick));
        assert!(away_from_rest(-1.0, stick));
        assert!(away_from_rest(0.5, stick));
        assert!(!away_from_rest(f32::NAN, stick));
        assert_eq!(axis_rest(f32::NAN), 0.0);
    }

    #[test]
    fn standard_mapping_matches_the_web_gamepad_order() {
        // Indices stored by the Electron build must keep their meaning.
        assert_eq!(STANDARD[0], Button::South);
        assert_eq!(STANDARD[9], Button::Start);
        assert_eq!(STANDARD[12], Button::DPadUp);
        assert_eq!(STANDARD.len(), 17);
    }

    #[test]
    fn a_nintendo_pads_face_buttons_go_by_letter() {
        use super::{by_letter, letter_order, lettered, nintendo_layout};
        let pro = (Some(0x057e), Some(0x2009));
        let index = |ids, button| lettered(ids, STANDARD.iter().position(|b| *b == button).unwrap());
        // A is on the right, B below, X on top, Y on the left; the rest stay put.
        let face = [Button::East, Button::South, Button::North, Button::West];
        assert_eq!(face.map(|button| index(pro, button)), [0, 1, 2, 3]);
        assert_eq!((4..21).map(by_letter).collect::<Vec<_>>(), (4..21).collect::<Vec<_>>());
        for down in 0..STANDARD.len() {
            let mut buttons = states(&[down]);
            letter_order(&mut buttons);
            assert_eq!(buttons, states(&[by_letter(down)]));
        }
        // Xbox, PlayStation, Steam's virtual pad, a single Joy-Con, GameCube, and no ids.
        for other in [(0x045e, 0x0b13), (0x054c, 0x0ce6), (0x28de, 0x11ff), (0x057e, 0x2007), (0x057e, 0x2073)] {
            let ids = (Some(other.0), Some(other.1));
            assert!(!nintendo_layout(ids));
            assert_eq!(index(ids, Button::South), 0);
        }
        assert!(!nintendo_layout((None, None)));
    }

    fn states(indices: &[usize]) -> Vec<bool> {
        (0..STANDARD.len()).map(|i| indices.contains(&i)).collect()
    }

    #[test]
    fn the_largest_fully_held_chord_fires() {
        let bindings = [("triggerScan", vec![10]), ("openControllerMenu", vec![10, 11])];
        // RS joins a held LS: both chords include the new press, the larger one wins.
        assert_eq!(chord_to_fire(&bindings, &states(&[10, 11]), &states(&[11])), Some("openControllerMenu"));
        // LS alone fires the single-button binding.
        assert_eq!(chord_to_fire(&bindings, &states(&[10]), &states(&[10])), Some("triggerScan"));
        // Holding a chord without a new press fires nothing.
        assert_eq!(chord_to_fire(&bindings, &states(&[10, 11]), &states(&[])), None);
        // A partly held chord fires nothing on its own.
        let menu_only = [("openControllerMenu", vec![10, 11])];
        assert_eq!(chord_to_fire(&menu_only, &states(&[11]), &states(&[11])), None);
        // A press unrelated to a held chord does not fire it.
        assert_eq!(chord_to_fire(&menu_only, &states(&[0, 10, 11]), &states(&[0])), None);
    }

    #[test]
    fn chord_ties_go_to_the_first_binding_and_empty_chords_never_fire() {
        let bindings = [("triggerScan", vec![]), ("openControllerMenu", vec![4, 5]), ("later", vec![5, 6])];
        assert_eq!(chord_to_fire(&bindings, &states(&[4, 5, 6]), &states(&[5])), Some("openControllerMenu"));
    }

    #[test]
    fn sticks_have_a_radial_deadzone_and_two_decimals() {
        assert_eq!(stick(0.2, 0.1), (0.0, 0.0));
        assert_eq!(stick(0.0, 0.3), (0.0, 0.3));
        assert_eq!(stick(0.123_456, -0.987_654), (0.12, -0.99));
        assert_eq!(stick(1.5, 0.0), (1.0, 0.0));
    }

    #[test]
    fn nav_reports_edges_and_stick_movement_only() {
        let mut reported = [(0.0, 0.0); 2];
        let still = [(0.0, 0.0); 2];
        assert!(nav_report(&states(&[]), &states(&[]), &mut reported, still).is_none());

        let report = nav_report(&states(&[10]), &states(&[0, 10]), &mut reported, still).unwrap();
        assert_eq!(report["pressed"], json!([0]));
        assert_eq!(report["released"], json!([]));
        assert_eq!(report["held"], json!([0, 10]));

        let tilted = [(0.5, 0.0), (0.0, 0.0)];
        let report = nav_report(&states(&[]), &states(&[]), &mut reported, tilted).unwrap();
        assert_eq!(report["stick"], json!({"x": 0.5, "y": 0.0}));
        // Less than a step since the last report: nothing.
        let nudged = [(0.51, 0.0), (0.0, 0.0)];
        assert!(nav_report(&states(&[]), &states(&[]), &mut reported, nudged).is_none());
        // Back to centre is always reported.
        let report = nav_report(&states(&[]), &states(&[]), &mut reported, still).unwrap();
        assert_eq!(report["stick"], json!({"x": 0.0, "y": 0.0}));
        assert_eq!(report["released"], json!([]));
    }

    /// #257: R1 held while the right stick scrolls is one press, not one per tick.
    #[test]
    fn a_held_shoulder_button_is_pressed_once() {
        let rb = 5;
        let mut reported = [(0.0, 0.0); 2];
        let still = [(0.0, 0.0); 2];
        let report = nav_report(&states(&[]), &states(&[rb]), &mut reported, still).unwrap();
        assert_eq!(report["pressed"], json!([rb]));
        let mut presses = 1;
        for i in 1..=20 {
            let scrolling = [(0.0, 0.0), (0.0, f64::from(i) * 0.04)];
            if let Some(report) = nav_report(&states(&[rb]), &states(&[rb]), &mut reported, scrolling) {
                assert_eq!(report["held"], json!([rb]));
                presses += report["pressed"].as_array().unwrap().len();
            }
        }
        assert_eq!(presses, 1);
        let report = nav_report(&states(&[rb]), &states(&[]), &mut reported, still).unwrap();
        assert_eq!(report["released"], json!([rb]));
        let report = nav_report(&states(&[]), &states(&[rb]), &mut reported, still).unwrap();
        assert_eq!(report["pressed"], json!([rb]));
    }
}
