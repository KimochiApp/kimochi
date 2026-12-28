//! Shared application state: the capture backend, the in-memory image store that backs
//! the `capture:` protocol, and the view snapshot panels read.
use crate::platform::FrontWindow;
use crate::settings::Settings;
use kimochi_capture::{CaptureBackend, Rect, SourceId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    sync::{atomic::AtomicBool, Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct Image {
    png: Arc<OnceLock<kimochi_capture::Result<Vec<u8>>>>,
    raw: Option<Arc<kimochi_capture::Frame>>,
    /// The `FrameInfo` this image was captured with. OCR must be run against the
    /// frame's own geometry, never against a later recapture whose dimensions or
    /// crop may differ.
    pub info: Value,
    /// What the Auto OCR watcher already read on exactly these pixels, as `(engine, scan
    /// result)`: the same engine asked to read this frame again returns it instead of running
    /// its models a second time (`text_observer::scan_for`).
    observed: Option<Arc<(&'static str, Value)>>,
}

impl Image {
    pub fn encoded(png: Vec<u8>, info: Value) -> Self {
        Self { png: Arc::new(OnceLock::from(Ok(png))), raw: None, info, observed: None }
    }

    /// Observations keep pixels; encode only if OCR or a preview consumes them.
    pub fn captured(frame: kimochi_capture::Frame, info: Value) -> Self {
        Self { png: Arc::new(OnceLock::new()), raw: Some(Arc::new(frame)), info, observed: None }
    }

    /// Keep the watcher's reading of these exact pixels for the scan that follows.
    pub fn with_observed(mut self, observed: Option<(&'static str, Value)>) -> Self {
        self.observed = observed.map(Arc::new);
        self
    }

    /// The watcher's reading of these pixels, when `engine` is the one that made it.
    pub fn observed_by(&self, engine: &str) -> Option<Value> {
        let observed = self.observed.as_ref()?;
        let engine = if engine == "local" { "meikiocr" } else { engine };
        (observed.0 == engine).then(|| observed.1.clone())
    }

    /// The captured pixels, when this image still has them (an engine that reads
    /// RGBA directly skips the PNG round trip).
    pub fn frame(&self) -> Option<Arc<kimochi_capture::Frame>> {
        self.raw.clone()
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        self.png
            .get_or_init(|| self.raw.as_ref().expect("raw image").png())
            .clone()
            .map_err(|error| format!("{}: {}", error.code, error.message))
    }

    /// The frame's RGBA pixels, lent to `read`: the captured ones where this image has them,
    /// decoded from its PNG otherwise. None when neither can be read.
    pub fn with_pixels<R>(&self, read: impl FnOnce(&crate::surface::Pixels) -> R) -> Option<R> {
        if let Some(frame) = &self.raw {
            let (width, height) = (frame.info.width, frame.info.height);
            let stride = frame.info.stride.max(width as usize * 4);
            if width == 0 || height == 0 || frame.pixels.len() < stride * (height as usize - 1) + width as usize * 4 {
                return None;
            }
            return Some(read(&crate::surface::Pixels { rgba: &frame.pixels, width, height, stride }));
        }
        let decoded = image::load_from_memory_with_format(&self.png().ok()?, image::ImageFormat::Png).ok()?.to_rgba8();
        let (width, height) = decoded.dimensions();
        Some(read(&crate::surface::Pixels { rgba: decoded.as_raw(), width, height, stride: width as usize * 4 }))
    }

    /// Local models read captured pixels directly. Keep encoded-only previews working too.
    pub fn rgb(&self) -> Result<image::RgbImage, String> {
        if let Some(frame) = &self.raw {
            return crate::text_observer::rgb_image(frame).map_err(|error| format!("image: {}", error.message));
        }
        image::load_from_memory_with_format(&self.png()?, image::ImageFormat::Png)
            .map(|image| image.to_rgb8())
            .map_err(|error| format!("image: {error}"))
    }

    /// The pixels as VOCR's integer luma, read straight from the captured rows (no RGB copy).
    pub fn grey(&self) -> Result<kimochi_vocr::Grey, String> {
        if let Some(frame) = &self.raw {
            let (width, height) = (frame.info.width as usize, frame.info.height as usize);
            let stride = frame.info.stride.max(width * 4);
            if width == 0 || height == 0 || frame.pixels.len() < stride * (height - 1) + width * 4 {
                return Err("image: the frame is empty or shorter than its geometry".into());
            }
            return Ok(kimochi_vocr::Grey::from_interleaved(&frame.pixels, width, height, stride, 4));
        }
        let rgb = self.rgb()?;
        let (width, height) = (rgb.width() as usize, rgb.height() as usize);
        Ok(kimochi_vocr::Grey::from_interleaved(rgb.as_raw(), width, height, width * 3, 3))
    }
}

/// Pixels never touch disk and never leave the process except through an explicit
/// OCR request. The `capture:` protocol serves them by id, so no image is ever
/// base64-encoded through the IPC bridge.
#[derive(Default)]
pub struct Images {
    pub capture_error: Option<String>,
    /// The newest captured frame, published or not.
    latest: Option<(u64, Arc<Image>)>,
    /// The frame whose result is currently on screen, pinned so the Capture Preview
    /// keeps resolving. Without this, a change-detection probe that is discarded by
    /// the hash would still evict the image the published `snapshot().scan.id` points
    /// at, and the preview would 404 while the snapshot still named it.
    published: Option<(u64, Arc<Image>)>,
    /// Independent candidate/in-flight owners, bounded by MAX_RETAINED_FRAMES.
    /// A newer probe cannot revoke a frame another operation still owns. Each frame keeps how
    /// many pins each page holds on it (by its webview's label), so a page that reloads or
    /// closes mid-scan gives back what it held (`release_owner`) instead of keeping it for good.
    retained: HashMap<u64, (Arc<Image>, HashMap<String, usize>)>,
    /// Source-picker previews, served at `capture://localhost/preview/{id}`. Bounded
    /// so browsing a long source list cannot grow memory without limit.
    previews: Vec<(u64, Arc<Image>)>,
    live_previews: Vec<(u64, Arc<Image>)>,
    /// The overlay's hover preview of the selected window, served at
    /// `capture://localhost/hover/{id}`. One slot of its own, so a hover can never
    /// evict a picker preview, the latest frame, the published frame or a frame a
    /// settling candidate holds — and never becomes an auto-OCR observation.
    hover: Option<(u64, Arc<Image>)>,
    next_token: u64,
    /// One monotonic id space shared by `scan` and `capture_frame`, so a frame can be
    /// captured by one and OCR'd by the other without ambiguity.
    next_frame: u64,
}

const MAX_PREVIEWS: usize = 4;
const MAX_RETAINED_FRAMES: usize = 8;

impl Images {
    pub fn put_latest(&mut self, mut image: Image) -> u64 {
        image.info["capturedAt"] = serde_json::json!(std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64);
        self.capture_error = None;
        self.next_frame += 1;
        let id = self.next_frame;
        self.latest = Some((id, Arc::new(image)));
        id
    }

    pub fn put_preview(&mut self, image: Image) -> u64 {
        self.next_token += 1;
        let token = self.next_token;
        self.previews.push((token, Arc::new(image)));
        if self.previews.len() > MAX_PREVIEWS {
            self.previews.remove(0);
        }
        token
    }

    /// Replace the hover preview. Shares the preview token space, so a stale URL
    /// for a replaced hover image 404s instead of resolving to the new one.
    pub fn put_hover(&mut self, image: Image) -> u64 {
        self.next_token += 1;
        let token = self.next_token;
        self.hover = Some((token, Arc::new(image)));
        token
    }

    pub fn hover_image(&self, token: u64) -> Option<&Arc<Image>> {
        self.hover.as_ref().filter(|(known, _)| *known == token).map(|(_, image)| image)
    }

    /// Pin a frame against eviction because its result is now on screen. Shares the
    /// existing allocation rather than copying the pixels.
    pub fn pin_published(&mut self, id: u64) -> bool {
        if self.published.as_ref().is_some_and(|(known, _)| *known == id) {
            return true;
        }
        match self.frame(id) {
            Some(image) => {
                let image = image.clone();
                self.published = Some((id, image));
                true
            }
            None => false,
        }
    }

    /// Pin frame `id` for `owner` (the page asking: its webview's label).
    pub fn pin_candidate(&mut self, id: u64, owner: &str) -> bool {
        if let Some((_, owners)) = self.retained.get_mut(&id) {
            *owners.entry(owner.to_string()).or_insert(0) += 1;
            return true;
        }
        if self.retained.len() >= MAX_RETAINED_FRAMES {
            return false;
        }
        let Some(image) = self.frame(id).cloned() else {
            return false;
        };
        self.retained.insert(id, (image, HashMap::from([(owner.to_string(), 1)])));
        true
    }

    /// Give back one of `owner`'s pins on frame `id`; false when it held none.
    pub fn release_candidate(&mut self, id: u64, owner: &str) -> bool {
        let Some((_, owners)) = self.retained.get_mut(&id) else {
            return false;
        };
        let Some(count) = owners.get_mut(owner) else {
            return false;
        };
        *count -= 1;
        if *count == 0 {
            owners.remove(owner);
        }
        if owners.is_empty() {
            self.retained.remove(&id);
        }
        true
    }

    /// Give back every pin `owner` holds: its page is loading afresh (a reload, which in
    /// development comes with every edit of a page) or its window is gone, and nothing on it
    /// will ever release them. Kept, they filled the slots until no frame could be pinned
    /// (Auto OCR failed every recognition until the app restarted). Returns how many frames it
    /// held.
    pub fn release_owner(&mut self, owner: &str) -> usize {
        let mut released = 0;
        self.retained.retain(|_, (_, owners)| {
            if owners.remove(owner).is_some() {
                released += 1;
            }
            !owners.is_empty()
        });
        released
    }

    pub fn frame(&self, id: u64) -> Option<&Arc<Image>> {
        self.retained.get(&id).map(|(image, _)| image).or_else(|| {
            [self.published.as_ref(), self.latest.as_ref()]
                .into_iter()
                .flatten()
                .find(|(known, _)| *known == id)
                .map(|(_, image)| image)
        })
    }

    /// The frame a mining screenshot shows (a dictionary extension's
    /// `tabs.captureVisibleTab`): `wanted` when that frame is still held, otherwise the
    /// frame whose text is on screen, otherwise the newest capture. The flag says whether
    /// `wanted` was the one found.
    pub fn mining_frame(&self, wanted: Option<u64>) -> Option<(u64, bool)> {
        if let Some(id) = wanted.filter(|id| self.frame(*id).is_some()) {
            return Some((id, true));
        }
        self.published.as_ref().or(self.latest.as_ref()).map(|(id, _)| (*id, false))
    }

    /// Preview ownership is separate from OCR and source-picker ownership. Two slots
    /// let the browser finish loading the previous image while its successor arrives.
    pub fn live_preview(&mut self) -> Option<(u64, Arc<Image>)> {
        let (id, image) = self.latest.as_ref()?;
        let result = (*id, image.clone());
        if !self.live_previews.iter().any(|(known, _)| known == id) {
            self.live_previews.push(result.clone());
            if self.live_previews.len() > 2 {
                self.live_previews.remove(0);
            }
        }
        Some(result)
    }

    pub fn live_image(&self, id: u64) -> Option<&Arc<Image>> {
        self.live_previews.iter().find(|(known, _)| *known == id).map(|(_, image)| image)
    }

    pub fn preview(&self, token: u64) -> Option<&Arc<Image>> {
        self.previews.iter().find(|(known, _)| *known == token).map(|(_, image)| image)
    }

    pub fn clear(&mut self) {
        self.latest = None;
        self.published = None;
        self.retained.clear();
        self.previews.clear();
        self.live_previews.clear();
        self.hover = None;
    }
}

/// A cached thumbnail data URI. Thumbnails are expensive — one real ScreenCaptureKit
/// capture each — so a short TTL keeps scrolling a source list from re-capturing.
pub struct Thumbnail {
    pub taken: Instant,
    pub data_uri: Arc<str>,
}

/// One rectangle in which the overlay window takes the mouse, in desktop points.
///
/// The overlay is click-through everywhere else, so this list is the whole of its
/// interactive surface: a rectangle that is missing is a rectangle whose clicks go
/// to the application underneath *and* count as a click away from the dictionary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Entering this rectangle takes the keyboard for the window that published it.
    ///
    /// Scanned words deliberately do not: a word is something to point at, the keyboard
    /// belongs to whatever is being read, and a lookup needs no focus — the modifier
    /// arrives with the pointer instead. The dictionary's own window does, because a
    /// reader whose pointer has reached it has reached for it. Absent in older
    /// payloads, where nothing was focusable, hence the default.
    #[serde(default)]
    pub focus: bool,
    /// Takes the mouse only while Shift is held ([`View::shift_gate`]); otherwise clicks pass
    /// through to the application underneath. The overlay's words and the Text Hooker's card are
    /// drawn over the game's own buttons, so a reader reaches for them by holding Shift, the key
    /// that looks words up anyway. Absent in older payloads, which were always interactive.
    #[serde(default)]
    pub shift: bool,
    /// This rectangle is a dictionary pop-up's card (in the overlay, or in the pop-up host).
    /// Routing ignores it; the diagnostics read it, to find the pop-up the pointer is on (#392).
    #[serde(default)]
    pub popup: bool,
}

impl Region {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }

    pub fn usable(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.width > 0. && self.height > 0.
    }
}

/// Every window's interactive rectangles, keyed by window label.
///
/// More than one window can own part of the desktop: the overlay owns the words it
/// drew, and the dictionary popup's host owns the popup. A press belongs to whichever
/// window claims the point, and to nobody at all only when no window does.
pub type Regions = HashMap<String, Vec<Region>>;

/// What the previous cursor sample saw, so a sample can be read as a transition.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerHistory {
    pub interactive: bool,
    pub down: bool,
    pub over_target: bool,
}

/// What one cursor sample means for one window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerVerdict {
    /// Take the mouse rather than letting it through to whatever is underneath.
    pub interactive: bool,
    /// The pointer is on a lookup target.
    pub over_target: bool,
    /// The pointer has just *arrived* on a lookup target.
    pub take_focus: bool,
}

