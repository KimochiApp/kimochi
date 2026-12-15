//! Wayland capture: the xdg-desktop-portal ScreenCast portal plus a PipeWire stream
//! (plan Phase 7, v1 Wayland tier: portal capture + detached reader).
//!
//! **A session, not an inventory.** Wayland gives an unprivileged client no list of
//! windows or monitors. `request_permission` opens the system picker; whatever the user
//! shares there is the whole catalog until the session ends. `enumerate` lists only the
//! streams of the current session, and before the first pick it is empty. The UI shows
//! "Choose in system picker" (`Capabilities.system_picker_required`) and calls
//! `request_permission` from a user gesture.
//!
//! **Ids.** `portal:display:{node}` for a monitor (or a virtual output) and
//! `portal:window:{node}` for a window, `{node}` being the PipeWire node id of the
//! stream. They go through the shared `SourceId` codec like every other backend (the
//! codec has `display` and `window` kinds only; a third `stream` kind would parse as
//! "unknown source"). Node ids are meaningful only inside one portal session: a source
//! id from an earlier session is `stale_source`, never a guess.
//!
//! **Portal flow** (`request_permission`, blocking, call it on a worker):
//! `Screencast::new` → `create_session` → `select_sources(cursor hidden, monitor |
//! window, single selection, restore token, persist until revoked)` → `start` (the
//! picker; the compositor may skip it when the restore token is still valid) →
//! `open_pipe_wire_remote`. The portal's new restore token is handed to the
//! [`TokenStore`] (`set_portal_token_store`); tokens are single use, so a session that
//! returns none clears the stored one. The picker takes as long as the user does:
//! `request_permission` waits up to [`PICKER_TIMEOUT`] and then closes the session
//! (which dismisses the dialog) and returns `false`. Cancel and denial return `false`
//! too; `last_error` says which.
//!
//! **Threads.** Each session owns two threads. The portal thread runs the D-Bus flow
//! with `async_io::block_on` (ashpd on zbus's `async-io` runtime, which needs no tokio
//! context and matches the app's own `zbus`), then stays to watch the session's
//! `Closed` signal and to close the session when the backend stops it. The PipeWire
//! thread runs a `pw::MainLoop` connected through the portal's fd, one `pw::Stream` per
//! shared node, and copies each buffer into a latest-frame mailbox as tightly packed
//! RGBA (the same shape as `windows.rs`); `capture` waits at most 500 ms for a first
//! frame and otherwise copies the newest one.
//!
//! **Formats.** The stream offers BGRx, BGRA, RGBx and RGBA in shared memory: buffers are
//! `MemPtr` or `MemFd` (mapped by PipeWire). Compositors that pad rows get a stride-aware
//! copy; window streams that carry a `VideoCrop` region (GNOME) are cut to it. On Niri, the
//! native driver and the portal session also offer BGRx and BGRA as DMA-BUFs, after shared
//! memory, from the start, because Niri 26.04 offers nothing else (#273, #391;
//! [`portal_dmabuf`]). Every other stream offers shared memory alone, and if the producer refuses
//! it before any format is agreed, reconnects once offering the DMA-BUF formats too
//! ([`stream_transition`]). DMA-BUF frames are read back through EGL (`linux_dmabuf`). What a portal stream negotiated and
//! why it ended is kept for diagnostics ([`last_portal_stream`]).
//!
//! **Coordinates.** A monitor stream's position and size are in the compositor's
//! logical coordinate space; frames are physical pixels. `Source.bounds` and
//! `FrameInfo.source_bounds` are that logical rectangle for monitors and `None` for
//! windows (Wayland does not disclose where a window is) and for virtual outputs (KDE's
//! "virtual screen": an output made for the share, on no screen anyone sees, so nothing can
//! be drawn over it). `FrameInfo.scale_factor` is
//! frame pixels per logical unit, `frame width / logical width`, when the portal gave a
//! size, and 1.0 otherwise.
//!
//! The pure parts (ids, sources, format choice, stride-aware conversion, crop meta
//! handling) compile and are unit-tested on every host; the ashpd/PipeWire backend is
//! Linux-only.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::{Platform, Rect, Source, SourceId};
use std::sync::Mutex;
use std::time::Duration;

#[cfg(target_os = "linux")]
pub use backend::PortalCapture;

/// How long `request_permission` waits for the user to finish in the system picker.
pub const PICKER_TIMEOUT: Duration = Duration::from_secs(120);

// ----- Restore tokens --------------------------------------------------------------------

/// Where the portal's restore token lives between sessions and app launches. A valid
/// token lets the compositor reopen the same share without showing the picker again
/// (portal v4+, `PersistMode::ExplicitlyRevoked`). The app plugs in a store backed by
/// its settings; the default keeps the token in memory for this process only.
pub trait TokenStore: Send {
    fn get(&self) -> Option<String>;
    /// `None` forgets the token (tokens are single use; a session that returns none
    /// has invalidated the old one).
    fn set(&self, token: Option<&str>);
}

/// The default [`TokenStore`]: this process only.
#[derive(Default)]
pub struct MemoryTokenStore(Mutex<Option<String>>);

impl TokenStore for MemoryTokenStore {
    fn get(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
    fn set(&self, token: Option<&str>) {
        *self.0.lock().unwrap() = token.map(str::to_string);
    }
}

static TOKEN_STORE: Mutex<Option<Box<dyn TokenStore>>> = Mutex::new(None);
static LAST_PICK_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// Native failure text for the last portal pick, without exposing the restore token.
pub fn last_portal_pick_error() -> Option<String> {
    LAST_PICK_ERROR.lock().unwrap().clone()
}

/// What the last portal pick asked for and got back, for diagnostics (never the token itself).
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortalPickInfo {
    /// The ScreenCast portal's interface version.
    pub version: u32,
    /// What the portal offers (`monitor`, `window`, `virtual`), if it said.
    pub available: Vec<&'static str>,
    /// What Kimochi asked for.
    pub requested: Vec<&'static str>,
    /// A saved restore token was offered (the compositor may skip its picker).
    pub token_offered: bool,
    /// The portal returned a new restore token.
    pub token_returned: bool,
    /// Each stream the portal started: kind, size and position in compositor pixels.
    pub streams: Vec<PortalStreamInfo>,
    /// `granted`, `cancelled`, `timeout`, `failed`, or `no-streams`.
    pub outcome: &'static str,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct PortalStreamInfo {
    pub kind: &'static str,
    pub size: Option<(i32, i32)>,
    pub position: Option<(i32, i32)>,
}

static LAST_PICK_INFO: Mutex<Option<PortalPickInfo>> = Mutex::new(None);

/// The record of the last portal pick (see [`PortalPickInfo`]).
pub fn last_portal_pick_info() -> Option<PortalPickInfo> {
    LAST_PICK_INFO.lock().unwrap().clone()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn note_pick(update: impl FnOnce(&mut PortalPickInfo)) {
    update(LAST_PICK_INFO.lock().unwrap().get_or_insert_with(PortalPickInfo::default));
}

/// What the current (or last) portal session's PipeWire stream did: whether it offered
/// DMA-BUF, which format it settled on, whether a frame ever arrived, and why it ended. For
/// the debug report and the `source-closed` evidence, so a stream that dies right after the
/// pick (#391) says why.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortalStreamReport {
    /// `offered` (DMA-BUF formats after shared memory from the start), `if-refused` (shared
    /// memory, and DMA-BUF only if the producer turns it down), `fallback` (it did, and the
    /// stream reconnected offering DMA-BUF too), `no-egl` (DMA-BUF wanted, but no usable EGL to
    /// read it back), or `off` (shared memory only).
    pub dmabuf: &'static str,
    /// PipeWire's error when the producer turned shared memory down, before the DMA-BUF
    /// fallback (`no more input formats`).
    pub refused: Option<String>,
    /// The format the producer and Kimochi settled on, as `shm Bgrx 1920x1080` or
    /// `dmabuf Bgrx 1920x1080`; `None` while nothing is negotiated.
    pub negotiated: Option<String>,
    /// At least one frame arrived.
    pub frame_arrived: bool,
    /// Why the stream stopped: PipeWire's own error (`error: no more input formats` is a
    /// format mismatch), `disconnected`, `connection: …`, or `portal closed the session`.
    pub ended: Option<String>,
}

static LAST_STREAM: Mutex<Option<PortalStreamReport>> = Mutex::new(None);

/// The record of the current or last portal stream (see [`PortalStreamReport`]).
pub fn last_portal_stream() -> Option<PortalStreamReport> {
    LAST_STREAM.lock().unwrap().clone()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn note_stream(update: impl FnOnce(&mut PortalStreamReport)) {
    update(LAST_STREAM.lock().unwrap().get_or_insert_with(PortalStreamReport::default));
}

/// When a PipeWire stream offers DMA-BUF formats, which always come after shared memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dmabuf {
    /// From the start: the producer is known to have nothing else (Niri 26.04).
    Now,
    /// Only if the producer turns shared memory down: the stream then reconnects once, offering
    /// DMA-BUF too. A producer that has shared memory never costs an EGL context.
    IfRefused,
    /// Never (`KIMOCHI_PORTAL_DMABUF=0`, to see a producer's refusal as it is).
    Never,
}

/// When a portal session's stream offers DMA-BUF.
///
/// Niri 26.04 screencasts DMA-BUF only (#273), and behind the portal
/// (xdg-desktop-portal-gnome, which asks Niri's own ScreenCast) the stream is still Niri's: a
/// shared-memory-only consumer fails format negotiation the moment it connects, and the share
/// reads as closed (#391). The Flatpak always takes this path, since the native Niri driver
/// needs `NIRI_SOCKET`, which the sandbox can't reach. So on Niri DMA-BUF is offered at once;
/// anywhere else only if the producer refuses shared memory. `KIMOCHI_PORTAL_DMABUF` forces
/// `1` (at once), `0` (never) or `fallback` (only if refused).
pub(crate) fn portal_dmabuf(forced: Option<&str>, desktop: Option<&str>, niri_socket: bool) -> Dmabuf {
    match forced.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "true" | "on" | "yes") => return Dmabuf::Now,
        Some("0" | "false" | "off" | "no") => return Dmabuf::Never,
        Some("fallback" | "if-refused") => return Dmabuf::IfRefused,
        _ => {}
    }
    let niri =
        niri_socket || desktop.is_some_and(|d| d.split(':').any(|part| part.trim().eq_ignore_ascii_case("niri")));
    if niri {
        Dmabuf::Now
    } else {
        Dmabuf::IfRefused
    }
}

/// A PipeWire stream's state, without the error text (`pw::stream::StreamState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Unconnected,
    Connecting,
    Paused,
    Streaming,
    Error,
}

/// What a stream's state change means for its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Transition {
    Continue,
    /// The stream is gone: nothing more comes, and the share reads as closed.
    Ended,
    /// The producer refused every format offered before any was agreed: reconnect, offering
    /// DMA-BUF too.
    RetryWithDmabuf,
}

/// `negotiated`: a format was ever agreed, or a frame arrived. `can_retry`: the stream hasn't
/// offered DMA-BUF yet and may still (`Dmabuf::IfRefused`, once).
pub(crate) fn stream_transition(old: Phase, new: Phase, negotiated: bool, can_retry: bool) -> Transition {
    match new {
        Phase::Error if !negotiated && can_retry => Transition::RetryWithDmabuf,
        Phase::Error => Transition::Ended,
        // Dropped by the server, or disconnected by us. After an error the error already
        // decided. (PipeWire 1.6 reports a negotiation failure without moving the stream's own
        // state, so disconnecting a refused stream reports Paused → Unconnected: the fallback
        // retires that stream before it disconnects it, rather than relying on this.)
        Phase::Unconnected if !matches!(old, Phase::Unconnected | Phase::Error) => Transition::Ended,
        _ => Transition::Continue,
    }
}

