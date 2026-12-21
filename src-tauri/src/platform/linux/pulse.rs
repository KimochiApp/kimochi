//! Low-overhead native PCM playback through `libpulse.so.0` (PipeWire-pulse / PulseAudio).
//!
//! WebKitGTK 4.1's `HTMLAudioElement` (`MediaPlayerPrivateGStreamer`) deadlocks its web process on
//! teardown, while its `AudioContext` (`AudioDestinationGStreamer`) renders at a fixed ~10–21 ms
//! quantum that underflows on VM and resampled PipeWire sinks. Decoding with `OfflineAudioContext`
//! (no live output stream) and playing the resulting S16LE PCM here gives buffered, glitch-free
//! speech with zero idle audio streams and zero GStreamer teardown deadlocks.
//!
//! This drives libpulse's public, stable API (a threaded main loop and one playback stream, what
//! `pa_simple` does inside) rather than `libpulse-simple.so.0`. AppImages up to 1.5.2 bundled the
//! build machine's `libpulse.so.0` and its private `libpulsecommon-<version>.so` (for GStreamer),
//! but not `libpulse-simple`, so loading the host's `libpulse-simple` beside the bundled `libpulse`
//! put two `libpulsecommon` builds in one process. libpulse 16.1 then called 17.0's
//! `pa_pstream_send_memblock`, which grew an `align` argument, with a garbage `align`: its split
//! loop queued zero-byte items forever and Kimochi grew by a gigabyte a second (#420). The
//! AppImage now leaves libpulse to the host (`hostOnlyLibrary` in `scripts/linux-appimage.mjs`);
//! here, one `libpulse.so.0` brings exactly one `libpulsecommon`, and [`mixed_pulsecommon`]
//! refuses native playback if something in the process has loaded a second one anyway.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

#[repr(C)]
struct PaSampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

const PA_SAMPLE_S16LE: c_int = 3;
const PA_CONTEXT_READY: c_int = 4;
const PA_STREAM_READY: c_int = 2;
const PA_OPERATION_RUNNING: c_int = 0;
const PA_SEEK_RELATIVE: c_int = 0;
/// `PA_STREAM_INTERPOLATE_TIMING | PA_STREAM_AUTO_TIMING_UPDATE | PA_STREAM_ADJUST_LATENCY`, the
/// flags `pa_simple_new` connects a playback stream with.
const PLAYBACK_FLAGS: u32 = 0x0002 | 0x0008 | 0x2000;
const MAX_PCM_BYTES: usize = 16 * 1024 * 1024;
/// Close the PulseAudio/PipeWire stream after this much silence so idle pop-ups hold zero audio
/// streams (avoiding background PipeWire wakeups on laptops and Steam Deck).
const IDLE_CLOSE: Duration = Duration::from_secs(2);

/// `PA_CONTEXT_CONNECTING ..= PA_CONTEXT_READY` (`PA_CONTEXT_IS_GOOD`).
fn context_good(state: c_int) -> bool {
    (1..=PA_CONTEXT_READY).contains(&state)
}

/// `PA_STREAM_CREATING ..= PA_STREAM_READY` (`PA_STREAM_IS_GOOD`).
fn stream_good(state: c_int) -> bool {
    (1..=PA_STREAM_READY).contains(&state)
}

type Raw = *mut c_void;
type NotifyCb = unsafe extern "C" fn(Raw, *mut c_void);
type RequestCb = unsafe extern "C" fn(Raw, usize, *mut c_void);
type SuccessCb = unsafe extern "C" fn(Raw, c_int, *mut c_void);

