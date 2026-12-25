// popover.rs — orchestrates showing/positioning the popover window and
// pushes Yomitan lookup data to it via events.

use super::yomitan;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager};

const POPOVER_LABEL: &str = "reader-popup";

/// How many pop-ups can stand on one another: the first, and a word Shift-scanned inside it opens
/// the next, as Yomitan nests its pop-ups. Each level is a window of its own.
pub const LEVELS: usize = 5;

/// The window for a level: `reader-popup`, then `reader-popup-2` … `reader-popup-5`.
fn label(level: usize) -> String {
    if level == 0 {
        POPOVER_LABEL.into()
    } else {
        format!("{POPOVER_LABEL}-{}", level + 1)
    }
}

/// The level a pop-up window is, from its label.
fn level_of(label: &str) -> Option<usize> {
    if label == POPOVER_LABEL {
        return Some(0);
    }
    let n: usize = label.strip_prefix(POPOVER_LABEL)?.strip_prefix('-')?.parse().ok()?;
    (2..=LEVELS).contains(&n).then(|| n - 1)
}

/// Builds one level's window, hidden. The first is built at startup; the others when the level
/// below them first shows, so one is ready by the time the reader scans inside it.
pub fn build_window(app: &AppHandle, level: usize) -> tauri::Result<tauri::WebviewWindow> {
    let builder =
        tauri::WebviewWindowBuilder::new(app, label(level), tauri::WebviewUrl::App("app/reader-popup.html".into()))
            .title("Dictionary")
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .visible(false)
            .focused(false)
            .accept_first_mouse(true)
            .skip_taskbar(true)
            .inner_size(500., 380.)
            // Hidden from capture unless the reader turned that off (`exclude_from_capture`); on
            // Windows the cursor poll then narrows it to display sources (`sync_capture_protection`).
            .content_protected(
                app.try_state::<crate::state::Shared>()
                    .is_none_or(|service| crate::settings::exclude_from_capture(&service.settings)),
            )
            .initialization_script_for_all_frames(crate::platform::platform_prelude());
    #[cfg(target_os = "linux")]
    let builder = builder.focusable(crate::platform::wayland_overlay_unavailable());
    // Without a shadow from the start. An undecorated window built with one is sized for its
    // frame, and turning the shadow off while the window was still hidden (`reader_popup_ready`)
    // left that whole frame on screen as a solid white box over the reader's game, which stayed
    // until Kimochi quit; screenshots showed it whenever capture protection was off.
    #[cfg(target_os = "windows")]
    let builder = builder.shadow(false);
    builder.build()
}

/// Marks `level`'s window as having finished `make_panel` setup (called at boot for level 0 and
/// by `prepare_level` for nested levels).
pub fn mark_panel_ready(level: usize) {
    if level < LEVELS {
        PANEL_READY[level].store(true, Ordering::SeqCst);
        READY_CHANGED[level].notify_waiters();
    }
}

/// Builds the window for `level` if it is not there yet. Off the main thread (building a window
/// there can deadlock on Windows); making it a panel is main-thread work and completes before
/// `PANEL_READY[level]` becomes true so `show_popover` never maps a window before its role is set.
fn prepare_level(app: &AppHandle, level: usize) {
    if level >= LEVELS || app.get_webview_window(&label(level)).is_some() {
        return;
    }
    if PREPARING[level].swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match build_window(&app, level) {
            Ok(window) => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let scheduled = app.run_on_main_thread(move || {
                    if let Err(error) = crate::platform::make_panel(&window) {
                        eprintln!("kimochi: nested dictionary pop-up is not a panel: {error}");
                    }
                    mark_panel_ready(level);
                    let _ = tx.send(());
                });
                if scheduled.is_ok() {
                    let _ = rx.await;
                } else {
                    mark_panel_ready(level);
                }
            }
            Err(error) => eprintln!("kimochi: nested dictionary pop-up: {error}"),
        }
        PREPARING[level].store(false, Ordering::SeqCst);
    });
}

static PREPARING: [AtomicBool; LEVELS] = [const { AtomicBool::new(false) }; LEVELS];
static PANEL_READY: [AtomicBool; LEVELS] = [const { AtomicBool::new(false) }; LEVELS];

/// Transparent margin baked into the window around the visible card so the
/// card's CSS drop-shadow is not clipped by the window bounds. It must equal
/// `--popover-pad` (sides/bottom) and `--popover-pad-top` (top) in
/// `frontend/texthooker/popover.css`: the shell pads the card by exactly this
/// much, so the card is the caller's `width` × `height` and its shadow (which
/// reaches 16px down, 10px sideways and 4px up) lives in the margin.
/// A clipped shadow shows up as a hard grey band under the card.
const SHADOW_PAD: f64 = 16.0;
const SHADOW_PAD_TOP: f64 = 6.0;

/// Space between the word (or cursor) and the visible card edge. Below matches
/// Yomitan's default 10px vertical offset while keeping the top transparent
/// margin (6px) clear of the word; above keeps the 16px bottom shadow margin
/// clear of the word so it never steals hover events.
const GAP_BELOW: f64 = 10.0;
const GAP_ABOVE: f64 = SHADOW_PAD + 2.0;

/// Minimum card height when shrinking to fit above or below a word on a short display.
const MIN_CARD_HEIGHT: f64 = 120.0;
/// Minimum margin from the screen edges (bottom keeps room for `SHADOW_PAD` so
/// layer-shell clamping never pushes a card placed below a word back onto it).
const EDGE_PAD: f64 = 8.0;

/// How long a lookup may take before the popup opens on a loading state instead of the entry.
const SHOW_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

/// Gaming Mode: the window whose page draws the pop-ups, in frames of its own (ui/popup-frames.ts).
/// Gamescope draws the app in front and one overlay, so a window of the pop-up's own is never on
/// screen there (#513).
#[derive(Clone)]
struct FrameHost {
    label: String,
    /// The page's zoom: its CSS pixels, which the cards are placed in, times this are desktop points.
    zoom: f64,
}
static FRAME_HOST: Mutex<Option<FrameHost>> = Mutex::new(None);