/// Read one cursor sample against one window's published regions.
///
/// Separated from the poll so the rules are testable, because each of them is a
/// rule about something invisible:
///
///  - a drag that began on a region stays interactive while the button is held, so
///    sliding off the edge mid-drag does not drop the rest of the gesture;
///  - focus is taken on the *rising edge* onto a target, and only when the pointer
///    moved onto it. Resting on one never re-takes focus, and neither does a window
///    that opens under a stationary pointer — the dictionary popup appears next to
///    the word being read, and it must not grab the keyboard from underneath a reader
///    who has not reached for it yet.
pub fn classify_pointer(
    regions: &[Region],
    visible: bool,
    x: f64,
    y: f64,
    down: bool,
    moved: bool,
    was: PointerHistory,
) -> PointerVerdict {
    let hit = visible && regions.iter().any(|r| r.contains(x, y));
    let over_target = visible && regions.iter().any(|r| r.focus && r.contains(x, y));
    PointerVerdict {
        interactive: hit || (was.interactive && down),
        over_target,
        take_focus: over_target && !was.over_target && moved,
    }
}

/// Moved to `platform` with the per-OS samplers; re-exported for existing callers.
pub use crate::platform::Modifiers;

/// Whether a press at this point is a click *away* from everything the app owns.
///
/// The union matters, and it is the whole of the rule. A press inside the dictionary
/// popup, or on a different word, is interaction — even though the popup and the word
/// may be published by two different windows. Only a press that no window claims
/// closes the dictionary, and only on the edge: holding the button down is one press,
/// not one per frame.
pub fn dismissed(regions: &Regions, hidden: &[&str], x: f64, y: f64, down: bool, was_down: bool) -> bool {
    if !down || was_down {
        return false;
    }
    !regions
        .iter()
        .filter(|(label, _)| !hidden.contains(&label.as_str()))
        .any(|(_, rects)| rects.iter().any(|r| r.contains(x, y)))
}

/// Whether the captured window is still the one the reader is looking at.
///
/// Scanned text is a copy of what is on another window. When that window goes behind
/// something else, is minimised or closed, the copy is no longer over anything and
/// has to go — visually *and* as a click target, because an invisible rectangle that
/// still takes the mouse is worse than a visible one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SourceFocus {
    /// The captured window is the frontmost window of the frontmost application.
    pub focused: bool,
    /// It still exists and is on screen — not closed, not minimised, not on another
    /// Space.
    pub present: bool,
    /// One of Kimochi's own windows is in front, so `focused` is being held at what it
    /// was rather than recomputed.
    pub held: bool,
    /// The captured window was the one in front the last time an application other than
    /// Kimochi was. Only a sample establishes it, and Kimochi's own windows carry it
    /// forward: it is what `focused` returns to when the reader moves Kimochi off the text.
    pub source_front: bool,
    /// One of Kimochi's ordinary windows is in front *and* covers some of the text, so
    /// `focused` is false even though the captured window was in front before it.
    pub covered: bool,
    /// The window the comparison was made against, and the captured window it was
    /// compared with. Ids only — never a title. An application can order an auxiliary
    /// window in front of the one being read, and "the popup thinks I left" is only
    /// ever explained by which two windows were compared.
    pub front_window: u32,
    pub source_window: u32,
    /// With a display as the source, the process whose window is on top on that display, our
    /// own aside (`platform::display_front_pid`): what is being read there. `None` for a
    /// window, and where the platform cannot say.
    pub display_app: Option<u32>,
}

impl Default for SourceFocus {
    /// Unknown shows text. Focus is established at startup, but until it is, hiding
    /// everything would be a worse guess than showing it: the reader chose the source.
    fn default() -> Self {
        Self {
            focused: true,
            present: true,
            held: false,
            // Unknown until a sample says so: at startup with Kimochi in front, nothing
            // says the captured window was in front before it.
            source_front: false,
            covered: false,
            front_window: 0,
            source_window: 0,
            display_app: None,
        }
    }
}

/// The window-server id inside a source id, when the source is a window of this
/// platform with a numeric handle at all.
#[allow(dead_code)] // Callers now parse with `SourceId`; kept as the documented helper.
pub fn window_id_of(source_id: &str) -> Option<u32> {
    kimochi_capture::ids::local_window_number(source_id)
}

/// Decide whether the captured window is in front, from one window-server sample.
///
/// Four rules, and each exists because of a way the naive version is wrong:
///
///  - **a display capture is always in front.** A screen capture is of whatever is on
///    that screen, so there is no window whose focus could be lost, and applying
///    window rules to it would blank text for no reason;
///  - **an id this build cannot resolve is unknown, not a display.** A malformed id, or
///    one minted by another platform's backend, points at nothing here: it is neither
///    focused nor present, rather than being waved through as "a screen";
///  - **our reading windows hold the answer.** Hovering the scanned text focuses the
///    overlay, and clicking the dictionary focuses the popup — both make Kimochi
///    frontmost. Recomputing then would decide the source had lost focus and hide the
///    very text being read, which would also close the popup that took the focus: a
///    self-dismissal loop. So while one of those windows is in front, the previous
///    answer stands. Any *other* application takes precedence immediately;
///  - **our ordinary windows hold it only while they are off the text.** `panel_focused`
///    says the main window (or mini mode), Settings or another ordinary window has the
///    keyboard: the reader switched to Kimochi itself. The source is still where it was,
///    just behind Kimochi, so its text stays as long as none of Kimochi's windows is on
///    top of it — Kimochi on another monitor, tucked in a corner, moved aside.
///    `covers_text` (from `cover::covered_now`) says one is: then the text has to go
///    just as it would for any other application. What comes back when Kimochi moves
///    off is `source_front`, whether the source was in front before Kimochi was, not
///    the last `focused`, which the covering window itself turned off;
///  - **no answer is not an answer.** With no frontmost application at all, the
///    window server has nothing to say, and the last answer is better than a guess.
///
/// `front` is the frontmost window *of the frontmost application*, not the topmost
/// window on the desktop — see `platform::front_window`. Kimochi's own windows are
/// ordinary layer-0 windows that float above everything, so by z-order alone the
/// captured window would never be in front once the overlay was up, and its text would
/// never come back.
pub fn source_focus(
    source_id: Option<&str>,
    front: Option<FrontWindow>,
    own_pid: u32,
    panel_focused: bool,
    covers_text: bool,
    bounds: Option<(Rect, bool)>,
    previous: SourceFocus,
) -> SourceFocus {
    let front_window = front.as_ref().and_then(|f| f.window.as_ref()).and_then(SourceId::handle_u32).unwrap_or(0);
    let shown = SourceFocus {
        focused: true,
        present: true,
        held: false,
        source_front: true,
        covered: false,
        front_window,
        source_window: 0,
        display_app: None,
    };
    // No source chosen: nothing to hide.
    let Some(source_id) = source_id else {
        return shown;
    };
    let window = match SourceId::parse(source_id).filter(SourceId::is_local) {
        Some(id) if id.is_display() => return shown,
        Some(id) => id,
        None => return SourceFocus { focused: false, present: false, ..shown },
    };
    let present = bounds.is_some_and(|(_, on_screen)| on_screen);
    let seen = SourceFocus {
        focused: previous.focused,
        present,
        held: false,
        source_front: previous.source_front,
        covered: false,
        front_window,
        source_window: window.handle_u32().unwrap_or(0),
        display_app: None,
    };
    match front {
        None => seen,
        // An explicitly selected own window is OCR fixture content, not a reader panel.
        Some(front)
            if front.pid == own_pid
                && window.pid() == Some(own_pid)
                && front
                    .window
                    .as_ref()
                    .is_some_and(|w| w.platform() == window.platform() && w.handle() == window.handle()) =>
        {
            SourceFocus { focused: true, source_front: true, ..seen }
        }
        Some(front) if front.pid == own_pid && panel_focused && covers_text => {
            SourceFocus { focused: false, covered: true, ..seen }
        }
        Some(front) if front.pid == own_pid && panel_focused => {
            SourceFocus { focused: seen.source_front, held: true, ..seen }
        }
        Some(front) if front.pid == own_pid => SourceFocus { held: true, ..seen },
        Some(front) => {
            let focused = front
                .window
                .as_ref()
                .is_some_and(|w| w.platform() == window.platform() && w.handle() == window.handle());
            SourceFocus { focused, source_front: focused, ..seen }
        }
    }
}

