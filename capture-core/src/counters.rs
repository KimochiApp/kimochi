//! Running totals of what the PipeWire capture threads do (frames in, bytes copied, conversions,
//! live streams), for the app's verbose `vitals` (#420: memory growing by a frame's worth many
//! times a second has to be told apart from everything else that allocates). Relaxed atomic adds
//! only, so they cost nothing measurable and are always kept; the app reads [`snapshot`] and
//! reports the difference between two readings.
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};

/// One counter.
pub(crate) struct Counter(AtomicU64);

// Only the Linux capture threads add to them.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Counter {
    const fn new() -> Self {
        Self(AtomicU64::new(0))
    }
    pub(crate) fn add(&self, n: u64) {
        self.0.fetch_add(n, Ordering::Relaxed);
    }
    pub(crate) fn sub(&self, n: u64) {
        self.0.fetch_sub(n, Ordering::Relaxed);
    }
    fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// Buffers a stream's `process` callback took from PipeWire, kept or not.
pub(crate) static PW_BUFFERS: Counter = Counter::new();
/// Frames copied into a slot from shared memory.
pub(crate) static PW_SHM_FRAMES: Counter = Counter::new();
/// Frames read back from a DMA-BUF through EGL.
pub(crate) static PW_DMABUF_FRAMES: Counter = Counter::new();
/// Bytes copied into slots (PipeWire, both kinds, and the ext driver).
pub(crate) static PW_BYTES: Counter = Counter::new();
/// Format negotiations (`param_changed` with a format).
pub(crate) static PW_FORMATS: Counter = Counter::new();
/// PipeWire capture threads running now.
pub(crate) static PW_THREADS: Counter = Counter::new();
/// Newest frames converted to RGBA for a capture.
pub(crate) static CONVERSIONS: Counter = Counter::new();

/// The counters now, by name. Totals since start, except `pwThreads` (running now).
pub fn snapshot() -> Value {
    json!({
        "pwBuffers": PW_BUFFERS.get(),
        "pwShmFrames": PW_SHM_FRAMES.get(),
        "pwDmabufFrames": PW_DMABUF_FRAMES.get(),
        "frameBytes": PW_BYTES.get(),
        "pwFormats": PW_FORMATS.get(),
        "pwThreads": PW_THREADS.get(),
        "conversions": CONVERSIONS.get(),
    })
}