fn frame_host() -> Option<FrameHost> {
    FRAME_HOST.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Whether pop-ups open inside the page that asks for them instead of in windows.
pub fn framed() -> bool {
    #[cfg(target_os = "linux")]
    return crate::platform::gamescope::active();
    #[cfg(not(target_os = "linux"))]
    false
}

#[derive(Serialize, Clone)]
struct FrameMessage<T: Serialize + Clone> {
    host: String,
    level: usize,
    event: &'static str,
    payload: T,
}

fn send_frame<T: Serialize + Clone>(app: &AppHandle, host: &str, level: usize, event: &'static str, payload: T) {
    let _ = app.emit_to(host, "popover:frame", FrameMessage { host: host.into(), level, event, payload });
}

/// Send an event to one pop-up's page: its window, or its frame in the page that hosts it.
fn send<T: Serialize + Clone>(app: &AppHandle, level: usize, event: &'static str, payload: T) {
    match frame_host() {
        Some(host) => send_frame(app, &host.label, level, event, payload),
        None => {
            let _ = app.emit_to(label(level), event, payload);
        }
    }
}

/// The page of `window` draws the pop-ups from here on; one still open in another page closes.
#[cfg(target_os = "linux")]
fn host_frames(window: &tauri::WebviewWindow, zoom: f64) {
    let host = FrameHost { label: window.label().into(), zoom };
    let previous = FRAME_HOST.lock().unwrap_or_else(|p| p.into_inner()).replace(host);
    let Some(previous) = previous.filter(|previous| previous.label != window.label()) else { return };
    for level in (0..LEVELS).rev().filter(|&level| VISIBLE[level].swap(false, Ordering::Relaxed)) {
        send_frame(window.app_handle(), &previous.label, level, "hide", ());
    }
}

/// A desktop point in the coordinates the cards are placed in.
fn card_point(x: f64, y: f64) -> (f64, f64) {
    let zoom = frame_host().map_or(1.0, |host| host.zoom);
    (x / zoom, y / zoom)
}

/// Which levels are on screen. Used by the desktop pointer poll to avoid work while none is.
static VISIBLE: [AtomicBool; LEVELS] = [const { AtomicBool::new(false) }; LEVELS];

/// A card's place in desktop points: `(x, y, width, height)`.
type Card = (f64, f64, f64, f64);

/// Where each level's card was last placed.
static CARDS: std::sync::Mutex<[Option<Card>; LEVELS]> = std::sync::Mutex::new([None; LEVELS]);

/// The topmost visible pop-up whose card holds a desktop point, with that card.
fn level_at(x: f64, y: f64) -> Option<(usize, Card)> {
    let (x, y) = card_point(x, y);
    let cards = CARDS.lock().unwrap_or_else(|p| p.into_inner());
    (0..LEVELS).rev().find_map(|level| {
        let card = cards[level]?;
        let (cx, cy, w, h) = card;
        (VISIBLE[level].load(Ordering::Relaxed) && x >= cx && x < cx + w && y >= cy && y < cy + h)
            .then_some((level, card))
    })
}

#[derive(Serialize, Clone)]
struct CardRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Tells every window where the visible pop-ups are (`popover:cards`, desktop points). The window
/// with the keyboard (the Log) keeps getting the pointer's moves while it is over a pop-up, and
/// must not scan the text the pop-up covers.
fn announce_cards(app: &AppHandle) {
    let cards = CARDS.lock().unwrap_or_else(|p| p.into_inner());
    let visible: Vec<CardRect> = (0..LEVELS)
        .filter(|&level| VISIBLE[level].load(Ordering::Relaxed))
        .filter_map(|level| cards[level])
        .map(|(x, y, width, height)| CardRect { x, y, width, height })
        .collect();
    drop(cards);
    let _ = app.emit("popover:cards", visible);
}

/// Whether a visible pop-up's card covers a desktop point. The overlay's pointer feed counts
/// such a point as blocked, as it does an extension's pop-up: a Shift-scan through the card would
/// look up the text under it, and reading or scrolling the card would change it.
pub fn covers(x: f64, y: f64) -> bool {
    level_at(x, y).is_some()
}

/// Every visible pop-up's window label and card (desktop points), topmost first: the Windows mouse
/// hook gives them the wheel.
#[cfg(target_os = "windows")]
pub fn visible_cards() -> Vec<(String, kimochi_capture::Rect)> {
    let cards = CARDS.lock().unwrap_or_else(|p| p.into_inner());
    (0..LEVELS)
        .rev()
        .filter(|&level| VISIBLE[level].load(Ordering::Relaxed))
        .filter_map(|level| cards[level].map(|(x, y, width, height)| (level, x, y, width, height)))
        .map(|(level, x, y, width, height)| (label(level), kimochi_capture::Rect { x, y, width, height }))
        .collect()
}

/// The topmost visible pop-up: its window's label and its card (desktop points), and whether the
/// point is on that card. For the diagnostics of a pop-up the pointer cannot use (#392).
#[cfg(target_os = "linux")]
pub fn top_card(x: f64, y: f64) -> Option<(String, kimochi_capture::Rect, bool)> {
    let level = top_visible_level()?;
    let (cx, cy, w, h) = CARDS.lock().unwrap_or_else(|p| p.into_inner())[level]?;
    let over = level_at(x, y).is_some_and(|(at, _)| at == level);
    Some((label(level), kimochi_capture::Rect { x: cx, y: cy, width: w, height: h }, over))
}

/// Where a visible `reader-popup*` window currently sits in desktop points (window bounds
/// including shadow margins), for `window_bounds` on Wayland where GTK reports `(0, 0)`.
#[cfg(target_os = "linux")]
pub fn window_rect(window_label: &str) -> Option<kimochi_capture::Rect> {
    let level = level_of(window_label)?;
    if !VISIBLE[level].load(Ordering::Relaxed) {
        return None;
    }
    let (cx, cy, w, h) = CARDS.lock().ok()?[level]?;
    Some(kimochi_capture::Rect {
        x: (cx - SHADOW_PAD).round(),
        y: (cy - SHADOW_PAD_TOP).round(),
        width: w + 2.0 * SHADOW_PAD,
        height: h + SHADOW_PAD_TOP + SHADOW_PAD,
    })
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PopupPointer {
    /// In the pop-up's own viewport (CSS pixels).
    x: f64,
    y: f64,
    /// On the desktop, in the units `show_popover` takes.
    screen_x: f64,
    screen_y: f64,
    shift: bool,
}

/// Sentinel for `LAST_POINTER_LEVEL` when no pop-up currently holds an active pointer scan.
const NO_LEVEL: usize = usize::MAX;

/// The last pop-up level that received a `popover:pointer` event with `shift: true`, so moving
/// onto another level or off all pop-ups stops its scanner instead of leaving a dwell timer armed.
static LAST_POINTER_LEVEL: AtomicUsize = AtomicUsize::new(NO_LEVEL);

/// Highest currently visible pop-up level, or `None` when no pop-up is open.
fn top_visible_level_in(visible: &[bool]) -> Option<usize> {
    visible.iter().rposition(|&v| v)
}

fn top_visible_level() -> Option<usize> {
    let flags: [bool; LEVELS] = std::array::from_fn(|level| VISIBLE[level].load(Ordering::Relaxed));
    top_visible_level_in(&flags)
}

/// The native cursor poll's sample, handed to the pop-up under the pointer. A pop-up reads Shift
/// and the pointer from here rather than from its own events, which it only gets once it has the
/// keyboard: Shift-scanning a word inside it then works the moment the pointer is over it, and
/// the text underneath never sees the scan.
pub fn pointer(app: &AppHandle, x: f64, y: f64, shift: bool) {
    let current = if VISIBLE.iter().any(|v| v.load(Ordering::Relaxed)) { level_at(x, y) } else { None };
    let next_level = match current {
        Some((level, _)) if shift => level,
        _ => NO_LEVEL,
    };
    let prev = LAST_POINTER_LEVEL.swap(next_level, Ordering::Relaxed);
    // Moving onto another pop-up or off all pop-ups while Shift is held must stop the previous
    // pop-up's scanner so its pending dwell timer cannot open a stale child behind the reader.
    if prev < LEVELS && current.map(|(l, _)| l) != Some(prev) {
        send(app, prev, "popover:pointer", PopupPointer { x: -1.0, y: -1.0, screen_x: x, screen_y: y, shift: false });
    }
    let Some((level, (cx, cy, _, _))) = current else {
        return;
    };
    let (x, y) = card_point(x, y);
    // The window's origin, where `show_popover` put it.
    let (ox, oy) = ((cx - SHADOW_PAD).round(), (cy - SHADOW_PAD_TOP).round());
    let scale = if crate::platform::desktop_unit() == crate::platform::DesktopUnit::Points {
        1.0
    } else {
        app.get_webview_window(&label(level)).and_then(|w| w.scale_factor().ok()).unwrap_or(1.0)
    };
    send(
        app,
        level,
        "popover:pointer",
        PopupPointer { x: (x - ox) / scale, y: (y - oy) / scale, screen_x: x, screen_y: y, shift },
    );
}

/// Each level's window has registered its listeners; `show_popover` waits for it.
static READY: [AtomicBool; LEVELS] = [const { AtomicBool::new(false) }; LEVELS];

static READY_CHANGED: [tokio::sync::Notify; LEVELS] = [const { tokio::sync::Notify::const_new() }; LEVELS];

async fn wait_until_ready(level: usize) {
    loop {
        // Subscribe before checking both flags so neither transition can be missed.
        let changed = READY_CHANGED[level].notified();
        if READY[level].load(Ordering::SeqCst) && PANEL_READY[level].load(Ordering::SeqCst) {
            return;
        }
        changed.await;
    }
}

#[tauri::command]
pub async fn reader_popup_ready(window: tauri::WebviewWindow) {
    // The card and its shadow are drawn by CSS inside a transparent window.
    // A native window shadow on top of that is computed by the window server
    // from the window's alpha and cached; it goes stale as the window is
    // resized and the card fades in, and outlines the card a second time
    // (a doubled bottom edge and odd translucent fringes). Turn it off before
    // the first show; `show_popover` waits for this command.
    let _ = window.set_shadow(false);
    if let Some(level) = level_of(window.label()) {
        READY[level].store(true, Ordering::SeqCst);
        READY_CHANGED[level].notify_waiters();
    }
}

/// Gives the keyboard to the pop-up that asks (the reader's pointer arrived on it).
#[tauri::command]
pub async fn reader_popup_focus(window: tauri::WebviewWindow) -> Result<(), String> {
    let level = level_of(window.label()).unwrap_or(0);
    on_popup_main(window.app_handle(), level, |window| crate::platform::promote_to_key(&window).map(|_| ())).await
}

/// Plays decoded S16LE PCM audio from a dictionary pop-up on Linux via `libpulse.so.0`
/// (PipeWire-pulse / PulseAudio), avoiding both WebKitGTK's `HTMLAudioElement` teardown deadlock
/// and `AudioContext`'s tiny render quantum XRUNs. Returns `false` off Linux or when PulseAudio is
/// unavailable so the frontend falls back cleanly.
#[tauri::command]
pub async fn reader_popup_play_pcm(request: tauri::ipc::Request<'_>) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    {
        let headers = request.headers();
        let sample_rate: u32 =
            headers.get("x-sample-rate").and_then(|v| v.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(48_000);
        let channels: u8 =
            headers.get("x-channels").and_then(|v| v.to_str().ok()).and_then(|s| s.parse().ok()).unwrap_or(1);
        let pcm = match request.body() {
            tauri::ipc::InvokeBody::Raw(bytes) => bytes.clone(),
            tauri::ipc::InvokeBody::Json(_) => return Err("PCM audio requires raw bytes".into()),
        };
        crate::platform::pulse::play_pcm(pcm, sample_rate, channels)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = request;
        Ok(false)
    }
}

/// Stops any in-flight native Linux dictionary pop-up audio clip.
#[tauri::command]
pub async fn reader_popup_stop_audio() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    crate::platform::pulse::stop();
    Ok(())
}

/// Monotonic lookup generation per level. Bumped on every show_popover (and hide), so
/// in-flight fetches from a superseded lookup can detect they're stale and
/// skip emitting — the lookup now runs in two phases (fields fast, media
/// slow), which widens the window for such races.
static LOOKUP_GEN: [AtomicU64; LEVELS] = [const { AtomicU64::new(0) }; LEVELS];

/// Async commands run on Tokio workers. Tauri's window methods dispatch for
/// themselves, but our direct AppKit helpers do not. Keep that boundary here:
/// orderFrontRegardless on a worker aborts in NSWMWindowCoordinator.
async fn on_popup_main<T: Send + 'static>(
    app: &AppHandle,
    level: usize,
    operation: impl FnOnce(tauri::WebviewWindow) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let handle = app.clone();
    on_main(app, move || {
        handle
            .get_webview_window(&label(level))
            .ok_or_else(|| "Dictionary window is unavailable".to_string())
            .and_then(operation)
    })
    .await
}