#[derive(Default)]
pub struct View {
    pub revision: u64,
    pub scan: Option<Value>,
    pub status: String,
    pub logs: Vec<Value>,
    /// Every window's published rectangles, Shift-only ones included; what takes the mouse
    /// now is [`View::live_regions`].
    pub regions: Regions,
    /// Whether Shift-only rectangles take the mouse: Shift is held, or a press that began while
    /// it was is still down (a drag of the hook card outlives letting go of Shift).
    pub shift_gate: bool,
    pub source_focus: SourceFocus,
    pub origin: Option<Rect>,
    pub interactive: bool,
    pub dictionary: bool,
    pub dismiss: u64,
    // Panel-facing state, so panels can render without polling an expensive
    // enumeration every tick.
    pub scanning: bool,
    pub auto_ocr: bool,
    pub overlay_visible: bool,
    pub text_overlay_visible: bool,
    pub debug_overlay_visible: bool,
    /// The overlay measured itself being redrawn about ten times a second while a full-screen
    /// app was in front: macOS Game Mode throttles every other app's display updates. The main
    /// window says so beside Show overlay.
    pub overlay_throttled: bool,
    /// Raw frontmost application name, unfiltered. Consumers apply their own rules
    /// (Kimochi's own windows are neutral; unknown focus must not hide text).
    pub frontmost_app: Option<String>,
    pub action_seq: u64,
    pub last_action: Option<String>,
    /// The frame id whose result is currently published. Lets a repeated publish for
    /// the same frame be ignored instead of bumping the revision and re-rendering.
    pub published_frame: Option<u64>,
}

impl View {
    /// The rectangles that take the mouse now: every published one, less the Shift-only ones
    /// while the gate is shut. Windows left with nothing are absent, as if they had published
    /// nothing.
    pub fn live_regions(&self) -> Regions {
        live_regions(&self.regions, self.shift_gate)
    }
}

/// [`View::live_regions`] for a given map and gate.
pub fn live_regions(regions: &Regions, gate: bool) -> Regions {
    regions
        .iter()
        .filter_map(|(label, rects)| {
            let live: Vec<Region> = rects.iter().copied().filter(|r| gate || !r.shift).collect();
            (!live.is_empty()).then(|| (label.clone(), live))
        })
        .collect()
}

/// Whether Shift-only rectangles take the mouse ([`View::shift_gate`]), sample by sample.
///
/// Shift opens it. Once open it is sticky: it stays open while the pointer is over a Shift-only
/// rectangle (a reader glides along a line without holding Shift), while a press begun with it
/// open is still down (a drag of the hook card outlives letting go), and for [`ShiftGate::GRACE`]
/// after the pointer last left one (the gaps between a line's word boxes).
#[derive(Clone, Copy, Debug, Default)]
pub struct ShiftGate {
    open: bool,
    /// When the pointer was last over a Shift-only rectangle while the gate was open.
    inside_at: Option<Instant>,
}

impl ShiftGate {
    pub const GRACE: Duration = Duration::from_millis(350);

    /// One sample: Shift held, a button down, and the pointer over a Shift-only rectangle.
    pub fn update(&mut self, shift: bool, down: bool, over: bool, now: Instant) -> bool {
        let lingering = self.inside_at.is_some_and(|at| now.saturating_duration_since(at) < Self::GRACE);
        let open = shift || (self.open && (down || over || lingering));
        self.inside_at = match (open, over) {
            (false, _) => None,
            (true, true) => Some(now),
            (true, false) => self.inside_at,
        };
        self.open = open;
        open
    }
}

/// When to record what the window server makes of the pointer over the dictionary pop-up (#392:
/// on X11 a pop-up that took neither the wheel nor a selection, with nothing in the log to say
/// why). Sample by sample, it answers with at most one step:
///
/// - [`PopupInputStep::Shown`] a moment after a pop-up appeared (its input shape has settled),
///   at most every [`PopupInputWatch::SHOWN_EVERY`];
/// - [`PopupInputStep::Pressed`] as a press starts over it, at most every
///   [`PopupInputWatch::PRESS_EVERY`], and [`PopupInputStep::Released`] once that press is let
///   go (a grab check needs the press's own implicit grab gone).
#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, Default)]
pub struct PopupInputWatch {
    /// When the pop-up last appeared, until its `Shown` step went (or it went away).
    shown_at: Option<Instant>,
    visible: bool,
    last_shown: Option<Instant>,
    last_press: Option<Instant>,
    was_down: bool,
    /// A `Pressed` step went and its press is still down.
    pressing: bool,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupInputStep {
    Shown,
    Pressed,
    Released,
}

#[cfg(any(target_os = "linux", test))]
impl PopupInputWatch {
    /// How long after a pop-up appears its state is read.
    pub const SETTLE: Duration = Duration::from_millis(400);
    pub const SHOWN_EVERY: Duration = Duration::from_secs(60);
    pub const PRESS_EVERY: Duration = Duration::from_secs(20);

    /// One sample: whether the pop-up has regions, whether the pointer is over them, and
    /// whether the primary button is down.
    pub fn update(&mut self, visible: bool, over: bool, down: bool, now: Instant) -> Option<PopupInputStep> {
        let pressed = down && !self.was_down;
        self.was_down = down;
        if !visible {
            self.shown_at = None;
        } else if !self.visible {
            self.shown_at = Some(now);
        }
        self.visible = visible;
        if self.pressing {
            if !down {
                self.pressing = false;
                return Some(PopupInputStep::Released);
            }
            return None;
        }
        let due =
            |last: Option<Instant>, every: Duration| last.is_none_or(|at| now.saturating_duration_since(at) >= every);
        if pressed && visible && over && due(self.last_press, Self::PRESS_EVERY) {
            self.last_press = Some(now);
            self.pressing = true;
            return Some(PopupInputStep::Pressed);
        }
        if let Some(at) = self.shown_at {
            if now.saturating_duration_since(at) >= Self::SETTLE {
                self.shown_at = None;
                if due(self.last_shown, Self::SHOWN_EVERY) {
                    self.last_shown = Some(now);
                    return Some(PopupInputStep::Shown);
                }
            }
        }
        None
    }
}

/// When to take the pointer back from a game that holds it (#541), sample by sample.
///
/// A game can confine the pointer to its window (Wine's `ClipCursor`, which XWayland turns into a
/// Wayland pointer constraint; SDL's mouse grab). While it has the keyboard too, Hyprland sends
/// every move, click and wheel to it, wherever the pointer is: a dictionary pop-up drawn over the
/// game shows, but its buttons, its scrolling and the click away that closes it all reach the game.
/// The constraint lapses while the game does not have the keyboard, so a layer surface that takes
/// the keyboard for a moment gets the pointer (Hyprland hit-tests it at once) and keeps it once it
/// hands the keyboard back; the game's constraint comes back when the pointer returns to it.
///
/// [`PointerRescue::update`] answers [`RescueStep::Take`] once the pointer has moved over a pop-up
/// (or over the overlay's click-away area while one is up) and none of Kimochi's surfaces has heard
/// it for [`PointerRescue::PATIENCE`] since, and [`RescueStep::Give`] as soon as one does, the
/// pop-up goes, or [`PointerRescue::HOLD`] runs out. A pointer that has not moved proves nothing (a
/// surface can be told the pointer left when it did not): taking the keyboard from a game that
/// holds nothing would only blink its focus. Never while a button is down (a drag), and at most
/// once per [`PointerRescue::REST`], so a compositor that never hands the pointer over costs one
/// short keyboard blink a second at worst, only while a pop-up is up and the pointer moves.
#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, Default)]
pub struct PointerRescue {
    /// Where the pointer was when it was first over a pop-up that did not hear it, and when it
    /// first moved from there (still unheard).
    lost: Option<((f64, f64), Option<Instant>)>,
    /// When the keyboard was taken, until it is given back.
    taken_at: Option<Instant>,
    /// When it was last taken.
    last_take: Option<Instant>,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RescueStep {
    /// Take the keyboard, which takes the pointer from the game.
    Take,
    /// Give the keyboard back to the game; the pointer stays.
    Give,
}

#[cfg(any(target_os = "linux", test))]
impl PointerRescue {
    /// How long after moving the pointer may go unheard. Long enough for the compositor to answer
    /// an ordinary move onto a surface; short next to reaching for a button.
    pub const PATIENCE: Duration = Duration::from_millis(150);
    /// The longest the keyboard is kept from the game.
    pub const HOLD: Duration = Duration::from_millis(500);
    pub const REST: Duration = Duration::from_secs(1);

    /// One sample: whether the pointer is over a pop-up (or the click-away area) with no button
    /// down, whether one of Kimochi's surfaces has the pointer, and where the compositor has it.
    pub fn update(&mut self, over_popup: bool, heard: bool, (x, y): (f64, f64), now: Instant) -> Option<RescueStep> {
        if let Some(at) = self.taken_at {
            if heard || !over_popup || now.saturating_duration_since(at) >= Self::HOLD {
                self.taken_at = None;
                self.lost = None;
                return Some(RescueStep::Give);
            }
            return None;
        }
        if !over_popup || heard {
            self.lost = None;
            return None;
        }
        let ((fx, fy), moved) = self.lost.get_or_insert(((x, y), None));
        if moved.is_none() && ((x - *fx).abs() > 2. || (y - *fy).abs() > 2.) {
            *moved = Some(now);
        }
        let unheard = moved.is_some_and(|at| now.saturating_duration_since(at) >= Self::PATIENCE);
        let rested = self.last_take.is_none_or(|at| now.saturating_duration_since(at) >= Self::REST);
        if !unheard || !rested {
            return None;
        }
        self.taken_at = Some(now);
        self.last_take = Some(now);
        Some(RescueStep::Take)
    }

    /// Whether the pointer is lost to something else, or the keyboard taken to win it back: its
    /// position is wanted at every sample meanwhile.
    pub fn active(&self) -> bool {
        self.taken_at.is_some() || self.lost.is_some()
    }
}

/// Whether one of Kimochi's surfaces really has the pointer at `(x, y)` (the compositor's cursor),
/// given where it last heard it and how long ago (`heard`). GTK can be left with an enter and no
/// leave when a game takes the pointer back (#541), so having heard it once is not enough: the
/// surface must have heard it a moment ago, or the pointer must not have moved since.
#[cfg(any(target_os = "linux", test))]
pub fn surface_hears(heard: Option<(f64, f64, Duration)>, x: f64, y: f64) -> bool {
    /// About two samples of the cursor poll: a pointer still moving over the surface is heard
    /// more often than that.
    const RECENT: Duration = Duration::from_millis(40);
    heard.is_some_and(|(hx, hy, ago)| ago <= RECENT || ((hx - x).abs() <= 2. && (hy - y).abs() <= 2.))
}

/// Hover lookup (`overlayHoverLookup`): whether the pointer is reading or just travelling.
///
/// With hover lookup on, the overlay's words are looked up with no key held, but only once the
/// pointer has stayed slow over them for [`HoverIntent::DWELL`]. Crossing the screen to click
/// something in the game passes over text without a pop-up flashing up at every word on the
/// way; resting on a word, or gliding slowly along a line, reads it. Nothing here takes the
/// mouse: it only says which samples the lookup feed treats as if the lookup key were held.
#[derive(Clone, Copy, Debug, Default)]
pub struct HoverIntent {
    /// The last sample: where, and when.
    last: Option<(f64, f64, Instant)>,
    /// Since when the pointer has been slower than [`HoverIntent::TRAVEL_SPEED`].
    slow_since: Option<Instant>,
    /// Where the last press was let go, until the pointer moves away from it.
    released_at: Option<(f64, f64)>,
}

impl HoverIntent {
    /// How long the pointer has to stay slow before it reads.
    pub const DWELL: Duration = Duration::from_millis(120);
    /// Faster than this (desktop units a second) is travelling, not reading.
    pub const TRAVEL_SPEED: f64 = 900.0;
    /// How far the pointer has to move after a click before it reads again (desktop units).
    pub const MOVE_AFTER_CLICK: f64 = 3.0;