/// Install the restore-token store the Wayland backend uses. Call once at startup,
/// before or after `platform_backend()`; it is read at every pick. A no-op in effect on
/// other platforms (nothing reads it), so callers need no `cfg`.
pub fn set_portal_token_store(store: Box<dyn TokenStore>) {
    *TOKEN_STORE.lock().unwrap() = Some(store);
}

fn stored_token() -> Option<String> {
    let mut guard = TOKEN_STORE.lock().unwrap();
    guard.get_or_insert_with(|| Box::new(MemoryTokenStore::default())).get().filter(|t| !t.is_empty())
}

fn store_token(token: Option<&str>) {
    let mut guard = TOKEN_STORE.lock().unwrap();
    guard.get_or_insert_with(|| Box::new(MemoryTokenStore::default())).set(token);
}

// ----- Streams and ids -------------------------------------------------------------------

/// What the portal said a stream is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StreamKind {
    Monitor,
    Window,
    /// A virtual output the compositor created for this share; captured like a monitor.
    Virtual,
}

/// One stream of the current portal session.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PortalStream {
    pub node_id: u32,
    pub kind: StreamKind,
    /// Compositor (logical) coordinates; monitors only.
    pub position: Option<(i32, i32)>,
    /// Compositor (logical) size, as displayed.
    pub size: Option<(i32, i32)>,
}

impl PortalStream {
    pub fn source_id(&self) -> String {
        match self.kind {
            StreamKind::Window => {
                SourceId::Window { platform: Platform::Portal, handle: self.node_id.to_string(), pid: None }
            }
            StreamKind::Monitor | StreamKind::Virtual => SourceId::display(Platform::Portal, self.node_id),
        }
        .to_string()
    }

    /// Logical bounds: monitors only, and only when the portal sent both halves. A virtual
    /// output has a place in the compositor's layout but on no physical screen, so it has none.
    pub fn bounds(&self) -> Option<Rect> {
        if self.kind != StreamKind::Monitor {
            return None;
        }
        let ((x, y), (w, h)) = (self.position?, self.size?);
        (w > 0 && h > 0).then(|| Rect { x: f64::from(x), y: f64::from(y), width: f64::from(w), height: f64::from(h) })
    }

    pub fn source(&self) -> Source {
        let (kind, name) = match self.kind {
            StreamKind::Window => ("window", "Shared window"),
            StreamKind::Monitor => ("display", "Shared screen"),
            StreamKind::Virtual => ("display", "Virtual screen"),
        };
        Source { id: self.source_id(), kind, name: name.to_string(), app: None, bounds: self.bounds(), on_screen: None }
    }
}

/// The PipeWire node a portal source id names, if it is one.
pub(crate) fn parse_stream_id(id: &str) -> Option<u32> {
    SourceId::parse(id).filter(|p| p.platform() == Platform::Portal)?.handle_u32()
}

/// Frame pixels per compositor unit: the portal's sizes are logical, frames physical.
pub(crate) fn frame_scale(frame_width: u32, logical: Option<(i32, i32)>) -> f64 {
    match logical {
        Some((w, _)) if w > 0 && frame_width > 0 => f64::from(frame_width) / f64::from(w),
        _ => 1.0,
    }
}

// ----- Pixels ----------------------------------------------------------------------------

/// The 32-bit layouts the stream accepts, byte order in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PixelOrder {
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
}

impl PixelOrder {
    /// Offered to the compositor in this order. BGRx first: it is what GNOME, KDE and
    /// wlroots produce for SHM screencasts, so it is never a conversion on their side.
    pub const PREFERRED: [PixelOrder; 4] = [PixelOrder::Bgrx, PixelOrder::Bgra, PixelOrder::Rgbx, PixelOrder::Rgba];

    fn swaps_red_blue(self) -> bool {
        matches!(self, PixelOrder::Bgrx | PixelOrder::Bgra)
    }
    fn has_alpha(self) -> bool {
        matches!(self, PixelOrder::Bgra | PixelOrder::Rgba)
    }
}

/// The part of a `width` x `height` buffer that is the picture: the producer's
/// `VideoCrop` region `(x, y, w, h)` when it is valid and inside the buffer, else the
/// whole buffer.
pub(crate) fn crop_region(width: u32, height: u32, crop: Option<(i32, i32, u32, u32)>) -> [u32; 4] {
    let whole = [0, 0, width, height];
    let Some((x, y, w, h)) = crop else {
        return whole;
    };
    if x < 0 || y < 0 || w == 0 || h == 0 {
        return whole;
    }
    let (x, y) = (x as u32, y as u32);
    match (x.checked_add(w), y.checked_add(h)) {
        (Some(r), Some(b)) if r <= width && b <= height => [x, y, w, h],
        _ => whole,
    }
}

/// Where `region`'s first pixel starts in a plane of `len` bytes, and the plane's row stride;
/// `None` when the region or the stride does not fit the plane.
pub(crate) fn plane_layout(
    len: usize,
    offset: usize,
    stride: i32,
    width: u32,
    height: u32,
    region: [u32; 4],
) -> Option<(usize, usize)> {
    let [x, y, w, h] = region;
    if w == 0 || h == 0 || x.checked_add(w)? > width || y.checked_add(h)? > height {
        return None;
    }
    let row_bytes = width as usize * 4;
    let stride = match stride {
        0 => row_bytes,
        s if s < 0 => return None,
        s => s as usize,
    };
    if stride < row_bytes {
        return None;
    }
    let first = offset.checked_add(y as usize * stride + x as usize * 4)?;
    let end = first.checked_add((h as usize - 1) * stride + w as usize * 4)?;
    (end <= len).then_some((first, stride))
}

/// Copy `region` of one 32-bit plane into tightly packed RGBA8.
///
/// `data` is the mapped plane, `offset` the chunk offset to the first row and `stride`
/// the bytes per row (0 means tightly packed). Returns `None` for anything that does
/// not fit: a negative (bottom-up) or too-small stride, a region outside the frame, or
/// a plane shorter than the rows it claims. Padding alpha (`x` formats) becomes 255;
/// real alpha stays as delivered.
pub(crate) fn plane_to_rgba(
    data: &[u8],
    offset: usize,
    stride: i32,
    width: u32,
    height: u32,
    region: [u32; 4],
    order: PixelOrder,
) -> Option<Vec<u8>> {
    let (first, stride) = plane_layout(data.len(), offset, stride, width, height, region)?;
    let [_, _, w, h] = region;
    let out_row = w as usize * 4;
    let mut out = vec![0u8; out_row * h as usize];
    let swap = order.swaps_red_blue();
    let opaque = !order.has_alpha();
    for (row, target) in out.chunks_exact_mut(out_row).enumerate() {
        let from = first + row * stride;
        let line = &data[from..from + out_row];
        if !swap && !opaque {
            target.copy_from_slice(line);
            continue;
        }
        for (p, q) in line.as_chunks::<4>().0.iter().zip(target.as_chunks_mut::<4>().0) {
            let (r, b) = if swap { (p[2], p[0]) } else { (p[0], p[2]) };
            *q = [r, p[1], b, if opaque { 255 } else { p[3] }];
        }
    }
    Some(out)
}

// ----- Backend ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
pub(crate) mod backend {
    use super::{
        crop_region, frame_scale, parse_stream_id, plane_layout, plane_to_rgba, store_token, stored_token, PixelOrder,
        PortalStream, StreamKind, PICKER_TIMEOUT,
    };
    use crate::linux_dmabuf;
    use crate::pixels::{box_downscale, crop_pixels, fit_within, unpremultiply};
    use crate::{
        crop_rect, elapsed_ms, Capabilities, CaptureBackend, CaptureError, CaptureRequest, Crop, Frame, FrameInfo,
        Result, Source,
    };
    use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
    use ashpd::desktop::{PersistMode, ResponseError, Session};
    use futures_util::future::{select, Either};
    use futures_util::StreamExt;
    use pipewire as pw;
    use pw::spa;
    use spa::pod::{ChoiceValue, Object, Pod, PodPropFlags, Property, PropertyFlags, Value};
    use spa::utils::{Choice, ChoiceEnum, ChoiceFlags};
    use std::cell::RefCell;
    use std::os::fd::OwnedFd;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Condvar, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    pub(crate) const FIRST_FRAME_WAIT: Duration = Duration::from_millis(500);
    /// Connecting to PipeWire through the portal's fd is local and quick.
    pub(crate) const PIPEWIRE_START_WAIT: Duration = Duration::from_secs(5);
    /// How often the portal thread looks at the stop flag while it waits on D-Bus.
    pub(crate) const STOP_POLL: Duration = Duration::from_millis(200);
    pub(crate) const MAX_PIXELS: u64 = 64_000_000;
    pub(crate) const PIXEL_FORMAT: &str = "RGBA8 straight alpha, top-left rows";
    pub(crate) const COLOR_SPACE: &str = "Display native (SDR; no embedded ICC profile)";

    fn native_error(e: impl ToString) -> CaptureError {
        CaptureError::new("native", e)
    }
    fn stale_source() -> CaptureError {
        CaptureError::new(
            "stale_source",
            "The shared screen or window has closed. Choose it again in the system picker.",
        )
    }
    fn not_picked() -> CaptureError {
        CaptureError::new("permission", "Choose a screen or window to share in the system picker first.")
    }

    // ----- Mailbox -----------------------------------------------------------------

    /// One frame, already converted to tightly packed RGBA.
    pub(crate) struct LatestFrame {
        pub(crate) pixels: Vec<u8>,
        pub(crate) width: u32,
        pub(crate) height: u32,
    }

    /// The newest buffer as PipeWire delivered it, copied into memory the slot keeps and reuses.
    /// It becomes RGBA only when a capture asks for it: a game animates (the ▼ that says the line
    /// is done), so frames arrive at the stream's rate while captures want one every second or so.
    struct RawFrame {
        received: Instant,
        bytes: Vec<u8>,
        offset: usize,
        stride: i32,
        width: u32,
        height: u32,
        region: [u32; 4],
        order: PixelOrder,
    }

    /// What one stream's PipeWire callbacks share with captures.
    #[derive(Default)]
    pub(crate) struct Slot {
        raw: Mutex<Option<RawFrame>>,
        /// `raw` as RGBA, and the generation it was made from.
        converted: Mutex<Option<(u64, Arc<LatestFrame>)>>,
        arrived: Condvar,
        generation: AtomicU64,
        /// The stream has stopped: nothing more comes.
        pub(crate) ended: AtomicBool,
    }

    impl Slot {
        /// Keep `data` (a mapped buffer's valid bytes) as the newest frame, in the slot's own
        /// memory: no allocation once the size is steady, and no per-pixel work.
        #[allow(clippy::too_many_arguments)]
        pub(crate) fn publish_raw(
            &self,
            data: &[u8],
            offset: usize,
            stride: i32,
            width: u32,
            height: u32,
            region: [u32; 4],
            order: PixelOrder,
        ) {
            crate::counters::PW_BYTES.add(data.len() as u64);
            let mut raw = self.raw.lock().unwrap();
            let mut bytes = raw.take().map(|r| r.bytes).unwrap_or_default();
            bytes.clear();
            bytes.extend_from_slice(data);
            *raw = Some(RawFrame { received: Instant::now(), bytes, offset, stride, width, height, region, order });
            self.generation.fetch_add(1, Ordering::SeqCst);
            drop(raw);
            self.arrived.notify_all();
        }
        #[cfg(test)]
        fn publish(&self, pixels: Vec<u8>, width: u32, height: u32) {
            let stride = width as i32 * 4;
            self.publish_raw(&pixels, 0, stride, width, height, [0, 0, width, height], PixelOrder::Rgba);
        }
        pub(crate) fn end(&self) {
            self.ended.store(true, Ordering::SeqCst);
            self.arrived.notify_all();
        }
        /// The newest frame, waiting up to `limit` for the first one.
        pub(crate) fn frame(&self, limit: Duration, after: Option<Instant>) -> Option<Arc<LatestFrame>> {
            self.frame_region(limit, after, None).map(|(frame, _)| frame)
        }