async fn on_main<T: Send + 'static>(
    app: &AppHandle,
    operation: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(operation());
    })
    .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())?
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    pub anki_filename: String,
    pub content_base64: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct EntryFieldPatch {
    index: usize,
    /// Only the fields on this entry that changed when media arrived (typically `audio`, and
    /// `glossary` only when dictionary image `src` attributes were populated).
    fields: serde_json::Map<String, Value>,
}

// Preserve the exact order and multiplicity of the new list. An integer
// refers to an unchanged blob in the preceding snapshot for this lookup.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
enum MediaChange {
    Reuse(usize),
    Item(MediaItem),
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
struct MediaDeltaPayload {
    lookup_id: u64,
    audio_media: Vec<MediaChange>,
    dictionary_media: Vec<MediaChange>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    entry_patches: Vec<EntryFieldPatch>,
}

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ShowPayload {
    Loading {
        term: String,
        sentence: Option<String>,
    },
    Loaded {
        /// Monotonic lookup generation used to correlate subsequent `popover:media` deltas.
        #[serde(rename = "lookupId")]
        lookup_id: u64,
        term: String,
        /// The lookup's first result (a new word), as opposed to the same lookup's media
        /// arriving later; the popup resets its navigation for a fresh one.
        fresh: bool,
        /// All matched entries, longest match first (Yomitan-style: exact
        /// compound, then progressively shorter sub-terms).
        entries: Vec<Value>,
        #[serde(rename = "audioMedia")]
        audio_media: Vec<MediaItem>,
        #[serde(rename = "dictionaryMedia")]
        dictionary_media: Vec<MediaItem>,
        sentence: Option<String>,
        /// Where `term` starts in `sentence` (UTF-16 code units): the occurrence the reader looked
        /// up, which a card bolds (`cardBoldWord`).
        #[serde(rename = "sentenceWord", skip_serializing_if = "Option::is_none")]
        sentence_word: Option<u32>,
        #[serde(rename = "audioAutoplay")]
        audio_autoplay: bool,
        #[serde(rename = "audioVolume")]
        audio_volume: f32,
        #[serde(rename = "ankiConfig")]
        anki_config: Option<Value>,
        /// The Yomitan host URL, threaded through so the popover can resolve
        /// cross-reference links (`⟶ 取り憑く`) in glossary content by looking
        /// the target term up itself, without re-positioning the window.
        #[serde(rename = "baseUrl")]
        base_url: String,
        /// The caller's requested card size before `place_card` shrank it to fit the work area,
        /// so nested pop-ups inherit the user's configured card size instead of a shrunk parent's.
        #[serde(rename = "preferredWidth")]
        preferred_width: f64,
        #[serde(rename = "preferredHeight")]
        preferred_height: f64,
    },
    Error {
        term: String,
        message: String,
        sentence: Option<String>,
    },
    Notebook {
        entry: Value,
        sentence: Option<String>,
        /// What looks up a word inside the card (PopoverApp.tsx `NotebookLookup`); none from the Log.
        #[serde(skip_serializing_if = "Option::is_none")]
        lookup: Option<Value>,
    },
}

/// A box in desktop coordinates (the matched word, from the page that asked for the lookup). The
/// page also sends its width, which placement doesn't need.
#[derive(Deserialize, Clone, Copy, Debug)]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
    pub height: f64,
}

/// The card's `(x, y, width, height)` in the work area `(x, y, w, h)`, following Yomitan's
/// horizontal-text placement: left-aligned with the word (or cursor when unanchored), placed
/// below it by default (`GAP_BELOW`), flipping above (`GAP_ABOVE`) when below overflows more than
/// above, and shrinking height to fit the chosen side so it never covers the word or cursor.
fn place_card(
    anchor: Option<Anchor>,
    cursor: (f64, f64),
    width: f64,
    height: f64,
    work: (f64, f64, f64, f64),
) -> (f64, f64, f64, f64) {
    let (mon_x, mon_y, mon_w, mon_h) = work;
    let max_w = (mon_w - 2.0 * EDGE_PAD).max(1.0);
    let bottom_pad = SHADOW_PAD.max(EDGE_PAD);
    let max_h = (mon_h - EDGE_PAD - bottom_pad).max(1.0);
    let card_w = width.min(max_w).round();
    let wanted_h = height.min(max_h);

    let (left, top, bottom) = match anchor {
        Some(a) => (a.x, a.y, a.y + a.height),
        None => (cursor.0, cursor.1, cursor.1),
    };

    let x = left.min(mon_x + mon_w - card_w - EDGE_PAD).max(mon_x + EDGE_PAD);

    let top_below = bottom + GAP_BELOW;
    let bottom_above = top - GAP_ABOVE;
    let avail_below = (mon_y + mon_h - bottom_pad) - top_below;
    let avail_above = bottom_above - (mon_y + EDGE_PAD);
    let min_h = MIN_CARD_HEIGHT.min(max_h);

    let place_below = avail_below >= wanted_h || avail_below >= avail_above;
    let (card_h, y) = if place_below {
        let h = wanted_h.min(avail_below.max(min_h)).round();
        let y = top_below.min(mon_y + mon_h - h - bottom_pad).max(mon_y + EDGE_PAD);
        (h, y)
    } else {
        let h = wanted_h.min(avail_above.max(min_h)).round();
        let y = (bottom_above - h).max(mon_y + EDGE_PAD).min(mon_y + mon_h - h - bottom_pad);
        (h, y)
    };
    (x, y, card_w, card_h)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)] // Preserve Super Texthooker invoke payload compatibility.