/// The libpulse entry points used, all public API (stable across libpulse versions).
struct Api {
    mainloop_new: unsafe extern "C" fn() -> Raw,
    mainloop_free: unsafe extern "C" fn(Raw),
    mainloop_start: unsafe extern "C" fn(Raw) -> c_int,
    mainloop_stop: unsafe extern "C" fn(Raw),
    mainloop_lock: unsafe extern "C" fn(Raw),
    mainloop_unlock: unsafe extern "C" fn(Raw),
    mainloop_wait: unsafe extern "C" fn(Raw),
    mainloop_signal: unsafe extern "C" fn(Raw, c_int),
    mainloop_get_api: unsafe extern "C" fn(Raw) -> *mut c_void,
    context_new: unsafe extern "C" fn(*mut c_void, *const c_char) -> Raw,
    context_set_state_callback: unsafe extern "C" fn(Raw, Option<NotifyCb>, *mut c_void),
    context_connect: unsafe extern "C" fn(Raw, *const c_char, c_int, *const c_void) -> c_int,
    context_get_state: unsafe extern "C" fn(Raw) -> c_int,
    context_disconnect: unsafe extern "C" fn(Raw),
    context_unref: unsafe extern "C" fn(Raw),
    stream_new: unsafe extern "C" fn(Raw, *const c_char, *const PaSampleSpec, *const c_void) -> Raw,
    stream_set_state_callback: unsafe extern "C" fn(Raw, Option<NotifyCb>, *mut c_void),
    stream_set_write_callback: unsafe extern "C" fn(Raw, Option<RequestCb>, *mut c_void),
    stream_connect_playback: unsafe extern "C" fn(Raw, *const c_char, *const c_void, u32, *const c_void, Raw) -> c_int,
    stream_get_state: unsafe extern "C" fn(Raw) -> c_int,
    stream_writable_size: unsafe extern "C" fn(Raw) -> usize,
    stream_write: unsafe extern "C" fn(Raw, *const c_void, usize, *const c_void, i64, c_int) -> c_int,
    stream_drain: unsafe extern "C" fn(Raw, Option<SuccessCb>, *mut c_void) -> Raw,
    stream_flush: unsafe extern "C" fn(Raw, Option<SuccessCb>, *mut c_void) -> Raw,
    stream_unref: unsafe extern "C" fn(Raw),
    operation_get_state: unsafe extern "C" fn(Raw) -> c_int,
    operation_cancel: unsafe extern "C" fn(Raw),
    operation_unref: unsafe extern "C" fn(Raw),
}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get_or_init(load).as_ref()
}

fn load() -> Option<Api> {
    // The system's `libpulse.so.0` (an AppImage's own first, through the executable's RUNPATH, if
    // it carries one), with its matching `libpulsecommon`. A `libpulse.so.0` something else in
    // the process loaded already is reused as it is.
    let library = unsafe { libc::dlopen(c"libpulse.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if library.is_null() {
        return None;
    }
    let common = loaded_pulsecommon();
    if mixed_pulsecommon(&common) {
        eprintln!("[kimochi] native dictionary audio off: libpulse builds mixed in one process ({common:?})");
        crate::debug_report::count("audio-pulse-mixed");
        return None;
    }
    macro_rules! symbol {
        ($name:literal) => {
            // SAFETY: each field's type is the C signature libpulse documents for `$name`.
            unsafe { symbol(library, concat!($name, "\0"))? }
        };
    }
    Some(Api {
        mainloop_new: symbol!("pa_threaded_mainloop_new"),
        mainloop_free: symbol!("pa_threaded_mainloop_free"),
        mainloop_start: symbol!("pa_threaded_mainloop_start"),
        mainloop_stop: symbol!("pa_threaded_mainloop_stop"),
        mainloop_lock: symbol!("pa_threaded_mainloop_lock"),
        mainloop_unlock: symbol!("pa_threaded_mainloop_unlock"),
        mainloop_wait: symbol!("pa_threaded_mainloop_wait"),
        mainloop_signal: symbol!("pa_threaded_mainloop_signal"),
        mainloop_get_api: symbol!("pa_threaded_mainloop_get_api"),
        context_new: symbol!("pa_context_new"),
        context_set_state_callback: symbol!("pa_context_set_state_callback"),
        context_connect: symbol!("pa_context_connect"),
        context_get_state: symbol!("pa_context_get_state"),
        context_disconnect: symbol!("pa_context_disconnect"),
        context_unref: symbol!("pa_context_unref"),
        stream_new: symbol!("pa_stream_new"),
        stream_set_state_callback: symbol!("pa_stream_set_state_callback"),
        stream_set_write_callback: symbol!("pa_stream_set_write_callback"),
        stream_connect_playback: symbol!("pa_stream_connect_playback"),
        stream_get_state: symbol!("pa_stream_get_state"),
        stream_writable_size: symbol!("pa_stream_writable_size"),
        stream_write: symbol!("pa_stream_write"),
        stream_drain: symbol!("pa_stream_drain"),
        stream_flush: symbol!("pa_stream_flush"),
        stream_unref: symbol!("pa_stream_unref"),
        operation_get_state: symbol!("pa_operation_get_state"),
        operation_cancel: symbol!("pa_operation_cancel"),
        operation_unref: symbol!("pa_operation_unref"),
    })
}

/// The function `name` (NUL-terminated) in `library`, as the function pointer type `F`.
///
/// # Safety
/// `F` must be a function pointer type matching the symbol's C signature.
unsafe fn symbol<F: Copy>(library: *mut c_void, name: &str) -> Option<F> {
    assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<*mut c_void>());
    let pointer = unsafe { libc::dlsym(library, name.as_ptr().cast()) };
    (!pointer.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, F>(&pointer) })
}