    /// One sample of the pointer (`down`: a button is held); whether it is reading now.
    ///
    /// Never while a button is down, and not after it until the pointer has moved: a click with
    /// the pointer resting on the text (advancing a visual novel) closes the pop-up, and the
    /// release must not open it again at once. The dwell starts over from the move.
    pub fn update(&mut self, x: f64, y: f64, down: bool, now: Instant) -> bool {
        if down {
            self.last = Some((x, y, now));
            self.slow_since = None;
            self.released_at = Some((x, y));
            return false;
        }
        if let Some((rx, ry)) = self.released_at {
            if (x - rx).hypot(y - ry) < Self::MOVE_AFTER_CLICK {
                self.last = Some((x, y, now));
                self.slow_since = None;
                return false;
            }
            self.released_at = None;
        }
        let speed = self.last.map_or(0.0, |(px, py, at)| {
            let distance = (x - px).hypot(y - py);
            let seconds = now.saturating_duration_since(at).as_secs_f64();
            if distance == 0.0 {
                0.0
            } else if seconds <= 0.0 {
                f64::INFINITY
            } else {
                distance / seconds
            }
        });
        self.last = Some((x, y, now));
        if speed > Self::TRAVEL_SPEED {
            self.slow_since = None;
            return false;
        }
        let since = *self.slow_since.get_or_insert(now);
        now.saturating_duration_since(since) >= Self::DWELL
    }

    /// Forgets the pointer (hover lookup turned off, or no sample to go on).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// One pending notification is enough: the receiver reads the latest view.
/// A write while it is emitting stays pending for the next pass.
pub struct ViewStore {
    inner: Mutex<(View, BroadcastState)>,
    changed: OnceLock<std::sync::mpsc::SyncSender<()>>,
    cursor: OnceLock<std::thread::Thread>,
}

impl ViewStore {
    pub fn new(view: View) -> Self {
        let previous = BroadcastState::new(&view);
        Self { inner: Mutex::new((view, previous)), changed: OnceLock::new(), cursor: OnceLock::new() }
    }

    pub fn subscribe(&self) -> std::sync::mpsc::Receiver<()> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        self.changed.set(tx).expect("one state broadcaster");
        rx
    }

    pub fn register_cursor(&self) {
        self.cursor.set(std::thread::current()).expect("one cursor poll");
    }

    pub fn notify_state(&self) {
        if let Some(tx) = self.changed.get() {
            let _ = tx.try_send(());
        }
    }

    pub fn lock(&self) -> std::sync::LockResult<ViewGuard<'_>> {
        let wrap = |view| ViewGuard { view, store: self, changed: false, idle: false };
        self.inner.lock().map(wrap).map_err(|e| std::sync::PoisonError::new(wrap(e.into_inner())))
    }
}

/// All writers, including hotkeys and background OCR, go through this guard.
/// Read-only locks never signal. Capture input availability before the first write.
pub struct ViewGuard<'a> {
    view: std::sync::MutexGuard<'a, (View, BroadcastState)>,
    store: &'a ViewStore,
    changed: bool,
    idle: bool,
}

impl std::ops::Deref for ViewGuard<'_> {
    type Target = View;
    fn deref(&self) -> &View {
        &self.view.0
    }
}

impl std::ops::DerefMut for ViewGuard<'_> {
    fn deref_mut(&mut self) -> &mut View {
        if !self.changed {
            self.idle = self.view.0.regions.is_empty() && !self.view.0.dictionary;
            self.changed = true;
        }
        &mut self.view.0
    }
}

impl Drop for ViewGuard<'_> {
    fn drop(&mut self) {
        if self.changed {
            if self.idle && (!self.view.0.regions.is_empty() || self.view.0.dictionary) {
                if let Some(cursor) = self.store.cursor.get() {
                    cursor.unpark();
                }
            }
            let (view, previous) = &mut *self.view;
            if previous.update(view) {
                self.store.notify_state();
            }
        }
    }
}

/// Exactly the view fields watched by the panel broadcaster. Comparing here
/// keeps pointer movement, region updates and repeated writes off its queue.
/// Strings retain their buffers and only copy when the content changes.
pub struct BroadcastState {
    flags: BroadcastFlags,
    status: String,
    frontmost: Option<String>,
}

#[derive(PartialEq)]
struct BroadcastFlags {
    revision: u64,
    action_seq: u64,
    scanning: bool,
    auto_ocr: bool,
    overlays: (bool, bool, bool),
    dictionary: bool,
    dismiss: u64,
    logs: usize,
    focus: SourceFocus,
    throttled: bool,
}

impl BroadcastFlags {
    fn new(v: &View) -> Self {
        Self {
            revision: v.revision,
            action_seq: v.action_seq,
            scanning: v.scanning,
            auto_ocr: v.auto_ocr,
            overlays: (v.overlay_visible, v.text_overlay_visible, v.debug_overlay_visible),
            dictionary: v.dictionary,
            dismiss: v.dismiss,
            logs: v.logs.len(),
            focus: v.source_focus,
            throttled: v.overlay_throttled,
        }
    }
}

impl BroadcastState {
    pub fn new(v: &View) -> Self {
        Self { flags: BroadcastFlags::new(v), status: v.status.clone(), frontmost: v.frontmost_app.clone() }
    }