pub async fn show_popover(
    app: AppHandle,
    caller: tauri::WebviewWindow,
    term: String,
    cursor_x: f64,
    cursor_y: f64,
    width: f64,
    height: f64,
    base_url: String,
    #[allow(non_snake_case)] focus: Option<bool>,
    sentence: Option<String>,
    sentence_word: Option<u32>,
    include_media: Option<bool>,
    audio_autoplay: Option<bool>,
    audio_volume: Option<f32>,
    anki_config: Option<Value>,
    kind: Option<String>,
    notebook_entry: Option<Value>,
    notebook_lookup: Option<Value>,
    anchor: Option<Anchor>,
    level: Option<usize>,
) -> Result<(), String> {
    // A word scanned inside the pop-up at `level - 1` opens this one on top of it.
    let level = level.unwrap_or(0).min(LEVELS - 1);
    crate::debug_report::count("popover-show");
    let is_notebook = kind.as_deref() == Some("notebook");
    // This pop-up is now the newest at its level: an older one still waiting for its lookup gives
    // way, and its lookup, if it has not been sent yet, never is (yomitan.rs `Lane`).
    let gen = LOOKUP_GEN[level].fetch_add(1, Ordering::Relaxed) + 1;
    if !is_notebook {
        yomitan::set_showing(&base_url, &term);
    }
    // Fast-path cache hits: if full media-included entries are already cached (e.g. re-hovering
    // a recent word), show them immediately in one event and skip Steps 2, 3, and 4 completely.
    let fetch_media = include_media.unwrap_or(false);
    let cached_all_media = (!is_notebook && fetch_media)
        .then(|| yomitan::media_entries_ready(&base_url, &term, yomitan::MAX_ENTRIES))
        .flatten();
    let cached_all_entries = (!is_notebook && cached_all_media.is_none())
        .then(|| yomitan::entries_ready(&base_url, &term, yomitan::Stage::All))
        .flatten();
    let already_all = cached_all_media.is_some() || cached_all_entries.is_some();

    // Start the lookup now: it usually lands while the window is being placed, and the popup then
    // opens on the entry rather than flashing a loading state first. It opens on the word's first
    // entries (every entry, if they are already here); the rest follow below.
    let mut fields = (!is_notebook && cached_all_media.is_none()).then(|| {
        if let Some(all) = cached_all_entries {
            return tokio::spawn(async move { Ok(all) });
        }
        let (base_url, term) = (base_url.clone(), term.clone());
        tokio::spawn(async move {
            let current = move || LOOKUP_GEN[level].load(Ordering::Relaxed) == gen;
            yomitan::entries(&base_url, &term, yomitan::Stage::First, &current).await
        })
    });

    // Start autoplay media alongside the fields, before waiting for placement.
    // Only the media continuation awaits this task, never the definition path.
    let first_media = (fetch_media && fields.is_some()).then(|| {
        let (base_url, term) = (base_url.clone(), term.clone());
        tokio::spawn(async move {
            if LOOKUP_GEN[level].load(Ordering::Relaxed) != gen {
                return None;
            }
            yomitan::ankifields_media_cached(&base_url, &term, 1).await.ok()
        })
    });

    let framed = framed();
    if !framed {
        prepare_level(&app, level);
        if tokio::time::timeout(std::time::Duration::from_secs(5), wait_until_ready(level)).await.is_err() {
            return Err("Dictionary popup is still loading; retry shortly".into());
        }
    }
    // Wait for the lookup before moving the window, so the popup showing now stays put with its
    // word until the next one is ready to replace it.
    let mut first: Option<Result<Vec<Value>, String>> = None;
    if let Some(handle) = fields.as_mut() {
        first = tokio::time::timeout(SHOW_WAIT, handle)
            .await
            .ok()
            .map(|joined| joined.map_err(|e| e.to_string()).and_then(|r| r).map(|v| extract_entries(&v)));
        if LOOKUP_GEN[level].load(Ordering::Relaxed) != gen {
            return Ok(()); // a newer lookup took over while this one ran
        }
    }
    // A nested pop-up must not appear if its parent closed while this lookup ran.
    if level > 0 && !VISIBLE[level - 1].load(Ordering::Relaxed) {
        return Ok(());
    }
    // A new word at this level closes the pop-ups that were open on top of the old one.
    hide_from(&app, level + 1).await;
    if LOOKUP_GEN[level].load(Ordering::Relaxed) != gen || (level > 0 && !VISIBLE[level - 1].load(Ordering::Relaxed)) {
        return Ok(());
    }
    // Whole logical pixels, so the card's 1px ring lands on the pixel grid
    // instead of straddling two device pixels (which reads as a double line).
    let preferred_width = width.clamp(240., 1200.).round();
    let preferred_height = height.clamp(120., 1000.).round();
    let width = preferred_width;
    let height = preferred_height;
    // GNOME Wayland exposes its work areas through the Shell, off the GTK thread.
    #[cfg(target_os = "linux")]
    let shell_displays = if crate::platform::gnome::reader_popups() {
        let monitors = tokio::task::spawn_blocking(crate::platform::gnome::monitors).await.unwrap_or_default();
        Some(
            monitors
                .into_iter()
                .enumerate()
                .map(|(i, (bounds, work_area))| crate::platform::DisplayInfo {
                    id: i as u32,
                    source_id: String::new(),
                    bounds,
                    work_area,
                    scale_factor: 1.,
                })
                .collect(),
        )
    } else {
        None
    };

    #[cfg(target_os = "linux")]
    let page = if framed {
        let window = caller.clone();
        let (page, zoom) = on_main(&app, move || crate::platform::gamescope::page_area(&window)).await?;
        if LOOKUP_GEN[level].load(Ordering::Relaxed) != gen {
            return Ok(());
        }
        host_frames(&caller, zoom);
        Some(page)
    } else {
        None
    };
    #[cfg(not(target_os = "linux"))]
    let page: Option<kimochi_capture::Rect> = {
        let _ = &caller;
        None
    };

    // Read current work areas and place the native window in one main-thread
    // visit. No cached geometry can outlive an output switch or work-area change.
    let logical = crate::platform::tauri_places_in_desktop_points();
    let place = move |window: Option<&tauri::WebviewWindow>| {
        #[cfg(target_os = "linux")]
        let displays = shell_displays.unwrap_or_else(crate::platform::desktop_display_infos);
        #[cfg(not(target_os = "linux"))]
        let displays = crate::platform::desktop_display_infos();
        let panel_area = crate::platform::desktop_panel_area();
        // cursor_x / cursor_y arrive in desktop points (event.screenX/Y on macOS, where they
        // coincide; on Windows through ui/desktop-point.ts, since WebView2 may render at a scale
        // above the display's). Find the monitor that contains the cursor so we put the popover
        // on the same physical display the user is reading on.
        // A Wayland layer-shell desktop lists no displays: the pop-up goes on the output the overlay
        // is on (`desktop_panel_area`), in that output's coordinates, which are the overlay's.
        let target = displays
            .iter()
            .find(|m| {
                let b = m.bounds;
                cursor_x >= b.x && cursor_x < b.x + b.width && cursor_y >= b.y && cursor_y < b.y + b.height
            })
            .or_else(|| displays.first());
        let (work, area) = match (page, target, panel_area) {
            (Some(page), _, _) => (page, "page"),
            (None, Some(m), _) => (m.work_area, "display"),
            (None, None, Some(panel)) => (panel, "panel"),
            (None, None, None) => (kimochi_capture::Rect { x: 0., y: 0., width: 1920., height: 1080. }, "default"),
        };
        let (mon_x, mon_y, mon_w, mon_h) = (work.x, work.y, work.width, work.height);

        let card = place_card(anchor, (cursor_x, cursor_y), width, height, (mon_x, mon_y, mon_w, mon_h));
        let (x, y, width, height) = card;
        // The window includes transparent margins for the card's shadow.
        let rect = kimochi_capture::Rect {
            x: (x - SHADOW_PAD).round(),
            y: (y - SHADOW_PAD_TOP).round(),
            width: width + 2.0 * SHADOW_PAD,
            height: height + SHADOW_PAD_TOP + SHADOW_PAD,
        };
        if let Some(window) = window.filter(|_| !logical && LOOKUP_GEN[level].load(Ordering::Relaxed) == gen) {
            let _ = crate::platform::desktop_place(window, rect);
        }
        (card, rect, work, area)
    };
    let (window, ((x, y, width, height), rect, work, area)) = if framed {
        (None, on_main(&app, move || Ok(place(None))).await?)
    } else {
        on_popup_main(&app, level, move |window| {
            let placed = place(Some(&window));
            Ok((Some(window), placed))
        })
        .await?
    };
    if LOOKUP_GEN[level].load(Ordering::Relaxed) != gen {
        return Ok(());
    }
    if framed {
        send(&app, level, "place", rect);
    } else if let Some(window) = window.filter(|_| logical) {
        let _ = window.set_size(LogicalSize::new(rect.width, rect.height));
        let _ = window.set_position(LogicalPosition::new(rect.x, rect.y));
    }

    CARDS.lock().unwrap_or_else(|p| p.into_inner())[level] = Some((x, y, width, height));
    // Where the card went and why: a pop-up that looks up but never shows was placed off the
    // reader's screen, or by a means the window system ignores.
    crate::debug_report::trace_now(serde_json::json!({
        "check": "popover-placed",
        "level": level,
        "card": [x.round(), y.round(), width, height],
        "cursor": [cursor_x.round(), cursor_y.round()],
        "anchored": anchor.is_some(),
        "area": area,
        "work": [work.x, work.y, work.width, work.height],
        "by": if framed { "frame" } else if logical { "tauri" } else { "platform" },
    }));

    let audio_autoplay_v = audio_autoplay.unwrap_or(true);
    let audio_volume_v = audio_volume.unwrap_or(0.9);
    let loaded = {
        let (term, sentence, anki_config, base_url) =
            (term.clone(), sentence.clone(), anki_config.clone(), base_url.clone());
        move |fresh: bool, entries: Vec<Value>, audio_media, dictionary_media| ShowPayload::Loaded {
            lookup_id: gen,
            term: term.clone(),
            fresh,
            entries,
            audio_media,
            dictionary_media,
            sentence: sentence.clone(),
            sentence_word,
            audio_autoplay: audio_autoplay_v,
            audio_volume: audio_volume_v,
            anki_config: anki_config.clone(),
            base_url: base_url.clone(),
            preferred_width,
            preferred_height,
        }
    };
    let failed = {
        let (term, sentence) = (term.clone(), sentence.clone());
        move |message: String| ShowPayload::Error { term: term.clone(), message, sentence: sentence.clone() }
    };

    // The initial payload. A notebook entry carries everything; a lookup that finished within
    // SHOW_WAIT opens on its entry; a slower one opens on a loading state.
    if is_notebook {
        let entry = notebook_entry.clone().ok_or_else(|| "notebook payload missing".to_string())?;
        // Dismissed while the window was being placed: the next show must not find it showing.
        if LOOKUP_GEN[level].load(Ordering::Relaxed) != gen {
            return Ok(());
        }
        let shown = ShowPayload::Notebook { entry, sentence: sentence.clone(), lookup: notebook_lookup.clone() };
        send(&app, level, "popover:show", shown);
    } else if let Some(all_media_val) = cached_all_media {
        if LOOKUP_GEN[level].load(Ordering::Relaxed) != gen {
            return Ok(());
        }
        let entries = extract_entries(&all_media_val);
        let audio = extract_media(&all_media_val, "audioMedia");
        let dictionary = extract_media(&all_media_val, "dictionaryMedia");
        send(&app, level, "popover:show", loaded(true, entries, audio, dictionary));
    } else if fields.is_some() {
        let payload = match &first {
            Some(Ok(entries)) => loaded(true, entries.clone(), Vec::new(), Vec::new()),
            Some(Err(err)) => failed(err.clone()),
            None => ShowPayload::Loading { term: term.clone(), sentence: sentence.clone() },
        };
        if LOOKUP_GEN[level].load(Ordering::Relaxed) != gen {
            return Ok(());
        }
        send(&app, level, "popover:show", payload);
    }

    #[cfg(target_os = "linux")]
    let card_input = kimochi_capture::Rect { x: SHADOW_PAD, y: SHADOW_PAD_TOP, width, height };
    let superseded = move || {
        LOOKUP_GEN[level].load(Ordering::Relaxed) != gen || (level > 0 && !VISIBLE[level - 1].load(Ordering::Relaxed))
    };
    let shown_now = if framed {
        let handle = app.clone();
        on_main(&app, move || {
            if superseded() {
                return Ok(false);
            }
            send(&handle, level, "show", serde_json::json!({ "focus": focus.unwrap_or(false) }));
            VISIBLE[level].store(true, Ordering::Relaxed);
            Ok(true)
        })
        .await?
    } else {
        on_popup_main(&app, level, move |window| {
            if superseded() {
                return Ok(false);
            }
            // On Wayland layer-shell, restrict the surface's input region to the visible card so
            // GTK's invisible CSD resize border and transparent shadow padding never intercept hover,
            // clicks, or wheel events meant for the scanned word or parent pop-up underneath.
            #[cfg(target_os = "linux")]
            if crate::platform::wayland_layer_overlay() {
                let _ = crate::platform::set_input_regions(&window, Some(&[card_input]));
            }
            crate::platform::order_front(&window)?;
            VISIBLE[level].store(true, Ordering::Relaxed);
            if focus.unwrap_or(false) {
                crate::platform::promote_to_key(&window)?;
            }
            Ok(true)
        })
        .await?
    };
    if !shown_now {
        return Ok(());
    }
    announce_cards(&app);
    // The next level, ready before the reader Shift-scans a word inside this one.
    if !framed {
        prepare_level(&app, level + 1);
    }

    let Some(handle) = fields else {
        // Notebook popovers carry all their data in the initial event.
        return Ok(());
    };

    // Four steps:
    //   1. the first entries, no media (tens of ms), usually already shown above
    //   2. every entry, no media, when the first answer may not have had them all
    //   3. the first entry's media (started with 1), put on that entry as soon as it lands, so
    //      its audio plays at once
    //   4. every entry's fields + media (audio downloads can take seconds) → re-emit with
    //      audio/dictionary media attached; the frontend reconciles in place.
    // Steps 2–4 land in any order; each emits what has arrived so far (`Shown`).
    let app2 = app.clone();
    let term2 = term.clone();
    tauri::async_runtime::spawn(async move {
        let is_current = move || LOOKUP_GEN[level].load(Ordering::Relaxed) == gen;

        let entries = match first {
            Some(Ok(entries)) => entries,
            Some(Err(_)) => return,
            None => {
                let result = handle.await.map_err(|e| e.to_string()).and_then(|r| r).map(|v| extract_entries(&v));
                if !is_current() {
                    return;
                }
                match result {
                    Ok(entries) => {
                        send(&app2, level, "popover:show", loaded(true, entries.clone(), Vec::new(), Vec::new()));
                        entries
                    }
                    Err(err) => {
                        send(&app2, level, "popover:show", failed(err));
                        return;
                    }
                }
            }
        };
        if entries.is_empty() {
            return;
        }
        let shown = Arc::new(Mutex::new(Shown { entries, ..Default::default() }));
        // Publish under the same lock as the update. A later step cannot overtake
        // this one and cause two copies of the same snapshot to be sent.
        let emit = move |s: &Shown, update: MediaUpdate| {
            if !is_current() {
                return;
            }
            match update {
                MediaUpdate::Unchanged => {}
                MediaUpdate::Delta(delta) => {
                    send(&app2, level, "popover:media", delta);
                }
                MediaUpdate::Full => {
                    send(
                        &app2,
                        level,
                        "popover:show",
                        loaded(false, s.entries.clone(), s.audio.clone(), s.dictionary.clone()),
                    );
                }
            }
        };

        if let Some(first_media) = first_media {
            let (shown, emit) = (shown.clone(), emit.clone());
            tauri::async_runtime::spawn(async move {
                let Ok(Some(v)) = first_media.await else { return };
                if !is_current() {
                    return;
                }
                let Some(first) = extract_entries(&v).into_iter().next() else { return };
                let audio = extract_media(&v, "audioMedia");
                let dictionary = extract_media(&v, "dictionaryMedia");
                let mut s = shown.lock().unwrap_or_else(|p| p.into_inner());
                let update = apply_first_media_update(gen, &mut s, first, audio, dictionary);
                emit(&s, update);
            });
        }

        // Step 2: skip if Step 1 already served Stage::All from cache.
        let maybe_more = !already_all
            && shown.lock().unwrap_or_else(|p| p.into_inner()).entries.len() >= yomitan::FIRST_ENTRIES as usize;
        if maybe_more {
            // Only once the pointer has stayed: a glide crosses a word in well under this, and an
            // all-entries lookup sent for a word already left would hold up the next word's.
            tokio::time::sleep(ALL_SETTLE).await;
            if !is_current() {
                return;
            }
            let current = is_current;
            if let Ok(v) = yomitan::entries(&base_url, &term2, yomitan::Stage::All, &current).await {
                let mut all = extract_entries(&v);
                let mut s = shown.lock().unwrap_or_else(|p| p.into_inner());
                if all.len() > s.entries.len() {
                    // The first entry may already carry its media (step 3): it stays.
                    if same_entry(&s.entries[0], &all[0]) {
                        std::mem::swap(&mut s.entries[0], &mut all[0]);
                    }
                    s.entries = all;
                    emit(&s, MediaUpdate::Full);
                }
            }
        }

        if !fetch_media {
            return;
        }
        // Step 4 is heavy, and a helper that relays one request at a time (both released ones)
        // holds every other lookup until it ends. Wait for the cursor to settle on this term
        // before starting it, so glides over many words don't start media fetches the user
        // already moved past.
        tokio::time::sleep(MEDIA_SETTLE).await;
        if !is_current() {
            return;
        }
        // On error, stay silent — the fields-only payload is already
        // showing and is strictly better than replacing it with an error.
        if let Ok(v) = yomitan::ankifields_media(&base_url, &term2).await {
            let mut s = shown.lock().unwrap_or_else(|p| p.into_inner());
            s.all_media = true;
            let entries = extract_entries(&v);
            let audio = extract_media(&v, "audioMedia");
            let dictionary = extract_media(&v, "dictionaryMedia");
            // A single match often already has all its media from Step 3; otherwise send only
            // the new/changed media blobs and entry field diffs via `popover:media`.
            let update = apply_all_media_update(gen, &mut s, entries, audio, dictionary);
            emit(&s, update);
        }
    });

    Ok(())
}