/// The file names of every `libpulsecommon-*.so` loaded in this process.
fn loaded_pulsecommon() -> Vec<String> {
    unsafe extern "C" fn visit(info: *mut libc::dl_phdr_info, _: usize, out: *mut c_void) -> c_int {
        let out = unsafe { &mut *out.cast::<Vec<String>>() };
        let name = unsafe { (*info).dlpi_name };
        if !name.is_null() {
            let path = unsafe { CStr::from_ptr(name) }.to_string_lossy();
            let file = path.rsplit('/').next().unwrap_or_default();
            if file.starts_with("libpulsecommon-") {
                out.push(file.to_owned());
            }
        }
        0
    }
    let mut out: Vec<String> = Vec::new();
    unsafe { libc::dl_iterate_phdr(Some(visit), (&raw mut out).cast()) };
    out
}

/// Whether more than one `libpulsecommon` build is loaded. Each `libpulse.so.0` needs the private
/// library of its own version; with two, symbols bind across versions whose private ABI differs
/// (#420), so native playback is not safe.
fn mixed_pulsecommon(loaded: &[String]) -> bool {
    let mut names: Vec<&str> = loaded.iter().map(String::as_str).collect();
    names.sort_unstable();
    names.dedup();
    names.len() > 1
}

struct Clip {
    gen: u64,
    sample_rate: u32,
    channels: u8,
    pcm: Vec<u8>,
}

struct Queue {
    pending: Mutex<Option<Clip>>,
    wake: Condvar,
}

static PLAY_GEN: AtomicU64 = AtomicU64::new(0);
static QUEUE: OnceLock<&'static Queue> = OnceLock::new();

fn queue() -> &'static Queue {
    QUEUE.get_or_init(|| {
        let q: &'static Queue = Box::leak(Box::new(Queue { pending: Mutex::new(None), wake: Condvar::new() }));
        let _ = std::thread::Builder::new().name("kimochi-pulse-audio".into()).spawn(move || worker(q));
        q
    })
}

/// What libpulse's callbacks, on its main-loop thread, reach: the loop to wake and the last
/// operation's result. Boxed so its address stays put while a [`Stream`] moves.
struct Shared {
    api: &'static Api,
    mainloop: Raw,
    success: AtomicI32,
}

unsafe extern "C" fn on_notify(_: Raw, userdata: *mut c_void) {
    let shared = unsafe { &*userdata.cast::<Shared>() };
    unsafe { (shared.api.mainloop_signal)(shared.mainloop, 0) };
}

unsafe extern "C" fn on_request(_: Raw, _: usize, userdata: *mut c_void) {
    unsafe { on_notify(std::ptr::null_mut(), userdata) };
}

unsafe extern "C" fn on_success(_: Raw, success: c_int, userdata: *mut c_void) {
    let shared = unsafe { &*userdata.cast::<Shared>() };
    shared.success.store(success, Ordering::SeqCst);
    unsafe { (shared.api.mainloop_signal)(shared.mainloop, 0) };
}

/// One playback stream on its own threaded main loop and context: `pa_simple`, on public API.
/// Every handle may be null while opening; `Drop` frees only what was made.
struct Stream {
    api: &'static Api,
    shared: Box<Shared>,
    context: Raw,
    stream: Raw,
    opened: bool,
}

