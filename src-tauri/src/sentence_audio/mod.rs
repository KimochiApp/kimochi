//! Sentence audio: what this computer plays, kept for a little while when the setting is on, so
//! each Log line gets the clip of its voice, to play from the Log and to go on the cards mined
//! from it. Game Sentence Miner's idea (an OBS replay buffer cut at each line), done without OBS
//! and listening to what was said.
//!
//! - **Capture** (`kimochi_capture::audio`, the `record` thread): what the computer plays, mono,
//!   into a ring of `sentenceAudio.seconds`. Restarted when it stops. With a window selected,
//!   only its app's sound (Linux and Windows: `window_audio`, which says what happens until that
//!   is found).
//! - **Listening** (`kimochi_speech::listener`, the `listen` thread): follows a copy of the ring,
//!   hears where speech is and, once the speech model is downloaded (Settings → Anki), what was
//!   said; decides for each line the Log reports (`sentence_audio_line`) what its voice was. The
//!   automatic-scan observer's quick readings (`screen_text`) tell it when an OCR'd line began to
//!   appear. Every decision cuts a clip into the clip store (`sentenceAudio.clips` kept, MP3 files
//!   in `<app local data>/sentence-audio/`) and is announced as `sentence-audio-line`.
//! - **Cards**: after a card is added (a dictionary extension's `addNote` through the AnkiConnect
//!   relay, or Kimochi's own pop-up through `sentence_audio_attach`), its line is found by its
//!   text, its clip put in the card's sentence-audio field, and, when a word-audio field is set
//!   and the clip was matched by its words, the mined word's own audio in that field. Only empty
//!   fields are filled. The card is never held up: the audio follows it.
//!
//! - **Game pauses** ("Pause the game while reading", `game_pause`): the recording and everything
//!   timed against it run on a game clock that leaves out the time the game was paused, so a voice
//!   cut by a pause comes out whole, without the pause's silence or the stutter after it, and a
//!   card added during a pause waits for the game to play the rest (`kimochi_capture::audio::pause`).
//!
//! Settings: `sentenceAudio` (a machine key, never synced: recording is this computer's choice).
pub(crate) mod voice_hook;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod window_audio;
use crate::reader::ankiconnect;
use crate::settings::Settings;
use base64::Engine as _;
use kimochi_capture::audio::{now_ms, AudioRing, GameClock, PauseSpans, Splicer, SystemAudio};
use kimochi_speech::clips::{self, ClipStore};
use kimochi_speech::listener::{Cutting, Decision, Listener, Outcome};
use kimochi_speech::sense_voice::SenseVoice;
use kimochi_speech::timeline::{self, Line};
use kimochi_speech::vad::Vad;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};

/// However long the game stays paused, a card stops waiting for its line after this long.
const MAX_PAUSED_WAIT: Duration = Duration::from_secs(10 * 60);
/// How long a card waits for its line to be decided (its voice to end) before taking what has
/// been heard.
const MAX_WAIT_MS: f64 = 15_000.0;
/// How far back, once the game's voice stream is established, lines voiced by timing alone are
/// taken back (`untime`): the warm-up before it, a minute or two of play.
const UNTIME_MS: f64 = 10.0 * 60_000.0;
/// How long a card waits while the game's own voice for its line is still expected.
const HOOK_WAIT_MS: f64 = 30_000.0;
const DRAIN_EVERY: Duration = Duration::from_millis(50);
const LISTEN_EVERY: Duration = Duration::from_millis(100);
/// How long a line the hook gave up on keeps the listener running until it is decided.
const UNDECIDED_MS: f64 = 300_000.0;
/// How often the listener looks for the speech model (downloaded, or removed).
const MODEL_CHECK_EVERY: Duration = Duration::from_secs(2);
/// CPU threads the recogniser uses: enough to keep well ahead of the recording, little enough
/// to leave the game alone.
const RECOGNISER_THREADS: usize = 2;
const RESTART_AFTER: Duration = Duration::from_secs(5);
const RETRY_UNAVAILABLE: Duration = Duration::from_secs(30);
/// Line states kept for the Log: far more than the clips kept.
const LINES_KEEP: usize = 500;
/// The Diagnostics window shows this many of the newest lines, and what was heard this far back.
const DEBUG_LINES: usize = 40;
const DEBUG_HEARD_MS: f64 = 60_000.0;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub enabled: bool,
    /// Prefer clean game clips on Windows; fall back when unavailable.
    pub voice_hook: bool,
    /// Audio kept, in seconds.
    pub seconds: f64,
    /// The note field the line's audio goes in.
    pub field: String,
    /// The note field the mined word's audio goes in; empty: none.
    pub word_field: String,
    /// Clips kept on disk.
    pub clips: usize,
    /// Moves the clip's start and end (negative: earlier).
    pub start_offset_ms: f64,
    pub end_offset_ms: f64,
    /// Cut a clip found by timing to the voice in it; off keeps the line's whole window.
    pub trim: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            voice_hook: true,
            seconds: 30.0,
            field: "SentenceAudio".into(),
            word_field: String::new(),
            clips: 15,
            start_offset_ms: 0.0,
            end_offset_ms: 0.0,
            trim: true,
        }
    }
}

impl Config {
    pub fn load(settings: &Settings) -> Self {
        let mut config: Config = settings
            .get("sentenceAudio")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        config.seconds = config.seconds.clamp(10.0, 120.0);
        config.clips = config.clips.min(100);
        config.start_offset_ms = config.start_offset_ms.clamp(-5_000.0, 5_000.0);
        config.end_offset_ms = config.end_offset_ms.clamp(-5_000.0, 5_000.0);
        config.field = config.field.trim().to_string();
        config.word_field = config.word_field.trim().to_string();
        config
    }

    fn cutting(&self) -> Cutting {
        Cutting {
            start_offset_ms: self.start_offset_ms,
            end_offset_ms: self.end_offset_ms,
            trim: self.trim,
            ..Cutting::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum State {
    Off,
    Starting,
    /// `source`: what is recorded. `excludesOwnAudio`: Kimochi's own sounds are left out.
    #[serde(rename_all = "camelCase")]
    Recording {
        source: String,
        excludes_own_audio: bool,
    },
    /// macOS: Screen Recording is not granted.
    NoPermission {
        message: String,
    },
    /// This computer cannot record its audio now (no PipeWire, no output device); tried again
    /// every `RETRY_UNAVAILABLE`.
    Unavailable {
        message: String,
    },
    /// No backend for this OS.
    Unsupported {
        message: String,
    },
    /// The stream failed or stopped; it is started again shortly.
    Error {
        message: String,
    },
}

/// Whether lines are matched by their words: the speech model's state in the listener.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Recogniser {
    /// Not downloaded: lines are placed by timing.
    Absent,
    /// The language being read is one the speech model is not used for (it hears Japanese only
    /// for now): lines are placed by timing, nothing is downloaded, and there is no word audio.
    OtherLanguage,
    Loading,
    Ready,
    Failed {
        message: String,
    },
}

/// What happened to the last card's audio, for Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastCard {
    pub at: f64,
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    pub state: State,
    /// `macos`, `windows` or `linux`: what the recording can do differs.
    pub platform: &'static str,
    /// Seconds of audio held.
    pub held: f64,
    /// Loudness of the last half second, 0..1, for a level meter.
    pub level: f32,
    pub recogniser: Recogniser,
    pub last: Option<LastCard>,
}

/// A line's audio, as the Log shows it (`sentence-audio-line`, `sentence_audio_lines`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineAudio {
    pub uid: String,
    /// `voiced` (a clip to play), `silent` (no voice was found) or `missed` (its audio was gone).
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
    /// `matched` (found by its words) or `timed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The voice hook's captures and verdicts in the log when they change (captures, clips, matches,
/// the stream taken for voice): what Diagnostics shows, for a session with no window open.
fn say_hooked(hooked: &kimochi_speech::hooked::Hooked, said: String) -> String {
    let r = &hooked.report;
    if r.captures == 0 {
        return said;
    }
    let best = r
        .groups
        .iter()
        .map(|g| format!("[{} {:.2} ({} clips) {}]", g.group.trim(), g.voice, g.clips, g.reasons.join("; ")))
        .collect::<Vec<_>>()
        .join(" ");
    let now = format!(
        "{} capture(s), {} clips, {} lines, {} matched ({} by words), established {}, lead {:.0} lag {:.0} typing {:.0}, error {:?}, streams {best}",
        r.captures,
        r.clips_seen,
        hooked.lines().len(),
        r.matched,
        r.by_words,
        hooked.established(),
        r.lead_ms,
        r.lag_ms,
        r.typing_ms,
        r.error
    );
    if now != said {
        eprintln!("[sentence-audio] voice hook: {now}");
    }
    now
}

/// What the Diagnostics window shows (`sentence_audio_debug`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Debug {
    pub hooked: kimochi_speech::hooked::Report,
    pub hook_error: Option<String>,
    pub status: Status,
    /// Clips kept on disk.
    pub clips: usize,
    /// None until recording starts.
    pub listener: Option<kimochi_speech::listener::Report>,
}

/// A clip ready for Anki.
/// Taken from the clip store in one go, so a line decided again while the card is being sent
/// cannot mix one clip's audio with another's word.
pub struct Made {
    pub filename: String,
    pub mp3: Vec<u8>,
    pub duration_ms: f64,
    pub matched: bool,
    /// The mined word and its audio, when asked for and found in the line.
    pub word: Option<(String, Vec<u8>)>,
}

/// What the service needs from the app: kept apart so the tests run it without one.
pub struct Host {
    /// Initialise the ONNX Runtime (`meiki_ocr::onnx_runtime`).
    pub runtime: Box<dyn Fn() -> Result<(), String> + Send + Sync>,
    /// Where the downloaded speech model is, when it is ready.
    pub model_dir: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    /// Start downloading the speech model if it never was (a paused or failed download is left
    /// to Settings' Resume and Retry).
    pub fetch_model: Box<dyn Fn() + Send + Sync>,
    pub emit: Box<dyn Fn(&LineAudio) + Send + Sync>,
    /// The app, for the selected window (none in tests: everything is recorded).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub app: Option<tauri::AppHandle>,
}

/// The game's pauses, from "Pause the game while reading".
struct GamePauses;

impl PauseSpans for GamePauses {
    fn spans_since(&self, since_ms: f64) -> Vec<kimochi_capture::audio::PauseSpan> {
        crate::game_pause::spans_since(since_ms)
            .into_iter()
            .map(|s| kimochi_capture::audio::PauseSpan { start_ms: s.start_ms, end_ms: s.end_ms })
            .collect()
    }
    fn may_pause(&self) -> bool {
        crate::game_pause::app::enabled_now()
    }
}

/// The game clock (`kimochi_capture::audio::pause`): Unix ms with the game's pauses left out.
/// Every time that is measured against the recording goes through it.
pub(crate) struct Pauses {
    source: Box<dyn PauseSpans>,
    clock: Mutex<GameClock>,
}

impl Pauses {
    fn new(source: Box<dyn PauseSpans>) -> Arc<Self> {
        Arc::new(Self { source, clock: Mutex::new(GameClock::new()) })
    }