/// What a pop-up shows of its lookup so far: steps 2–4 of `show_popover` each add to it.
#[derive(Default)]
struct Shown {
    entries: Vec<Value>,
    audio: Vec<MediaItem>,
    dictionary: Vec<MediaItem>,
    /// Step 4 has landed: every entry with its media, which nothing replaces.
    all_media: bool,
}

/// How long a pop-up must stay the newest before the rest of its word's entries are asked for.
const ALL_SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

/// How long the pointer must rest on a word (after its entries are all showing) before every
/// entry's media is asked for: that request can hold a one-at-a-time helper for seconds.
const MEDIA_SETTLE: std::time::Duration = std::time::Duration::from_millis(600);

/// Whether two lookups' entries are the same word, so one's media can go on the other.
fn same_entry(a: &Value, b: &Value) -> bool {
    ["expression", "reading"].iter().all(|k| a.get(k) == b.get(k))
}

enum MediaUpdate {
    Unchanged,
    Delta(MediaDeltaPayload),
    Full,
}

fn diff_media(existing: &[MediaItem], incoming: &[MediaItem]) -> Vec<MediaChange> {
    incoming
        .iter()
        .map(|item| match existing.iter().position(|old| old == item) {
            Some(i) => MediaChange::Reuse(i),
            None => MediaChange::Item(item.clone()),
        })
        .collect()
}