        /// Only whole frames enter the shared cache. A fresh cropped read converts
        /// directly from the plane, relative to PipeWire's own visible region.
        fn frame_region(
            &self,
            limit: Duration,
            after: Option<Instant>,
            crop: Option<Crop>,
        ) -> Option<(Arc<LatestFrame>, (u32, u32))> {
            let raw = self.raw.lock().unwrap();
            let (raw, _) = self
                .arrived
                .wait_timeout_while(raw, limit, |frame| {
                    frame.as_ref().is_none_or(|frame| after.is_some_and(|after| frame.received < after))
                        && !self.ended.load(Ordering::SeqCst)
                })
                .unwrap();
            let frame = raw.as_ref().filter(|frame| after.is_none_or(|after| frame.received >= after))?;
            // Read under `raw`'s lock, which publishing holds while it bumps it.
            let generation = self.generation.load(Ordering::SeqCst);
            let mut converted = self.converted.lock().unwrap();
            if let Some((_, latest)) = converted.as_ref().filter(|(made, _)| *made == generation) {
                return Some((latest.clone(), (latest.width, latest.height)));
            }
            let [left, top, fw, fh] = frame.region;
            let [x, y, w, h] = crop_rect(crop, fw, fh).ok()?;
            let pixels = plane_to_rgba(
                &frame.bytes,
                frame.offset,
                frame.stride,
                frame.width,
                frame.height,
                [left.checked_add(x)?, top.checked_add(y)?, w, h],
                frame.order,
            )?;
            crate::counters::CONVERSIONS.add(1);
            let latest = Arc::new(LatestFrame { pixels, width: w, height: h });
            if (w, h) == (fw, fh) {
                *converted = Some((generation, latest.clone()));
            }
            Some((latest, (fw, fh)))
        }
    }

    /// Flags the session's threads share.
    #[derive(Default)]
    pub(crate) struct Shared {
        /// The portal closed the session, or PipeWire dropped the stream.
        pub(crate) closed: AtomicBool,
        /// The backend wants the session gone.
        pub(crate) stop: AtomicBool,
        /// A portal session's: its stream notes what it does in `LAST_STREAM`.
        pub(crate) report: bool,
    }

    impl Shared {
        /// Note why the stream ended, the first time it does. Not once the backend has asked
        /// for the session to stop: its own disconnect is no ending to report.
        pub(crate) fn note_end(&self, why: impl FnOnce() -> String) {
            if self.report && !self.stop.load(Ordering::SeqCst) {
                super::note_stream(|r| {
                    if r.ended.is_none() {
                        r.ended = Some(why());
                    }
                });
            }
        }

        /// The stream can't go on: say so to captures, and have the portal thread close the
        /// session, so the compositor stops casting rather than sitting in its error state
        /// until the next pick (#391).
        pub(crate) fn finish(&self) {
            self.closed.store(true, Ordering::SeqCst);
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    // ----- Session -----------------------------------------------------------------

    /// One live portal session and its threads.
    struct Cast {
        streams: Vec<PortalStream>,
        slots: Vec<(u32, Arc<Slot>)>,
        shared: Arc<Shared>,
        pw_stop: Option<pw::channel::Sender<()>>,
        threads: Vec<JoinHandle<()>>,
    }

    impl Cast {
        fn alive(&self) -> bool {
            !self.shared.closed.load(Ordering::SeqCst)
                && !self.slots.iter().all(|(_, s)| s.ended.load(Ordering::SeqCst))
        }
        fn slot(&self, node: u32) -> Option<(&PortalStream, Arc<Slot>)> {
            let stream = self.streams.iter().find(|s| s.node_id == node)?;
            let slot = self.slots.iter().find(|(n, _)| *n == node)?.1.clone();
            Some((stream, slot))
        }
        fn stop(mut self) {
            self.shared.stop.store(true, Ordering::SeqCst);
            if let Some(tx) = self.pw_stop.take() {
                let _ = tx.send(());
            }
            for (_, slot) in &self.slots {
                slot.end();
            }
            // Both threads notice within `STOP_POLL` (portal) or at once (PipeWire).
            for thread in self.threads.drain(..) {
                let _ = thread.join();
            }
        }
    }

    /// What the portal hands back once the user has picked.
    struct Started {
        streams: Vec<PortalStream>,
        fd: OwnedFd,
        token: Option<String>,
    }

    enum PickError {
        Cancelled,
        Failed(String),
    }

    fn pick_error(e: ashpd::Error) -> PickError {
        match e {
            ashpd::Error::Response(ResponseError::Cancelled) => PickError::Cancelled,
            ashpd::Error::Response(ResponseError::Other) => {
                PickError::Failed("The portal refused the screen share".into())
            }
            ashpd::Error::PortalNotFound(_) => PickError::Failed(
                "No ScreenCast portal: install xdg-desktop-portal and your desktop's portal backend".into(),
            ),
            e => PickError::Failed(e.to_string()),
        }
    }

    fn type_names(types: ashpd::enumflags2::BitFlags<SourceType>) -> Vec<&'static str> {
        let mut out = Vec::new();
        if types.contains(SourceType::Monitor) {
            out.push("monitor")
        }
        if types.contains(SourceType::Window) {
            out.push("window")
        }
        if types.contains(SourceType::Virtual) {
            out.push("virtual")
        }
        out
    }

    fn kind_name(kind: StreamKind) -> &'static str {
        match kind {
            StreamKind::Monitor => "monitor",
            StreamKind::Window => "window",
            StreamKind::Virtual => "virtual",
        }
    }

    fn stream_kind(t: Option<SourceType>) -> StreamKind {
        match t {
            Some(SourceType::Window) => StreamKind::Window,
            Some(SourceType::Virtual) => StreamKind::Virtual,
            // Portals older than v3 do not say; a monitor is the only thing they share.
            Some(SourceType::Monitor) | None => StreamKind::Monitor,
        }
    }

    /// SelectSources → Start → OpenPipeWireRemote on an existing session.
    async fn pick(
        proxy: &Screencast,
        session: &Session<Screencast>,
        token: Option<&str>,
    ) -> std::result::Result<Started, PickError> {
        let version = proxy.version();
        let wanted = SourceType::Monitor | SourceType::Window;
        let available = proxy.available_source_types().await.ok();
        let mut types = available.map(|available| available & wanted).unwrap_or(wanted);
        if types.is_empty() {
            types = SourceType::Monitor.into();
        }
        *super::LAST_PICK_INFO.lock().unwrap() = Some(super::PortalPickInfo {
            version,
            available: available.map(type_names).unwrap_or_default(),
            requested: type_names(types),
            token_offered: version >= 4 && token.is_some(),
            outcome: "pending",
            ..Default::default()
        });
        let mut options =
            SelectSourcesOptions::default().set_cursor_mode(CursorMode::Hidden).set_sources(types).set_multiple(false);
        // Restore tokens and persistence arrived in ScreenCast v4.
        if version >= 4 {
            options = options.set_persist_mode(PersistMode::ExplicitlyRevoked).set_restore_token(token);
        }
        proxy.select_sources(session, options).await.map_err(pick_error)?.response().map_err(pick_error)?;
        let response =
            proxy.start(session, None, Default::default()).await.map_err(pick_error)?.response().map_err(pick_error)?;
        let streams: Vec<PortalStream> = response
            .streams()
            .iter()
            .map(|s| PortalStream {
                node_id: s.pipe_wire_node_id(),
                kind: stream_kind(s.source_type()),
                position: s.position(),
                size: s.size(),
            })
            .collect();
        super::note_pick(|info| {
            info.token_returned = response.restore_token().is_some();
            info.streams = streams
                .iter()
                .map(|s| super::PortalStreamInfo { kind: kind_name(s.kind), size: s.size, position: s.position })
                .collect();
        });
        if streams.is_empty() {
            super::note_pick(|info| info.outcome = "no-streams");
            return Err(PickError::Cancelled);
        }
        let fd = proxy.open_pipe_wire_remote(session, Default::default()).await.map_err(pick_error)?;
        Ok(Started { streams, fd, token: response.restore_token().map(str::to_string) })
    }

    async fn stop_requested(shared: &Shared) {
        while !shared.stop.load(Ordering::SeqCst) {
            async_io::Timer::after(STOP_POLL).await;
        }
    }

    /// The portal thread: run the pick, report it, then watch the session until it
    /// closes or the backend stops it.
    fn portal_thread(
        token: Option<String>,
        shared: Arc<Shared>,
        reply: mpsc::Sender<std::result::Result<Started, PickError>>,
    ) {
        async_io::block_on(async move {
            // Steam's shortcut scope is identified as `app<id>`, which is not
            // a valid portal AppID. Register a fresh host connection before its
            // first portal call; ordinary desktop identity detection stays intact.
            let proxy = if std::env::var("KIMOCHI_STEAM_MANAGED").as_deref() == Ok("1") {
                async {
                    let connection = ashpd::zbus::Connection::session().await?;
                    let app_id = "dev.kimochi.app".parse().expect("valid Kimochi AppID");
                    ashpd::register_host_app_with_connection(connection.clone(), app_id).await?;
                    Screencast::with_connection(connection).await
                }
                .await
            } else {
                Screencast::new().await
            };
            let proxy = match proxy {
                Ok(p) => p,
                Err(e) => {
                    let _ = reply.send(Err(pick_error(e)));
                    return;
                }
            };
            let session = match proxy.create_session(Default::default()).await {
                Ok(s) => s,
                Err(e) => {
                    let _ = reply.send(Err(pick_error(e)));
                    return;
                }
            };
            // Subscribe before Start, so a close during the picker is not missed.
            let closed = session.receive_closed().await.ok();

            let picked = {
                let flow = std::pin::pin!(pick(&proxy, &session, token.as_deref()));
                let stopper = std::pin::pin!(stop_requested(&shared));
                match select(flow, stopper).await {
                    Either::Left((result, _)) => Some(result),
                    Either::Right(_) => None,
                }
            };
            let Some(picked) = picked else {
                // Timed out or stopped: closing the session dismisses the dialog.
                let _ = session.close().await;
                return;
            };
            let ok = picked.is_ok();
            if reply.send(picked).is_err() || !ok {
                let _ = session.close().await;
                return;
            }

            match closed {
                Some(closed) => {
                    let mut closed = std::pin::pin!(closed);
                    let stopper = std::pin::pin!(stop_requested(&shared));
                    match select(closed.next(), stopper).await {
                        Either::Left(_) => {
                            // Revoked from the compositor's indicator, or the source
                            // went away.
                            shared.note_end(|| "portal closed the session".into());
                            shared.closed.store(true, Ordering::SeqCst);
                        }
                        Either::Right(_) => {
                            let _ = session.close().await;
                        }
                    }
                }
                None => {
                    stop_requested(&shared).await;
                    let _ = session.close().await;
                }
            }
        });
    }

    // ----- PipeWire ----------------------------------------------------------------

    pub(crate) fn pixel_order(format: spa::param::video::VideoFormat) -> Option<PixelOrder> {
        use spa::param::video::VideoFormat as F;
        Some(match format {
            F::BGRx => PixelOrder::Bgrx,
            F::BGRA => PixelOrder::Bgra,
            F::RGBx => PixelOrder::Rgbx,
            F::RGBA => PixelOrder::Rgba,
            _ => return None,
        })
    }