    /// The clock, brought up to date.
    fn clock(&self) -> std::sync::MutexGuard<'_, GameClock> {
        let mut clock = lock(&self.clock);
        clock.sync(self.source.as_ref());
        clock
    }

    /// Game time at Unix ms `wall_ms`.
    fn game(&self, wall_ms: f64) -> f64 {
        self.clock().game_ms(wall_ms)
    }

    /// Game time now: standing still while the game is paused.
    fn now(&self) -> f64 {
        self.game(now_ms())
    }
}

enum Input {
    Line(Line),
    Forget(Vec<String>),
    Screen(String, f64),
}

/// The listener and its own copy of the recording, owned by the `listen` thread (and borrowed by
/// a card that cannot wait).
struct Ears {
    hooked: kimochi_speech::hooked::Hooked,
    discovery: voice_hook::Discovery,
    listener: Listener,
    ring: AudioRing,
    /// The next sample of the shared ring to copy.
    cursor: Option<u64>,
    model: Option<PathBuf>,
    model_checked: Option<Instant>,
    /// The speech model being loaded on its own thread (seconds on a slow CPU), for `model`.
    loading: Option<std::sync::mpsc::Receiver<(PathBuf, Result<SenseVoice, String>)>>,
    /// The game's voice stream was established at the last pass (`Hooked::established`).
    established: bool,
    /// What [`say_hooked`] last said of the voice hook's captures.
    hook_said: String,
}