// Step 3 updates one entry. Step 4 replaces the complete list. Patching is
// lossless only for matching entries without field removals.
fn media_update(
    lookup_id: u64,
    shown: &mut Shown,
    entries: &[Value],
    audio: Vec<MediaItem>,
    dictionary: Vec<MediaItem>,
) -> MediaUpdate {
    let update = if entries.len() <= shown.entries.len() {
        entry_patches(&shown.entries, entries).map(|entry_patches| {
            if entry_patches.is_empty() && audio == shown.audio && dictionary == shown.dictionary {
                return MediaUpdate::Unchanged;
            }
            MediaUpdate::Delta(MediaDeltaPayload {
                lookup_id,
                audio_media: diff_media(&shown.audio, &audio),
                dictionary_media: diff_media(&shown.dictionary, &dictionary),
                entry_patches,
            })
        })
    } else {
        None
    };
    shown.audio = audio;
    shown.dictionary = dictionary;
    update.unwrap_or(MediaUpdate::Full)
}

fn entry_patches(old: &[Value], new: &[Value]) -> Option<Vec<EntryFieldPatch>> {
    let mut patches = Vec::new();
    for (index, (before, after)) in old.iter().zip(new).enumerate() {
        if !same_entry(before, after) {
            return None;
        }
        let (before, after) = (before.as_object()?, after.as_object()?);
        if before.keys().any(|key| !after.contains_key(key)) {
            return None;
        }
        let fields: serde_json::Map<_, _> =
            after.iter().filter(|(k, v)| before.get(*k) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if !fields.is_empty() {
            patches.push(EntryFieldPatch { index, fields });
        }
    }
    Some(patches)
}

fn apply_first_media_update(
    lookup_id: u64,
    shown: &mut Shown,
    first: Value,
    audio: Vec<MediaItem>,
    dictionary: Vec<MediaItem>,
) -> MediaUpdate {
    // The full result may have won the race, or the lookup may have changed
    // its first match while this request was in flight.
    if shown.all_media || !shown.entries.first().is_some_and(|e| same_entry(&first, e)) {
        return MediaUpdate::Unchanged;
    }
    let update = media_update(lookup_id, shown, std::slice::from_ref(&first), audio, dictionary);
    shown.entries[0] = first;
    update
}

fn apply_all_media_update(
    lookup_id: u64,
    shown: &mut Shown,
    entries: Vec<Value>,
    audio: Vec<MediaItem>,
    dictionary: Vec<MediaItem>,
) -> MediaUpdate {
    let update = if entries.len() == shown.entries.len() {
        media_update(lookup_id, shown, &entries, audio, dictionary)
    } else {
        shown.audio = audio;
        shown.dictionary = dictionary;
        MediaUpdate::Full
    };
    shown.entries = entries;
    update
}

fn extract_entries(v: &Value) -> Vec<Value> {
    v.get("fields").and_then(|f| f.as_array()).cloned().unwrap_or_default()
}

fn extract_media(v: &Value, key: &str) -> Vec<MediaItem> {
    let Some(arr) = v.get(key).and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let filename = item.get("ankiFilename").and_then(|x| x.as_str()).map(|s| s.to_string())?;
            let content = item.get("content").and_then(|x| x.as_str()).map(|s| s.to_string())?;
            Some(MediaItem { anki_filename: filename, content_base64: content })
        })
        .collect()
}