impl Stream {
    fn open(api: &'static Api, sample_rate: u32, channels: u8) -> Option<Self> {
        let opened = Self::connect(api, sample_rate, channels);
        if opened.is_none() {
            crate::debug_report::count("audio-stream-failed");
        }
        opened
    }

    fn connect(api: &'static Api, sample_rate: u32, channels: u8) -> Option<Self> {
        let mainloop = unsafe { (api.mainloop_new)() };
        if mainloop.is_null() {
            return None;
        }
        let mut s = Stream {
            api,
            shared: Box::new(Shared { api, mainloop, success: AtomicI32::new(0) }),
            context: std::ptr::null_mut(),
            stream: std::ptr::null_mut(),
            opened: false,
        };
        let userdata: *mut c_void = (&raw const *s.shared).cast_mut().cast();
        unsafe {
            s.context = (api.context_new)((api.mainloop_get_api)(mainloop), c"kimochi".as_ptr());
            if s.context.is_null() {
                return None;
            }
            (api.context_set_state_callback)(s.context, Some(on_notify), userdata);
            if (api.context_connect)(s.context, std::ptr::null(), 0, std::ptr::null()) < 0 {
                return None;
            }
            (api.mainloop_lock)(mainloop);
            let ready = s.connect_locked(sample_rate, channels, userdata);
            (api.mainloop_unlock)(mainloop);
            if !ready {
                return None;
            }
        }
        s.opened = true;
        crate::debug_report::count("audio-stream-open");
        Some(s)
    }

    /// With the main loop locked: start it, wait for the context, then connect and wait for the
    /// playback stream.
    unsafe fn connect_locked(&mut self, sample_rate: u32, channels: u8, userdata: *mut c_void) -> bool {
        let api = self.api;
        let mainloop = self.shared.mainloop;
        unsafe {
            if (api.mainloop_start)(mainloop) < 0 {
                return false;
            }
            loop {
                let state = (api.context_get_state)(self.context);
                if state == PA_CONTEXT_READY {
                    break;
                }
                if !context_good(state) {
                    return false;
                }
                (api.mainloop_wait)(mainloop);
            }
            let ss = PaSampleSpec { format: PA_SAMPLE_S16LE, rate: sample_rate, channels };
            self.stream = (api.stream_new)(self.context, c"Dictionary audio".as_ptr(), &ss, std::ptr::null());
            if self.stream.is_null() {
                return false;
            }
            (api.stream_set_state_callback)(self.stream, Some(on_notify), userdata);
            (api.stream_set_write_callback)(self.stream, Some(on_request), userdata);
            if (api.stream_connect_playback)(
                self.stream,
                std::ptr::null(),
                std::ptr::null(),
                PLAYBACK_FLAGS,
                std::ptr::null(),
                std::ptr::null_mut(),
            ) < 0
            {
                return false;
            }
            loop {
                let state = (api.stream_get_state)(self.stream);
                if state == PA_STREAM_READY {
                    return true;
                }
                if !stream_good(state) {
                    return false;
                }
                (api.mainloop_wait)(mainloop);
            }
        }
    }

    /// Whether the context and stream still work (`CHECK_DEAD_GOTO`). Main loop locked.
    unsafe fn alive(&self) -> bool {
        unsafe {
            context_good((self.api.context_get_state)(self.context))
                && stream_good((self.api.stream_get_state)(self.stream))
        }
    }

    /// Queues `chunk`, waiting for the server to ask for more as `pa_simple_write` does.
    fn write(&self, mut chunk: &[u8]) -> bool {
        let api = self.api;
        let mainloop = self.shared.mainloop;
        unsafe {
            (api.mainloop_lock)(mainloop);
            let mut ok = true;
            while !chunk.is_empty() {
                if !self.alive() {
                    ok = false;
                    break;
                }
                let writable = (api.stream_writable_size)(self.stream);
                if writable == 0 {
                    (api.mainloop_wait)(mainloop);
                    continue;
                }
                if writable == usize::MAX {
                    ok = false;
                    break;
                }
                let n = writable.min(chunk.len());
                let queued =
                    (api.stream_write)(self.stream, chunk.as_ptr().cast(), n, std::ptr::null(), 0, PA_SEEK_RELATIVE);
                if queued < 0 {
                    ok = false;
                    break;
                }
                chunk = &chunk[n..];
            }
            (api.mainloop_unlock)(mainloop);
            ok
        }
    }