pub struct SentenceAudio {
    capture: Mutex<voice_hook::Capture>,
    host: Arc<Host>,
    settings: Arc<Settings>,
    ring: Arc<Mutex<AudioRing>>,
    ears: Arc<Mutex<Option<Ears>>>,
    inbox: Arc<Mutex<Vec<Input>>>,
    store: Arc<Mutex<ClipStore>>,
    lines: Arc<Mutex<VecDeque<LineAudio>>>,
    state: Arc<Mutex<State>>,
    recogniser: Arc<Mutex<Recogniser>>,
    last: Mutex<Option<LastCard>>,
    /// Bumped on every stop, so the threads from before exit.
    generation: Arc<AtomicU64>,
    pauses: Arc<Pauses>,
    running: Mutex<bool>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl SentenceAudio {
    pub fn new(app: tauri::AppHandle, settings: Arc<Settings>) -> Arc<Self> {
        let clips_dir = app
            .path()
            .app_local_data_dir()
            .map(|d| d.join("sentence-audio"))
            .unwrap_or_else(|_| std::env::temp_dir().join("kimochi-sentence-audio"));
        let (runtime_app, model_app, fetch_app, emit_app) = (app.clone(), app.clone(), app.clone(), app.clone());
        let host = Host {
            runtime: Box::new(move || crate::meiki_ocr::onnx_runtime(&runtime_app)),
            model_dir: Box::new(move || {
                crate::model_store::models_dir(&model_app, crate::model_store::Engine::SenseVoice).ok()
            }),
            fetch_model: Box::new(move || {
                crate::model_store::ensure_started(&fetch_app, crate::model_store::Engine::SenseVoice)
            }),
            emit: Box::new(move |line| {
                let _ = emit_app.emit("sentence-audio-line", line);
            }),
            app: Some(app),
        };
        Self::with_pauses(settings, host, clips_dir, Pauses::new(Box::new(GamePauses)))
    }

    #[cfg(test)]
    fn with_host(settings: Arc<Settings>, host: Host, clips_dir: PathBuf) -> Arc<Self> {
        Self::with_pauses(settings, host, clips_dir, Pauses::new(Box::new(kimochi_capture::audio::NoPauses)))
    }

    fn with_pauses(settings: Arc<Settings>, host: Host, clips_dir: PathBuf, pauses: Arc<Pauses>) -> Arc<Self> {
        let config = Config::load(&settings);
        Arc::new(Self {
            capture: Mutex::new(voice_hook::Capture::default()),
            host: Arc::new(host),
            settings,
            ring: Arc::new(Mutex::new(AudioRing::new(48_000, config.seconds))),
            ears: Arc::new(Mutex::new(None)),
            inbox: Arc::new(Mutex::new(Vec::new())),
            store: Arc::new(Mutex::new(ClipStore::open(clips_dir, config.clips))),
            lines: Arc::new(Mutex::new(VecDeque::new())),
            state: Arc::new(Mutex::new(State::Off)),
            recogniser: Arc::new(Mutex::new(Recogniser::Absent)),
            last: Mutex::new(None),
            generation: Arc::new(AtomicU64::new(0)),
            pauses,
            running: Mutex::new(false),
        })
    }

    pub fn config(&self) -> Config {
        Config::load(&self.settings)
    }

    /// Whether the speech model is used for the language being read: Japanese only for now (its
    /// language prompt and the kanji-to-kana word matching are Japanese). Otherwise lines are
    /// placed by timing and cards get no word audio.
    fn recognises(&self) -> bool {
        crate::language::current(&self.settings).is_japanese()
    }

    /// Start or stop recording, and resize the buffer and the clip store, to match the settings.
    pub fn settings_changed(self: &Arc<Self>) {
        let config = self.config();
        lock(&self.ring).set_seconds(config.seconds);
        lock(&self.store).set_keep(config.clips);
        crate::text_hook::refresh_voice_hook();
        let mut running = lock(&self.running);
        if config.enabled == *running {
            return;
        }
        *running = config.enabled;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if config.enabled {
            self.start(generation);
            if self.recognises() && (self.host.model_dir)().is_none() {
                let host = self.host.clone();
                std::thread::spawn(move || (host.fetch_model)());
            }
        } else {
            *lock(&self.state) = State::Off;
            lock(&self.ring).clear();
            *lock(&self.ears) = None;
            lock(&self.inbox).clear();
            *lock(&self.recogniser) = Recogniser::Absent;
        }
    }

    /// Record and listen, for `generation`.
    fn start(self: &Arc<Self>, generation: u64) {
        *lock(&self.state) = State::Starting;
        let (ring, state, current) = (self.ring.clone(), self.state.clone(), self.generation.clone());
        let pauses = self.pauses.clone();
        let (settings, host) = (self.settings.clone(), self.host.clone());
        std::thread::Builder::new()
            .name("sentence-audio".into())
            .spawn(move || record(generation, current, ring, state, pauses, settings, host))
            .ok();
        let service = self.clone();
        std::thread::Builder::new().name("sentence-audio-listen".into()).spawn(move || service.listen(generation)).ok();
    }

    pub fn status(&self) -> Status {
        let ring = lock(&self.ring);
        let level = ring
            .end_ms()
            .and_then(|end| ring.snapshot(end - 500.0, end))
            .map(|c| (c.samples.iter().map(|s| s * s).sum::<f32>() / c.samples.len().max(1) as f32).sqrt())
            .unwrap_or(0.0);
        Status {
            state: lock(&self.state).clone(),
            platform: std::env::consts::OS,
            held: ring.len() as f64 / ring.sample_rate() as f64,
            level: (level * 4.0).min(1.0),
            recogniser: lock(&self.recogniser).clone(),
            last: lock(&self.last).clone(),
        }
    }

    fn recording(&self) -> bool {
        matches!(*lock(&self.state), State::Recording { .. })
            || (*lock(&self.running) && !lock(&self.capture).pids.is_empty())
    }

    fn live(&self, generation: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == generation
    }

    /// A line the Log reported, its times in Unix ms.
    pub fn record_line(&self, mut line: Line) {
        if *lock(&self.running) {
            line.ts = self.pauses.game(line.ts);
            line.appeared = line.appeared.map(|t| self.pauses.game(t));
            lock(&self.inbox).push(Input::Line(line));
        }
    }

    /// The Log deleted lines (or a fuller reading replaced them).
    pub fn forget_lines(&self, uids: Vec<String>) {
        if *lock(&self.running) && !uids.is_empty() {
            lock(&self.inbox).push(Input::Forget(uids));
        }
    }

    /// What the listener knows, for the Diagnostics window.
    pub fn debug(&self) -> Debug {
        let (mut report, worded) = lock(&self.ears).as_ref().map_or((None, Vec::new()), |ears| {
            let report = ears.listener.report(DEBUG_LINES, DEBUG_HEARD_MS);
            let worded =
                report.lines.iter().filter(|l| ears.hooked.by_its_words(&l.uid)).map(|l| l.uid.clone()).collect();
            (Some(report), worded)
        });
        if let Some(report) = report.as_mut() {
            let store = lock(&self.store);
            for line in &mut report.lines {
                // The line's own state too: its clip may have left the store (only the newest `clips` are kept) since.
                let kept = self.line_state(&line.uid);
                let state = kept.as_ref().filter(|l| l.how.as_deref() == Some("hooked"));
                let info = store.get(&line.uid).filter(|i| i.how == "hooked");
                if kept.as_ref().is_some_and(|l| l.state == "silent") && line.outcome == "voiced" {
                    // The listener placed audio by timing alone, but with the game's voices being
                    // captured the line was kept as unvoiced (see `listen`): show what the Log has.
                    line.outcome = "silent";
                    line.how = None;
                    line.clip = None;
                    line.note = "Unvoiced: the game's voices are being captured and none came with this line.".into();
                } else if state.is_some() || info.is_some() {
                    line.outcome = "voiced";
                    line.how = Some("hooked");
                    line.score = None;
                    line.heard = None;
                    line.clip = info.map(|info| (info.start_ms, info.start_ms + info.duration_ms));
                    line.provisional = false;
                    line.note = if worded.contains(&line.uid) {
                        "Clean game voice, matched by its words.".into()
                    } else {
                        "Clean game voice, matched by capture timing and stream heuristics.".into()
                    };
                }
            }
        }
        if let Some(report) = report.as_mut() {
            // Game time back to the wall clock, for times of day.
            let clock = self.pauses.clock().clone();
            let wall = |t: f64| clock.wall_ms(t);
            report.heard_until = report.heard_until.map(wall);
            report.transcribed_until = report.transcribed_until.map(wall);
            for line in &mut report.lines {
                line.ts = wall(line.ts);
                line.appeared = line.appeared.map(wall);
                line.clip = line.clip.map(|(a, b)| (wall(a), wall(b)));
                line.window = line.window.map(|(a, b)| (wall(a), wall(b)));
                line.decided_at = line.decided_at.map(wall);
            }
            for heard in &mut report.heard {
                heard.start_ms = wall(heard.start_ms);
                heard.end_ms = wall(heard.end_ms);
            }
        }
        let hooked = lock(&self.ears).as_ref().map(|ears| ears.hooked.report.clone()).unwrap_or_default();
        Debug {
            status: self.status(),
            clips: lock(&self.store).all().count(),
            listener: report,
            hooked,
            hook_error: lock(&self.capture).error.clone(),
        }
    }

    /// The automatic-scan observer read `text` from the screen at `at_ms`.
    pub fn screen_text(&self, text: &str, at_ms: f64) {
        if *lock(&self.running) {
            lock(&self.inbox).push(Input::Screen(text.to_string(), self.pauses.game(at_ms)));
        }
    }

    /// The Log's view of every line decided (the newest `LINES_KEEP`), with what each kept clip
    /// says about itself after a restart.
    pub fn lines(&self) -> Vec<LineAudio> {
        let mut out: Vec<LineAudio> = lock(&self.lines).iter().cloned().collect();
        for info in lock(&self.store).all() {
            if !out.iter().any(|l| l.uid == info.uid) {
                out.push(LineAudio {
                    uid: info.uid.clone(),
                    state: "voiced",
                    duration_ms: Some(info.duration_ms),
                    how: Some(info.how.clone()),
                    message: None,
                });
            }
        }
        out
    }

    /// The clip of line `uid`, as MP3.
    pub fn clip(&self, uid: &str) -> Option<Vec<u8>> {
        lock(&self.store).read(uid)
    }

    fn line_state(&self, uid: &str) -> Option<LineAudio> {
        lock(&self.lines).iter().rev().find(|l| l.uid == uid).cloned()
    }

    fn note(&self, ok: bool, message: impl Into<String>) {
        let message = message.into();
        if !ok {
            eprintln!("[sentence-audio] {message}");
        }
        *lock(&self.last) = Some(LastCard { at: now_ms(), ok, message });
    }

    /// The listening thread: follow the recording, decide lines, keep their clips.
    fn listen(self: Arc<Self>, generation: u64) {
        while self.live(generation) {
            std::thread::sleep(LISTEN_EVERY);
            let mut ears = lock(&self.ears);
            if !self.live(generation) {
                break;
            }
            let began = Instant::now();
            let ears = ears.get_or_insert_with(|| self.hear());
            self.check_model(ears);
            let model_ms = began.elapsed().as_millis();
            self.copy_audio(ears);
            ears.listener.cutting = self.config().cutting();
            ears.discovery.poll(&lock(&self.capture), &mut ears.hooked, self.config().voice_hook);
            ears.hooked.max_wait_ms = (self.config().seconds * 1000.0 - 2000.0).min(15_000.0);
            for input in lock(&self.inbox).drain(..) {
                match input {
                    Input::Line(line) => {
                        if !lock(&self.capture).pids.is_empty() {
                            let text: String = line.text.chars().take(16).collect();
                            eprintln!(
                                "[sentence-audio] voice hook: line {} ts {:.0} appeared {:?} ocr {} at {:.0}: {text}",
                                &line.uid[..8.min(line.uid.len())],
                                line.ts,
                                line.appeared.map(|a| a.round()),
                                line.ocr,
                                self.pauses.now()
                            );
                        }
                        lock(&self.store).update_hooked_text(&line.uid, &line.text);
                        ears.listener.line(line.clone());
                        let line = ears.listener.get_line(&line.uid).cloned().unwrap_or(line);
                        ears.hooked.line(line);
                    }
                    Input::Forget(uids) => {
                        ears.listener.forget(&uids);
                        ears.hooked.forget(&uids);
                        lock(&self.lines).retain(|l| !uids.contains(&l.uid));
                        let mut store = lock(&self.store);
                        for uid in &uids {
                            store.remove(uid);
                        }
                    }
                    Input::Screen(text, at) => ears.listener.screen.observed(&text, at),
                }
            }
            let inputs_ms = began.elapsed().as_millis();
            let now = self.pauses.now();
            let mut matched = ears.hooked.tick(now);
            // Lines the timing gave no clip, or a clip that says something else: given theirs by
            // the clip's words, with the recogniser (Japanese, once its model is loaded). A line
            // the system recording already voiced gets its clean clip in its place.
            if let Some(asr) = ears.listener.recogniser() {
                let mut hear = |samples: &[f32], rate: u32| {
                    asr.transcribe(&kimochi_speech::vad::to_16k(samples, rate))
                        .map_err(|e| eprintln!("[sentence-audio] a clip could not be heard: {e}"))
                        .ok()
                };
                matched.extend(ears.hooked.by_words(now, &mut hear));
            }
            for matched in matched {
                if let Err(e) = self.keep_hooked(&matched) {
                    ears.hooked.report.error = Some(e);
                    ears.hooked.retry(&matched.line.uid);
                }
            }
            ears.discovery.remember(&mut ears.hooked, &voice_hook::base_dir());
            ears.hook_said = say_hooked(&ears.hooked, std::mem::take(&mut ears.hook_said));
            // The game's voices are being captured from now on: what the recording placed by timing
            // alone on this session's lines before that (the music, an effect, another line, most
            // likely) is taken back, as it would not have been given now (`keep`).
            let established = ears.hooked.established();
            if established && !ears.established {
                self.untime(ears, now);
            }
            ears.established = established;
            let hooked_ms = began.elapsed().as_millis();
            // A line the hook gave up on is the listener's, however late: one left undecided when a slow
            // pass outlasted the hook's own horizon would otherwise wait forever.
            let undecided = ears.hooked.lines().iter().any(|l| {
                now - l.ts < UNDECIDED_MS
                    && !ears.hooked.completed(&l.uid)
                    && !ears.hooked.waiting(&l.uid, now)
                    && ears.listener.get_line(&l.uid).is_some()
                    && ears.listener.decision(&l.uid).is_none()
            });
            let mut decisions = if undecided || ears.hooked.needs_fallback(now) {
                ears.listener.tick(&ears.ring, now)
            } else {
                Vec::new()
            };
            let listener_ms = began.elapsed().as_millis();
            for line in ears.hooked.lines() {
                if !ears.hooked.completed(&line.uid)
                    && !ears.hooked.waiting(&line.uid, now)
                    && self.line_state(&line.uid).is_none()
                    && !decisions.iter().any(|d| d.uid == line.uid)
                {
                    if let Some(decision) = ears.listener.decision(&line.uid) {
                        decisions.push(decision.clone());
                    }
                }
            }
            for decision in decisions {
                if !ears.hooked.completed(&decision.uid) && !ears.hooked.waiting(&decision.uid, now) {
                    self.keep(ears, &decision);
                }
            }
            let total = began.elapsed().as_millis();
            if total > 500 {
                eprintln!("[sentence-audio] slow pass: {total} ms (model {model_ms}, inputs {inputs_ms}, hooked {hooked_ms}, listener {listener_ms})");
            }
        }
    }

    /// A fresh listener: speech detection when the ONNX Runtime loads, else timing alone.
    fn hear(&self) -> Ears {
        let vad = (self.host.runtime)().and_then(|()| Vad::new());
        if let Err(e) = &vad {
            eprintln!("[sentence-audio] speech detection unavailable: {e}");
        }
        let config = self.config();
        let mut listener = Listener::new(vad.ok(), None);
        listener.cutting = config.cutting();
        // Its own speech detection: the listener's streams the recording, this one judges whole clips.
        let mut hooked = kimochi_speech::hooked::Hooked::default();
        let pauses = self.pauses.clone();
        hooked.clock = Some(Arc::new(move |t| pauses.game(t)));
        hooked.speech = (self.host.runtime)().and_then(|()| Vad::new()).ok();
        Ears {
            hooked,
            discovery: Default::default(),
            listener,
            ring: AudioRing::new(48_000, config.seconds),
            cursor: None,
            model: None,
            model_checked: None,
            loading: None,
            established: false,
            hook_said: String::new(),
        }
    }

    /// Load the speech model once it is downloaded; drop it once it is removed.
    fn check_model(&self, ears: &mut Ears) {
        // Loaded off this thread: the listening pass holds the listener, and a load under it would
        // hold up clean-voice matching and every command that reads the listener meanwhile.
        if let Some(Ok((dir, loaded))) = ears.loading.as_ref().map(|rx| rx.try_recv()) {
            ears.loading = None;
            if ears.model.as_ref() == Some(&dir) {
                *lock(&self.recogniser) = match loaded {
                    Ok(model) => {
                        ears.listener.set_recogniser(Some(model));
                        Recogniser::Ready
                    }
                    Err(message) => {
                        eprintln!("[sentence-audio] the speech model did not load: {message}");
                        Recogniser::Failed { message }
                    }
                };
            }
        }
        if ears.model_checked.is_some_and(|at| at.elapsed() < MODEL_CHECK_EVERY) {
            return;
        }
        ears.model_checked = Some(Instant::now());
        if !self.recognises() {
            // Another language: let the model go (switched away from Japanese) and say so.
            ears.listener.set_recogniser(None);
            ears.model = None;
            ears.loading = None;
            *lock(&self.recogniser) = Recogniser::OtherLanguage;
            return;
        }
        let dir = (self.host.model_dir)();
        let mut recogniser = lock(&self.recogniser);
        if *recogniser == Recogniser::OtherLanguage {
            // Back to Japanese: start from no model, fetching it as turning recording on does.
            *recogniser = Recogniser::Absent;
            if dir.is_none() {
                let host = self.host.clone();
                std::thread::spawn(move || (host.fetch_model)());
            }
        }
        drop(recogniser);
        if dir == ears.model {
            return;
        }
        ears.listener.set_recogniser(None);
        ears.model = dir.clone();
        ears.loading = None;
        let Some(dir) = dir else {
            *lock(&self.recogniser) = Recogniser::Absent;
            return;
        };
        if !ears.listener.has_speech_detection() {
            *lock(&self.recogniser) = Recogniser::Failed { message: "The ONNX Runtime did not load.".into() };
            return;
        }
        *lock(&self.recogniser) = Recogniser::Loading;
        let (tx, rx) = std::sync::mpsc::channel();
        ears.loading = Some(rx);
        std::thread::Builder::new()
            .name("sentence-audio-model".into())
            .spawn(move || {
                let loaded = crate::engine_probe::guarded(|| SenseVoice::load(&dir, RECOGNISER_THREADS));
                let _ = tx.send((dir, loaded));
            })
            .ok();
    }

    /// Copy what the capture added to the shared ring into the listener's own, so recognising
    /// speech never holds up the capture.
    fn copy_audio(&self, ears: &mut Ears) {
        let (start, samples, wall, rate, seconds) = {
            let ring = lock(&self.ring);
            let behind = ears.cursor.is_none_or(|c| c < ring.first_index() || c > ring.end_index());
            let from = if behind { ring.first_index() } else { ears.cursor.unwrap() };
            let (start, samples) = ring.read_from(from);
            (start, samples, ring.wall_ms_at(start), ring.sample_rate(), ring.seconds())
        };
        if ears.ring.seconds() != seconds {
            ears.ring.set_seconds(seconds);
        }
        if let (Some(wall), false) = (wall, samples.is_empty()) {
            ears.ring.push(wall, rate, &samples);
        }
        ears.cursor = Some(start + samples.len() as u64);
    }

    /// This session's recent lines that the recording voiced by timing alone, and no hooked clip
    /// since, left unvoiced: see `listen` (the game's voice stream has just been established).
    fn untime(&self, ears: &Ears, now: f64) {
        for line in ears.hooked.lines() {
            if now - line.ts > UNTIME_MS || ears.hooked.completed(&line.uid) {
                continue;
            }
            if self.line_state(&line.uid).is_some_and(|l| l.state == "voiced" && l.how.as_deref() == Some("timed")) {
                lock(&self.store).remove(&line.uid);
                let silent =
                    LineAudio { uid: line.uid.clone(), state: "silent", duration_ms: None, how: None, message: None };
                {
                    let mut lines = lock(&self.lines);
                    lines.retain(|l| l.uid != silent.uid);
                    lines.push_back(silent.clone());
                }
                (self.host.emit)(&silent);
            }
        }
    }

    /// Keep what was decided for a line: its clip in the store, its state for the Log.
    fn keep(&self, ears: &Ears, decision: &Decision) {
        if self.config().clips == 0 {
            return;
        }
        if self.line_state(&decision.uid).is_some_and(|l| l.how.as_deref() == Some("hooked")) {
            return;
        }
        // With the game's voices being captured, a line given no clip of its own is most likely
        // unvoiced: what the system recording placed there by timing alone is the music, effects or
        // another line, not its voice. A match by its words still counts. Every decision comes
        // here: the listening pass, and a card that cannot wait (`decide`).
        let silenced;
        let decision = if ears.hooked.established()
            && matches!(&decision.outcome, Outcome::Voiced(v) if matches!(v.how, kimochi_speech::listener::How::Timed))
        {
            silenced = Decision { outcome: Outcome::Silent, ..decision.clone() };
            &silenced
        } else {
            decision
        };
        let line = match &decision.outcome {
            Outcome::Voiced(voice) => match clips::render(&ears.ring, voice) {
                Ok(rendered) => match lock(&self.store).put(&decision.uid, &decision.text, voice, &rendered) {
                    Ok(info) => voiced(&decision.uid, info),
                    Err(e) => missed(&decision.uid, format!("The clip could not be saved: {e}")),
                },
                // Decided again once its audio has left the recording (a provisional match
                // confirmed by a line read long after): the clip already cut stays the line's.
                Err(e) => match lock(&self.store).get(&decision.uid) {
                    Some(info) => voiced(&decision.uid, info.clone()),
                    None => missed(&decision.uid, e),
                },
            },
            Outcome::Silent => {
                lock(&self.store).remove(&decision.uid);
                LineAudio { uid: decision.uid.clone(), state: "silent", duration_ms: None, how: None, message: None }
            }
            Outcome::Missed(why) => missed(&decision.uid, why.clone()),
        };
        {
            let mut lines = lock(&self.lines);
            lines.retain(|l| l.uid != line.uid);
            lines.push_back(line.clone());
            while lines.len() > LINES_KEEP {
                lines.pop_front();
            }
        }
        (self.host.emit)(&line);
    }

    /// Select only processes belonging to the explicit text-hook source.
    pub fn hook_targets(&self, pids: Vec<u32>, bases: Vec<std::path::PathBuf>) {
        let mut capture = lock(&self.capture);
        if capture.pids != pids || capture.bases != bases {
            if !pids.is_empty() {
                eprintln!("[sentence-audio] voice hook: watching game pids {pids:?} in {bases:?}");
            }
            capture.pids = pids;
            capture.bases = bases;
            capture.generation += 1;
            capture.error = None;
            capture.attempted.clear();
        }
    }
    pub fn hook_attempt(&self, pid: u32) -> bool {
        let mut capture = lock(&self.capture);
        if capture.attempted.contains(&pid) {
            false
        } else {
            capture.attempted.push(pid);
            true
        }
    }
    /// Has `pid` tried again at the next chance, after a failure that can be put right.
    pub fn hook_again(&self, pid: u32) {
        lock(&self.capture).attempted.retain(|p| *p != pid);
    }
    pub fn hook_failed(&self, error: String) {
        lock(&self.capture).error = Some(error);
    }

    fn keep_hooked(&self, matched: &kimochi_speech::hooked::Matched) -> Result<(), String> {
        if self.config().clips == 0 {
            return Ok(());
        }
        let mut samples = matched.samples.clone();
        samples.truncate(kimochi_speech::trim::sound_end(&samples, matched.sample_rate));
        kimochi_speech::trim::fade(&mut samples, matched.sample_rate);
        let rendered = clips::Rendered {
            mp3: kimochi_speech::encode::mp3(&samples, matched.sample_rate)?,
            duration_ms: samples.len() as f64 * 1000.0 / matched.sample_rate as f64,
            pcm: samples,
            sample_rate: matched.sample_rate,
            start_ms: matched.clip.start,
        };
        let voice = kimochi_speech::listener::Voice {
            from_ms: rendered.start_ms,
            to_ms: rendered.start_ms + rendered.duration_ms,
            how: kimochi_speech::listener::How::Hooked,
        };
        let info = lock(&self.store).put(&matched.line.uid, &matched.line.text, &voice, &rendered)?;
        let line = voiced(&matched.line.uid, info);
        let mut lines = lock(&self.lines);
        lines.retain(|l| l.uid != line.uid);
        lines.push_back(line.clone());
        while lines.len() > LINES_KEEP {
            lines.pop_front();
        }
        drop(lines);
        (self.host.emit)(&line);
        Ok(())
    }

    /// The line a card was made from (found by its fields' text: its sentence, or all of them),
    /// and its audio. Waits (up to `MAX_WAIT_MS`) while the line's voice may still be playing.
    /// `fields`: the card's fields (name, text); `word`: the mined word, when known, else found
    /// among the fields; `want_word`: cut the word's audio too.
    /// The clip for a card with these fields: of the lines heard since recording started and the
    /// clips kept on disk (which outlive a restart: the Log still plays them), the one whose text
    /// matches the card's sentence best, the newest on a tie. A line still being heard is waited
    /// for, up to `MAX_WAIT_MS`.
    pub fn make(&self, fields: &[(String, String)], words: Vec<String>, want_word: bool) -> Result<Made, String> {
        if self.config().clips == 0 {
            return Err("Audio clip saving is disabled in Settings → Log & Sessions.".into());
        }
        let texts: Vec<&str> = fields.iter().map(|(_, v)| v.as_str()).collect();
        let live = if self.recording() {
            let ears = lock(&self.ears);
            ears.as_ref()
                .and_then(|ears| ears.listener.mined(&texts))
                .map(|line| (line.uid.clone(), line.ts, timeline::card_score(&line.text, &texts)))
                .filter(|(_, _, score)| *score > 0)
        } else {
            None
        };
        let kept = {
            let store = lock(&self.store);
            let mut best: Option<(String, u8)> = None;
            for clip in store.all() {
                let score = timeline::card_score(&clip.text, &texts);
                if score > 0 && score >= best.as_ref().map_or(0, |(_, s)| *s) {
                    best = Some((clip.uid.clone(), score));
                }
            }
            best
        };
        let uid = match (live, kept) {
            (Some((uid, ts, score)), kept) if kept.as_ref().is_none_or(|(_, k)| score >= *k) => {
                self.decide(&uid, ts);
                uid
            }
            (_, Some((uid, _))) => uid,
            (None, None) if !self.recording() && lock(&self.store).all().next().is_none() => {
                return Err("System audio is not being recorded.".into())
            }
            _ => return Err("The card's sentence is not a line with audio, so no audio was added.".into()),
        };
        // A kept clip from before this run has no line state: its clip is its state.
        let state = self.line_state(&uid).unwrap_or_else(|| LineAudio {
            uid: uid.clone(),
            state: if lock(&self.store).get(&uid).is_some() { "voiced" } else { "missed" },
            duration_ms: None,
            how: None,
            message: None,
        });
        match state.state {
            "voiced" => {
                let store = lock(&self.store);
                let info = store.get(&uid).ok_or("The line's clip is no longer kept.")?;
                let mp3 = store.read(&uid).ok_or("The line's clip is no longer kept.")?;
                let word = if want_word && self.recognises() {
                    word_candidates(fields, words, &info.text)
                        .into_iter()
                        .find_map(|w| store.word(&uid, &w).map(|mp3| (w, mp3)))
                } else {
                    None
                };
                Ok(Made {
                    filename: format!("kimochi_{}.mp3", now_ms() as u64),
                    mp3,
                    duration_ms: info.duration_ms,
                    matched: info.how == "matched",
                    word,
                })
            }
            "silent" => Err(SILENT.into()),
            _ => Err(state.message.unwrap_or_else(|| "The line's audio is no longer held.".into())),
        }
    }

    /// Wait for a live line to be decided (its voice to end), then, undecided or decided without
    /// a match by its words, try it with everything heard by now.
    fn decide(&self, uid: &str, ts: f64) {
        // Longer while the game's own voice for the line is still expected (a long line still
        // playing, or held until the game's timing is learned): its clean clip beats the recording.
        // `ts` and the waits are in game time: while the game is paused, the line's voice is too, so
        // the wait stands still (a card added during a lookup gets the voice played after it).
        let now = || self.pauses.now();
        let hook_waiting = || {
            lock(&self.ears)
                .as_ref()
                .is_some_and(|ears| ears.hooked.waiting(uid, now()) || ears.hooked.pending(uid, now()))
        };
        let began = Instant::now();
        while self.line_state(uid).is_none()
            && (now() - ts < MAX_WAIT_MS || (now() - ts < HOOK_WAIT_MS && hook_waiting()))
            && self.recording()
            && began.elapsed() < MAX_PAUSED_WAIT
        {
            std::thread::sleep(Duration::from_millis(200));
        }
        if self.line_state(uid).is_none_or(|l| !matches!(l.how.as_deref(), Some("matched" | "hooked"))) {
            let mut guard = lock(&self.ears);
            if let Some(ears) = guard.as_mut() {
                if let Some(decision) = ears.listener.decide_now(&ears.ring, self.pauses.now(), uid) {
                    self.keep(ears, &decision);
                }
            }
        }
    }

    /// Put the audio of the card's line in note `note_id`'s sentence-audio field (`field`, or the
    /// configured one), and the mined word's in the word-audio field, when the note has those
    /// fields and they are empty. `fields`: the card's fields as sent (name → text), or just its
    /// sentence; `word`: the mined word, when known. Reports how it went in the status.
    pub async fn attach(
        self: Arc<Self>,
        anki: Anki,
        note_id: u64,
        fields: Vec<(String, String)>,
        field: Option<String>,
        words: Vec<String>,
    ) {
        let config = self.config();
        let field = field.filter(|f| !f.trim().is_empty()).unwrap_or(config.field);
        if let Err(message) = self.clone().attach_inner(&anki, note_id, fields, &field, &config.word_field, words).await
        {
            let ok = message == SILENT;
            self.note(ok, message);
        }
    }

    async fn attach_inner(
        self: Arc<Self>,
        anki: &Anki,
        note_id: u64,
        fields: Vec<(String, String)>,
        field: &str,
        word_field: &str,
        words: Vec<String>,
    ) -> Result<(), String> {
        if field.is_empty() {
            return Err("No sentence-audio field is set in Settings → Anki.".into());
        }
        let info = anki.call("notesInfo", json!({ "notes": [note_id] })).await?;
        let note = info.get(0).and_then(|n| n.get("fields")).ok_or("Anki did not find the new card.")?;
        let empty = |name: &str| {
            note.get(name).map(|f| f.get("value").and_then(Value::as_str).is_none_or(|v| v.trim().is_empty()))
        };
        let Some(sentence_empty) = empty(field) else {
            return Err(format!("The card's note type has no “{field}” field, so no audio was added."));
        };
        let word_empty = !word_field.is_empty() && empty(word_field) == Some(true);
        if !sentence_empty && !word_empty {
            self.note(true, format!("The card's “{field}” field was already filled; left as it was."));
            return Ok(());
        }
        let service = self.clone();
        let made = tauri::async_runtime::spawn_blocking(move || service.make(&fields, words, word_empty))
            .await
            .map_err(|e| e.to_string())??;
        let mut update = serde_json::Map::new();
        let mut done = Vec::new();
        if sentence_empty {
            let data = base64::engine::general_purpose::STANDARD.encode(&made.mp3);
            let stored = anki.store_media(&made.filename, data).await?;
            update.insert(field.to_string(), json!(format!("[sound:{stored}]")));
            done.push(format!("{:.1} seconds of audio to “{field}”", made.duration_ms / 1000.0));
        }
        if word_empty {
            match made.word {
                Some((w, mp3)) => {
                    let filename = format!("kimochi_{}_word.mp3", now_ms() as u64);
                    let data = base64::engine::general_purpose::STANDARD.encode(&mp3);
                    let stored = anki.store_media(&filename, data).await?;
                    update.insert(word_field.to_string(), json!(format!("[sound:{stored}]")));
                    done.push(format!("“{w}” to “{word_field}”"));
                }
                None if !self.recognises() => done.push("no word audio (Japanese only for now)".into()),
                None if made.matched => done.push("no word audio (the word was not found in the line)".into()),
                None => done.push("no word audio (needs the speech model)".into()),
            }
        }
        // Filled meanwhile (by hand, or another card's audio): left as it is.
        let written = anki.fill_empty_fields(note_id, update).await?;
        if !written.is_empty() {
            // The Anki tab marks the card as given its audio by Kimochi.
            let kinds: Vec<&str> = written
                .iter()
                .map(
                    |name| {
                        if name == field {
                            crate::anki_cards::SENTENCE_AUDIO
                        } else {
                            crate::anki_cards::WORD_AUDIO
                        }
                    },
                )
                .collect();
            crate::anki_cards::enhanced(note_id, &kinds);
        }
        let how = if made.matched { "matched by its words" } else { "placed by timing" };
        self.note(true, format!("Added {} ({how}).", done.join(", ")));
        Ok(())
    }
}

const SILENT: &str = "No voice was detected for the card's line, so no audio was added.";

fn voiced(uid: &str, info: clips::ClipInfo) -> LineAudio {
    LineAudio {
        uid: uid.to_string(),
        state: "voiced",
        duration_ms: Some(info.duration_ms),
        how: Some(info.how),
        message: None,
    }
}

fn missed(uid: &str, message: String) -> LineAudio {
    LineAudio { uid: uid.to_string(), state: "missed", duration_ms: None, how: None, message: Some(message) }
}

/// The spellings to look for a card's word by in its line, best first: the words given (the
/// pop-up's word and reading), the card's word field, then its reading fields. A dictionary form often isn't how the line wrote it
/// (今日は mined from こんにちは), and the reading then is.
fn word_candidates(fields: &[(String, String)], words: Vec<String>, line: &str) -> Vec<String> {
    const READINGS: [&str; 6] = ["reading", "expressionreading", "wordreading", "kana", "furigana", "読み"];
    let mut out: Vec<String> = words.into_iter().chain(card_word(fields, line)).collect();
    for (name, value) in fields {
        let name = name.to_lowercase().replace([' ', '_', '-'], "");
        if READINGS.contains(&name.as_str()) {
            out.push(timeline::normalize(value));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|w| !w.trim().is_empty() && seen.insert(w.clone()));
    out
}

/// The word a dictionary extension's card was mined for: a field named for it (Expression, Word,
/// Term, …) if the card has one, else its shortest field that is in the line.
pub(crate) fn card_word(fields: &[(String, String)], line: &str) -> Option<String> {
    const NAMES: [&str; 8] = ["expression", "word", "term", "vocab", "vocabulary", "kanji", "単語", "front"];
    let plain = |v: &str| timeline::normalize(v);
    let named = fields.iter().find(|(name, value)| {
        let name = name.to_lowercase();
        NAMES.iter().any(|n| name == *n || name.starts_with(n))
            && !plain(value).is_empty()
            && plain(value).chars().count() <= 15
    });
    if let Some((_, value)) = named {
        return Some(plain(value));
    }
    let line = plain(line);
    fields
        .iter()
        .map(|(_, v)| plain(v))
        .filter(|v| (1..=15).contains(&v.chars().count()) && line.contains(v.as_str()))
        .min_by_key(|v| v.chars().count())
}

/// A card's fields as sent: (name, text).
type Fields = Vec<(String, String)>;

/// Where a card's AnkiConnect is: the extension's own address and key for its cards, Kimochi's
/// for the pop-up's.
pub struct Anki {
    pub url: String,
    pub key: Option<String>,
}

impl Anki {
    async fn call(&self, action: &str, params: Value) -> Result<Value, String> {
        ankiconnect::action(&self.url, self.key.as_deref(), action, params).await
    }

    /// Store a file; the name it was stored under, for the field (ankiconnect::store_media).
    pub(crate) async fn store_media(&self, filename: &str, data: String) -> Result<String, String> {
        ankiconnect::store_media(&self.url, self.key.as_deref(), filename, data).await
    }

    /// Fill the note's still-empty fields among `fields`; the names written
    /// (ankiconnect::fill_empty_fields).
    pub(crate) async fn fill_empty_fields(
        &self,
        note_id: u64,
        fields: serde_json::Map<String, Value>,
    ) -> Result<Vec<String>, String> {
        ankiconnect::fill_empty_fields(&self.url, self.key.as_deref(), note_id, fields).await
    }
}

/// `kimochi --check-audio [seconds] [pid]`: records what this computer plays for a few seconds (3 by
/// default) with the capture this binary carries (in an AppImage, the bundled PipeWire), says how
/// it went and exits, for support and for checking a build over SSH. With a window's process `pid`
/// (Linux, Windows), as with that window selected: its app's sound alone once there is some.
pub fn run_check() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("--check-audio") {
        return false;
    }
    let seconds = args.next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(3.0).clamp(0.5, 30.0);
    let mut capture = match SystemAudio::start() {
        Ok(capture) => capture,
        Err(e) => {
            eprintln!("Audio check failed ({}): {}", e.code, e.message);
            std::process::exit(1);
        }
    };
    let mut ring = AudioRing::new(48_000, seconds + 1.0);
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let mut window = args.next().and_then(|s| s.parse().ok()).map(window_audio::Follow::process);
    let until = Instant::now() + Duration::from_secs_f64(seconds);
    while Instant::now() < until {
        std::thread::sleep(DRAIN_EVERY);
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if let Some(window_audio::Next::App(app)) = window.as_mut().map(window_audio::Follow::poll) {
            // Only the app's sound counts here.
            capture = *app;
            capture.take_over();
            ring.clear();
        }
        capture.drain_into(&mut ring);
        if let Some(why) = capture.ended() {
            eprintln!("Audio check failed: recording stopped: {why}");
            std::process::exit(1);
        }
    }
    capture.drain_into(&mut ring);
    let (_, samples) = ring.read_from(ring.first_index());
    let peak = samples.iter().fold(0f32, |peak, s| peak.max(s.abs()));
    println!(
        "Audio ok: {}: {:.1} s at {} Hz, peak {peak:.3}{}",
        capture.source(),
        samples.len() as f64 / ring.sample_rate() as f64,
        ring.sample_rate(),
        if peak == 0.0 { " (silence: is anything playing?)" } else { "" }
    );
    true
}

/// Window capture stays confined to its host process. Only an explicitly selected display
/// requests system-wide audio; a closed, missing or invalid window never broadens the capture.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MacAudioTarget {
    Waiting,
    System,
    Process(u32),
}