fn hide_on_main(window: &tauri::WebviewWindow, level: usize) -> Result<(), String> {
    crate::debug_report::count("popover-hide");
    #[cfg(target_os = "linux")]
    crate::platform::gamescope::hide(window)?;
    #[cfg(not(target_os = "linux"))]
    window.hide().map_err(|e| e.to_string())?;
    LOOKUP_GEN[level].fetch_add(1, Ordering::Relaxed);
    VISIBLE[level].store(false, Ordering::Relaxed);
    Ok(())
}

#[derive(Serialize, Clone)]
struct Hidden {
    /// The lowest level that closed; every level above it closed too.
    level: usize,
}

/// Hides the pop-ups from `from` up, innermost first, and says so (`popover:hide`): the Log and
/// the overlay clear their scanned word when the first closes, a pop-up its own when the one on
/// top of it does.
async fn hide_from(app: &AppHandle, from: usize) {
    // Cancel any in-flight `show_popover` at or above `from` even if that level has not yet
    // mapped (`VISIBLE[level]` still false), so it cannot appear orphaned after `hide_from`.
    for gen in &LOOKUP_GEN[from..LEVELS] {
        gen.fetch_add(1, Ordering::SeqCst);
    }
    let prev = LAST_POINTER_LEVEL.load(Ordering::Relaxed);
    if prev >= from && prev < LEVELS {
        LAST_POINTER_LEVEL.store(NO_LEVEL, Ordering::Relaxed);
    }
    let mut any = from == 0;
    for level in (from..LEVELS).rev() {
        let host = frame_host();
        if !VISIBLE[level].load(Ordering::Relaxed)
            || (host.is_none() && app.get_webview_window(&label(level)).is_none())
        {
            if let Ok(mut cards) = CARDS.lock() {
                cards[level] = None;
            }
            continue;
        }
        any = true;
        if host.is_some() {
            crate::debug_report::count("popover-hide");
            send(app, level, "hide", ());
            VISIBLE[level].store(false, Ordering::Relaxed);
        } else {
            let _ = on_popup_main(app, level, move |window| hide_on_main(&window, level)).await;
        }
        if let Ok(mut cards) = CARDS.lock() {
            cards[level] = None;
        }
    }
    if any {
        announce_cards(app);
        let _ = app.emit("popover:hide", Hidden { level: from });
    }
}

/// Hides the pop-up at `level` (default: the first) and every one on top of it.
/// When `top` is true, closes only the highest currently visible pop-up (for Escape) and returns
/// focus to the parent pop-up underneath it when one remains open. Returns whether a pop-up closed.
#[tauri::command]
pub async fn hide_popover(app: AppHandle, level: Option<usize>, top: Option<bool>) -> Result<bool, String> {
    if top.unwrap_or(false) {
        let Some(highest) = top_visible_level() else {
            return Ok(false);
        };
        hide_from(&app, highest).await;
        if highest > 0 && VISIBLE[highest - 1].load(Ordering::Relaxed) {
            let _ =
                on_popup_main(&app, highest - 1, |window| crate::platform::promote_to_key(&window).map(|_| ())).await;
        }
        return Ok(true);
    }
    hide_from(&app, level.unwrap_or(0).min(LEVELS - 1)).await;
    Ok(true)
}

/// A desktop click outside every pop-up dismisses them all; one inside a pop-up closes only the
/// pop-ups on top of it, as in Yomitan. Called by the native pointer worker.
pub fn pointer_down(app: &AppHandle, x: f64, y: f64) {
    if !VISIBLE.iter().any(|v| v.load(Ordering::Relaxed)) {
        return;
    }
    let from = level_at(x, y).map_or(0, |(level, _)| level + 1);
    if from >= LEVELS || !VISIBLE[from].load(Ordering::Relaxed) {
        return;
    }
    let generation = LOOKUP_GEN[from].load(Ordering::Relaxed);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Do not let a queued click dismiss a newer lookup.
        if LOOKUP_GEN[from].load(Ordering::Relaxed) == generation {
            hide_from(&app, from).await;
        }
    });
}

