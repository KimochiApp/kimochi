//! Low-overhead native PCM playback via `libpulse-simple.so.0` (PipeWire-pulse / PulseAudio).
//!
//! WebKitGTK 4.1's `HTMLAudioElement` (`MediaPlayerPrivateGStreamer`) deadlocks its web process on
//! teardown, while its `AudioContext` (`AudioDestinationGStreamer`) renders at a fixed ~10–21 ms
//! quantum that underflows on VM and resampled PipeWire sinks. Decoding with `OfflineAudioContext`
//! (no live output stream) and playing the resulting S16LE PCM here gives buffered, glitch-free
//! speech with zero idle audio streams and zero GStreamer teardown deadlocks.

use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

#[repr(C)]
struct PaSampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

const PA_SAMPLE_S16LE: c_int = 3;
const PA_STREAM_PLAYBACK: c_int = 1;
const MAX_PCM_BYTES: usize = 16 * 1024 * 1024;
/// Close the PulseAudio/PipeWire stream after this much silence so idle pop-ups hold zero audio
/// streams (avoiding background PipeWire wakeups on laptops and Steam Deck).
const IDLE_CLOSE: Duration = Duration::from_secs(2);

struct Api {
    new: unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        c_int,
        *const c_char,
        *const c_char,
        *const PaSampleSpec,
        *const c_void,
        *const c_void,
        *mut c_int,
    ) -> *mut c_void,
    write: unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int,
    drain: unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int,
    flush: unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int,
    free: unsafe extern "C" fn(*mut c_void),
}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get_or_init(|| unsafe {
        let library = libc::dlopen(c"libpulse-simple.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if library.is_null() {
            return None;
        }
        macro_rules! symbol {
            ($name:literal, $ty:ty) => {{
                let pointer = libc::dlsym(library, concat!($name, "\0").as_ptr().cast());
                if pointer.is_null() {
                    return None;
                }
                std::mem::transmute::<*mut c_void, $ty>(pointer)
            }};
        }
        Some(Api {
            new: symbol!(
                "pa_simple_new",
                unsafe extern "C" fn(
                    *const c_char,
                    *const c_char,
                    c_int,
                    *const c_char,
                    *const c_char,
                    *const PaSampleSpec,
                    *const c_void,
                    *const c_void,
                    *mut c_int,
                ) -> *mut c_void
            ),
            write: symbol!(
                "pa_simple_write",
                unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int
            ),
            drain: symbol!("pa_simple_drain", unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int),
            flush: symbol!("pa_simple_flush", unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int),
            free: symbol!("pa_simple_free", unsafe extern "C" fn(*mut c_void)),
        })
    })
    .as_ref()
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

struct Stream {
    raw: *mut c_void,
    api: &'static Api,
}

impl Stream {
    fn open(api: &'static Api, sample_rate: u32, channels: u8) -> Option<Self> {
        let ss = PaSampleSpec { format: PA_SAMPLE_S16LE, rate: sample_rate, channels };
        let mut err: c_int = 0;
        let raw = unsafe {
            (api.new)(
                std::ptr::null(),
                c"kimochi".as_ptr(),
                PA_STREAM_PLAYBACK,
                std::ptr::null(),
                c"Dictionary audio".as_ptr(),
                &ss,
                std::ptr::null(),
                std::ptr::null(),
                &mut err,
            )
        };
        // Only an opened stream owns a handle. Dropping a null handle calls
        // pa_simple_free(NULL), which aborts the process.
        if raw.is_null() {
            crate::debug_report::count("audio-stream-failed");
            return None;
        }
        crate::debug_report::count("audio-stream-open");
        Some(Self { raw, api })
    }

    fn write(&self, chunk: &[u8]) -> bool {
        let mut err: c_int = 0;
        unsafe { (self.api.write)(self.raw, chunk.as_ptr().cast(), chunk.len(), &mut err) == 0 }
    }

    fn flush(&self) {
        let mut err: c_int = 0;
        unsafe {
            let _ = (self.api.flush)(self.raw, &mut err);
        }
    }

    fn drain(&self) {
        let mut err: c_int = 0;
        unsafe {
            let _ = (self.api.drain)(self.raw, &mut err);
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        crate::debug_report::count("audio-stream-free");
        unsafe { (self.api.free)(self.raw) };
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
/// Returns `Ok(false)` when `libpulse-simple.so.0` is unavailable so the caller can fall back.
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

    #[test]
    fn a_failed_connection_never_frees_a_null_stream() {
        static FREES: AtomicU64 = AtomicU64::new(0);
        unsafe extern "C" fn unavailable(
            _: *const c_char,
            _: *const c_char,
            _: c_int,
            _: *const c_char,
            _: *const c_char,
            _: *const PaSampleSpec,
            _: *const c_void,
            _: *const c_void,
            _: *mut c_int,
        ) -> *mut c_void {
            std::ptr::null_mut()
        }
        unsafe extern "C" fn write(_: *mut c_void, _: *const c_void, _: usize, _: *mut c_int) -> c_int {
            -1
        }
        unsafe extern "C" fn unused(_: *mut c_void, _: *mut c_int) -> c_int {
            -1
        }
        unsafe extern "C" fn free(_: *mut c_void) {
            FREES.fetch_add(1, Ordering::Relaxed);
        }
        static UNAVAILABLE: Api = Api { new: unavailable, write, drain: unused, flush: unused, free };
        assert!(Stream::open(&UNAVAILABLE, 48_000, 1).is_none());
        assert_eq!(FREES.load(Ordering::Relaxed), 0);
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