#[cfg(any(target_os = "macos", test))]
fn mac_audio_target(source: Option<&str>) -> MacAudioTarget {
    use kimochi_capture::{Platform, SourceId};
    match source.and_then(SourceId::parse) {
        Some(SourceId::Window { platform: Platform::MacOs, pid: Some(pid), .. }) if pid > 0 => {
            MacAudioTarget::Process(pid)
        }
        Some(SourceId::Display { platform: Platform::MacOs, .. }) => MacAudioTarget::System,
        _ => MacAudioTarget::Waiting,
    }
}

#[cfg(target_os = "macos")]
fn requested_audio_target(settings: &Settings) -> MacAudioTarget {
    let source = settings.get("lastSelectedSource").ok().flatten();
    mac_audio_target(source.as_ref().and_then(|s| s["sourceId"].as_str()))
}

/// The capture thread: start, drain into the ring, and start again after a failure, until the
/// generation moves on.
fn record(
    generation: u64,
    current: Arc<AtomicU64>,
    ring: Arc<Mutex<AudioRing>>,
    state: Arc<Mutex<State>>,
    pauses: Arc<Pauses>,
    _settings: Arc<Settings>,
    _host: Arc<Host>,
) {
    #[cfg(target_os = "macos")]
    let mut previous = None;
    let live = || current.load(Ordering::SeqCst) == generation;
    let set = |next: State| {
        if live() {
            *lock(&state) = next;
        }
    };
    #[allow(unused_labels)]
    'capture: while live() {
        set(State::Starting);
        #[cfg(target_os = "macos")]
        let target = requested_audio_target(&_settings);
        #[cfg(target_os = "macos")]
        if previous != Some(target) {
            lock(&ring).clear();
            previous = Some(target);
        }
        #[cfg(target_os = "macos")]
        let started = match target {
            MacAudioTarget::System => SystemAudio::start(),
            MacAudioTarget::Process(pid) => SystemAudio::start_for_process(pid),
            MacAudioTarget::Waiting => Err(kimochi_capture::CaptureError::new(
                "unavailable",
                "Choose a game window or display to record audio.",
            )),
        };
        #[cfg(not(target_os = "macos"))]
        let started = SystemAudio::start();
        match started {
            Ok(mut capture) => {
                set(State::Recording { source: capture.source(), excludes_own_audio: capture.excludes_own_audio() });
                // What played while the game was paused is cut out, the rest stamped in game time.
                let mut splicer = Splicer::new();
                #[cfg(any(target_os = "linux", target_os = "windows"))]
                let mut window = window_audio::Follow::new(_host.app.clone());
                while live() {
                    std::thread::sleep(DRAIN_EVERY);
                    #[cfg(any(target_os = "linux", target_os = "windows"))]
                    match window.poll() {
                        window_audio::Next::Keep => {}
                        window_audio::Next::Everything => continue 'capture,
                        window_audio::Next::App(mut app) => {
                            let clock = pauses.clock().clone();
                            capture.drain_spliced(&mut splicer, &clock, &mut lock(&ring));
                            splicer.flush(&clock, &mut lock(&ring));
                            app.take_over();
                            capture = *app;
                            set(State::Recording {
                                source: capture.source(),
                                excludes_own_audio: capture.excludes_own_audio(),
                            });
                        }
                    }
                    #[cfg(target_os = "macos")]
                    if requested_audio_target(&_settings) != target {
                        continue 'capture;
                    }
                    let clock = pauses.clock().clone();
                    capture.drain_spliced(&mut splicer, &clock, &mut lock(&ring));
                    if let Some(why) = capture.ended() {
                        splicer.flush(&clock, &mut lock(&ring));
                        set(State::Error { message: format!("Recording stopped: {why}") });
                        break;
                    }
                }
            }
            Err(e) if e.code == "unsupported" => {
                set(State::Unsupported { message: e.message });
                return;
            }
            Err(e) if e.code == "permission" => set(State::NoPermission { message: e.message }),
            Err(e) if e.code == "unavailable" => set(State::Unavailable { message: e.message }),
            Err(e) => set(State::Error { message: e.message }),
        }
        let wait = if matches!(*lock(&state), State::Unavailable { .. }) { RETRY_UNAVAILABLE } else { RESTART_AFTER };
        let until = Instant::now() + wait;
        while live() && Instant::now() < until {
            #[cfg(target_os = "macos")]
            if requested_audio_target(&_settings) != target {
                continue 'capture;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// After the relay carried a dictionary extension's request: when it was an `addNote` that
/// AnkiConnect accepted, the card's audio follows.
pub fn after_relay(app: &tauri::AppHandle, url: &str, request: &Value, reply_status: u16, reply_body: &str) {
    let Some(service) = app.try_state::<Arc<SentenceAudio>>() else {
        return;
    };
    // On, recording or not: a clip kept from earlier (before a restart, say) still fits the card.
    if !service.config().enabled {
        return;
    }
    let Some((anki, note_id, fields)) = added_card(url, request, reply_status, reply_body) else {
        return;
    };
    let service = service.inner().clone();
    tauri::async_runtime::spawn(service.attach(anki, note_id, fields, None, Vec::new()));
}

/// The card a relayed request added: where its AnkiConnect is (the extension's address and key),
/// its id, and its fields (name, text).
pub(crate) fn added_card(
    url: &str,
    request: &Value,
    reply_status: u16,
    reply_body: &str,
) -> Option<(Anki, u64, Fields)> {
    if request.get("action").and_then(Value::as_str) != Some("addNote") || reply_status != 200 {
        return None;
    }
    let note_id = added_note_id(reply_body)?;
    let fields = request
        .pointer("/params/note/fields")
        .and_then(Value::as_object)
        .map(|fields| fields.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
        .unwrap_or_default();
    let anki = Anki { url: url.to_string(), key: request.get("key").and_then(Value::as_str).map(str::to_string) };
    Some((anki, note_id, fields))
}

/// The new note's id from `addNote`'s answer: `{"result": id, "error": null}` (API version 6),
/// or the bare id (the version 2 Yomitan speaks).
fn added_note_id(body: &str) -> Option<u64> {
    let value: Value = serde_json::from_str(body).ok()?;
    match value.as_object() {
        Some(o) if o.contains_key("result") => {
            o.get("error").filter(|e| !e.is_null()).map_or(o["result"].as_u64(), |_| None)
        }
        _ => value.as_u64(),
    }
}

/// The automatic-scan observer read `text` from the screen at `at_ms`: when an OCR'd line began
/// to appear, which is when its voice began.
pub fn screen_text(app: &tauri::AppHandle, text: &str, at_ms: f64) {
    if let Some(service) = app.try_state::<Arc<SentenceAudio>>() {
        service.screen_text(text, at_ms);
    }
}

/// The speech model is about to be removed: let go of its files first (Windows cannot delete a
/// file that is open).
pub fn unload_model(app: &tauri::AppHandle) {
    if let Some(service) = app.try_state::<Arc<SentenceAudio>>() {
        if let Some(ears) = lock(&service.ears).as_mut() {
            ears.listener.set_recogniser(None);
            ears.model = None;
            // Looked for again later: a removed model is found absent then.
            ears.model_checked = Some(Instant::now());
        }
        *lock(&service.recogniser) = Recogniser::Absent;
    }
}

// ---------------------------------------------------------------- commands

#[tauri::command]
pub fn sentence_audio_status(service: tauri::State<'_, Arc<SentenceAudio>>) -> Status {
    service.status()
}

/// The Log added a line (or changed one: a start-merge keeps its `uid`). `ts`: its arrival, in
/// Unix ms. `source`: the Log's line source (`ocr`, `websocket`, `clipboard`, `webhook`).
/// `scan`: the OCR scan it was read in (a scan's lines, a name box and the dialogue, share it).
#[tauri::command]
pub fn sentence_audio_line(
    service: tauri::State<'_, Arc<SentenceAudio>>,
    uid: String,
    text: String,
    ts: f64,
    source: String,
    scan: Option<String>,
) {
    service.record_line(Line { uid, text, ts, ocr: source == "ocr", appeared: None, scan });
}

/// The Log deleted lines, or a fuller reading of the same text replaced them.
#[tauri::command]
pub fn sentence_audio_forget(service: tauri::State<'_, Arc<SentenceAudio>>, uids: Vec<String>) {
    service.forget_lines(uids);
}

/// The recording, the speech model and the listener's view of the recent lines, for the
/// Diagnostics window. Off the main thread: the report waits for the listening pass, which can
/// take seconds while speech is recognised, and a synchronous command would freeze every window.
#[tauri::command]
pub async fn sentence_audio_debug(service: tauri::State<'_, Arc<SentenceAudio>>) -> Result<Debug, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.debug()).await.map_err(|e| e.to_string())
}

/// What is known about each recent line's audio, for the Log.
#[tauri::command]
pub fn sentence_audio_lines(service: tauri::State<'_, Arc<SentenceAudio>>) -> Vec<LineAudio> {
    service.lines()
}

/// Line `uid`'s clip, as base64 MP3, or null when it has none.
#[tauri::command]
pub fn sentence_audio_clip(service: tauri::State<'_, Arc<SentenceAudio>>, uid: String) -> Option<String> {
    service.clip(&uid).map(|mp3| base64::engine::general_purpose::STANDARD.encode(mp3))
}

/// Kimochi's pop-up added note `note_id` from `sentence` for `word`: its audio follows, into
/// `field` (a field mapped to the sentence audio) or the configured field, and the word's audio
/// into `wordField` (mapped to the word audio) or the configured word field.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // a command's arguments are its parameters, by name
pub fn sentence_audio_attach(
    service: tauri::State<'_, Arc<SentenceAudio>>,
    settings: tauri::State<'_, crate::state::Shared>,
    url: String,
    note_id: u64,
    sentence: Option<String>,
    field: Option<String>,
    word: Option<String>,
    word_field: Option<String>,
    reading: Option<String>,
) {
    if !service.config().enabled {
        return;
    }
    let (_, key) = ankiconnect::configured(&settings.settings);
    let anki = Anki { url, key };
    let service = service.inner().clone();
    let fields = sentence.into_iter().map(|s| ("Sentence".to_string(), s)).collect();
    let words: Vec<String> = word.into_iter().chain(reading).collect();
    let word_field = word_field.filter(|f| !f.trim().is_empty());
    tauri::async_runtime::spawn(async move {
        match word_field {
            // The pop-up's own mapping names the word field: it wins over the setting.
            Some(word_field) => {
                let config = service.config();
                let field = field.filter(|f| !f.trim().is_empty()).unwrap_or(config.field);
                if let Err(message) =
                    service.clone().attach_inner(&anki, note_id, fields, &field, &word_field, words).await
                {
                    let ok = message == SILENT;
                    service.note(ok, message);
                }
            }
            None => service.attach(anki, note_id, fields, field, words).await,
        }
    });
}

/// The Anki tab's Add sentence audio, for a card made without it (sentence audio was off, or its
/// line's clip could not be found then): the note's fields are read back from Anki, through
/// Kimochi's AnkiConnect, and its line's kept clip is put in its empty sentence-audio field (and
/// the word's in the word-audio field). Works while recording is off: the clips are kept.
#[tauri::command]
pub async fn sentence_audio_add_to_note(
    service: tauri::State<'_, Arc<SentenceAudio>>,
    settings: tauri::State<'_, crate::state::Shared>,
    note_id: u64,
) -> Result<(), String> {
    let (url, key) = ankiconnect::configured(&settings.settings);
    let anki = Anki { url, key };
    let info = anki.call("notesInfo", json!({ "notes": [note_id] })).await?;
    let fields: Fields = info
        .get(0)
        .and_then(|n| n.get("fields"))
        .and_then(Value::as_object)
        .ok_or("Anki did not find the card.")?
        .iter()
        .map(|(name, f)| (name.clone(), f.get("value").and_then(Value::as_str).unwrap_or_default().to_string()))
        .collect();
    let config = service.config();
    let service = service.inner().clone();
    let result =
        service.clone().attach_inner(&anki, note_id, fields, &config.field, &config.word_field, Vec::new()).await;
    if let Err(message) = &result {
        service.note(false, message.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn mac_audio_stays_with_the_selected_app_and_only_displays_request_system_audio() {
        use super::{mac_audio_target, MacAudioTarget};
        assert_eq!(mac_audio_target(Some("macos:window:123:456")), MacAudioTarget::Process(456));
        assert_eq!(mac_audio_target(Some("macos:display:1")), MacAudioTarget::System);
        for source in
            [None, Some("macos:window:123"), Some("macos:window:123:0"), Some("broken"), Some("windows:display:1")]
        {
            assert_eq!(mac_audio_target(source), MacAudioTarget::Waiting);
        }
    }

    use super::*;

    #[test]
    fn the_new_notes_id_is_read_from_either_api_version() {
        assert_eq!(added_note_id(r#"{"result":1700000000000,"error":null}"#), Some(1_700_000_000_000));
        assert_eq!(added_note_id("1700000000000"), Some(1_700_000_000_000));
        assert_eq!(added_note_id(r#"{"result":null,"error":"cannot create note because it is a duplicate"}"#), None);
        assert_eq!(added_note_id(r#"{"error":"x"}"#), None);
        assert_eq!(added_note_id("not json"), None);
    }

    #[test]
    fn a_relayed_addnote_names_the_card_and_where_its_anki_is() {
        let request = json!({
            "action": "addNote", "version": 2, "key": "theirs",
            "params": { "note": { "deckName": "D", "fields": { "Sentence": "猫が好き。", "Word": "猫", "Freq": 3 } } }
        });
        let (anki, id, mut fields) = added_card("http://127.0.0.1:8765", &request, 200, "1234").unwrap();
        fields.sort();
        assert_eq!((anki.url.as_str(), anki.key.as_deref(), id), ("http://127.0.0.1:8765", Some("theirs"), 1234));
        assert_eq!(
            fields,
            vec![("Sentence".to_string(), "猫が好き。".to_string()), ("Word".to_string(), "猫".to_string())]
        );
        assert!(added_card("u", &request, 403, "1234").is_none(), "refused");
        assert!(added_card("u", &request, 200, r#"{"result":null,"error":"duplicate"}"#).is_none());
        let mut other = request.clone();
        other["action"] = json!("updateNoteFields");
        assert!(added_card("u", &other, 200, "null").is_none(), "only new cards");
    }

    #[test]
    fn the_cards_word_is_its_word_field_or_its_shortest_field_in_the_line() {
        let line = "今日はいい天気ですね。";
        let field = |n: &str, v: &str| (n.to_string(), v.to_string());
        assert_eq!(
            card_word(&[field("Sentence", line), field("Expression", "<b>天気</b>")], line).as_deref(),
            Some("天気")
        );
        assert_eq!(
            card_word(&[field("Front", "天気[てんき]"), field("Back", "weather")], line).as_deref(),
            Some("天気")
        );
        assert_eq!(
            card_word(&[field("A", line), field("B", "天気"), field("C", "weather")], line).as_deref(),
            Some("天気")
        );
        assert_eq!(card_word(&[field("A", "weather")], line), None);
    }

    /// Pauses as a test sets them.
    struct Spans(Arc<Mutex<Vec<kimochi_capture::audio::PauseSpan>>>);
    impl PauseSpans for Spans {
        fn spans_since(&self, since: f64) -> Vec<kimochi_capture::audio::PauseSpan> {
            lock(&self.0).iter().filter(|s| s.end_ms.is_none_or(|e| e > since)).copied().collect()
        }
    }

    #[test]
    fn lines_and_now_run_on_the_game_clock() {
        use kimochi_capture::audio::pause::{GUARD_AFTER_MS, GUARD_BEFORE_MS};
        use kimochi_capture::audio::PauseSpan;
        let spans = Arc::new(Mutex::new(Vec::new()));
        let pauses = Pauses::new(Box::new(Spans(spans.clone())));
        let dir = std::env::temp_dir().join(format!("kimochi-sa-pause-{}", std::process::id()));
        let host = Host {
            runtime: Box::new(|| Err("no runtime in tests".into())),
            model_dir: Box::new(|| None),
            fetch_model: Box::new(|| {}),
            emit: Box::new(|_| {}),
            app: None,
        };
        let service = SentenceAudio::with_pauses(
            Arc::new(Settings::load(dir.join("settings.json"))),
            host,
            dir.join("clips"),
            pauses,
        );
        *lock(&service.running) = true;
        let start = now_ms() - 10_000.0;
        lock(&spans).push(PauseSpan { start_ms: start, end_ms: None });
        // Paused: game time stands still at the pause's start.
        let frozen = service.pauses.now();
        assert_eq!(frozen, start - GUARD_BEFORE_MS);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(service.pauses.now(), frozen);
        // A line reported during the pause is placed where the game stopped.
        service.record_line(Line {
            uid: "a".into(),
            text: "x".into(),
            ts: now_ms(),
            ocr: false,
            appeared: None,
            scan: None,
        });
        // Resumed 5 s later: a line after that is 5 s (and the guards) earlier in game time.
        lock(&spans)[0].end_ms = Some(start + 5_000.0);
        let later = now_ms();
        service.record_line(Line {
            uid: "b".into(),
            text: "y".into(),
            ts: later,
            ocr: false,
            appeared: Some(later - 100.0),
            scan: None,
        });
        let inbox = lock(&service.inbox);
        let ts: Vec<(f64, Option<f64>)> = inbox
            .iter()
            .filter_map(|i| match i {
                Input::Line(l) => Some((l.ts, l.appeared)),
                _ => None,
            })
            .collect();
        let cut = 5_000.0 + GUARD_BEFORE_MS + GUARD_AFTER_MS;
        assert_eq!(ts[0], (frozen, None));
        assert_eq!(ts[1], (later - cut, Some(later - 100.0 - cut)));
        drop(inbox);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_are_read_with_defaults_and_limits() {
        let dir = std::env::temp_dir().join(format!("kimochi-sentence-audio-{}", std::process::id()));
        let settings = Settings::load(dir.join("settings.json"));
        assert_eq!(Config::load(&settings), Config::default());
        settings.set("sentenceAudio", json!({ "enabled": true, "seconds": 999, "field": " Audio ", "startOffsetMs": -200, "clips": 1, "wordField": " Word " })).unwrap();
        let config = Config::load(&settings);
        assert!(config.enabled && config.trim);
        assert_eq!((config.seconds, config.field.as_str(), config.start_offset_ms), (120.0, "Audio", -200.0));
        assert_eq!((config.clips, config.word_field.as_str()), (1, "Word"));
        settings.set("sentenceAudio", json!({ "clips": 0 })).unwrap();
        assert_eq!(Config::load(&settings).clips, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cards_word_is_also_looked_for_by_its_reading() {
        let fields = vec![
            ("Expression".to_string(), "今日は".to_string()),
            ("ExpressionReading".to_string(), "こんにちは".to_string()),
            ("Sentence".to_string(), "こんにちは".to_string()),
        ];
        assert_eq!(word_candidates(&fields, Vec::new(), "こんにちは"), vec!["今日は", "こんにちは"]);
        // The pop-up's word and reading come first, once each.
        let given = vec!["今日は".to_string(), "こんにちは".to_string()];
        assert_eq!(
            word_candidates(&[("Sentence".into(), "こんにちは".into())], given, "こんにちは"),
            vec!["今日は", "こんにちは"]
        );
    }

    #[test]
    fn a_card_finds_a_clip_kept_from_before_a_restart() {
        let dir = std::env::temp_dir().join(format!("kimochi-sentence-audio-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let clips = dir.join("clips");
        std::fs::create_dir_all(&clips).unwrap();
        std::fs::write(clips.join("clip-1.mp3"), b"ID3 kept").unwrap();
        std::fs::write(clips.join("clip-2.mp3"), b"ID3 other").unwrap();
        let info = |uid: &str, text: &str, file: &str| json!({ "uid": uid, "text": text, "file": file, "durationMs": 900.0, "how": "matched", "startMs": 0.0 });
        std::fs::write(
            clips.join("clips.json"),
            serde_json::to_vec(&json!([
                info("a", "こんにちは", "clip-1.mp3"),
                info("b", "話はだいたい聞いてるよ。", "clip-2.mp3")
            ]))
            .unwrap(),
        )
        .unwrap();
        let settings = Arc::new(Settings::load(dir.join("settings.json")));
        let host = Host {
            runtime: Box::new(|| Err("no runtime in tests".into())),
            model_dir: Box::new(|| None),
            fetch_model: Box::new(|| {}),
            emit: Box::new(|_| {}),
            app: None,
        };
        let service = SentenceAudio::with_host(settings, host, clips);
        let fields =
            vec![("Expression".to_string(), "今日は".to_string()), ("Sentence".to_string(), "こんにちは".to_string())];
        let made = service.make(&fields, Vec::new(), false).map_err(|e| e.to_string()).unwrap();
        assert_eq!(made.mp3, b"ID3 kept");
        let other = vec![("Sentence".to_string(), "知らない台詞です。".to_string())];
        assert!(service.make(&other, Vec::new(), false).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A provisional match confirmed once the next line comes, long after its audio left the
    /// recording: the clip already cut stays the line's, rather than the line losing its audio.
    #[test]
    fn a_line_decided_again_after_its_audio_is_gone_keeps_its_clip() {
        use kimochi_speech::listener::{How, Voice};
        let dir = std::env::temp_dir().join(format!("kimochi-sentence-audio-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let clips = dir.join("clips");
        std::fs::create_dir_all(&clips).unwrap();
        std::fs::write(clips.join("clip-1.mp3"), b"ID3 kept").unwrap();
        let info = json!({ "uid": "a", "text": "こんにちは", "file": "clip-1.mp3", "durationMs": 900.0, "how": "matched", "startMs": 0.0 });
        std::fs::write(clips.join("clips.json"), serde_json::to_vec(&json!([info])).unwrap()).unwrap();
        let emitted = Arc::new(Mutex::new(Vec::<LineAudio>::new()));
        let seen = emitted.clone();
        let host = Host {
            runtime: Box::new(|| Err("no runtime in tests".into())),
            model_dir: Box::new(|| None),
            fetch_model: Box::new(|| {}),
            emit: Box::new(move |line| seen.lock().unwrap().push(line.clone())),
            app: None,
        };
        let service = SentenceAudio::with_host(Arc::new(Settings::load(dir.join("settings.json"))), host, clips);
        // An empty recording: whatever the lines' voices were, they are no longer held.
        let ears = Ears {
            hooked: Default::default(),
            discovery: Default::default(),
            listener: Listener::new(None, None),
            ring: AudioRing::new(48_000, 30.0),
            cursor: None,
            model: None,
            model_checked: None,
            loading: None,
            established: false,
            hook_said: String::new(),
        };
        let voice = || Outcome::Voiced(Voice { from_ms: 1_000.0, to_ms: 2_000.0, how: How::Timed });
        service.keep(
            &ears,
            &Decision { uid: "a".into(), text: "こんにちは".into(), outcome: voice(), provisional: false },
        );
        service.keep(
            &ears,
            &Decision { uid: "b".into(), text: "猫が好きです。".into(), outcome: voice(), provisional: false },
        );
        let states: Vec<(String, &str)> = emitted.lock().unwrap().iter().map(|l| (l.uid.clone(), l.state)).collect();
        assert_eq!(states, vec![("a".to_string(), "voiced"), ("b".to_string(), "missed")]);
        assert_eq!(
            service.make(&[("Sentence".into(), "こんにちは".into())], Vec::new(), false).map(|m| m.mp3).ok(),
            Some(b"ID3 kept".to_vec())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn with_the_games_voices_captured_a_timed_guess_is_silence_on_every_path() {
        // Live Ren'Py: narration mined into cards got snippets of the music, because the card path
        // (`decide`) kept the system recording's timed guess that the listening pass discards.
        use kimochi_speech::listener::{How, Voice};
        let dir = std::env::temp_dir().join(format!("kimochi-sentence-audio-silenced-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let clips = dir.join("clips");
        std::fs::create_dir_all(&clips).unwrap();
        let emitted = Arc::new(Mutex::new(Vec::<LineAudio>::new()));
        let seen = emitted.clone();
        let host = Host {
            runtime: Box::new(|| Err("no runtime in tests".into())),
            model_dir: Box::new(|| None),
            fetch_model: Box::new(|| {}),
            emit: Box::new(move |line| seen.lock().unwrap().push(line.clone())),
            app: None,
        };
        let service = SentenceAudio::with_host(Arc::new(Settings::load(dir.join("settings.json"))), host, clips);
        // A game whose voice stream an earlier session established, its capture running.
        let mut hooked = kimochi_speech::hooked::Hooked::default();
        hooked.add_capture(dir.join("capture"));
        hooked.remembered = Some("renpy | ogg | audio/voice/hero".into());
        assert!(hooked.established());
        let ears = Ears {
            hooked,
            discovery: Default::default(),
            listener: Listener::new(None, None),
            ring: AudioRing::new(48_000, 30.0),
            cursor: None,
            model: None,
            model_checked: None,
            loading: None,
            established: false,
            hook_said: String::new(),
        };
        let timed = Outcome::Voiced(Voice { from_ms: 1_000.0, to_ms: 2_000.0, how: How::Timed });
        service.keep(
            &ears,
            &Decision {
                uid: "narration".into(),
                text: "彼が手を差し伸べてくる。".into(),
                outcome: timed,
                provisional: false,
            },
        );
        let states: Vec<(String, &str)> = emitted.lock().unwrap().iter().map(|l| (l.uid.clone(), l.state)).collect();
        assert_eq!(states, vec![("narration".to_string(), "silent")]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn recording_can_start_while_the_fallback_model_downloads() {
        let dir = std::env::temp_dir().join(format!("kimochi-sentence-audio-gate-{}", std::process::id()));
        let settings = Arc::new(Settings::load(dir.join("settings.json")));
        settings.set("sentenceAudio", json!({ "enabled": true })).unwrap();
        let fetched = Arc::new(AtomicU64::new(0));
        let counter = fetched.clone();
        let host = Host {
            runtime: Box::new(|| Err("no runtime in tests".into())),
            model_dir: Box::new(|| None),
            fetch_model: Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
            emit: Box::new(|_| {}),
            app: None,
        };
        let service = SentenceAudio::with_host(settings.clone(), host, dir.join("clips"));
        service.settings_changed();
        assert!(*lock(&service.running));
        for _ in 0..50 {
            if fetched.load(Ordering::SeqCst) > 0 && lock(&service.ears).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(fetched.load(Ordering::SeqCst), 1);
        assert!(lock(&service.ears).is_some(), "listener must start without the speech model");
        assert!(*lock(&service.running));
        settings.set("sentenceAudio", json!({ "enabled": false })).unwrap();
        service.settings_changed();
        assert_eq!(service.status().state, State::Off);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_language_records_by_timing_without_the_speech_model() {
        let dir = std::env::temp_dir().join(format!("kimochi-sentence-audio-language-{}", std::process::id()));
        let settings = Arc::new(Settings::load(dir.join("settings.json")));
        settings.set("language", json!("ko")).unwrap();
        settings.set("sentenceAudio", json!({ "enabled": true })).unwrap();
        let fetched = Arc::new(AtomicU64::new(0));
        let counter = fetched.clone();
        let host = Host {
            runtime: Box::new(|| Err("no runtime in tests".into())),
            // Downloaded already: still not loaded for Korean.
            model_dir: Box::new(|| Some(PathBuf::from("/nonexistent/sensevoice"))),
            fetch_model: Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
            emit: Box::new(|_| {}),
            app: None,
        };
        let service = SentenceAudio::with_host(settings.clone(), host, dir.join("clips"));
        assert!(!service.recognises());
        service.settings_changed();
        for _ in 0..50 {
            if *lock(&service.recogniser) == Recogniser::OtherLanguage {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(*lock(&service.recogniser), Recogniser::OtherLanguage);
        assert_eq!(fetched.load(Ordering::SeqCst), 0, "no Japanese model is fetched for Korean");
        assert!(lock(&service.ears).as_ref().is_some_and(|ears| ears.model.is_none()));
        settings.set("language", json!("ja")).unwrap();
        assert!(service.recognises());
        settings.set("sentenceAudio", json!({ "enabled": false })).unwrap();
        service.settings_changed();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The whole path on this Mac, opt-in, with a fake AnkiConnect: records system audio while two
    /// lines' speech plays (out loud, at half volume), then attaches the first line's audio (and
    /// its word's) to a card. `KIMOCHI_ORT=…/libonnxruntime.dylib KIMOCHI_SPEECH_WAV=a.wav
    /// KIMOCHI_SPEECH_WAV2=b.wav KIMOCHI_SENSEVOICE=<model dir> [KIMOCHI_OUT=clip.mp3]
    /// cargo test --bin kimochi card_gets -- --ignored --nocapture`. Needs Screen Recording for the
    /// terminal on macOS, and on Windows `KIMOCHI_AUDIO_ENDPOINT_LOOPBACK=1` (the test's own player
    /// is Kimochi's child there, which process loopback leaves out).
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn a_card_gets_its_lines_voice_from_system_audio() {
        use crate::reader::ankiconnect::tests::serve;
        let ort_path = std::env::var("KIMOCHI_ORT").expect("KIMOCHI_ORT");
        let wavs = [std::env::var("KIMOCHI_SPEECH_WAV").unwrap(), std::env::var("KIMOCHI_SPEECH_WAV2").unwrap()];
        let model = Some(PathBuf::from(std::env::var("KIMOCHI_SENSEVOICE").expect("KIMOCHI_SENSEVOICE")));
        let dir = std::env::temp_dir().join(format!("kimochi-sentence-audio-e2e-{}", std::process::id()));
        let settings = Arc::new(Settings::load(dir.join("settings.json")));
        settings.set("sentenceAudio", json!({ "enabled": true, "wordField": "WordAudio" })).unwrap();
        let host = Host {
            runtime: Box::new(move || ort::init_from(ort_path.clone()).commit().map(|_| ()).map_err(|e| e.to_string())),
            model_dir: Box::new(move || model.clone()),
            fetch_model: Box::new(|| {}),
            emit: Box::new(|line| eprintln!("line {line:?}")),
            app: None,
        };
        let service = SentenceAudio::with_host(settings, host, dir.join("clips"));
        service.settings_changed();
        for _ in 0..50 {
            if service.recording() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(service.recording(), "{:?}", service.status().state);
        // Let the listener load the model.
        std::thread::sleep(Duration::from_millis(3_000));
        eprintln!("recogniser {:?}", service.status().recogniser);

        let play = |path: &str| {
            let status = if cfg!(target_os = "macos") {
                std::process::Command::new("afplay").args(["-v", "0.3", path]).status()
            } else if cfg!(target_os = "windows") {
                let script = format!("(New-Object Media.SoundPlayer '{path}').PlaySync()");
                std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).status()
            } else {
                std::process::Command::new("pw-play").args(["--volume", "0.5", path]).status()
            };
            assert!(status.unwrap().success());
        };
        let lines = ["今日はいい天気ですね。散歩に行きましょう。", "猫が好きです。"];
        let mut spoken_ms = Vec::new();
        for (i, (text, wav)) in lines.iter().zip(&wavs).enumerate() {
            service.record_line(Line {
                uid: i.to_string(),
                text: text.to_string(),
                ts: now_ms(),
                ocr: false,
                appeared: None,
                scan: None,
            });
            let started = now_ms();
            play(wav);
            spoken_ms.push(now_ms() - started);
            std::thread::sleep(Duration::from_millis(400));
        }

        let (url, seen) = serve(|body| {
            let request: Value = serde_json::from_str(body).unwrap();
            let result = match request["action"].as_str().unwrap() {
                "notesInfo" => json!([{ "noteId": 42, "fields": {
                    "Word": { "value": "天気", "order": 0 },
                    "SentenceAudio": { "value": "", "order": 1 },
                    "WordAudio": { "value": "", "order": 2 }
                } }]),
                "storeMediaFile" => request["params"]["filename"].clone(),
                _ => Value::Null,
            };
            (200, json!({ "result": result, "error": null }).to_string())
        });
        // The extension's card: its sentence field holds the first line, in markup.
        let fields = vec![
            ("Word".to_string(), "天気".to_string()),
            ("Sentence".to_string(), "<b>今日</b>はいい天気ですね。".to_string()),
        ];
        service.clone().attach(Anki { url, key: None }, 42, fields, None, Vec::new()).await;

        let last = service.status().last.unwrap();
        eprintln!("{}", last.message);
        assert!(last.ok, "{}", last.message);
        let requests = seen.lock().unwrap().clone();
        let body = |action: &str| -> Value {
            let raw = requests.iter().find(|r| r.contains(&format!("\"action\":\"{action}\""))).unwrap();
            serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap()
        };
        let stored = body("storeMediaFile");
        let mp3 = base64::engine::general_purpose::STANDARD.decode(stored["params"]["data"].as_str().unwrap()).unwrap();
        if let Ok(out) = std::env::var("KIMOCHI_OUT") {
            std::fs::write(out, &mp3).unwrap();
        }
        let seconds = mp3.len() as f64 * 8.0 / 96_000.0;
        let first_line = spoken_ms[0] / 1000.0;
        eprintln!(
            "clip {seconds:.2}s; the first line played for {first_line:.2}s, the second for {:.2}s",
            spoken_ms[1] / 1000.0
        );
        assert!((seconds - first_line).abs() < 0.8, "clip {seconds:.2}s vs line {first_line:.2}s");
        let updated = body("updateNoteFields");
        let sound = updated["params"]["note"]["fields"]["SentenceAudio"].as_str().unwrap();
        assert_eq!(sound, format!("[sound:{}]", stored["params"]["filename"].as_str().unwrap()));
        assert!(service.lines().iter().any(|l| l.uid == "0" && l.state == "voiced"));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod hooked_integration_tests {
    use super::*;
    #[test]
    fn clean_clip_is_kept_for_cards_and_fallback_cannot_overwrite_it() {
        let dir = std::env::temp_dir().join(format!("kimochi-hook-integration-{}", std::process::id()));
        let host = Host {
            runtime: Box::new(|| Err("no runtime".into())),
            model_dir: Box::new(|| None),
            fetch_model: Box::new(|| {}),
            emit: Box::new(|_| {}),
            app: None,
        };
        let service =
            SentenceAudio::with_host(Arc::new(Settings::load(dir.join("settings.json"))), host, dir.join("clips"));
        let line = Line {
            uid: "hooked".into(),
            text: "\u{4eca}\u{65e5}\u{306f}\u{6674}\u{308c}\u{3067}\u{3059}".into(),
            ts: 1000.,
            ocr: false,
            appeared: None,
            scan: None,
        };
        let clip = kimochi_speech::hooked::HookClip {
            seq: 1,
            stream: 1,
            api: "dsound".into(),
            start: 1000.,
            dur: 1.,
            file: None,
            source: None,
            fmt: None,
            looping: false,
            channel: None,
            rms: None,
        };
        service
            .keep_hooked(&kimochi_speech::hooked::Matched {
                line: line.clone(),
                clip: clip.clone(),
                samples: vec![0.2; 16000],
                sample_rate: 16000,
            })
            .unwrap();
        let ears = service.hear();
        service.keep(
            &ears,
            &Decision { uid: line.uid.clone(), text: line.text.clone(), outcome: Outcome::Silent, provisional: false },
        );
        assert_eq!(service.line_state(&line.uid).unwrap().how.as_deref(), Some("hooked"));
        let made = service.make(&[("Sentence".into(), line.text.clone())], Vec::new(), true).unwrap();
        assert!(!made.mp3.is_empty());
        assert!(!made.matched);
        assert!(made.word.is_none());
        service.settings.set("sentenceAudio", json!({ "clips": 0 })).unwrap();
        service.settings_changed();
        assert!(service.clip(&line.uid).is_none());
        service
            .keep_hooked(&kimochi_speech::hooked::Matched {
                line: line.clone(),
                clip,
                samples: vec![0.2; 16000],
                sample_rate: 16000,
            })
            .unwrap();
        service.keep(
            &ears,
            &Decision {
                uid: "fallback".into(),
                text: "猫".into(),
                outcome: Outcome::Voiced(kimochi_speech::listener::Voice {
                    from_ms: 1000.,
                    to_ms: 2000.,
                    how: kimochi_speech::listener::How::Timed,
                }),
                provisional: false,
            },
        );
        assert_eq!(lock(&service.store).all().count(), 0);
        assert!(service.make(&[("Sentence".into(), line.text)], Vec::new(), false).err().unwrap().contains("disabled"));
        assert!(std::fs::read_dir(dir.join("clips")).unwrap().all(|e| !e
            .unwrap()
            .path()
            .extension()
            .is_some_and(|e| e == "mp3")));
        let _ = std::fs::remove_dir_all(dir);
    }
}