/// Exercises the real asynchronous commands and AppKit window with a synthetic
/// notebook payload. No capture, dictionary server, OCR, or user text is involved.
#[cfg(debug_assertions)]
pub async fn smoke(app: AppHandle) -> Result<(), String> {
    let entry = serde_json::json!({
        "id": "smoke", "kind": "thing", "name": "猫", "aliases": [],
        "description": "Synthetic popup regression", "notes": [], "images": [],
        "matchEnabled": false, "createdAt": 0, "updatedAt": 0
    });
    let window = app.get_webview_window(POPOVER_LABEL).ok_or("missing window")?;
    // The helpers must fail safely if a future caller forgets the dispatcher.
    if crate::platform::order_front(&window).is_ok() || crate::platform::promote_to_key(&window).is_ok() {
        return Err("native helpers accepted a worker-thread call".into());
    }
    for _ in 0..3 {
        show_popover(
            app.clone(),
            window.clone(),
            "猫".into(),
            300.,
            300.,
            400.,
            300.,
            String::new(),
            Some(false),
            None,
            None,
            Some(false),
            Some(false),
            None,
            None,
            Some("notebook".into()),
            Some(entry.clone()),
            None,
            None,
            None,
        )
        .await?;
        let window = app.get_webview_window(POPOVER_LABEL).ok_or("missing window")?;
        reader_popup_focus(window.clone()).await?;
        if !window.is_visible().map_err(|e| e.to_string())? {
            return Err("popup did not become visible".into());
        }
        let b = on_popup_main(&app, 0, |w| crate::platform::desktop_bounds(&w)).await?;
        pointer_down(&app, b.x + b.width / 2., b.y + b.height / 2.);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if !window.is_visible().map_err(|e| e.to_string())? {
            return Err("inside click dismissed the popup".into());
        }
        pointer_down(&app, b.x - 100., b.y - 100.);
        for _ in 0..20 {
            if !window.is_visible().map_err(|e| e.to_string())? {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        if window.is_visible().map_err(|e| e.to_string())? {
            return Err("outside click did not dismiss the popup".into());
        }
        hide_popover(app.clone(), None, None).await?;
        if window.is_visible().map_err(|e| e.to_string())? {
            return Err("popup did not hide".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_has_its_own_window_and_reads_back() {
        let labels: Vec<String> = (0..LEVELS).map(label).collect();
        assert_eq!(labels, ["reader-popup", "reader-popup-2", "reader-popup-3", "reader-popup-4", "reader-popup-5"]);
        for (level, label) in labels.iter().enumerate() {
            assert_eq!(level_of(label), Some(level));
        }
        for other in ["reader-popup-1", "reader-popup-6", "reader-popupx", "overlay", "reader-popup-"] {
            assert_eq!(level_of(other), None, "{other}");
        }
    }

    const WORK: (f64, f64, f64, f64) = (0., 25., 1440., 875.);

    fn word(x: f64, y: f64) -> Option<Anchor> {
        Some(Anchor { x, y, height: 30. })
    }

    #[test]
    fn sits_below_the_word_by_default_with_left_edges_aligned() {
        let (x, y, w, h) = place_card(word(300., 200.), (340., 215.), 400., 300., WORK);
        assert_eq!((x, y, w, h), (300., 230. + GAP_BELOW, 400., 300.));
    }

    #[test]
    fn its_window_margin_stays_off_the_word() {
        // Placed below: top transparent margin stops short of the word's bottom.
        let (_, y, _, _) = place_card(word(300., 200.), (340., 215.), 400., 300., WORK);
        assert!(y - SHADOW_PAD_TOP > 230.);
        // Flipped above near bottom: bottom transparent margin stops short of the word's top.
        let (_, y, _, h) = place_card(word(300., 700.), (340., 715.), 400., 300., WORK);
        assert!(y + h + SHADOW_PAD < 700.);
    }

    #[test]
    fn flips_above_when_there_is_no_room_below() {
        let (_, y, _, h) = place_card(word(300., 700.), (340., 715.), 400., 300., WORK);
        assert_eq!(h, 300.);
        assert_eq!(y, 700. - GAP_ABOVE - 300.);
    }

    #[test]
    fn shrinks_to_fit_without_covering_the_word_on_a_short_screen() {
        // A 1053x690 display (e.g. 2.5x scaled) with a 360px card and a word in the middle:
        // neither side holds 360px, so it picks the roomier side and shrinks instead of
        // overlapping the word or cursor.
        let short = (0., 0., 1053., 690.);
        let (_, y, _, h) = place_card(Some(Anchor { x: 272., y: 320., height: 34. }), (300., 335.), 480., 360., short);
        assert!(y - SHADOW_PAD_TOP > 354., "must stay below the word (y={y}, h={h})");
        assert!(y + h + SHADOW_PAD <= 690., "must keep bottom shadow inside the output");
        assert!((MIN_CARD_HEIGHT..360.).contains(&h));

        // Slightly lower: above is now roomier, so it flips above and shrinks to fit.
        let (_, y, _, h) = place_card(Some(Anchor { x: 272., y: 370., height: 34. }), (300., 385.), 480., 360., short);
        assert!(y + h + SHADOW_PAD < 370., "must stay above the word (y={y}, h={h})");
        assert!(y >= EDGE_PAD);
    }

    #[test]
    fn stays_on_screen_at_the_right_edge() {
        let (x, _, _, _) = place_card(word(1400., 200.), (1410., 215.), 400., 300., WORK);
        assert_eq!(x, 1440. - 400. - EDGE_PAD);
    }

    #[test]
    fn without_a_word_left_aligns_below_the_cursor() {
        let (x, y, _, _) = place_card(None, (700., 200.), 400., 300., WORK);
        assert_eq!(x, 700.);
        assert_eq!(y, 200. + GAP_BELOW);
    }

    #[test]
    fn top_visible_level_unwinds_from_highest_open_to_none() {
        assert_eq!(top_visible_level_in(&[false, false, false, false, false]), None);
        assert_eq!(top_visible_level_in(&[true, false, false, false, false]), Some(0));
        assert_eq!(top_visible_level_in(&[true, true, true, false, false]), Some(2));
        assert_eq!(top_visible_level_in(&[true, true, true, true, true]), Some(4));
    }

    #[test]
    fn media_deltas_carry_only_new_media_and_changed_fields() {
        let glossary = "<style>.d{color:red}</style>".repeat(200);
        let base_entries: Vec<Value> = (0..4)
            .map(|i| {
                serde_json::json!({
                    "expression": format!("見る{i}"),
                    "reading": format!("みる{i}"),
                    "glossary": glossary,
                    "audio": "",
                })
            })
            .collect();
        let mut shown = Shown { entries: base_entries.clone(), ..Default::default() };

        // Step 3: first entry gets its audio without re-sending any glossary HTML.
        let mut first_with_audio = base_entries[0].clone();
        first_with_audio["audio"] = serde_json::json!("[sound:a0.mp3]");
        let a0 = MediaItem { anki_filename: "a0.mp3".into(), content_base64: "AAAA".into() };
        let MediaUpdate::Delta(step3) =
            apply_first_media_update(42, &mut shown, first_with_audio, vec![a0.clone()], vec![])
        else {
            panic!("expected step 3 delta");
        };
        assert_eq!(step3.lookup_id, 42);
        assert_eq!(step3.audio_media, vec![MediaChange::Item(a0.clone())]);
        assert!(step3.dictionary_media.is_empty());
        assert_eq!(step3.entry_patches.len(), 1);
        assert_eq!(step3.entry_patches[0].index, 0);
        assert_eq!(step3.entry_patches[0].fields.len(), 1);
        assert_eq!(step3.entry_patches[0].fields["audio"], "[sound:a0.mp3]");

        // Step 4: all entries arrive; entry 0 and a0.mp3 were already sent and are omitted from the delta.
        let mut all_with_media = base_entries.clone();
        all_with_media[0]["audio"] = serde_json::json!("[sound:a0.mp3]");
        all_with_media[2]["audio"] = serde_json::json!("[sound:a2.mp3]");
        let a2 = MediaItem { anki_filename: "a2.mp3".into(), content_base64: "BBBB".into() };
        let MediaUpdate::Delta(step4) =
            apply_all_media_update(42, &mut shown, all_with_media.clone(), vec![a0.clone(), a2.clone()], vec![])
        else {
            panic!("expected step 4 delta");
        };
        assert_eq!(step4.lookup_id, 42);
        assert_eq!(step4.audio_media, vec![MediaChange::Reuse(0), MediaChange::Item(a2.clone())]);
        assert_eq!(step4.entry_patches.len(), 1);
        assert_eq!(step4.entry_patches[0].index, 2);
        assert_eq!(step4.entry_patches[0].fields["audio"], "[sound:a2.mp3]");

        // Re-applying identical state emits nothing.
        assert!(matches!(
            apply_all_media_update(42, &mut shown, all_with_media, vec![a0, a2], vec![]),
            MediaUpdate::Unchanged
        ));
    }

    #[test]
    fn first_media_ignores_duplicate_mismatched_and_late_results() {
        let entry = serde_json::json!({"expression":"猫","audio":"full"});
        let mut shown = Shown { entries: vec![entry.clone()], ..Default::default() };
        let early = serde_json::json!({"expression":"猫","audio":"early"});
        for (all_media, first) in
            [(false, entry.clone()), (false, serde_json::json!({"expression":"犬"})), (true, early)]
        {
            shown.all_media = all_media;
            assert!(matches!(apply_first_media_update(42, &mut shown, first, vec![], vec![]), MediaUpdate::Unchanged));
            assert_eq!(shown.entries[0], entry);
        }
    }

    #[test]
    fn media_delta_preserves_order_removals_and_updated_blobs() {
        let item = |file: &str, body: &str| MediaItem { anki_filename: file.into(), content_base64: body.into() };
        let old = vec![item("a", "1"), item("b", "2"), item("c", "3")];
        let changed = item("a", "4");
        let delta = diff_media(&old, &[old[1].clone(), changed.clone(), old[1].clone()]);
        assert_eq!(serde_json::to_value(&delta).unwrap(), serde_json::json!([1, changed, 1]));
        assert!(diff_media(&old, &[]).is_empty());
    }

    #[test]
    fn media_falls_back_to_snapshot_for_removed_fields_or_changed_entry_identity() {
        let mut shown =
            Shown { entries: vec![serde_json::json!({"expression":"猫","audio":"old"})], ..Default::default() };
        for entry in [serde_json::json!({"expression":"猫"}), serde_json::json!({"expression":"犬"})] {
            assert!(matches!(
                apply_all_media_update(2, &mut shown, vec![entry.clone()], vec![], vec![]),
                MediaUpdate::Full
            ));
            assert_eq!(shown.entries, vec![entry]);
        }
    }
}