    pub fn update(&mut self, v: &View) -> bool {
        let flags = BroadcastFlags::new(v);
        let mut changed = self.flags != flags;
        self.flags = flags;
        if self.status != v.status {
            self.status.clone_from(&v.status);
            changed = true;
        }
        if self.frontmost != v.frontmost_app {
            self.frontmost.clone_from(&v.frontmost_app);
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod notification_tests {
    use super::*;

    #[test]
    fn pointer_and_repeated_writes_do_not_wake_the_broadcaster() {
        let store = ViewStore::new(View::default());
        let changes = store.subscribe();
        for i in 0..1000 {
            let mut v = store.lock().unwrap();
            v.interactive = i % 2 == 0;
            v.shift_gate = !v.interactive;
            v.regions.insert("overlay".into(), vec![Region::default()]);
            v.status = String::new();
        }
        assert!(changes.try_recv().is_err());
        store.lock().unwrap().dismiss += 1;
        assert!(changes.try_recv().is_ok());
    }

    #[test]
    fn only_writes_wake_the_broadcaster_and_bursts_coalesce() {
        let store = ViewStore::new(View::default());
        let changes = store.subscribe();
        assert_eq!(store.lock().unwrap().revision, 0);
        assert!(changes.try_recv().is_err());
        store.lock().unwrap().status = "reading".into();
        store.lock().unwrap().revision += 1;
        assert!(changes.try_recv().is_ok());
        assert!(changes.try_recv().is_err());
        store.notify_state();
        assert!(changes.try_recv().is_ok());
    }

    #[test]
    fn publishing_input_wakes_a_parked_cursor() {
        for dictionary in [false, true] {
            let store = Arc::new(ViewStore::new(View::default()));
            let worker = store.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let poll = std::thread::spawn(move || {
                worker.register_cursor();
                tx.send(()).unwrap();
                std::thread::park_timeout(Duration::from_secs(5));
                tx.send(()).unwrap();
            });
            rx.recv().unwrap();
            if dictionary {
                store.lock().unwrap().dictionary = true;
            } else {
                store.lock().unwrap().regions.insert("overlay".into(), vec![Region::default()]);
            }
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
            poll.join().unwrap();
        }
    }
}

pub struct Service {
    pub backend: Mutex<Box<dyn CaptureBackend>>,
    /// The local first-pass text observer, behind its own lock.
    ///
    /// Separate from `backend` so an observation cannot be held up by a capture
    /// or a source enumeration, and vice versa. On a platform with no observer
    /// this is the honest stub, which reports unsupported and reads nothing.
    pub observer: Mutex<crate::text_observer::Observers>,
    pub images: Mutex<Images>,
    pub settings: Arc<Settings>,
    pub view: ViewStore,
    /// The committed source id. Session-scoped and never persisted directly; a
    /// descriptive record is persisted instead and resolved on restart.
    pub selection: Mutex<Option<String>>,
    /// The source id whose geometry is currently being tracked, if any.
    pub watching: Mutex<Option<String>>,
    /// The tracked window fills its display: a full-screen app (its own Space on macOS) or a
    /// borderless full-screen window. Set by the source watch; it picks which of the window's
    /// two saved crops applies (see `shaped_crop_key`).
    pub source_fullscreen: AtomicBool,
    /// Per-sender relay sequence, so a receiver can drop a redelivered message.
    pub relay_seq: Mutex<HashMap<String, u64>>,
    /// One streaming relay receiver per WebView; replaced when its document reloads.
    pub relay_channels: Mutex<HashMap<String, tauri::ipc::Channel<tauri::ipc::InvokeResponseBody>>>,
    pub scanning: AtomicBool,
    pub thumbnails: Mutex<HashMap<String, Thumbnail>>,
    /// Application icons keyed by localized name. `None` records a miss so a window
    /// with no owning running application is not re-resolved on every catalog call.
    pub icons: Mutex<HashMap<String, Option<Arc<str>>>>,
}

pub type Shared = Arc<Service>;

impl Service {
    pub fn set_status(&self, status: impl Into<String>) {
        self.view.lock().unwrap().status = status.into();
    }

    pub fn log(&self, value: Value) {
        let mut view = self.view.lock().unwrap();
        view.logs.push(value);
        if view.logs.len() > 60 {
            view.logs.remove(0);
        }
    }
}

/// capture-core calls a screen a "display"; the renderer's `CaptureSource` and its
/// `isScreenSource` check call it a "screen". The native catalog keeps the native
/// word, and everything persisted or handed to the frontend uses the frontend's.
pub fn descriptor_type(kind: &str) -> &str {
    match kind {
        "display" => "screen",
        other => other,
    }
}

/// A stable key for per-source settings, matching Electron's per-application crop
/// storage: application name first, then window title, then the source kind.
///
/// The kind is normalised first, so a key minted at commit time and one derived from
/// a restored descriptor agree even in the no-name fallback.
pub fn descriptor_key(kind: &str, name: &str, app: Option<&str>) -> String {
    match app {
        Some(app) if !app.trim().is_empty() => app.trim().to_string(),
        _ if !name.trim().is_empty() => name.trim().to_string(),
        _ => format!("{}:unknown", descriptor_type(kind)),
    }
}

/// The crop key for a window in its current shape. A window that goes full screen changes
/// shape completely (a 4:3 window becomes an ultrawide display with the game pillarboxed in
/// it), so a region drawn on one shape is meaningless on the other: each shape keeps its own,
/// and going back to a window brings its region back.
pub fn shaped_crop_key(key: String, kind: &str, fullscreen: bool) -> String {
    if fullscreen && descriptor_type(kind) == "window" {
        format!("{key} (full screen)")
    } else {
        key
    }
}

#[cfg(test)]
mod crop_key_tests {
    use super::*;

    #[test]
    fn a_full_screen_window_keeps_its_own_crop() {
        assert_eq!(shaped_crop_key("OpenEmu".into(), "window", false), "OpenEmu");
        assert_eq!(shaped_crop_key("OpenEmu".into(), "window", true), "OpenEmu (full screen)");
        // A display is always the whole screen: one crop.
        assert_eq!(shaped_crop_key("Display".into(), "display", true), "Display");
        assert_eq!(shaped_crop_key("Display".into(), "screen", true), "Display");
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;
    use kimochi_capture::Platform;

    const SOURCE_WINDOW: u32 = 15970;
    const SOURCE_PID: u32 = 56963;
    const OWN_PID: u32 = 4242;

    /// A window id as this build's backend mints it (`macos:window:15970:56963` on
    /// macOS), so the focus rules are exercised on every OS.
    fn source() -> String {
        SourceId::window(Platform::current(), SOURCE_WINDOW, SOURCE_PID).to_string()
    }

    fn display() -> String {
        SourceId::display(Platform::current(), 1).to_string()
    }

    /// The front window of the frontmost application; window `0` is "no ordinary
    /// window on screen".
    fn front(window: u32, pid: u32) -> Option<FrontWindow> {
        Some(FrontWindow { window: (window != 0).then(|| SourceId::window(Platform::current(), window, pid)), pid })
    }

    fn on_screen() -> Option<(Rect, bool)> {
        Some((Rect { x: 100., y: 200., width: 512., height: 796. }, true))
    }

    fn shown() -> SourceFocus {
        SourceFocus { focused: true, present: true, ..SourceFocus::default() }
    }

    #[test]
    fn a_window_id_is_read_out_of_the_source_id() {
        assert_eq!(window_id_of(&source()), Some(SOURCE_WINDOW));
        assert_eq!(window_id_of(&display()), None);
        assert_eq!(window_id_of("macos:window:"), None);
        assert_eq!(window_id_of("macos:window:not-a-number:1"), None);
    }

    #[test]
    fn the_captured_window_in_front_is_focused() {
        let focus = source_focus(
            Some(source().as_str()),
            front(SOURCE_WINDOW, 9001),
            OWN_PID,
            false,
            true,
            on_screen(),
            SourceFocus::default(),
        );
        assert!(focus.focused);
        assert!(focus.present);
        assert!(!focus.held);
    }

    #[test]
    fn another_window_of_the_same_application_is_not_the_source() {
        // The reason this asks the window server rather than comparing application
        // names: the owner is identical and the text still has to go.
        let focus = source_focus(
            Some(source().as_str()),
            front(SOURCE_WINDOW + 1, 9001),
            OWN_PID,
            false,
            true,
            on_screen(),
            shown(),
        );
        assert!(!focus.focused);
    }

    #[test]
    fn a_minimised_or_offscreen_window_is_not_present() {
        let minimised = Some((Rect { x: 0., y: 0., width: 512., height: 796. }, false));
        let focus =
            source_focus(Some(source().as_str()), front(SOURCE_WINDOW, 9001), OWN_PID, false, true, minimised, shown());
        assert!(!focus.present);
    }

    #[test]
    fn a_window_that_has_gone_is_not_present() {
        let focus = source_focus(Some(source().as_str()), front(7777, 9001), OWN_PID, false, true, None, shown());
        assert!(!focus.present);
        assert!(!focus.focused);
    }

    #[test]
    fn a_selected_own_fixture_establishes_focus_and_panels_then_hold_it() {
        let source = SourceId::window(Platform::current(), SOURCE_WINDOW, OWN_PID).to_string();
        // From a false answer: before the fix an own window in front only held the previous
        // value, so starting from the default (`focused: true`) would pass without the fix.
        let previous = SourceFocus { focused: false, ..SourceFocus::default() };
        let focus =
            source_focus(Some(&source), front(SOURCE_WINDOW, OWN_PID), OWN_PID, false, true, on_screen(), previous);
        assert!(focus.focused);
        assert!(!focus.held);
        let panel =
            source_focus(Some(&source), front(SOURCE_WINDOW + 1, OWN_PID), OWN_PID, false, true, on_screen(), focus);
        assert!(panel.focused);
        assert!(panel.held);
    }

    #[test]
    fn our_own_windows_hold_the_answer_instead_of_answering_it() {
        // Hovering the scanned text focuses the overlay and clicking the dictionary
        // focuses the popup. Recomputing then would decide the source had lost focus,
        // hide the text being read, and close the popup that took the focus.
        let focus =
            source_focus(Some(source().as_str()), front(1234, OWN_PID), OWN_PID, false, true, on_screen(), shown());
        assert!(focus.focused, "the reader is still reading the same window");
        assert!(focus.held);
    }

    #[test]
    fn switching_to_the_main_window_puts_the_source_behind() {
        // The reader left the game for Kimochi's main window or Settings: the game is
        // behind it now, and text drawn over the game would float over Kimochi instead.
        let focus =
            source_focus(Some(source().as_str()), front(1234, OWN_PID), OWN_PID, true, true, on_screen(), shown());
        assert!(!focus.focused);
        assert!(!focus.held);
        // Back in the game, the text returns.
        let back = source_focus(
            Some(source().as_str()),
            front(SOURCE_WINDOW, SOURCE_PID),
            OWN_PID,
            false,
            true,
            on_screen(),
            focus,
        );
        assert!(back.focused);
    }

    /// The reader was in the game: what every Kimochi-in-front case below starts from.
    fn in_game() -> SourceFocus {
        source_focus(
            Some(source().as_str()),
            front(SOURCE_WINDOW, SOURCE_PID),
            OWN_PID,
            false,
            false,
            on_screen(),
            SourceFocus::default(),
        )
    }

    /// The main window (or mini mode, Settings…) in front, covering the text or not.
    fn in_kimochi(covers: bool, previous: SourceFocus) -> SourceFocus {
        source_focus(Some(source().as_str()), front(1234, OWN_PID), OWN_PID, true, covers, on_screen(), previous)
    }

    #[test]
    fn the_main_window_off_the_text_keeps_it_on_screen() {
        // Kimochi on another monitor, in mini mode in a corner, or moved aside.
        let game = in_game();
        assert!(game.focused && game.source_front);
        let focus = in_kimochi(false, game);
        assert!(focus.focused, "nothing of Kimochi is over the text");
        assert!(focus.held);
        assert!(!focus.covered);
    }

    #[test]
    fn the_main_window_over_the_text_hides_it() {
        let focus = in_kimochi(true, in_game());
        assert!(!focus.focused);
        assert!(focus.covered);
        assert!(!focus.held);
        assert!(focus.source_front, "the game was in front before Kimochi");
    }

    #[test]
    fn moving_kimochi_off_the_text_brings_it_back() {
        // The covered answer is false; what returns is whether the game was in front.
        let covered = in_kimochi(true, in_game());
        let aside = in_kimochi(false, covered);
        assert!(aside.focused);
        // And back over it, and off again, any number of times.
        let mut focus = aside;
        for i in 0..20 {
            focus = in_kimochi(i % 2 == 0, focus);
            assert_eq!(focus.focused, i % 2 != 0);
        }
    }

    #[test]
    fn kimochi_after_another_application_keeps_the_text_hidden() {
        // Safari came in front of the game, then the reader switched to Kimochi: the game
        // is behind Safari, so its text has nothing to sit over, wherever Kimochi is.
        let safari =
            source_focus(Some(source().as_str()), front(555, 9001), OWN_PID, false, false, on_screen(), in_game());
        assert!(!safari.focused && !safari.source_front);
        let focus = in_kimochi(false, safari);
        assert!(!focus.focused);
    }

    #[test]
    fn kimochi_in_front_at_startup_does_not_show_text_it_cannot_place() {
        // Nothing has said the game was in front yet: the previous behaviour stands.
        let focus = in_kimochi(false, SourceFocus::default());
        assert!(!focus.focused);
    }

    #[test]
    fn the_reading_windows_still_hold_after_the_main_window() {
        // From the main window off to the side, the reader hovers a word (the overlay takes
        // the keyboard) and opens the dictionary: both are held, so the text stays.
        let aside = in_kimochi(false, in_game());
        let overlay =
            source_focus(Some(source().as_str()), front(4321, OWN_PID), OWN_PID, false, false, on_screen(), aside);
        assert!(overlay.focused && overlay.held);
        // Back to the game: shown, as always.
        let back = source_focus(
            Some(source().as_str()),
            front(SOURCE_WINDOW, SOURCE_PID),
            OWN_PID,
            false,
            false,
            on_screen(),
            overlay,
        );
        assert!(back.focused && !back.held && back.source_front);
    }

    #[test]
    fn another_application_is_never_excused_by_where_kimochi_is() {
        // The covering rule only applies to Kimochi's own windows.
        for covers in [false, true] {
            let focus =
                source_focus(Some(source().as_str()), front(555, 9001), OWN_PID, false, covers, on_screen(), in_game());
            assert!(!focus.focused);
            assert!(!focus.covered);
        }
    }

    #[test]
    fn a_minimised_source_stays_gone_while_kimochi_is_off_it() {
        let gone = Some((Rect { x: 0., y: 0., width: 512., height: 796. }, false));
        let focus = source_focus(Some(source().as_str()), front(1234, OWN_PID), OWN_PID, true, false, gone, in_game());
        assert!(!focus.present);
    }

    #[test]
    fn a_display_source_ignores_which_of_our_windows_is_focused() {
        let focus = source_focus(Some(display().as_str()), front(1, OWN_PID), OWN_PID, true, true, None, shown());
        assert!(focus.focused);
    }

    #[test]
    fn holding_preserves_a_hidden_state_as_well_as_a_shown_one() {
        let hidden = SourceFocus { focused: false, present: true, ..SourceFocus::default() };
        let focus =
            source_focus(Some(source().as_str()), front(1234, OWN_PID), OWN_PID, false, true, on_screen(), hidden);
        assert!(!focus.focused);
    }

    #[test]
    fn another_application_takes_precedence_over_a_held_answer() {
        let held = SourceFocus { focused: true, present: true, held: true, ..SourceFocus::default() };
        let focus = source_focus(Some(source().as_str()), front(555, 9001), OWN_PID, false, true, on_screen(), held);
        assert!(!focus.focused);
        assert!(!focus.held);
    }

    #[test]
    fn hovering_our_own_window_repeatedly_cannot_drift() {
        // The self-dismissal loop this exists to prevent: each sample holds, so the
        // answer never decays while the reader interacts with the dictionary.
        let mut focus = shown();
        for _ in 0..50 {
            focus =
                source_focus(Some(source().as_str()), front(1234, OWN_PID), OWN_PID, false, true, on_screen(), focus);
        }
        assert!(focus.focused);
    }

    #[test]
    fn no_frontmost_application_keeps_the_last_answer() {
        // The window server has nothing to say, and a guess would blink the text.
        let focus = source_focus(Some(source().as_str()), None, OWN_PID, false, true, on_screen(), shown());
        assert!(focus.focused);
        assert!(!focus.held);
    }

    #[test]
    fn our_own_windows_floating_above_the_source_do_not_count_as_being_in_front() {
        // The regression this rule exists for. Kimochi's windows are ordinary layer-0
        // windows that float above everything, so the topmost window on the desktop is
        // almost always one of ours. Answering by z-order alone left the captured
        // window permanently "behind" once the overlay was up, and its text never came
        // back. `front` is the frontmost window of the frontmost *application*: while
        // the reader is in the captured app, that is the captured window, whatever is
        // floating over it.
        let focus = source_focus(
            Some(source().as_str()),
            front(SOURCE_WINDOW, 56963),
            OWN_PID,
            false,
            true,
            on_screen(),
            SourceFocus { focused: false, present: true, ..SourceFocus::default() },
        );
        assert!(focus.focused, "the reader is in the captured window again");
    }

    #[test]
    fn an_application_with_no_ordinary_window_on_screen_is_not_the_source() {
        // A menu-bar agent, or an app whose windows are all minimised: window 0 matches
        // nothing, which is the right answer, and the pid still identifies the owner.
        let focus = source_focus(Some(source().as_str()), front(0, 9001), OWN_PID, false, true, on_screen(), shown());
        assert!(!focus.focused);

        let ours = source_focus(Some(source().as_str()), front(0, OWN_PID), OWN_PID, false, true, on_screen(), shown());
        assert!(ours.held, "and ours is still recognised as ours");
        assert!(ours.focused);
    }

    #[test]
    fn a_display_capture_is_always_in_front() {
        // A screen capture is of whatever is on that screen: there is no window whose
        // focus could be lost, and window rules would blank it for no reason.
        for front in [None, front(1, 9001), front(2, OWN_PID)] {
            let focus = source_focus(Some(display().as_str()), front, OWN_PID, false, true, None, shown());
            assert!(focus.focused);
            assert!(focus.present);
        }
    }

    #[test]
    fn an_id_this_build_cannot_resolve_is_unknown_not_a_display() {
        // A malformed id used to fall through to the display rule and count as
        // "focused, present". It points at nothing, so it is neither.
        let foreign = if Platform::current() == Platform::MacOs {
            "windows:window:0x000A0B2C:4242"
        } else {
            "macos:window:15970:56963"
        };
        for id in ["", "macos:window:", "nonsense", "amiga:display:1", foreign] {
            for front in [None, front(SOURCE_WINDOW, 9001), front(1, OWN_PID)] {
                let focus = source_focus(Some(id), front, OWN_PID, false, true, on_screen(), shown());
                assert!(!focus.focused, "{id:?}");
                assert!(!focus.present, "{id:?}");
                assert!(!focus.held, "{id:?}");
            }
        }
    }

    #[test]
    fn no_source_at_all_shows_rather_than_hides() {
        let focus = source_focus(None, front(1, 9001), OWN_PID, false, true, None, SourceFocus::default());
        assert!(focus.focused);
        assert!(focus.present);
    }

    #[test]
    fn the_unknown_state_shows_text_rather_than_hiding_it_forever() {
        // What the view starts with, before the first sample. The reader chose the
        // source; hiding everything until something unrelated happens is the failure
        // this default exists to avoid.
        let unknown = SourceFocus::default();
        assert!(unknown.focused);
        assert!(unknown.present);
    }
}

#[cfg(test)]
mod pointer_tests {
    use super::*;

    fn region(x: f64, y: f64, focus: bool) -> Region {
        Region { x, y, width: 100., height: 40., focus, shift: false, popup: false }
    }

    /// The overlay owns a word it drew; a separate window owns the dictionary popup
    /// that opened over it. Two windows, one desktop.
    fn desktop() -> Regions {
        Regions::from([
            ("overlay".to_string(), vec![region(200., 500., true)]),
            ("popup-host".to_string(), vec![region(200., 300., true)]),
        ])
    }

    fn look(regions: &Regions, label: &str, x: f64, y: f64, down: bool, was: PointerHistory) -> PointerVerdict {
        classify_pointer(&regions[label], true, x, y, down, true, was)
    }

    /// The pointer has not moved since the previous sample.
    fn resting(regions: &Regions, label: &str, x: f64, y: f64, was: PointerHistory) -> PointerVerdict {
        classify_pointer(&regions[label], true, x, y, false, false, was)
    }

    #[test]
    fn a_press_inside_the_popup_is_interaction_not_a_dismissal() {
        // The whole of the original fault: with no rectangle for the popup, this
        // press went to the application underneath *and* closed the dictionary.
        let regions = desktop();
        assert!(!dismissed(&regions, &[], 250., 320., true, false));
        assert!(look(&regions, "popup-host", 250., 320., true, PointerHistory::default()).interactive);
    }

    #[test]
    fn a_press_on_a_different_word_changes_the_lookup_rather_than_dismissing_it() {
        let regions = desktop();
        assert!(!dismissed(&regions, &[], 250., 520., true, false));
        assert!(look(&regions, "overlay", 250., 520., true, PointerHistory::default()).interactive);
    }

    #[test]
    fn a_press_the_popup_owns_does_not_dismiss_even_though_the_overlay_does_not_own_it() {
        // The union is the rule. Asking only the overlay would close the dictionary
        // the moment it was clicked, because the popup belongs to another window.
        let regions = desktop();
        assert!(!look(&regions, "overlay", 250., 320., true, PointerHistory::default()).interactive);
        assert!(!dismissed(&regions, &[], 250., 320., true, false));
    }

    #[test]
    fn a_press_on_bare_desktop_still_dismisses() {
        assert!(dismissed(&desktop(), &[], 900., 900., true, false));
    }

    #[test]
    fn holding_the_button_down_dismisses_once_not_every_frame() {
        let regions = desktop();
        let mut was_down = false;
        let mut dismissals = 0;
        for _ in 0..30 {
            dismissals += u32::from(dismissed(&regions, &[], 900., 900., true, was_down));
            was_down = true;
        }
        assert_eq!(dismissals, 1);
    }

    #[test]
    fn a_hidden_window_stops_claiming_its_rectangles() {
        // Hiding the overlay is a view flag, not a close: its rectangles are still
        // published, and a press over where its text used to be must dismiss.
        let regions = desktop();
        assert!(!dismissed(&regions, &[], 250., 520., true, false));
        assert!(dismissed(&regions, &["overlay"], 250., 520., true, false));
        assert!(!dismissed(&regions, &["overlay"], 250., 320., true, false));
    }

    #[test]
    fn a_drag_that_began_on_a_region_survives_leaving_it() {
        // Selecting text in the popup, or dragging its scrollbar, ends up outside.
        let regions = desktop();
        let was = PointerHistory { interactive: true, down: true, over_target: true };
        let v = look(&regions, "popup-host", 5000., 5000., true, was);
        assert!(v.interactive, "the rest of the gesture belongs to the popup");
        assert!(!dismissed(&regions, &[], 5000., 5000., true, true));
    }

    #[test]
    fn focus_is_taken_on_arrival_and_not_again_while_resting() {
        let regions = desktop();
        let first = look(&regions, "overlay", 250., 520., false, PointerHistory::default());
        assert!(first.take_focus, "arriving on a word must make the window key");

        let mut was = PointerHistory { interactive: first.interactive, down: false, over_target: first.over_target };
        for _ in 0..60 {
            let v = look(&regions, "overlay", 250., 520., false, was);
            assert!(!v.take_focus, "resting on a word must not re-take focus");
            was.over_target = v.over_target;
            was.interactive = v.interactive;
        }
    }

    #[test]
    fn moving_across_the_transparent_desktop_never_takes_focus() {
        let regions = desktop();
        let mut was = PointerHistory::default();
        for step in 0..200 {
            let v = look(&regions, "overlay", 900. + f64::from(step), 900., false, was);
            assert!(!v.take_focus);
            assert!(!v.interactive);
            was.over_target = v.over_target;
            was.interactive = v.interactive;
        }
    }

    #[test]
    fn the_region_select_drag_rectangle_is_not_a_focus_target() {
        // It covers the whole display: focusing on entry would mean focusing on any
        // pointer movement at all.
        let whole_display =
            vec![Region { x: 0., y: 0., width: 3440., height: 1440., focus: false, shift: false, popup: false }];
        let v = classify_pointer(&whole_display, true, 1000., 700., false, true, PointerHistory::default());
        assert!(v.interactive, "the drag still needs every event on the display");
        assert!(!v.take_focus);
    }

    #[test]
    fn leaving_and_returning_takes_focus_again() {
        let regions = desktop();
        let on = look(&regions, "overlay", 250., 520., false, PointerHistory::default());
        assert!(on.take_focus);
        let off = look(
            &regions,
            "overlay",
            900.,
            900.,
            false,
            PointerHistory { interactive: on.interactive, down: false, over_target: on.over_target },
        );
        assert!(!off.take_focus);
        let back = look(
            &regions,
            "overlay",
            250.,
            520.,
            false,
            PointerHistory { interactive: off.interactive, down: false, over_target: off.over_target },
        );
        assert!(back.take_focus);
    }

    #[test]
    fn a_hidden_window_owns_nothing_and_focuses_nothing() {
        let regions = desktop();
        let v = classify_pointer(&regions["overlay"], false, 250., 520., true, true, PointerHistory::default());
        assert!(!v.interactive);
        assert!(!v.over_target);
        assert!(!v.take_focus);
    }

    #[test]
    fn region_edges_are_half_open_so_adjacent_rectangles_do_not_overlap() {
        let r = region(200., 500., true);
        assert!(r.contains(200., 500.));
        assert!(!r.contains(300., 540.));
        assert!(r.contains(299.9, 539.9));
    }

    #[test]
    fn shift_only_rectangles_take_the_mouse_only_while_the_gate_is_open() {
        let word = Region { shift: true, ..region(0., 0., false) };
        let popup = region(200., 0., true);
        let mut regions = Regions::new();
        regions.insert("overlay".into(), vec![word, popup]);
        regions.insert("hook".into(), vec![word]);
        let shut = live_regions(&regions, false);
        assert_eq!(shut.get("overlay").map(Vec::len), Some(1), "the popup stays, the word goes");
        assert!(!shut.contains_key("hook"), "a window left with nothing is absent");
        let open = live_regions(&regions, true);
        assert_eq!(open.get("overlay").map(Vec::len), Some(2));
        assert_eq!(open.get("hook").map(Vec::len), Some(1));
    }

    #[test]
    fn the_gate_opens_with_shift_and_sticks_while_the_pointer_stays_on_text() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut gate = ShiftGate::default();
        assert!(!gate.update(false, false, true, at(0)), "text alone never opens it");
        assert!(!gate.update(false, true, true, at(10)), "nor a press without Shift");
        assert!(gate.update(true, false, true, at(20)));
        assert!(gate.update(false, false, true, at(30)), "Shift let go, still on the text");
        assert!(gate.update(false, false, true, at(900)), "for as long as it stays there");
        assert!(gate.update(false, false, false, at(1000)), "a gap between words");
        assert!(gate.update(false, false, true, at(1100)), "and on along the line");
        assert!(gate.update(false, false, false, at(1200)));
        assert!(!gate.update(false, false, false, at(1200 + 351)), "off the text past the grace");
        assert!(!gate.update(false, false, true, at(1600)), "coming back needs Shift again");
    }

    #[test]
    fn a_pop_up_the_pointer_cannot_reach_takes_it_back_once() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut rescue = PointerRescue::default();
        assert_eq!(rescue.update(true, true, (100., 100.), at(0)), None, "heard: nothing to do");
        assert_eq!(rescue.update(true, false, (100., 100.), at(10)), None, "lost, but not for long yet");
        assert!(rescue.active(), "its position is wanted while it is lost");
        assert_eq!(rescue.update(true, false, (140., 120.), at(100)), None, "it moves, still unheard");
        assert_eq!(rescue.update(true, false, (180., 140.), at(249)), None);
        assert_eq!(rescue.update(true, false, (180., 140.), at(250)), Some(RescueStep::Take));
        assert_eq!(rescue.update(true, false, (180., 140.), at(270)), None, "taken once");
        assert_eq!(rescue.update(true, true, (180., 140.), at(290)), Some(RescueStep::Give), "given back once heard");
        assert!(!rescue.active());
        assert_eq!(rescue.update(true, true, (200., 150.), at(400)), None);
    }

    #[test]
    fn a_pointer_that_has_not_moved_proves_nothing() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut rescue = PointerRescue::default();
        // Told the pointer left while it rests on a word (a pop-up opened under it, say).
        for ms in (0..3000).step_by(16) {
            assert_eq!(rescue.update(true, false, (100., 100.5), at(ms)), None, "{ms} ms");
        }
        assert_eq!(rescue.update(true, false, (101.5, 101.), at(3016)), None, "a pixel is not a move");
        assert_eq!(rescue.update(true, false, (120., 100.), at(3032)), None, "a move starts the wait");
        assert_eq!(rescue.update(true, false, (120., 100.), at(3182)), Some(RescueStep::Take));
    }

    #[test]
    fn a_surface_hears_the_pointer_only_while_it_is_really_there() {
        let ms = Duration::from_millis;
        assert!(!surface_hears(None, 10., 10.), "never heard");
        assert!(surface_hears(Some((10., 10., ms(5000))), 10.5, 11.), "the pointer has not moved since");
        assert!(surface_hears(Some((10., 10., ms(20))), 300., 200.), "heard a moment ago: still moving over it");
        assert!(!surface_hears(Some((669., 616., ms(3000))), 486., 465.), "an enter with no leave, long ago");
    }

    #[test]
    fn the_rescue_gives_the_keyboard_back_whatever_happens() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut rescue = PointerRescue::default();
        rescue.update(true, false, (0., 0.), at(0));
        rescue.update(true, false, (10., 0.), at(1));
        assert_eq!(rescue.update(true, false, (10., 0.), at(151)), Some(RescueStep::Take));
        assert_eq!(rescue.update(false, false, (10., 0.), at(170)), Some(RescueStep::Give), "the pop-up went");
        rescue.update(true, false, (10., 0.), at(1200));
        rescue.update(true, false, (30., 0.), at(1201));
        assert_eq!(rescue.update(true, false, (30., 0.), at(1351)), Some(RescueStep::Take));
        assert_eq!(rescue.update(true, false, (30., 0.), at(1850)), None);
        assert_eq!(rescue.update(true, false, (30., 0.), at(1851)), Some(RescueStep::Give), "never held past HOLD");
    }