    /// Runs one stream operation (drain or flush) and waits for it, as `pa_simple_drain` does.
    fn operate(&self, start: unsafe extern "C" fn(Raw, Option<SuccessCb>, *mut c_void) -> Raw) -> bool {
        let api = self.api;
        let mainloop = self.shared.mainloop;
        let userdata: *mut c_void = (&raw const *self.shared).cast_mut().cast();
        unsafe {
            (api.mainloop_lock)(mainloop);
            let mut ok = false;
            if self.alive() {
                self.shared.success.store(0, Ordering::SeqCst);
                let op = start(self.stream, Some(on_success), userdata);
                if !op.is_null() {
                    ok = true;
                    while (api.operation_get_state)(op) == PA_OPERATION_RUNNING {
                        (api.mainloop_wait)(mainloop);
                        if !self.alive() {
                            (api.operation_cancel)(op);
                            ok = false;
                            break;
                        }
                    }
                    ok = ok && self.shared.success.load(Ordering::SeqCst) != 0;
                    (api.operation_unref)(op);
                }
            }
            (api.mainloop_unlock)(mainloop);
            ok
        }
    }

    fn flush(&self) {
        let _ = self.operate(self.api.stream_flush);
    }

    fn drain(&self) {
        let _ = self.operate(self.api.stream_drain);
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let api = self.api;
        let mainloop = self.shared.mainloop;
        if self.opened {
            crate::debug_report::count("audio-stream-free");
        }
        // `pa_simple_free`'s order: stop the loop thread, then release the stream and context.
        unsafe {
            (api.mainloop_stop)(mainloop);
            if !self.stream.is_null() {
                (api.stream_unref)(self.stream);
            }
            if !self.context.is_null() {
                (api.context_disconnect)(self.context);
                (api.context_unref)(self.context);
            }
            (api.mainloop_free)(mainloop);
        }
    }
}

/// ~20 ms write chunk size aligned to the S16LE frame width (`channels * 2`), so word switches and
/// pop-up closes cancel promptly without draining stale audio.
fn chunk_bytes(sample_rate: u32, channels: u8) -> usize {
    let frame = usize::from(channels).max(1) * 2;
    ((sample_rate as usize / 50).max(1)) * frame
}

fn validate_pcm(pcm: &[u8], sample_rate: u32, channels: u8) -> Result<(), String> {
    if !(8_000..=192_000).contains(&sample_rate) {
        return Err(format!("invalid sample rate: {sample_rate}"));
    }
    if !(1..=2).contains(&channels) {
        return Err(format!("invalid channel count: {channels}"));
    }
    let frame = usize::from(channels) * 2;
    if pcm.is_empty() || pcm.len() > MAX_PCM_BYTES || !pcm.len().is_multiple_of(frame) {
        return Err(format!("invalid PCM payload length: {}", pcm.len()));
    }
    Ok(())
}

fn worker(q: &'static Queue) {
    let Some(api) = api() else { return };
    let mut open: Option<(Stream, u32, u8)> = None;
    loop {
        let clip = {
            let mut guard = q.pending.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if let Some(clip) = guard.take() {
                    break Some(clip);
                }
                if let Some((ref stream, _, _)) = open {
                    let (next, timeout) = q.wake.wait_timeout(guard, IDLE_CLOSE).unwrap_or_else(|p| p.into_inner());
                    guard = next;
                    if let Some(clip) = guard.take() {
                        break Some(clip);
                    }
                    if timeout.timed_out() {
                        break None;
                    }
                    // Woken by `stop()` with no new clip: flush immediately.
                    stream.flush();
                } else {
                    guard = q.wake.wait(guard).unwrap_or_else(|p| p.into_inner());
                }
            }
        };
        let Some(clip) = clip else {
            open = None;
            continue;
        };
        if PLAY_GEN.load(Ordering::Relaxed) != clip.gen {
            continue;
        }
        let reuse = open.as_ref().is_some_and(|(_, sr, ch)| *sr == clip.sample_rate && *ch == clip.channels);
        if reuse {
            if let Some((ref stream, _, _)) = open {
                stream.flush();
            }
        } else {
            open = Stream::open(api, clip.sample_rate, clip.channels).map(|s| (s, clip.sample_rate, clip.channels));
        }
        let Some((ref stream, _, _)) = open else {
            continue;
        };
        let step = chunk_bytes(clip.sample_rate, clip.channels);
        let mut interrupted = false;
        let mut failed = false;
        for chunk in clip.pcm.chunks(step) {
            if PLAY_GEN.load(Ordering::Relaxed) != clip.gen {
                stream.flush();
                interrupted = true;
                break;
            }
            if !stream.write(chunk) {
                crate::debug_report::count("audio-write-failed");
                failed = true;
                break;
            }
        }
        if failed {
            open = None;
        } else if !interrupted && PLAY_GEN.load(Ordering::Relaxed) == clip.gen {
            stream.drain();
        }
    }
}