    fn spa_format(order: PixelOrder) -> spa::param::video::VideoFormat {
        use spa::param::video::VideoFormat as F;
        match order {
            PixelOrder::Bgrx => F::BGRx,
            PixelOrder::Bgra => F::BGRA,
            PixelOrder::Rgbx => F::RGBx,
            PixelOrder::Rgba => F::RGBA,
        }
    }

    fn serialize(value: Value) -> Option<Vec<u8>> {
        spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &value)
            .ok()
            .map(|(cursor, _)| cursor.into_inner())
    }

    fn enum_format() -> Option<Vec<u8>> {
        enum_format_with(Vec::new())
    }

    /// The DMA-BUF layouts we read back: the negotiated order, its DRM fourcc, and the order
    /// of the RGBA bytes EGL hands back. Niri renders only these two.
    const DMABUF_LAYOUTS: [(PixelOrder, u32, PixelOrder); 2] = [
        (PixelOrder::Bgrx, linux_dmabuf::XRGB8888, PixelOrder::Rgbx),
        (PixelOrder::Bgra, linux_dmabuf::ARGB8888, PixelOrder::Rgba),
    ];

    /// Every EnumFormat the stream offers, most wanted first. Shared memory always leads, so a
    /// producer that has it keeps using it exactly as before; DMA-BUF formats (one per layout
    /// with the modifiers the reader can import) follow for producers that have nothing else.
    fn format_offers(dmabuf: &[(PixelOrder, Vec<u64>)]) -> Option<Vec<Vec<u8>>> {
        let mut offers = vec![enum_format()?];
        for (order, modifiers) in dmabuf {
            offers.push(dmabuf_format(*order, modifiers)?);
        }
        Some(offers)
    }

    /// EnumFormat for one DMA-BUF layout. The modifier is mandatory (that's what makes it a
    /// DMA-BUF format); with more than one, `DONT_FIXATE` lets the producer pick, as PipeWire's
    /// DMA-BUF negotiation asks.
    fn dmabuf_format(order: PixelOrder, modifiers: &[u64]) -> Option<Vec<u8>> {
        use spa::param::format::FormatProperties;
        use spa::utils::Fraction;
        let mut format = format_object(spa::pod::property!(FormatProperties::VideoFormat, Id, spa_format(order)));
        let flags = if modifiers.len() > 1 {
            PropertyFlags::from_bits_retain(PodPropFlags::DONT_FIXATE.bits())
        } else {
            PropertyFlags::empty()
        };
        format.properties.push(Property {
            key: FormatProperties::VideoModifier.as_raw(),
            flags: PropertyFlags::MANDATORY | flags,
            value: Value::Choice(ChoiceValue::Long(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Enum {
                    default: *modifiers.first()? as i64,
                    alternatives: modifiers.iter().map(|m| *m as i64).collect(),
                },
            ))),
        });
        // Niri streams at a variable rate (0/1) and paces by VideoMaxFramerate, which would
        // otherwise default to the output's refresh rate: ask for 10, like the shared path.
        format.properties.push(spa::pod::property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 10, denom: 1 },
            Fraction { num: 1, denom: 1 },
            Fraction { num: 30, denom: 1 }
        ));
        serialize(Value::Object(format))
    }

    /// EnumFormat: raw video in one of our four layouts, any size, 10 fps preferred
    /// (OCR needs no more, and every frame is a CPU copy), at most 30. No modifier
    /// property, so this one is always shared memory. `extra` adds producer-specific
    /// properties (Gamescope's focus app ID).
    pub(crate) fn enum_format_with(extra: Vec<Property>) -> Option<Vec<u8>> {
        use spa::param::format::FormatProperties;
        let [a, b, c, d] = PixelOrder::PREFERRED.map(spa_format);
        let mut object =
            format_object(spa::pod::property!(FormatProperties::VideoFormat, Choice, Enum, Id, a, a, b, c, d));
        object.properties.extend(extra);
        serialize(Value::Object(object))
    }

    fn format_object(pixel_format: Property) -> Object {
        use spa::param::format::{FormatProperties, MediaSubtype, MediaType};
        use spa::param::ParamType;
        use spa::utils::{Fraction, Rectangle, SpaTypes};
        spa::pod::object!(
            SpaTypes::ObjectParamFormat,
            ParamType::EnumFormat,
            spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
            spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
            pixel_format,
            spa::pod::property!(
                FormatProperties::VideoSize,
                Choice,
                Range,
                Rectangle,
                Rectangle { width: 1920, height: 1080 },
                Rectangle { width: 1, height: 1 },
                Rectangle { width: 16384, height: 16384 }
            ),
            spa::pod::property!(
                FormatProperties::VideoFramerate,
                Choice,
                Range,
                Fraction,
                Fraction { num: 10, denom: 1 },
                Fraction { num: 0, denom: 1 },
                Fraction { num: 30, denom: 1 }
            ),
        )
    }

    /// Buffers: CPU-mappable memory only, for the shared-memory formats.
    pub(crate) fn buffers_param() -> Option<Vec<u8>> {
        let types = (1u32 << spa::sys::SPA_DATA_MemPtr) | (1u32 << spa::sys::SPA_DATA_MemFd);
        buffer_param(Value::Int(types as i32))
    }

    /// Buffers: DMA-BUF only, once a DMA-BUF format (one with a modifier) is fixed.
    fn dmabuf_buffers_param() -> Option<Vec<u8>> {
        let dmabuf = 1 << spa::sys::SPA_DATA_DmaBuf;
        buffer_param(Value::Choice(ChoiceValue::Int(Choice(
            ChoiceFlags::empty(),
            ChoiceEnum::Flags { default: dmabuf, flags: vec![dmabuf] },
        ))))
    }

    fn buffer_param(data_type: Value) -> Option<Vec<u8>> {
        serialize(Value::Object(Object {
            type_: spa::utils::SpaTypes::ObjectParamBuffers.as_raw(),
            id: spa::param::ParamType::Buffers.as_raw(),
            properties: vec![Property {
                key: spa::sys::SPA_PARAM_BUFFERS_dataType,
                flags: PropertyFlags::empty(),
                value: data_type,
            }],
        }))
    }

    /// Meta: ask for the VideoCrop region (window streams on GNOME use it).
    fn crop_meta_param() -> Option<Vec<u8>> {
        serialize(Value::Object(Object {
            type_: spa::utils::SpaTypes::ObjectParamMeta.as_raw(),
            id: spa::param::ParamType::Meta.as_raw(),
            properties: vec![
                Property {
                    key: spa::sys::SPA_PARAM_META_type,
                    flags: PropertyFlags::empty(),
                    value: Value::Id(spa::utils::Id(spa::sys::SPA_META_VideoCrop)),
                },
                Property {
                    key: spa::sys::SPA_PARAM_META_size,
                    flags: PropertyFlags::empty(),
                    value: Value::Int(std::mem::size_of::<spa::sys::spa_meta_region>() as i32),
                },
            ],
        }))
    }

    /// A shared-memory buffer's fd mapped read-only for one frame (the bytes `mapoffset` to
    /// `mapoffset + maxsize`), unmapped when dropped.
    struct MappedFd {
        base: *mut libc::c_void,
        len: usize,
        offset: usize,
    }

    impl MappedFd {
        fn new(fd: i64, mapoffset: u32, maxsize: u32) -> Option<Self> {
            let fd = i32::try_from(fd).ok().filter(|fd| *fd >= 0)?;
            let (offset, size) = (mapoffset as usize, maxsize as usize);
            let len = offset.checked_add(size).filter(|len| size > 0 && *len > 0)?;
            // SAFETY: a fresh private read-only mapping of an fd PipeWire keeps open while the
            // buffer is dequeued; it is unmapped in Drop and never outlives this callback.
            let base = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, fd, 0) };
            (base != libc::MAP_FAILED).then_some(Self { base, len, offset })
        }

        fn bytes(&self) -> &[u8] {
            // SAFETY: `base` maps `len` readable bytes and `offset < len` (MappedFd::new).
            unsafe { std::slice::from_raw_parts((self.base as *const u8).add(self.offset), self.len - self.offset) }
        }
    }

    impl Drop for MappedFd {
        fn drop(&mut self) {
            // SAFETY: `base`/`len` are exactly the mapping MappedFd::new made.
            unsafe { libc::munmap(self.base, self.len) };
        }
    }

    #[derive(Clone, Copy)]
    struct Negotiated {
        order: PixelOrder,
        width: u32,
        height: u32,
        modifier: Option<u64>,
    }

    struct StreamData {
        slot: Arc<Slot>,
        shared: Arc<Shared>,
        format: Option<Negotiated>,
        /// The thread's DMA-BUF reader, once DMA-BUF is offered.
        dmabuf: Readback,
        /// A frame has arrived (noted once, for a portal stream's report).
        framed: bool,
        /// A format was agreed at some point.
        negotiated: bool,
        /// Where to ask for the DMA-BUF fallback, and this stream's index; taken when used.
        retry: Option<(pw::channel::Sender<usize>, usize)>,
        /// Replaced by the fallback's fresh stream: its callbacks do nothing.
        retired: bool,
        /// Stops the thread's loop, which then disconnects every stream.
        quit: pw::channel::Sender<()>,
    }

    /// The PipeWire thread's EGL reader for DMA-BUF frames, made when first needed.
    type Readback = Rc<RefCell<Option<linux_dmabuf::Reader>>>;

    /// Open the thread's reader if it isn't yet, and say which modifiers it imports for each
    /// layout. Empty when there's no usable EGL.
    fn open_readback(readback: &Readback) -> Vec<(PixelOrder, Vec<u64>)> {
        let mut reader = readback.borrow_mut();
        if reader.is_none() {
            *reader = linux_dmabuf::Reader::new();
        }
        reader
            .as_ref()
            .map(|reader| DMABUF_LAYOUTS.iter().map(|(order, fourcc, _)| (*order, reader.modifiers(*fourcc))).collect())
            .unwrap_or_default()
    }

    fn connect_stream(stream: &pw::stream::Stream, node: u32, formats: &[Vec<u8>]) -> std::result::Result<(), String> {
        let mut pods: Vec<&Pod> = formats
            .iter()
            .map(|f| Pod::from_bytes(f).ok_or("invalid format pod"))
            .collect::<std::result::Result<_, _>>()?;
        stream
            .connect(
                spa::utils::Direction::Input,
                Some(node),
                pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
                &mut pods,
            )
            .map_err(|e| e.to_string())
    }

    impl StreamData {
        fn new(
            slot: Arc<Slot>,
            shared: Arc<Shared>,
            dmabuf: Readback,
            retry: Option<(pw::channel::Sender<usize>, usize)>,
            quit: pw::channel::Sender<()>,
        ) -> Self {
            Self { slot, shared, format: None, dmabuf, framed: false, negotiated: false, retry, retired: false, quit }
        }

        /// The stream is over for good: note why, wake waiting captures, close the portal
        /// session and leave the loop, which disconnects the stream. (Until #391 a failed
        /// stream stayed connected, and the compositor kept casting, until the next pick.)
        fn end(&self, why: impl FnOnce() -> String) {
            self.shared.note_end(why);
            self.slot.end();
            self.shared.finish();
            let _ = self.quit.send(());
        }

        fn publish(
            &mut self,
            data: &[u8],
            offset: usize,
            stride: i32,
            size: (u32, u32),
            region: [u32; 4],
            order: PixelOrder,
        ) {
            self.slot.publish_raw(data, offset, stride, size.0, size.1, region, order);
            if !self.framed {
                self.framed = true;
                if self.shared.report {
                    super::note_stream(|r| r.frame_arrived = true);
                }
            }
        }
    }

    pub(crate) type Ready = mpsc::Sender<std::result::Result<pw::channel::Sender<()>, String>>;

    fn pipewire_main(
        fd: Option<OwnedFd>,
        nodes: &[(u32, Arc<Slot>)],
        shared: &Arc<Shared>,
        ready: &Ready,
        dmabuf: super::Dmabuf,
    ) -> std::result::Result<(), String> {
        let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
        let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| e.to_string())?;
        // A portal session hands over its own connection; compositor screencast APIs (Mutter,
        // KWin) publish their nodes on the session's daemon.
        let core = match fd {
            Some(fd) => {
                context.connect_fd_rc(fd, None).map_err(|e| format!("PipeWire refused the portal's connection: {e}"))?
            }
            None => context.connect_rc(None).map_err(|e| format!("PipeWire is not running: {e}"))?,
        };
        let _core_listener = core
            .add_listener_local()
            .error({
                let shared = shared.clone();
                let weak = mainloop.downgrade();
                move |id, _seq, res, message| {
                    // An error on the core object means the connection is gone.
                    if id == pw::core::PW_ID_CORE {
                        shared.note_end(|| format!("connection: {message} ({res})"));
                        shared.finish();
                        if let Some(mainloop) = weak.upgrade() {
                            mainloop.quit();
                        }
                    }
                }
            })
            .register();

        // One EGL reader for the thread (its context is current here), shared by its streams:
        // made at once for `Dmabuf::Now`, or when a producer refuses shared memory.
        let readback: Readback = Rc::new(RefCell::new(None));
        let offers = if dmabuf == super::Dmabuf::Now { open_readback(&readback) } else { Vec::new() };
        if shared.report {
            super::note_stream(|r| {
                r.dmabuf = match (dmabuf, offers.is_empty()) {
                    (super::Dmabuf::Now, false) => "offered",
                    (super::Dmabuf::Now, true) => "no-egl",
                    (super::Dmabuf::IfRefused, _) => "if-refused",
                    (super::Dmabuf::Never, _) => "off",
                }
            });
        }
        let formats = format_offers(&offers).ok_or("could not build the format request")?;
        // Stops the loop: the backend's stop, or a stream that ended for good.
        let (stop_tx, stop_rx) = pw::channel::channel::<()>();
        // A stream whose producer refuses shared memory asks for its reconnection here.
        let (retry_tx, retry_rx) = pw::channel::channel::<usize>();
        let streams: Rc<RefCell<Vec<Opened>>> = Rc::new(RefCell::new(Vec::new()));
        for (index, (node, slot)) in nodes.iter().enumerate() {
            let retry = (dmabuf == super::Dmabuf::IfRefused).then(|| (retry_tx.clone(), index));
            let data = StreamData::new(slot.clone(), shared.clone(), readback.clone(), retry, stop_tx.clone());
            let opened = open_stream(&core, *node, data, &formats)?;
            streams.borrow_mut().push(opened);
        }

        // The DMA-BUF fallback: the producer refused shared memory. A fresh stream offers
        // DMA-BUF as well and takes the refused one's place; the refused one, already retired,
        // is disconnected. (Disconnecting it reports Paused → Unconnected, since PipeWire 1.6
        // reports the refusal without changing the stream's state: as a live stream that would
        // read as the share ending, #391.)
        let _retry = retry_rx.attach(mainloop.loop_(), {
            let (readback, shared, streams, core) = (readback.clone(), shared.clone(), streams.clone(), core.clone());
            let quit = stop_tx.clone();
            let nodes = nodes.to_vec();
            move |index: usize| {
                let Some((node, slot)) = nodes.get(index) else { return };
                let offers = open_readback(&readback);
                if shared.report {
                    super::note_stream(|r| r.dmabuf = if offers.is_empty() { "no-egl" } else { "fallback" });
                }
                let opened = if offers.is_empty() {
                    Err("no usable EGL to read DMA-BUF".to_string())
                } else {
                    format_offers(&offers).ok_or_else(|| "could not build the format request".to_string()).and_then(
                        |formats| {
                            let data =
                                StreamData::new(slot.clone(), shared.clone(), readback.clone(), None, quit.clone());
                            open_stream(&core, *node, data, &formats)
                        },
                    )
                };
                match opened {
                    Ok(opened) => {
                        let refused = std::mem::replace(&mut streams.borrow_mut()[index], opened);
                        let (stream, listener) = refused;
                        let _ = stream.disconnect();
                        drop(listener);
                        drop(stream);
                    }
                    Err(why) => {
                        shared.note_end(|| format!("shared memory refused; DMA-BUF fallback failed: {why}"));
                        slot.end();
                        shared.finish();
                        let _ = quit.send(());
                    }
                }
            }
        });

        let weak = mainloop.downgrade();
        let _stop = stop_rx.attach(mainloop.loop_(), move |()| {
            if let Some(mainloop) = weak.upgrade() {
                mainloop.quit();
            }
        });
        ready.send(Ok(stop_tx)).map_err(|_| "capture backend went away".to_string())?;
        mainloop.run();
        for (stream, _) in streams.borrow().iter() {
            let _ = stream.disconnect();
        }
        Ok(())
    }

    /// A stream and its listener, which must live as long as it does.
    type Opened = (pw::stream::StreamRc, pw::stream::StreamListener<StreamData>);

    /// Make a capture stream for `node`, wire its callbacks to `data`, and connect it offering
    /// `formats`.
    fn open_stream(
        core: &pw::core::CoreRc,
        node: u32,
        data: StreamData,
        formats: &[Vec<u8>],
    ) -> std::result::Result<Opened, String> {
        let stream = pw::stream::StreamRc::new(
            core.clone(),
            "kimochi-capture",
            pw::properties::properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture",
                *pw::keys::MEDIA_ROLE => "Screen",
            },
        )
        .map_err(|e| e.to_string())?;
        let listener = stream
            .add_local_listener_with_user_data(data)
            .state_changed(|_, data, old, new| {
                use super::{Phase, Transition};
                use pw::stream::StreamState as S;
                if data.retired {
                    return;
                }
                let phase = |state: &S| match state {
                    S::Error(_) => Phase::Error,
                    S::Unconnected => Phase::Unconnected,
                    S::Connecting => Phase::Connecting,
                    S::Paused => Phase::Paused,
                    S::Streaming => Phase::Streaming,
                };
                let negotiated = data.negotiated || data.framed;
                match super::stream_transition(phase(&old), phase(&new), negotiated, data.retry.is_some()) {
                    Transition::Continue => {}
                    Transition::RetryWithDmabuf => {
                        // Taken: a stream falls back once. This one is replaced by a fresh
                        // stream, so whatever it says from now on is moot.
                        let Some((tx, index)) = data.retry.take() else { return };
                        data.retired = true;
                        if data.shared.report {
                            let refused = match &new {
                                S::Error(message) => message.clone(),
                                _ => String::new(),
                            };
                            super::note_stream(|r| r.refused = Some(refused));
                        }
                        // Reconnected from the loop, outside this callback.
                        if tx.send(index).is_err() {
                            data.end(|| "shared memory refused; no DMA-BUF fallback".into());
                        }
                    }
                    Transition::Ended => {
                        // "no more input formats" here is a format mismatch with the producer.
                        data.end(|| match &new {
                            S::Error(message) => format!("error: {message}"),
                            _ => "disconnected".into(),
                        });
                    }
                }
            })
            .param_changed(|stream, data, id, param| {
                if data.retired || id != spa::param::ParamType::Format.as_raw() {
                    return;
                }
                data.format = None;
                let Some(param) = param else { return };
                let Ok((media, sub)) = spa::param::format_utils::parse_format(param) else {
                    return;
                };
                if media != spa::param::format::MediaType::Video || sub != spa::param::format::MediaSubtype::Raw {
                    return;
                }
                let mut info = spa::param::video::VideoInfoRaw::default();
                // A modifier means the producer took one of our DMA-BUF formats. (Only
                // when we offered them: otherwise it's not ours to act on, and the buffers
                // stay shared memory as they always were.)
                let offered = data.dmabuf.borrow().is_some();
                let modifier = offered.then_some(()).and(param.as_object().ok()).and_then(|object| {
                    object.find_prop(spa::utils::Id(spa::param::format::FormatProperties::VideoModifier.as_raw()))
                });
                if modifier.is_some_and(|prop| prop.flags().contains(PodPropFlags::DONT_FIXATE)) {
                    // The producer still has to pick the modifier; it sends the final format.
                    return;
                }
                let dmabuf = modifier.is_some();
                data.format = info.parse(param).ok().and_then(|_| {
                    let size = info.size();
                    pixel_order(info.format()).map(|order| Negotiated {
                        order,
                        width: size.width,
                        height: size.height,
                        modifier: dmabuf.then(|| info.modifier()),
                    })
                });
                data.negotiated |= data.format.is_some();
                if data.format.is_some() {
                    crate::counters::PW_FORMATS.add(1);
                }
                if data.shared.report {
                    let negotiated = data.format.map(|f| {
                        let memory = if f.modifier.is_some() { "dmabuf" } else { "shm" };
                        format!("{memory} {:?} {}x{}", f.order, f.width, f.height)
                    });
                    super::note_stream(|r| r.negotiated = negotiated);
                }
                // The format is fixed: now say which buffers and metadata we take.
                let buffers = if dmabuf { dmabuf_buffers_param() } else { buffers_param() };
                let (Some(buffers), Some(meta)) = (buffers, crop_meta_param()) else {
                    return;
                };
                let mut params: Vec<&Pod> =
                    [buffers.as_slice(), meta.as_slice()].into_iter().filter_map(Pod::from_bytes).collect();
                let _ = stream.update_params(&mut params);
            })
            .process(|stream, data| {
                if data.retired {
                    return;
                }
                let Some(format) = data.format else {
                    // Not negotiated yet (or unsupported): return what arrives.
                    while stream.dequeue_buffer().is_some() {}
                    return;
                };
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                crate::counters::PW_BUFFERS.add(1);
                // Only the newest matters; older ones go straight back.
                while let Some(newer) = stream.dequeue_buffer() {
                    crate::counters::PW_BUFFERS.add(1);
                    buffer = newer;
                }
                let crop = buffer
                    .find_meta::<spa::buffer::meta::MetaVideoCrop>()
                    .map(|m| m.meta_region())
                    .filter(|r| r.is_valid())
                    .map(|r| {
                        let (p, s) = (r.position(), r.size());
                        (p.x, p.y, s.width, s.height)
                    });
                let datas = buffer.datas_mut();
                let (w, h) = (format.width, format.height);
                if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
                    return;
                }
                let region = crop_region(w, h, crop);
                if let Some(modifier) = format.modifier {
                    // A handle of our own: `data` is borrowed again to publish the frame.
                    let readback = data.dmabuf.clone();
                    let mut readback = readback.borrow_mut();
                    let Some(reader) = readback.as_mut() else { return };
                    let Some(&(_, fourcc, order)) = DMABUF_LAYOUTS.iter().find(|(o, ..)| *o == format.order) else {
                        return;
                    };
                    // Niri marks a frame it couldn't render with size 0 and CORRUPTED.
                    if !datas.first().is_some_and(|plane| {
                        plane.chunk().size() != 0 && !plane.chunk().flags().contains(spa::buffer::ChunkFlags::CORRUPTED)
                    }) {
                        return;
                    }
                    let planes = datas
                        .iter()
                        .map(|plane| {
                            (plane.type_() == spa::buffer::DataType::DmaBuf).then(|| linux_dmabuf::Plane {
                                fd: plane.fd(),
                                offset: plane.chunk().offset(),
                                stride: plane.chunk().stride(),
                            })
                        })
                        .collect::<Option<Vec<_>>>();
                    if let Some(bytes) = planes.and_then(|planes| reader.read(fourcc, modifier, w, h, &planes)) {
                        crate::counters::PW_DMABUF_FRAMES.add(1);
                        data.publish(bytes, 0, w as i32 * 4, (w, h), region, order);
                    }
                    return;
                }
                let Some(plane) = datas.first_mut() else {
                    return;
                };
                let kind = plane.type_();
                if kind != spa::buffer::DataType::MemPtr && kind != spa::buffer::DataType::MemFd {
                    return;
                }
                let chunk = plane.chunk();
                let (offset, size, stride) = (chunk.offset() as usize, chunk.size() as usize, chunk.stride());
                if size == 0 || chunk.flags().contains(spa::buffer::ChunkFlags::CORRUPTED) {
                    return;
                }
                // Shared memory the stream left unmapped: libpipewire 1.2 and later map only
                // data marked MAPPABLE, which older producers don't set (Mutter on PipeWire
                // 1.0, as on Ubuntu 24.04), and a Flatpak brings its runtime's newer
                // libpipewire to such a host. Map it for this frame, as GStreamer does.
                let mapped;
                let bytes: &[u8] = if kind == spa::buffer::DataType::MemFd && plane.as_raw().data.is_null() {
                    let raw = plane.as_raw();
                    let Some(map) = MappedFd::new(raw.fd, raw.mapoffset, raw.maxsize) else { return };
                    mapped = map;
                    mapped.bytes()
                } else {
                    let Some(bytes) = plane.data() else { return };
                    bytes
                };
                let valid = &bytes[..bytes.len().min(offset.saturating_add(size))];
                if plane_layout(valid.len(), offset, stride, w, h, region).is_some() {
                    crate::counters::PW_SHM_FRAMES.add(1);
                    data.publish(valid, offset, stride, (w, h), region, format.order);
                }
            })
            .register()
            .map_err(|e| e.to_string())?;
        connect_stream(&stream, node, formats)?;
        Ok((stream, listener))
    }

    pub(crate) fn pipewire_thread(
        fd: Option<OwnedFd>,
        nodes: Vec<(u32, Arc<Slot>)>,
        shared: Arc<Shared>,
        ready: Ready,
        dmabuf: super::Dmabuf,
    ) {
        crate::counters::PW_THREADS.add(1);
        if let Err(e) = pipewire_main(fd, &nodes, &shared, &ready, dmabuf) {
            let _ = ready.send(Err(e));
        }
        crate::counters::PW_THREADS.sub(1);
        for (_, slot) in &nodes {
            slot.end();
        }
    }

    /// Start PipeWire for a picked session. On failure the portal session is closed.
    fn start_cast(started: Started, shared: Arc<Shared>, portal: JoinHandle<()>) -> Result<Cast> {
        let slots: Vec<(u32, Arc<Slot>)> =
            started.streams.iter().map(|s| (s.node_id, Arc::new(Slot::default()))).collect();
        let (ready_tx, ready_rx) = mpsc::channel();
        let dmabuf = super::portal_dmabuf(
            std::env::var("KIMOCHI_PORTAL_DMABUF").ok().as_deref(),
            std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            std::env::var_os("NIRI_SOCKET").is_some_and(|s| !s.is_empty()),
        );
        // A fresh report for this session's stream.
        *super::LAST_STREAM.lock().unwrap() = Some(super::PortalStreamReport { dmabuf: "off", ..Default::default() });
        let pw = {
            let (nodes, shared) = (slots.clone(), shared.clone());
            std::thread::Builder::new()
                .name("kimochi-pipewire".into())
                .spawn(move || pipewire_thread(Some(started.fd), nodes, shared, ready_tx, dmabuf))
                .map_err(native_error)?
        };
        let mut cast = Cast { streams: started.streams, slots, shared, pw_stop: None, threads: vec![portal, pw] };
        match ready_rx.recv_timeout(PIPEWIRE_START_WAIT) {
            Ok(Ok(stop)) => {
                cast.pw_stop = Some(stop);
                Ok(cast)
            }
            Ok(Err(message)) => {
                cast.stop();
                Err(native_error(message))
            }
            Err(_) => {
                cast.stop();
                Err(native_error("PipeWire did not start in time"))
            }
        }
    }

    // ----- Backend -----------------------------------------------------------------

    /// xdg-desktop-portal ScreenCast + PipeWire. See the module docs.
    #[derive(Default)]
    pub struct PortalCapture {
        cast: Mutex<Option<Cast>>,
        /// Serialises pickers: a second request waits for the first, then reuses it.
        picking: Mutex<()>,
        last_error: Mutex<Option<String>>,
    }

    impl PortalCapture {
        pub fn new() -> Self {
            Self::default()
        }

        /// Why the last `request_permission` returned false ("cancelled" when the user
        /// dismissed the picker), or `None` after a successful pick.
        pub fn last_error(&self) -> Option<String> {
            self.last_error.lock().unwrap().clone()
        }

        fn live(&self) -> bool {
            self.cast.lock().unwrap().as_ref().is_some_and(Cast::alive)
        }

        fn drop_cast(&self) {
            let cast = self.cast.lock().unwrap().take();
            if let Some(cast) = cast {
                cast.stop();
            }
        }

        fn fail(&self, message: impl Into<String>) -> bool {
            let message = message.into();
            *super::LAST_PICK_ERROR.lock().unwrap() = Some(message.clone());
            *self.last_error.lock().unwrap() = Some(message);
            false
        }

        fn pick(&self) -> bool {
            let _picking = self.picking.lock().unwrap();
            if self.live() {
                return true;
            }
            // A dead session (revoked, source closed) is replaced by a fresh pick.
            self.drop_cast();
            let shared = Arc::new(Shared { report: true, ..Default::default() });
            let (tx, rx) = mpsc::channel();
            let portal = {
                let (token, shared) = (stored_token(), shared.clone());
                match std::thread::Builder::new()
                    .name("kimochi-portal".into())
                    .spawn(move || portal_thread(token, shared, tx))
                {
                    Ok(handle) => handle,
                    Err(e) => return self.fail(e.to_string()),
                }
            };
            let started = match rx.recv_timeout(PICKER_TIMEOUT) {
                Ok(Ok(started)) => started,
                Ok(Err(error)) => {
                    let _ = portal.join();
                    return match error {
                        PickError::Cancelled => {
                            super::note_pick(|info| {
                                if info.outcome == "pending" {
                                    info.outcome = "cancelled"
                                }
                            });
                            store_token(None);
                            self.fail("cancelled")
                        }
                        PickError::Failed(message) => {
                            super::note_pick(|info| info.outcome = "failed");
                            self.fail(message)
                        }
                    };
                }
                Err(_) => {
                    // Still in the picker: closing the session takes the dialog down.
                    shared.stop.store(true, Ordering::SeqCst);
                    let _ = portal.join();
                    super::note_pick(|info| info.outcome = "timeout");
                    return self.fail("The system picker timed out");
                }
            };
            // Tokens are single use: keep the new one, or forget the spent one.
            store_token(started.token.as_deref());
            match start_cast(started, shared, portal) {
                Ok(cast) => {
                    super::note_pick(|info| info.outcome = "granted");
                    *self.cast.lock().unwrap() = Some(cast);
                    *self.last_error.lock().unwrap() = None;
                    *super::LAST_PICK_ERROR.lock().unwrap() = None;
                    true
                }
                Err(e) => {
                    super::note_pick(|info| info.outcome = "failed");
                    self.fail(e.message)
                }
            }
        }

        /// The stream and mailbox behind a source id of the current session.
        fn resolve(&self, source_id: &str) -> Result<(PortalStream, Arc<Slot>)> {
            let node = parse_stream_id(source_id).ok_or_else(stale_source)?;
            let guard = self.cast.lock().unwrap();
            let cast = guard.as_ref().ok_or_else(not_picked)?;
            if !cast.alive() {
                return Err(stale_source());
            }
            let (stream, slot) = cast.slot(node).ok_or_else(stale_source)?;
            Ok((stream.clone(), slot))
        }

        fn grab(
            &self,
            source_id: &str,
            crop: Option<Crop>,
            edge: Option<u32>,
            after: Option<Instant>,
        ) -> Result<Frame> {
            let start = Instant::now();
            let (stream, slot) = self.resolve(source_id)?;
            // An isolated portal window does not contain separate layer surfaces;
            // hiding them may not damage this stream, so no new buffer is required.
            let after = if stream.kind == StreamKind::Window { None } else { after };
            let resolve_ms = elapsed_ms(start);
            let acquisition = Instant::now();
            // Validate the reference rectangle before waiting for the actual plane size.
            crop_rect(crop, 1, 1)?;
            let (frame, (fw, fh)) = slot.frame_region(FIRST_FRAME_WAIT, after, crop).ok_or_else(|| {
                if slot.ended.load(Ordering::SeqCst) {
                    stale_source()
                } else {
                    native_error("The shared source produced no image in time; retry")
                }
            })?;
            let acquisition_ms = elapsed_ms(acquisition);

            if fw == 0 || fh == 0 || u64::from(fw) * u64::from(fh) > MAX_PIXELS {
                return Err(CaptureError::new("dimensions", "Invalid or larger than 64 megapixel source"));
            }
            let copying = Instant::now();
            let crop = crop_rect(crop, fw, fh)?;
            let mut pixels = if (frame.width, frame.height) == (crop[2], crop[3]) {
                match Arc::try_unwrap(frame) {
                    Ok(owned) => owned.pixels,
                    Err(shared) => shared.pixels.clone(),
                }
            } else {
                crop_pixels(&frame.pixels, fw, crop)
            };
            let base_scale = frame_scale(fw, stream.size);
            let (mut info_crop, mut full, mut scale) = (crop, (fw, fh), base_scale);
            if let Some(edge) = edge {
                let (w, h) = fit_within(crop[2], crop[3], edge.max(1));
                if (w, h) != (crop[2], crop[3]) {
                    pixels = box_downscale(&pixels, crop[2], crop[3], w, h);
                }
                scale = base_scale * f64::from(w) / f64::from(fw);
                info_crop = [0, 0, w, h];
                full = (w, h);
            }
            // BGRA/RGBA screencasts are premultiplied; screens are opaque, so this is
            // nearly always a no-op pass.
            unpremultiply(&mut pixels);
            let [_, _, w, h] = info_crop;
            Ok(Frame {
                info: FrameInfo {
                    source_id: source_id.to_string(),
                    width: w,
                    height: h,
                    stride: w as usize * 4,
                    full_width: full.0,
                    full_height: full.1,
                    crop_pixels: info_crop,
                    scale_factor: scale,
                    source_bounds: stream.bounds(),
                    pixel_format: PIXEL_FORMAT,
                    color_space: COLOR_SPACE,
                    resolve_ms,
                    acquisition_ms,
                    pixels_ms: elapsed_ms(copying),
                    total_ms: elapsed_ms(start),
                },
                pixels,
            })
        }
    }

    impl CaptureBackend for PortalCapture {
        fn capabilities(&self) -> Capabilities {
            Capabilities {
                backend: "xdg-portal-pipewire",
                enumeration: false,
                system_picker_required: true,
                retained_session: true,
            }
        }
        fn permission(&self) -> &'static str {
            if self.live() {
                "granted"
            } else {
                "promptOnSelect"
            }
        }
        /// Opens the system picker and blocks until the user shares something (true),
        /// cancels or is refused (false), or `PICKER_TIMEOUT` passes (false). Returns
        /// true at once while a session is live. Never call on the UI thread.
        fn request_permission(&self) -> bool {
            self.pick()
        }
        fn enumerate(&mut self) -> Result<Vec<Source>> {
            let guard = self.cast.lock().unwrap();
            Ok(match guard.as_ref() {
                Some(cast) if cast.alive() => cast.streams.iter().map(PortalStream::source).collect(),
                _ => Vec::new(),
            })
        }
        fn capture(&mut self, request: &CaptureRequest) -> Result<Frame> {
            self.grab(&request.source_id, request.crop, None, None)
        }
        fn capture_after(&mut self, request: &CaptureRequest, after: Instant) -> Result<Frame> {
            self.grab(&request.source_id, request.crop, None, Some(after))
        }
        fn thumbnail(&mut self, source_id: &str, edge: u32) -> Result<Frame> {
            self.grab(source_id, None, Some(edge), None)
        }
        fn close(&mut self) {
            self.drop_cast();
        }
    }

    impl Drop for PortalCapture {
        fn drop(&mut self) {
            self.drop_cast();
        }
    }
    #[cfg(test)]
    mod dmabuf_tests {
        use super::*;
        use spa::param::format::FormatProperties;
        use spa::pod::deserialize::PodDeserializer;
        use spa::utils::{Fraction, Id, Rectangle};

        const NVIDIA: u64 = 0x0300_0000_0060_6015;
        const IMPLICIT: u64 = linux_dmabuf::IMPLICIT_MODIFIER;

        fn object(bytes: &[u8]) -> Object {
            match PodDeserializer::deserialize_any_from(bytes).unwrap().1 {
                Value::Object(object) => object,
                other => panic!("not an object: {other:?}"),
            }
        }

        fn modifier(bytes: &[u8]) -> Option<Property> {
            object(bytes).properties.into_iter().find(|p| p.key == FormatProperties::VideoModifier.as_raw())
        }

        /// What Niri 26.04 publishes (`make_video_params` in its `pw_utils.rs`): one layout,
        /// the output's size, variable rate, and a mandatory modifier from its renderer.
        fn niri_offer(order: PixelOrder, modifiers: &[u64]) -> Vec<u8> {
            let dont_fixate = if modifiers.len() > 1 {
                PropertyFlags::from_bits_retain(PodPropFlags::DONT_FIXATE.bits())
            } else {
                PropertyFlags::empty()
            };
            let mut format = shm_offer(order);
            format.properties.retain(|p| p.key != FormatProperties::VideoFramerate.as_raw());
            format.properties.push(spa::pod::property!(
                FormatProperties::VideoFramerate,
                Fraction,
                Fraction { num: 0, denom: 1 }
            ));
            format.properties.push(Property {
                key: FormatProperties::VideoModifier.as_raw(),
                flags: PropertyFlags::MANDATORY | dont_fixate,
                value: Value::Choice(ChoiceValue::Long(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Enum {
                        default: modifiers[0] as i64,
                        alternatives: modifiers.iter().map(|m| *m as i64).collect(),
                    },
                ))),
            });
            format.properties.push(spa::pod::property!(
                FormatProperties::VideoMaxFramerate,
                Choice,
                Range,
                Fraction,
                Fraction { num: 60, denom: 1 },
                Fraction { num: 1, denom: 1 },
                Fraction { num: 60, denom: 1 }
            ));
            serialize(Value::Object(format)).unwrap()
        }

        /// A shared-memory producer (Mutter, KWin, newer Niri): one layout at a fixed size.
        fn shm_offer(order: PixelOrder) -> Object {
            use spa::param::format::{MediaSubtype, MediaType};
            spa::pod::object!(
                spa::utils::SpaTypes::ObjectParamFormat,
                spa::param::ParamType::EnumFormat,
                spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
                spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
                spa::pod::property!(FormatProperties::VideoFormat, Id, spa_format(order)),
                spa::pod::property!(FormatProperties::VideoSize, Rectangle, Rectangle { width: 2560, height: 1440 }),
                spa::pod::property!(
                    FormatProperties::VideoFramerate,
                    Choice,
                    Range,
                    Fraction,
                    Fraction { num: 30, denom: 1 },
                    Fraction { num: 0, denom: 1 },
                    Fraction { num: 60, denom: 1 }
                ),
            )
        }

        fn intersects(producer: &[u8], consumer: &[u8]) -> bool {
            let (producer, consumer) = (Pod::from_bytes(producer).unwrap(), Pod::from_bytes(consumer).unwrap());
            let mut out = Vec::with_capacity(1024);
            let builder = spa::pod::builder::Builder::new(&mut out);
            // SAFETY: both pods and the builder outlive the call.
            unsafe {
                spa::sys::spa_pod_filter(
                    builder.as_raw_ptr(),
                    std::ptr::null_mut(),
                    producer.as_raw_ptr(),
                    consumer.as_raw_ptr(),
                ) >= 0
            }
        }

        /// Which of our offers PipeWire settles on: it walks the consumer's EnumFormats in order
        /// and takes the first any producer format intersects (`pw_context_find_format`);
        /// running out is the "no more input formats" (-22) of #273.
        fn negotiated(producer: &[Vec<u8>], offers: &[Vec<u8>]) -> Option<usize> {
            offers.iter().position(|offer| producer.iter().any(|p| intersects(p, offer)))
        }

        fn with_dmabuf(modifiers: &[u64]) -> Vec<Vec<u8>> {
            let layouts: Vec<_> = DMABUF_LAYOUTS.iter().map(|(order, ..)| (*order, modifiers.to_vec())).collect();
            format_offers(&layouts).unwrap()
        }

        #[test]
        fn without_a_reader_only_shared_memory_is_offered() {
            let offers = format_offers(&[]).unwrap();
            assert_eq!(offers, [enum_format().unwrap()]);
        }

        #[test]
        fn shared_memory_leads_and_dmabuf_formats_carry_a_mandatory_modifier() {
            let offers = with_dmabuf(&[NVIDIA, IMPLICIT]);
            assert_eq!(offers.len(), 3);
            assert_eq!(offers[0], enum_format().unwrap());
            assert!(modifier(&offers[0]).is_none());
            for (offer, (order, ..)) in offers[1..].iter().zip(DMABUF_LAYOUTS) {
                let format =
                    object(offer).properties.into_iter().find(|p| p.key == FormatProperties::VideoFormat.as_raw());
                assert_eq!(format.unwrap().value, Value::Id(Id(spa_format(order).as_raw())));
                let modifier = modifier(offer).unwrap();
                assert!(modifier.flags.contains(PropertyFlags::MANDATORY));
                assert!(modifier.flags.bits() & PodPropFlags::DONT_FIXATE.bits() != 0);
                let Value::Choice(ChoiceValue::Long(Choice(_, ChoiceEnum::Enum { default, alternatives }))) =
                    modifier.value
                else {
                    panic!("modifier is not an enum of longs");
                };
                assert_eq!((default, alternatives), (NVIDIA as i64, vec![NVIDIA as i64, IMPLICIT as i64]));
            }
        }

        #[test]
        fn a_single_modifier_is_left_for_us_to_fix() {
            let offers = with_dmabuf(&[IMPLICIT]);
            let modifier = modifier(&offers[1]).unwrap();
            assert!(modifier.flags.contains(PropertyFlags::MANDATORY));
            assert_eq!(modifier.flags.bits() & PodPropFlags::DONT_FIXATE.bits(), 0);
        }

        #[test]
        fn niri_26_04_fails_on_shared_memory_alone() {
            let niri = [niri_offer(PixelOrder::Bgrx, &[NVIDIA, IMPLICIT])];
            assert_eq!(negotiated(&niri, &format_offers(&[]).unwrap()), None);
        }

        #[test]
        fn niri_26_04_negotiates_the_dmabuf_layout_it_renders() {
            let offers = with_dmabuf(&[NVIDIA, 0, IMPLICIT]);
            let opaque = [niri_offer(PixelOrder::Bgrx, &[NVIDIA, 0])];
            assert_eq!(negotiated(&opaque, &offers), Some(1));
            let alpha = [niri_offer(PixelOrder::Bgra, &[0])];
            assert_eq!(negotiated(&alpha, &offers), Some(2));
            // Only the implicit layout on Niri's side (force-pipewire-invalid-modifier).
            let implicit = [niri_offer(PixelOrder::Bgrx, &[IMPLICIT])];
            assert_eq!(negotiated(&implicit, &offers), Some(1));
        }

        #[test]
        fn no_shared_modifier_means_no_format() {
            let niri = [niri_offer(PixelOrder::Bgrx, &[NVIDIA])];
            assert_eq!(negotiated(&niri, &with_dmabuf(&[0, IMPLICIT])), None);
        }

        #[test]
        fn shared_memory_producers_keep_shared_memory() {
            let mutter = [serialize(Value::Object(shm_offer(PixelOrder::Bgrx))).unwrap()];
            assert_eq!(negotiated(&mutter, &with_dmabuf(&[NVIDIA, IMPLICIT])), Some(0));
            // A producer with both (Niri since September 2026) stays on shared memory too.
            let both = [mutter[0].clone(), niri_offer(PixelOrder::Bgrx, &[NVIDIA, IMPLICIT])];
            assert_eq!(negotiated(&both, &with_dmabuf(&[NVIDIA, IMPLICIT])), Some(0));
        }

        #[test]
        fn dmabuf_layouts_read_back_as_rgba_bytes() {
            for (order, fourcc, readback) in DMABUF_LAYOUTS {
                let expected = match order {
                    PixelOrder::Bgrx => (u32::from_le_bytes(*b"XR24"), PixelOrder::Rgbx),
                    PixelOrder::Bgra => (u32::from_le_bytes(*b"AR24"), PixelOrder::Rgba),
                    _ => panic!("unexpected layout"),
                };
                assert_eq!((fourcc, readback), expected);
            }
        }
    }
    #[cfg(test)]
    mod freshness_tests {
        use super::*;
        #[test]
        fn a_stream_that_ends_for_good_closes_the_session() {
            let shared = Shared::default();
            shared.finish();
            assert!(shared.closed.load(Ordering::SeqCst), "captures see the share as closed");
            assert!(shared.stop.load(Ordering::SeqCst), "the portal thread closes the session");
        }

        #[test]
        fn the_backends_own_stop_is_no_ending_to_report() {
            let shared = Shared { report: true, ..Default::default() };
            shared.stop.store(true, Ordering::SeqCst);
            // Disconnecting on the backend's stop reports Paused → Unconnected.
            shared.note_end(|| panic!("a stop asked for is not why the share ended"));
        }

        #[test]
        fn a_crop_is_relative_to_the_plane_region_and_does_not_replace_the_full_frame() {
            let slot = Slot::default();
            let data: Vec<_> = (0..80).collect();
            slot.publish_raw(&data, 0, 20, 5, 4, [1, 1, 4, 3], PixelOrder::Rgba);
            let crop = Crop { x: 1, y: 1, width: 2, height: 1, reference_width: 4, reference_height: 3 };
            let (part, size) = slot.frame_region(Duration::ZERO, None, Some(crop)).unwrap();
            assert_eq!(size, (4, 3));
            assert_eq!(part.pixels, data[48..56]);
            let full = slot.frame(Duration::ZERO, None).unwrap();
            assert_eq!((full.width, full.height), (4, 3));
            assert_eq!(crop_pixels(&full.pixels, 4, [1, 1, 2, 1]), part.pixels);
        }

        #[test]
        fn cached_frame_before_suppression_is_never_returned() {
            let slot = Slot::default();
            slot.publish(vec![1; 4], 1, 1);
            let fence = Instant::now();
            assert!(slot.frame(Duration::from_millis(1), Some(fence)).is_none());
            slot.publish(vec![2; 4], 1, 1);
            assert_eq!(slot.frame(Duration::from_millis(1), Some(fence)).unwrap().pixels, vec![2; 4]);
        }
        #[test]
        fn capture_waits_for_a_post_suppression_frame() {
            let slot = Arc::new(Slot::default());
            slot.publish(vec![1; 4], 1, 1);
            let fence = Instant::now();
            let writer = slot.clone();
            let task = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(10));
                writer.publish(vec![3; 4], 1, 1);
            });
            assert_eq!(slot.frame(Duration::from_secs(1), Some(fence)).unwrap().pixels, vec![3; 4]);
            task.join().unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> PortalStream {
        PortalStream { node_id: 57, kind: StreamKind::Monitor, position: Some((-1920, 0)), size: Some((1920, 1080)) }
    }

    #[test]
    fn a_niri_portal_session_offers_dmabuf_at_once() {
        // #391: the Flatpak on Niri has no NIRI_SOCKET of its own to use, but the desktop says Niri.
        for (desktop, socket) in
            [(Some("niri"), false), (Some("Niri"), false), (Some("niri:GNOME"), false), (None, true), (Some(""), true)]
        {
            assert_eq!(portal_dmabuf(None, desktop, socket), Dmabuf::Now, "{desktop:?} {socket}");
        }
    }

    #[test]
    fn other_portal_sessions_offer_dmabuf_only_if_refused() {
        for desktop in [None, Some(""), Some("GNOME"), Some("KDE"), Some("Hyprland"), Some("sway:wlroots")] {
            assert_eq!(portal_dmabuf(None, desktop, false), Dmabuf::IfRefused, "{desktop:?}");
        }
        // Only a whole part of the desktop list names Niri.
        assert_eq!(portal_dmabuf(None, Some("niriish"), false), Dmabuf::IfRefused);
    }

    #[test]
    fn the_environment_forces_any_of_the_three() {
        for on in ["1", "true", "ON", " yes "] {
            assert_eq!(portal_dmabuf(Some(on), Some("GNOME"), false), Dmabuf::Now, "{on}");
        }
        for off in ["0", "false", "off", "No"] {
            assert_eq!(portal_dmabuf(Some(off), Some("niri"), true), Dmabuf::Never, "{off}");
        }
        for fallback in ["fallback", "if-refused"] {
            assert_eq!(portal_dmabuf(Some(fallback), Some("niri"), true), Dmabuf::IfRefused, "{fallback}");
        }
        // Anything else is no opinion.
        assert_eq!(portal_dmabuf(Some(""), Some("niri"), false), Dmabuf::Now);
        assert_eq!(portal_dmabuf(Some("maybe"), Some("KDE"), false), Dmabuf::IfRefused);
    }

    #[test]
    fn a_refused_offer_falls_back_to_dmabuf_once() {
        use Phase::*;
        // Niri 26.04 behind the portal: "no more input formats" as the stream connects.
        assert_eq!(stream_transition(Connecting, Error, false, true), Transition::RetryWithDmabuf);
        assert_eq!(stream_transition(Paused, Error, false, true), Transition::RetryWithDmabuf);
        // The second refusal (DMA-BUF offered too, or no fallback left) ends the stream.
        assert_eq!(stream_transition(Connecting, Error, false, false), Transition::Ended);
    }

    #[test]
    fn an_error_after_negotiation_is_the_end_not_a_refusal() {
        use Phase::*;
        // The format was agreed or frames came: a later error is the share going away.
        assert_eq!(stream_transition(Streaming, Error, true, true), Transition::Ended);
        assert_eq!(stream_transition(Paused, Error, true, true), Transition::Ended);
    }

    #[test]
    fn unconnected_ends_a_stream_unless_an_error_already_decided() {
        use Phase::*;
        for old in [Connecting, Paused, Streaming] {
            assert_eq!(stream_transition(old, Unconnected, true, false), Transition::Ended, "{old:?}");
            assert_eq!(stream_transition(old, Unconnected, false, true), Transition::Ended, "{old:?}");
        }
        // Winding down after an error, or disconnected for the fallback's reconnection.
        assert_eq!(stream_transition(Error, Unconnected, false, false), Transition::Continue);
        assert_eq!(stream_transition(Unconnected, Unconnected, false, true), Transition::Continue);
    }

    #[test]
    fn ordinary_progress_is_not_an_ending() {
        use Phase::*;
        for (old, new) in [(Unconnected, Connecting), (Connecting, Paused), (Paused, Streaming), (Streaming, Paused)] {
            for negotiated in [false, true] {
                for can_retry in [false, true] {
                    assert_eq!(stream_transition(old, new, negotiated, can_retry), Transition::Continue);
                }
            }
        }
    }

    #[test]
    fn the_stream_report_serialises_for_the_debug_report() {
        let report = PortalStreamReport {
            dmabuf: "fallback",
            refused: Some("no more input formats".into()),
            negotiated: Some("dmabuf Bgrx 1920x1080".into()),
            frame_arrived: true,
            ended: None,
        };
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "dmabuf": "fallback",
                "refused": "no more input formats",
                "negotiated": "dmabuf Bgrx 1920x1080",
                "frameArrived": true,
                "ended": null,
            })
        );
    }

    #[test]
    fn stream_ids_use_the_shared_codec() {
        let m = monitor();
        assert_eq!(m.source_id(), "portal:display:57");
        assert_eq!(parse_stream_id("portal:display:57"), Some(57));
        let w = PortalStream { kind: StreamKind::Window, ..m };
        assert_eq!(w.source_id(), "portal:window:57");
        assert_eq!(parse_stream_id(&w.source_id()), Some(57));
        assert!(SourceId::parse(&w.source_id()).unwrap().is_window());
    }

    #[test]
    fn foreign_and_malformed_ids_are_not_streams() {
        for id in
            ["x11:display:57", "macos:window:57:1", "portal:stream:57", "portal:display:", "portal:display:node", ""]
        {
            assert_eq!(parse_stream_id(id), None, "{id:?}");
        }
    }

    #[test]
    fn monitors_report_logical_bounds_windows_none() {
        let m = monitor().source();
        assert_eq!(m.kind, "display");
        assert_eq!(m.name, "Shared screen");
        let b = m.bounds.unwrap();
        assert_eq!((b.x, b.y, b.width, b.height), (-1920.0, 0.0, 1920.0, 1080.0));

        let w = PortalStream { kind: StreamKind::Window, position: Some((10, 10)), ..monitor() }.source();
        assert_eq!(w.kind, "window");
        assert_eq!(w.name, "Shared window");
        assert!(w.bounds.is_none());

        // A virtual output is captured like a monitor, but is on no screen: no bounds.
        let v = PortalStream { kind: StreamKind::Virtual, ..monitor() }.source();
        assert_eq!(v.kind, "display");
        assert_eq!(v.name, "Virtual screen");
        assert!(v.bounds.is_none());

        // Half a rectangle is no rectangle.
        let partial = PortalStream { position: None, ..monitor() };
        assert!(partial.bounds().is_none());
    }

    #[test]
    fn scale_is_physical_over_logical() {
        assert_eq!(frame_scale(3840, Some((1920, 1080))), 2.0);
        assert_eq!(frame_scale(2400, Some((1920, 1080))), 1.25);
        assert_eq!(frame_scale(1920, None), 1.0);
        assert_eq!(frame_scale(1920, Some((0, 0))), 1.0);
    }

    #[test]
    fn bgrx_is_preferred_and_only_32_bit_layouts_are_offered() {
        assert_eq!(PixelOrder::PREFERRED[0], PixelOrder::Bgrx);
        assert_eq!(PixelOrder::PREFERRED.len(), 4);
    }

    /// A 3x2 frame in `order` with `pad` bytes of row padding, pixel (x, y) =
    /// red x*10, green y*10, blue 7, fourth byte 0 (garbage for `x` layouts).
    fn plane(order: PixelOrder, pad: usize) -> (Vec<u8>, i32) {
        let stride = 3 * 4 + pad;
        let mut data = vec![0xEE; stride * 2];
        for y in 0..2 {
            for x in 0..3 {
                let (r, g, b) = ((x * 10) as u8, (y * 10) as u8, 7u8);
                let p = &mut data[y * stride + x * 4..][..4];
                match order {
                    PixelOrder::Bgrx | PixelOrder::Bgra => p.copy_from_slice(&[b, g, r, 0]),
                    PixelOrder::Rgbx | PixelOrder::Rgba => p.copy_from_slice(&[r, g, b, 0]),
                }
            }
        }
        (data, stride as i32)
    }

    #[test]
    fn padded_rows_convert_for_every_layout() {
        for order in PixelOrder::PREFERRED {
            let (data, stride) = plane(order, 8);
            let out = plane_to_rgba(&data, 0, stride, 3, 2, [0, 0, 3, 2], order).unwrap();
            assert_eq!(out.len(), 3 * 2 * 4);
            let alpha = if order.has_alpha() { 0 } else { 255 };
            assert_eq!(&out[..4], &[0, 0, 7, alpha], "{order:?}");
            // (2, 1): the last pixel of the second row, past the first row's padding.
            assert_eq!(&out[20..24], &[20, 10, 7, alpha], "{order:?}");
        }
    }

    #[test]
    fn region_offset_and_zero_stride() {
        let (data, _) = plane(PixelOrder::Rgbx, 0);
        let mut shifted = vec![0u8; 16];
        shifted.extend_from_slice(&data);
        // Stride 0 means tightly packed; the chunk offset skips a 16-byte header.
        let out = plane_to_rgba(&shifted, 16, 0, 3, 2, [1, 1, 2, 1], PixelOrder::Rgbx).unwrap();
        assert_eq!(out, vec![10, 10, 7, 255, 20, 10, 7, 255]);
    }

    #[test]
    fn short_planes_and_bad_strides_are_rejected() {
        let (data, stride) = plane(PixelOrder::Bgrx, 0);
        let full = [0, 0, 3, 2];
        assert!(plane_to_rgba(&data[..data.len() - 1], 0, stride, 3, 2, full, PixelOrder::Bgrx).is_none());
        assert!(plane_to_rgba(&data, 0, -stride, 3, 2, full, PixelOrder::Bgrx).is_none());
        assert!(plane_to_rgba(&data, 0, 8, 3, 2, full, PixelOrder::Bgrx).is_none());
        assert!(plane_to_rgba(&data, 4, stride, 3, 2, full, PixelOrder::Bgrx).is_none());
        assert!(plane_to_rgba(&data, 0, stride, 3, 2, [2, 0, 2, 1], PixelOrder::Bgrx).is_none());
        assert!(plane_to_rgba(&data, 0, stride, 3, 2, [0, 0, 0, 1], PixelOrder::Bgrx).is_none());
    }

    #[test]
    fn crop_meta_is_used_only_when_it_fits() {
        assert_eq!(crop_region(100, 50, None), [0, 0, 100, 50]);
        assert_eq!(crop_region(100, 50, Some((10, 5, 80, 40))), [10, 5, 80, 40]);
        assert_eq!(crop_region(100, 50, Some((30, 0, 80, 40))), [0, 0, 100, 50]);
        assert_eq!(crop_region(100, 50, Some((-1, 0, 10, 10))), [0, 0, 100, 50]);
        assert_eq!(crop_region(100, 50, Some((0, 0, 0, 10))), [0, 0, 100, 50]);
        assert_eq!(crop_region(100, 50, Some((1, 1, u32::MAX, 1))), [0, 0, 100, 50]);
    }

    #[test]
    fn memory_token_store_round_trips_and_forgets() {
        let store = MemoryTokenStore::default();
        assert_eq!(store.get(), None);
        store.set(Some("abc"));
        assert_eq!(store.get().as_deref(), Some("abc"));
        store.set(None);
        assert_eq!(store.get(), None);
    }
}