    #[test]
    fn the_rescue_rests_between_tries_and_leaves_moves_onto_a_pop_up_alone() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut rescue = PointerRescue::default();
        // An ordinary move onto a pop-up: the compositor answers within a few samples.
        assert_eq!(rescue.update(true, false, (0., 0.), at(0)), None);
        assert_eq!(rescue.update(true, false, (20., 0.), at(16)), None);
        assert_eq!(rescue.update(true, true, (40., 0.), at(32)), None);
        assert_eq!(rescue.update(true, false, (40., 0.), at(200)), None, "lost again: the wait starts over");
        // A compositor that never answers: one try a second.
        assert_eq!(rescue.update(true, false, (60., 0.), at(216)), None);
        assert_eq!(rescue.update(true, false, (80., 0.), at(366)), Some(RescueStep::Take));
        assert_eq!(rescue.update(true, false, (90., 0.), at(866)), Some(RescueStep::Give));
        assert_eq!(rescue.update(true, false, (90., 0.), at(1000)), None);
        assert_eq!(rescue.update(true, false, (120., 0.), at(1100)), None);
        assert_eq!(rescue.update(true, false, (120., 0.), at(1365)), None, "resting");
        assert_eq!(rescue.update(true, false, (120., 0.), at(1366)), Some(RescueStep::Take));
        // Off the pop-up (or a button down): the wait is forgotten.
        let mut rescue = PointerRescue::default();
        rescue.update(true, false, (0., 0.), at(0));
        rescue.update(true, false, (50., 0.), at(10));
        assert_eq!(rescue.update(false, false, (50., 0.), at(100)), None);
        assert!(!rescue.active());
        assert_eq!(rescue.update(true, false, (50., 0.), at(200)), None, "a fresh wait");
        assert_eq!(rescue.update(true, false, (50., 0.), at(400)), None, "which needs a move again");
    }

    #[test]
    fn hover_reads_once_the_pointer_rests_and_not_while_it_travels() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut hover = HoverIntent::default();
        assert!(!hover.update(100., 100., false, at(0)), "not on the first sample");
        assert!(!hover.update(100., 100., false, at(60)), "nor before the dwell");
        assert!(hover.update(100., 100., false, at(130)), "resting on a word reads it");
        assert!(hover.update(103., 100., false, at(146)), "gliding slowly along the line keeps reading");
        assert!(!hover.update(160., 100., false, at(162)), "a quick move away is travelling");
        assert!(!hover.update(400., 300., false, at(178)));
        assert!(!hover.update(401., 300., false, at(194)), "slowing down starts the dwell over");
        assert!(!hover.update(401., 300., false, at(250)));
        assert!(hover.update(401., 300., false, at(320)));
        hover.reset();
        assert!(!hover.update(401., 300., false, at(330)), "a reset forgets the dwell");
    }

    #[test]
    fn hover_sweeping_across_text_never_reads() {
        let t0 = Instant::now();
        let mut hover = HoverIntent::default();
        // 1500 points a second, sampled every 16 ms, for a second.
        for tick in 0..60u64 {
            let x = tick as f64 * 24.0;
            assert!(!hover.update(x, 200., false, t0 + Duration::from_millis(tick * 16)), "tick {tick}");
        }
    }

    #[test]
    fn a_click_on_resting_text_does_not_reopen_the_lookup_on_release() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut hover = HoverIntent::default();
        assert!(!hover.update(100., 100., false, at(0)));
        assert!(hover.update(100., 100., false, at(130)), "resting on the line reads it");
        assert!(!hover.update(100., 100., true, at(200)), "a press stops it");
        assert!(!hover.update(100., 100., true, at(260)), "for as long as the button is down");
        assert!(!hover.update(100., 100., false, at(300)), "the release does not read again");
        assert!(!hover.update(101., 100., false, at(1300)), "nor resting there, a second later");
        assert!(!hover.update(110., 100., false, at(1316)), "a move away starts the dwell over");
        assert!(!hover.update(110., 100., false, at(1400)));
        assert!(hover.update(110., 100., false, at(1440)), "and then it reads the new line");
    }

    #[test]
    fn a_press_begun_with_the_gate_open_keeps_it_open_until_release() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut gate = ShiftGate::default();
        assert!(gate.update(true, true, true, at(0)));
        assert!(gate.update(false, true, false, at(5000)), "dragging the card away, Shift let go");
        assert!(!gate.update(false, false, false, at(5010)), "released far from any text");
    }

    #[test]
    fn unusable_rectangles_are_rejected() {
        assert!(region(0., 0., true).usable());
        for bad in [
            Region { width: 0., ..region(0., 0., true) },
            Region { height: -1., ..region(0., 0., true) },
            Region { x: f64::NAN, ..region(0., 0., true) },
            Region { y: f64::INFINITY, ..region(0., 0., true) },
        ] {
            assert!(!bad.usable());
        }
    }

    #[test]
    fn focus_defaults_off_for_a_payload_that_does_not_mention_it() {
        let parsed: Region = serde_json::from_str(r#"{"x":1,"y":2,"width":3,"height":4}"#).expect("region");
        assert!(!parsed.focus);
    }

    #[test]
    fn a_popup_opening_under_a_still_pointer_does_not_take_focus() {
        // The dictionary opens beside the word being read. If it lands under a
        // pointer that has not moved, the reader has not reached for it, and taking
        // the keyboard would stop them moving on to the next word.
        let regions = desktop();
        let v = resting(&regions, "popup-host", 250., 320., PointerHistory::default());
        assert!(v.over_target);
        assert!(!v.take_focus);

        // Moving onto it is the whole difference.
        let moved = look(&regions, "popup-host", 251., 321., false, PointerHistory::default());
        assert!(moved.take_focus);
    }

    #[test]
    fn a_release_is_never_a_dismissal() {
        assert!(!dismissed(&desktop(), &[], 900., 900., false, true));
        assert!(!dismissed(&desktop(), &[], 900., 900., false, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_input_watch_reads_a_settled_popup_then_waits() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = PopupInputWatch::default();
        assert_eq!(w.update(true, false, false, at(0)), None, "not settled yet");
        assert_eq!(w.update(true, false, false, at(200)), None);
        assert_eq!(w.update(true, false, false, at(450)), Some(PopupInputStep::Shown));
        assert_eq!(w.update(true, false, false, at(900)), None, "once per appearance");
        // Hidden and shown again within a minute: not again.
        assert_eq!(w.update(false, false, false, at(1000)), None);
        assert_eq!(w.update(true, false, false, at(1100)), None);
        assert_eq!(w.update(true, false, false, at(1600)), None);
        // A minute later it is.
        assert_eq!(w.update(false, false, false, at(61_000)), None);
        assert_eq!(w.update(true, false, false, at(61_100)), None);
        assert_eq!(w.update(true, false, false, at(61_600)), Some(PopupInputStep::Shown));
    }

    #[test]
    fn popup_input_watch_pairs_a_press_on_the_popup_with_its_release() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = PopupInputWatch::default();
        w.update(true, false, false, at(0));
        w.update(true, false, false, at(500)); // Shown
                                               // A press away from the pop-up is not about it.
        assert_eq!(w.update(true, false, true, at(600)), None);
        assert_eq!(w.update(true, true, true, at(650)), None, "held, not a new press");
        assert_eq!(w.update(true, true, false, at(700)), None);
        assert_eq!(w.update(true, true, true, at(750)), Some(PopupInputStep::Pressed));
        assert_eq!(w.update(true, true, true, at(800)), None, "still held (a selection drag)");
        assert_eq!(w.update(false, false, true, at(850)), None, "the pop-up can close mid-press");
        assert_eq!(w.update(false, false, false, at(900)), Some(PopupInputStep::Released));
        // The next press within the interval is not read again.
        w.update(true, true, false, at(1000));
        assert_eq!(w.update(true, true, true, at(1050)), None);
        w.update(true, true, false, at(1100));
        assert_eq!(w.update(true, true, true, at(21_000)), Some(PopupInputStep::Pressed));
    }

    #[test]
    fn popup_input_watch_ignores_presses_with_no_popup() {
        let t0 = Instant::now();
        let mut w = PopupInputWatch::default();
        assert_eq!(w.update(false, true, true, t0), None);
        assert_eq!(w.update(false, true, false, t0 + Duration::from_millis(10)), None);
    }

    fn image() -> Image {
        Image::encoded(vec![1, 2, 3], Value::Null)
    }

    #[test]
    fn in_flight_frame_remains_publishable_when_a_new_candidate_arrives() {
        let mut images = Images::default();
        let in_flight = images.put_latest(image());
        assert!(images.pin_candidate(in_flight, "overlay"));
        let pending = images.put_latest(image());
        assert!(images.pin_candidate(pending, "overlay"));
        images.put_latest(image());
        assert!(images.frame(in_flight).is_some(), "OCR still owns the first frame");
        assert!(images.pin_published(in_flight), "completed OCR must remain previewable");
        assert!(images.release_candidate(in_flight, "overlay"));
        assert!(images.frame(pending).is_some());
    }

    #[test]
    fn live_preview_tracks_probes_without_revoking_ocr_or_picker_frames() {
        let mut images = Images::default();
        let published = images.put_latest(image());
        assert!(images.pin_published(published));
        let picker = images.put_preview(image());
        let first = images.live_preview().unwrap().0;
        let fresh = images.put_latest(image());
        assert_eq!(images.live_preview().unwrap().0, fresh);
        assert!(images.live_image(first).is_some());
        images.put_latest(image());
        images.live_preview();
        assert!(images.live_image(first).is_none());
        assert!(images.frame(published).is_some());
        assert!(images.preview(picker).is_some());
        assert_eq!(images.live_previews.len(), 2);
    }

    #[test]
    fn retaining_too_many_frames_refuses_without_revoking_existing_owners() {
        let mut images = Images::default();
        for _ in 0..MAX_RETAINED_FRAMES {
            let id = images.put_latest(image());
            assert!(images.pin_candidate(id, "overlay"));
        }
        let refused = images.put_latest(image());
        assert!(!images.pin_candidate(refused, "overlay"));
        assert!(images.frame(1).is_some());
        assert!(images.release_candidate(1, "overlay"));
        assert!(images.pin_candidate(refused, "overlay"));
    }

    #[test]
    fn a_page_that_reloads_gives_back_the_frames_it_held() {
        let mut images = Images::default();
        // The overlay reloaded mid-scan, again and again, never releasing what it had pinned.
        for _ in 0..MAX_RETAINED_FRAMES {
            let id = images.put_latest(image());
            assert!(images.pin_candidate(id, "overlay"));
        }
        let next = images.put_latest(image());
        assert!(!images.pin_candidate(next, "overlay"), "the slots are full");
        assert_eq!(images.release_owner("overlay"), MAX_RETAINED_FRAMES);
        assert!(images.pin_candidate(next, "overlay"), "the reloaded page can pin again");
    }

    #[test]
    fn a_page_gives_back_only_its_own_pins() {
        let mut images = Images::default();
        let shared = images.put_latest(image());
        assert!(images.pin_candidate(shared, "overlay"));
        assert!(images.pin_candidate(shared, "main"));
        assert!(images.pin_candidate(shared, "overlay"));
        assert!(!images.release_candidate(shared, "popup"), "a page that never pinned it");
        assert_eq!(images.release_owner("overlay"), 1);
        assert!(images.frame(shared).is_some(), "the main window still holds it");
        assert!(!images.release_candidate(shared, "overlay"), "already given back");
        assert!(images.release_candidate(shared, "main"));
        assert_eq!(images.release_owner("main"), 0);
    }

    #[test]
    fn mining_frame_prefers_the_wanted_scan_then_the_published_then_the_latest() {
        let mut images = Images::default();
        assert_eq!(images.mining_frame(None), None, "nothing captured yet");
        assert_eq!(images.mining_frame(Some(7)), None);
        let first = images.put_latest(image());
        assert_eq!(images.mining_frame(None), Some((first, false)));
        assert_eq!(images.mining_frame(Some(first)), Some((first, true)));
        assert!(images.pin_published(first));
        let probe = images.put_latest(image());
        assert_eq!(
            images.mining_frame(None),
            Some((first, false)),
            "the frame whose text is on screen wins over a newer probe"
        );
        assert_eq!(images.mining_frame(Some(probe)), Some((probe, true)));
        images.put_latest(image());
        assert_eq!(
            images.mining_frame(Some(probe)),
            Some((first, false)),
            "an evicted scan falls back to the current frame"
        );
        images.clear();
        assert_eq!(images.mining_frame(Some(first)), None);
    }

    #[test]
    fn native_frame_pins_count_independent_owners() {
        let mut images = Images::default();
        let id = images.put_latest(image());
        assert!(images.pin_candidate(id, "overlay"));
        assert!(images.pin_candidate(id, "overlay"));
        images.put_latest(image());
        assert!(images.release_candidate(id, "overlay"));
        assert!(images.frame(id).is_some());
        assert!(images.release_candidate(id, "overlay"));
        assert!(images.frame(id).is_none());
    }

    #[test]
    fn observation_frames_encode_only_on_consumption_and_share_the_cached_png() {
        let frame = kimochi_capture::Frame {
            info: kimochi_capture::FrameInfo {
                source_id: "fixture".into(),
                width: 2,
                height: 2,
                stride: 8,
                full_width: 2,
                full_height: 2,
                crop_pixels: [0, 0, 2, 2],
                scale_factor: 1.0,
                source_bounds: None,
                pixel_format: "rgba8",
                color_space: "srgb",
                resolve_ms: 0.0,
                acquisition_ms: 0.0,
                pixels_ms: 0.0,
                total_ms: 0.0,
            },
            pixels: vec![255; 16],
        };
        let image = Image::captured(frame, Value::Null);
        let reader = image.clone();
        assert!(image.png.get().is_none(), "storing a probe must not encode it");
        let png = reader.png().unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(image.png.get().is_some(), "consumers share the one encoding");
        drop(image);
        assert_eq!(reader.png().unwrap(), png, "reader retains its pixels independently");
    }

    fn rgb_fixture(width: u32, height: u32) -> Image {
        Image::captured(
            kimochi_capture::Frame {
                info: kimochi_capture::FrameInfo {
                    source_id: "rgb-fixture".into(),
                    width,
                    height,
                    stride: width as usize * 4,
                    full_width: width,
                    full_height: height,
                    crop_pixels: [0, 0, width, height],
                    scale_factor: 1.0,
                    source_bounds: None,
                    pixel_format: "rgba8",
                    color_space: "srgb",
                    resolve_ms: 0.0,
                    acquisition_ms: 0.0,
                    pixels_ms: 0.0,
                    total_ms: 0.0,
                },
                pixels: (0..width as usize * height as usize * 4)
                    .map(|i| (i.wrapping_mul(73) ^ (i >> 8)) as u8)
                    .collect(),
            },
            Value::Null,
        )
    }

    #[test]
    fn local_rgb_matches_png_decoding_without_encoding_the_capture() {
        let image = rgb_fixture(17, 13);
        let raw = image.rgb().unwrap();
        assert!(image.png.get().is_none(), "local inference does not need PNG encoding");
        let encoded = Image::encoded(image.png().unwrap(), Value::Null);
        assert_eq!(raw, encoded.rgb().unwrap());
        assert!(Image::encoded(vec![1, 2, 3], Value::Null).rgb().is_err());
    }

    #[test]
    #[ignore = "manual conversion benchmark; run with --release --ignored --nocapture"]
    fn benchmark_local_rgb_preparation() {
        use std::{hint::black_box, time::Instant};
        for (width, height) in [(1349, 272), (1920, 1080)] {
            let image = rgb_fixture(width, height);
            let encoded = Image::encoded(image.png().unwrap(), Value::Null);
            assert_eq!(image.rgb().unwrap(), encoded.rgb().unwrap());
            for (name, input) in [("png-decode", &encoded), ("raw-rgb", &image)] {
                let start = Instant::now();
                for _ in 0..30 {
                    black_box(input.rgb().unwrap());
                }
                println!("{width}x{height} {name}: {:.3} ms/frame", start.elapsed().as_secs_f64() * 1000.0 / 30.0);
            }
        }
    }

    #[test]
    fn a_published_frame_survives_later_captures() {
        let mut images = Images::default();
        let published = images.put_latest(image());
        assert!(images.pin_published(published));
        // Change-detection probes that the hash discards must not evict it.
        for _ in 0..5 {
            images.put_latest(image());
        }
        assert!(images.frame(published).is_some(), "the Capture Preview's snapshot.scan.id must keep resolving");
        // ...and the newest frame is still addressable too.
        let newest = images.put_latest(image());
        assert!(images.frame(newest).is_some());
        assert!(images.frame(published).is_some());
    }

    #[test]
    fn pinning_shares_bytes_rather_than_copying() {
        let mut images = Images::default();
        let id = images.put_latest(image());
        let before = Arc::as_ptr(images.frame(id).unwrap());
        images.pin_published(id);
        assert_eq!(before, Arc::as_ptr(images.frame(id).unwrap()));
    }

    #[test]
    fn pinning_an_unknown_frame_reports_failure() {
        let mut images = Images::default();
        assert!(!images.pin_published(999));
    }

    #[test]
    fn clear_releases_the_pinned_frame_too() {
        let mut images = Images::default();
        let id = images.put_latest(image());
        images.pin_published(id);
        images.clear();
        assert!(images.frame(id).is_none());
    }

    #[test]
    fn hover_preview_is_isolated_from_scan_frames() {
        let mut images = Images::default();
        let latest = images.put_latest(image());
        let picker = images.put_preview(image());
        let first = images.put_hover(image());
        let second = images.put_hover(image());
        assert!(images.hover_image(first).is_none(), "a replaced hover image must 404");
        assert!(images.hover_image(second).is_some());
        assert!(images.frame(latest).is_some(), "a hover must not evict the latest frame");
        assert!(images.preview(picker).is_some(), "a hover must not evict a picker preview");
        assert_eq!(images.next_frame, latest, "a hover must not consume a frame id");
    }

    #[test]
    fn previews_are_bounded_and_addressable() {
        let mut images = Images::default();
        let first = images.put_preview(image());
        for _ in 0..MAX_PREVIEWS {
            images.put_preview(image());
        }
        assert_eq!(images.previews.len(), MAX_PREVIEWS);
        // The oldest token has been evicted rather than served stale.
        assert!(images.preview(first).is_none());
        let newest = images.next_token;
        assert!(images.preview(newest).is_some());
    }

    #[test]
    fn an_unpinned_frame_only_answers_for_its_own_id() {
        let mut images = Images::default();
        let id = images.put_latest(image());
        assert!(images.frame(id).is_some());
        assert!(images.frame(id + 1).is_none());
        // Ids never repeat, so a stale url cannot resolve to a newer frame.
        let next = images.put_latest(image());
        assert_ne!(id, next);
        assert!(images.frame(id).is_none());
    }

    #[test]
    fn descriptor_prefers_app_then_title() {
        assert_eq!(descriptor_key("window", "Doc — Safari", Some("Safari")), "Safari");
        assert_eq!(descriptor_key("window", "Doc", Some("   ")), "Doc");
        // Normalised, so this key matches whether it was minted from the native kind
        // or from a restored descriptor.
        assert_eq!(descriptor_key("display", "", None), "screen:unknown");
        assert_eq!(descriptor_key("screen", "", None), "screen:unknown");
    }

    #[test]
    fn display_is_reported_to_the_frontend_as_screen() {
        assert_eq!(descriptor_type("display"), "screen");
        assert_eq!(descriptor_type("window"), "window");
    }
}