/// Queue S16LE PCM audio for buffered native playback via PulseAudio / PipeWire.
/// Returns `Ok(false)` when `libpulse.so.0` is unavailable, or unsafe to use (see
/// [`mixed_pulsecommon`]), so the caller can fall back.
pub fn play_pcm(pcm: Vec<u8>, sample_rate: u32, channels: u8) -> Result<bool, String> {
    if api().is_none() {
        return Ok(false);
    }
    validate_pcm(&pcm, sample_rate, channels)?;
    crate::debug_report::count("audio-clip");
    let gen = PLAY_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let q = queue();
    if let Ok(mut pending) = q.pending.lock() {
        *pending = Some(Clip { gen, sample_rate, channels, pcm });
    }
    q.wake.notify_one();
    Ok(true)
}

/// Cancel any currently playing dictionary audio clip immediately.
pub fn stop() {
    PLAY_GEN.fetch_add(1, Ordering::SeqCst);
    if let Some(q) = QUEUE.get() {
        if let Ok(mut pending) = q.pending.lock() {
            *pending = None;
        }
        q.wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A libpulse stand-in for one test thread: what it was asked to do, and how it answers.
    mod fake {
        use super::super::*;
        use std::cell::{Cell, RefCell};

        #[derive(Default)]
        pub struct Log {
            pub mainloop: Cell<bool>,
            pub context_ready: Cell<bool>,
            pub writable: Cell<usize>,
            pub writes: RefCell<Vec<usize>>,
            pub waits: Cell<usize>,
            pub freed: RefCell<Vec<&'static str>>,
        }

        thread_local! {
            pub static LOG: Log = Log::default();
        }

        const HANDLE: Raw = 0x1000 as Raw;

        unsafe extern "C" fn mainloop_new() -> Raw {
            LOG.with(|l| if l.mainloop.get() { HANDLE } else { std::ptr::null_mut() })
        }
        unsafe extern "C" fn mainloop_free(_: Raw) {
            LOG.with(|l| l.freed.borrow_mut().push("mainloop"));
        }
        unsafe extern "C" fn mainloop_start(_: Raw) -> c_int {
            0
        }
        unsafe extern "C" fn nothing(_: Raw) {}
        unsafe extern "C" fn mainloop_wait(_: Raw) {
            // The server asks for more data whenever the client waits.
            LOG.with(|l| {
                l.waits.set(l.waits.get() + 1);
                l.writable.set(1000);
            });
        }
        unsafe extern "C" fn mainloop_signal(_: Raw, _: c_int) {}
        unsafe extern "C" fn mainloop_get_api(_: Raw) -> *mut c_void {
            HANDLE
        }
        unsafe extern "C" fn context_new(_: *mut c_void, _: *const c_char) -> Raw {
            HANDLE
        }
        unsafe extern "C" fn set_notify(_: Raw, _: Option<NotifyCb>, _: *mut c_void) {}
        unsafe extern "C" fn set_request(_: Raw, _: Option<RequestCb>, _: *mut c_void) {}
        unsafe extern "C" fn context_connect(_: Raw, _: *const c_char, _: c_int, _: *const c_void) -> c_int {
            0
        }
        unsafe extern "C" fn context_get_state(_: Raw) -> c_int {
            // PA_CONTEXT_FAILED when the server is away.
            LOG.with(|l| if l.context_ready.get() { PA_CONTEXT_READY } else { 5 })
        }
        unsafe extern "C" fn context_disconnect(_: Raw) {
            LOG.with(|l| l.freed.borrow_mut().push("context-disconnect"));
        }
        unsafe extern "C" fn context_unref(_: Raw) {
            LOG.with(|l| l.freed.borrow_mut().push("context"));
        }
        unsafe extern "C" fn stream_new(_: Raw, _: *const c_char, _: *const PaSampleSpec, _: *const c_void) -> Raw {
            HANDLE
        }
        unsafe extern "C" fn stream_connect_playback(
            _: Raw,
            _: *const c_char,
            _: *const c_void,
            _: u32,
            _: *const c_void,
            _: Raw,
        ) -> c_int {
            0
        }
        unsafe extern "C" fn stream_get_state(_: Raw) -> c_int {
            PA_STREAM_READY
        }
        unsafe extern "C" fn stream_writable_size(_: Raw) -> usize {
            LOG.with(|l| l.writable.get())
        }
        unsafe extern "C" fn stream_write(
            _: Raw,
            _: *const c_void,
            n: usize,
            _: *const c_void,
            _: i64,
            _: c_int,
        ) -> c_int {
            LOG.with(|l| {
                l.writable.set(l.writable.get() - n);
                l.writes.borrow_mut().push(n);
            });
            0
        }
        unsafe extern "C" fn stream_operation(_: Raw, _: Option<SuccessCb>, _: *mut c_void) -> Raw {
            HANDLE
        }
        unsafe extern "C" fn stream_unref(_: Raw) {
            LOG.with(|l| l.freed.borrow_mut().push("stream"));
        }
        unsafe extern "C" fn operation_get_state(_: Raw) -> c_int {
            1
        }

        pub static API: Api = Api {
            mainloop_new,
            mainloop_free,
            mainloop_start,
            mainloop_stop: nothing,
            mainloop_lock: nothing,
            mainloop_unlock: nothing,
            mainloop_wait,
            mainloop_signal,
            mainloop_get_api,
            context_new,
            context_set_state_callback: set_notify,
            context_connect,
            context_get_state,
            context_disconnect,
            context_unref,
            stream_new,
            stream_set_state_callback: set_notify,
            stream_set_write_callback: set_request,
            stream_connect_playback,
            stream_get_state,
            stream_writable_size,
            stream_write,
            stream_drain: stream_operation,
            stream_flush: stream_operation,
            stream_unref,
            operation_get_state,
            operation_cancel: nothing,
            operation_unref: nothing,
        };
    }

    #[test]
    fn no_main_loop_frees_nothing() {
        fake::LOG.with(|l| l.mainloop.set(false));
        assert!(Stream::open(&fake::API, 48_000, 1).is_none());
        fake::LOG.with(|l| assert!(l.freed.borrow().is_empty()));
    }

    #[test]
    fn a_failed_connection_frees_only_what_it_made() {
        fake::LOG.with(|l| {
            l.mainloop.set(true);
            l.context_ready.set(false);
        });
        assert!(Stream::open(&fake::API, 48_000, 1).is_none());
        fake::LOG.with(|l| assert_eq!(*l.freed.borrow(), ["context-disconnect", "context", "mainloop"]));
    }

    #[test]
    fn writes_only_what_the_server_asks_for_and_frees_everything_once() {
        fake::LOG.with(|l| {
            l.mainloop.set(true);
            l.context_ready.set(true);
            l.writable.set(0);
        });
        let stream = Stream::open(&fake::API, 48_000, 1).expect("opens");
        assert!(stream.write(&[0u8; 2500]));
        stream.drain();
        stream.flush();
        drop(stream);
        fake::LOG.with(|l| {
            assert_eq!(*l.writes.borrow(), [1000, 1000, 500]);
            assert_eq!(l.waits.get(), 3);
            assert_eq!(*l.freed.borrow(), ["stream", "context-disconnect", "context", "mainloop"]);
        });
    }

    #[test]
    fn two_pulsecommon_builds_are_refused() {
        let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        // #420: the AppImage's libpulse 16.1 beside the host's libpulse-simple 17.0.
        assert!(mixed_pulsecommon(&names(&["libpulsecommon-16.1.so", "libpulsecommon-17.0.so"])));
        assert!(!mixed_pulsecommon(&names(&["libpulsecommon-17.0.so"])));
        assert!(!mixed_pulsecommon(&names(&["libpulsecommon-16.1.so", "libpulsecommon-16.1.so"])));
        assert!(!mixed_pulsecommon(&[]));
    }

    /// #420 on a real PulseAudio/PipeWire server: plays a pop-up-sized clip with the libraries an
    /// AppImage bundles first on the search path, as the AppImage's own libraries are, and fails if
    /// memory runs away. Needs a sound server and those libraries, so it runs only on request:
    /// `KIMOCHI_PULSE_BUNDLE=<AppImage>/usr/lib cargo test --lib pulse -- --ignored`
    /// (the libraries of a Kimochi AppImage built on an older distro than this machine).
    #[test]
    #[ignore = "needs a sound server and an AppImage's bundled libraries (KIMOCHI_PULSE_BUNDLE)"]
    fn a_clip_with_an_appimages_libpulse_stays_bounded() {
        const CHILD: &str = "KIMOCHI_PULSE_BOUNDED_CHILD";
        if std::env::var_os(CHILD).is_some() {
            play_one_clip_or_abort();
            return;
        }
        let Some(bundle) = std::env::var_os("KIMOCHI_PULSE_BUNDLE") else {
            eprintln!("KIMOCHI_PULSE_BUNDLE is not set; skipping");
            return;
        };
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "platform::linux::pulse::tests::a_clip_with_an_appimages_libpulse_stays_bounded"])
            .args(["--ignored", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env("LD_LIBRARY_PATH", bundle)
            .status()
            .unwrap();
        assert!(status.success(), "the clip did not finish within bounds: {status}");
    }

    /// Plays 52,470 bytes (the clip in #420's report) and aborts if resident memory passes 512 MB or
    /// playback takes over 10 s; on the old `libpulse-simple` path it passed 1 GB in a second.
    fn play_one_clip_or_abort() {
        std::thread::spawn(|| {
            let started = std::time::Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(50));
                let rss_kb = std::fs::read_to_string("/proc/self/status")
                    .ok()
                    .and_then(|s| {
                        s.lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().strip_suffix(" kB")?.parse().ok())
                    })
                    .unwrap_or(0u64);
                if rss_kb > 512 * 1024 || started.elapsed() > Duration::from_secs(10) {
                    eprintln!("unbounded: {} MB resident after {:?}", rss_kb / 1024, started.elapsed());
                    std::process::abort();
                }
            }
        });
        let Some(api) = api() else {
            panic!("libpulse unavailable or mixed: {:?}", loaded_pulsecommon());
        };
        let stream = Stream::open(api, 48_000, 1).expect("a sound server");
        let pcm = vec![0u8; 52_470];
        for chunk in pcm.chunks(chunk_bytes(48_000, 1)) {
            assert!(stream.write(chunk));
        }
        stream.drain();
        stream.flush();
        drop(stream);
        eprintln!("played; libpulsecommon loaded: {:?}", loaded_pulsecommon());
    }

    #[test]
    fn chunk_bytes_stays_frame_aligned() {
        assert_eq!(chunk_bytes(48_000, 1), 1920);
        assert_eq!(chunk_bytes(48_000, 2), 3840);
        assert_eq!(chunk_bytes(44_100, 1), 1764);
        assert_eq!(chunk_bytes(44_100, 2), 3528);
    }

    #[test]
    fn validates_pcm_parameters() {
        assert!(validate_pcm(&[0u8; 4], 48_000, 1).is_ok());
        assert!(validate_pcm(&[0u8; 4], 48_000, 2).is_ok());
        assert!(validate_pcm(&[], 48_000, 1).is_err());
        assert!(validate_pcm(&[0u8; 3], 48_000, 1).is_err());
        assert!(validate_pcm(&[0u8; 2], 48_000, 2).is_err());
        assert!(validate_pcm(&[0u8; 4], 1_000, 1).is_err());
        assert!(validate_pcm(&[0u8; 4], 48_000, 3).is_err());
    }
}
