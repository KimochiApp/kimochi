//! Settings → About → Debug info: everything a remote bug report needs, gathered in one place
//! (COMMANDS.md → Debug info).
//!
//! `debug_report` answers what this copy of Kimochi is and what it believes right now: version
//! and build, OS, CPU, GPU and memory, the displays with their scaling, the capture backend, the
//! OCR and dictionary engines and their downloads, the session, Kimochi's own windows and the
//! last diagnostic events. The About page turns it into Markdown for "Copy debug info"
//! (`ui/debug-report.ts`); `debug_bundle_save` writes that Markdown, the JSON and the tails of
//! the on-disk logs into a zip the reader chooses where to save.
//!
//! Nothing secret leaves: settings are read field by field from a short list rather than
//! dumped, and every value and log line goes through `redact` (tokens, keys, cookies, JWTs, URL
//! query strings, long opaque strings, e-mail addresses, and the user's name in paths).
//!
//! Verbose logging (`debug_verbose_set`): while on, `trace` adds window focus and visibility
//! changes, every scan's outcome and pointer diagnostics to `evidence.jsonl`, and `heartbeat`
//! adds a `vitals` record every few seconds. It stays on across restarts for a day
//! (`verbose-until` in the app data folder), so a report of the computer freezing, where the
//! reader has to force a restart, still has the minutes before it. Each change is announced as
//! `verbose-logging` so open windows start or stop their own diagnostics
//! (`ui/pointer-diagnostics.js`). With it off, nothing here runs or writes.
use crate::state::Shared;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        LazyLock,
    },
};
use tauri::{Emitter, Manager};

/// How much of the end of each log goes in a bundle: an hour or two of verbose `vitals`.
const TAIL_BYTES: u64 = 2 * 1024 * 1024;
/// How long verbose logging stays on, across restarts, once switched on.
const VERBOSE_FOR_MS: u64 = 24 * 60 * 60 * 1000;
/// Where that deadline is kept, in the app data folder; only there while verbose logging is on.
const VERBOSE_FILE: &str = "verbose-until";
/// How often `heartbeat` records `vitals`.
const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(5);
/// The diagnostic events the report itself carries (the bundle has the whole tail).
const RECENT_EVENTS: usize = 40;
/// The logs a bundle includes, when they exist: the diagnostics record (and its rotated copy),
/// Auto OCR's scheduling trace and sync's log.
const LOGS: &[&str] =
    &["evidence.jsonl", "evidence.1.jsonl", "auto-ocr-trace.jsonl", "auto-ocr-trace.1.jsonl", crate::sync_log::FILE];
/// The settings a report names. Never the whole file: it holds account and service tokens.
const SETTINGS: &[&str] = &[
    "language",
    "ocrMode",
    "yomitanSettings.popupType",
    "autoOCRSettings",
    "autoScanSettings",
    "liveOverlayEnabled",
    "excludeOverlayFromCapture",
    "pauseGameWhileReading",
    // Whether the local stats API runs, where (its key is redacted with every secret).
    "statsApi",
    "showGameCursor",
    "hasCompletedOnboarding",
    "gamepadSettings",
    "hotkeys",
    "controllerButtons",
    "controllerMenuItems",
    "serverSettings.mode",
    "interfaceScale",
    "appearance",
    "sentenceAudio.enabled",
    "cardScreenshot.enabled",
    "cardScreenshot.quality",
];

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Whether verbose logging is on (for this run).
pub fn verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

/// Records `value` in the diagnostics log while verbose logging is on.
pub fn trace(app: &tauri::AppHandle, value: Value) {
    if !verbose() {
        return;
    }
    if let Some(service) = app.try_state::<Shared>() {
        crate::record(app, &service, value);
    }
}

static APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();
/// The last value each `trace_changed` key recorded, so a poll only logs what changed.
static LAST: std::sync::Mutex<Option<std::collections::HashMap<&'static str, Value>>> = std::sync::Mutex::new(None);

/// Lets code without an `AppHandle` (capture catalogs, pickers) record verbose diagnostics, and
/// turns verbose logging back on when it was on when Kimochi last stopped, less than a day ago.
pub fn install(app: &tauri::AppHandle) {
    let _ = APP.set(app.clone());
    kimochi_capture::set_diagnostics(record_now);
    // From the Flatpak, other programs' processes are the host's, read through its relay.
    #[cfg(target_os = "linux")]
    kimochi_capture::set_process_exe(|pid| crate::flatpak::procfs::read_link(pid, "exe").ok());
    let Some(file) = verbose_file(app) else { return };
    let Some(until) = std::fs::read_to_string(&file).ok().and_then(|text| text.trim().parse::<u64>().ok()) else {
        return;
    };
    if until > now_ms() {
        VERBOSE.store(true, Ordering::Relaxed);
        start_heartbeat(app, Some(until));
    } else {
        let _ = std::fs::remove_file(file);
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn verbose_file(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
    Some(app.path().app_data_dir().ok()?.join(VERBOSE_FILE))
}

/// How many times each `count` key happened since the last heartbeat.
static COUNTS: std::sync::Mutex<Option<std::collections::BTreeMap<&'static str, u64>>> = std::sync::Mutex::new(None);

/// Counts one `key` event for the next `vitals` record, while verbose logging is on: for things
/// that happen too often to log one by one, like the overlay switching click-through, where a
/// flood is the finding.
pub fn count(key: &'static str) {
    if !verbose() {
        return;
    }
    let mut counts = COUNTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *counts.get_or_insert_with(Default::default).entry(key).or_default() += 1;
}

static HEARTBEAT_STARTED: std::sync::Once = std::sync::Once::new();

/// Starts the `vitals` thread the first time verbose logging is on in this run. It records
/// while verbose logging is on and only sleeps while it is off. `restored` is the deadline when
/// verbose logging came back on from the previous run.
fn start_heartbeat(app: &tauri::AppHandle, restored: Option<u64>) {
    HEARTBEAT_STARTED.call_once(|| {
        let app = app.clone();
        let _ = std::thread::Builder::new().name("kimochi-vitals".into()).spawn(move || heartbeat(&app, restored));
    });
}

fn heartbeat(app: &tauri::AppHandle, mut restored: Option<u64>) {
    let mut sampler = crate::vitals::Sampler::default();
    let mut last: Option<std::time::Instant> = None;
    let mut surges = Surges::default();
    loop {
        // Between beats, memory is checked every second: a leak of a gigabyte a second (#420)
        // fills a machine in the time a few beats take, so its first moments are caught as they
        // happen, in detail (`memory-surge`).
        for _ in 0..HEARTBEAT.as_secs() {
            std::thread::sleep(SURGE_CHECK);
            if verbose() {
                surges.check(app, &mut sampler);
            }
        }
        if !verbose() {
            last = None;
            surges = Surges::default();
            continue;
        }
        if let Some(until) = restored.take() {
            trace(app, json!({ "check": "verbose-logging", "enabled": true, "restored": true, "until": until }));
        }
        let now = std::time::Instant::now();
        let counts = COUNTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take().unwrap_or_default();
        let mut record = json!({
            "check": "vitals",
            // Late by more than a beat: this thread, or the whole machine, stalled.
            "gapMs": last.map(|at| now.duration_since(at).as_millis() as u64),
            "counts": counts,
        });
        if let (Some(object), Value::Object(sample)) = (record.as_object_mut(), sampler.sample()) {
            object.extend(sample);
        }
        last = Some(now);
        trace(app, record);
        // On disk now, not when the kernel gets round to it: a forced restart loses what's cached.
        if let Ok(dir) = app.path().app_data_dir() {
            if let Ok(file) = std::fs::File::open(dir.join("evidence.jsonl")) {
                let _ = file.sync_data();
            }
        }
    }
}

/// How often the heartbeat checks Kimochi's own memory between beats.
const SURGE_CHECK: std::time::Duration = std::time::Duration::from_secs(1);
/// Growth since the last surge record (or since checking began) that makes a `memory-surge`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const SURGE_KB: u64 = 256 * 1024;
/// At most this many `memory-surge` records per run of verbose logging: a runaway leak makes
/// one a second, and the first minute says everything.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const SURGE_LIMIT: u32 = 60;

/// Watches Kimochi's resident memory for sudden growth (#420).
#[derive(Default)]
struct Surges {
    /// The resident size the next surge is measured from, in kB.
    baseline: Option<u64>,
    /// Records made so far.
    made: u32,
}

impl Surges {
    #[cfg(target_os = "linux")]
    fn check(&mut self, app: &tauri::AppHandle, sampler: &mut crate::vitals::Sampler) {
        let Some(rss) = crate::vitals::own_rss_kb() else { return };
        let Some(baseline) = self.baseline else {
            self.baseline = Some(rss);
            return;
        };
        if rss < baseline {
            // Shrinking moves the baseline down, so growth back up counts from the low point.
            self.baseline = Some(rss);
            return;
        }
        if rss - baseline < SURGE_KB || self.made >= SURGE_LIMIT {
            return;
        }
        self.made += 1;
        self.baseline = Some(rss);
        // The events counted since the last beat, without taking them from it.
        let counts = COUNTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or_default();
        let mut record = json!({
            "check": "memory-surge",
            "rssMb": rss / 1024,
            "grewMb": (rss - baseline) / 1024,
            "counts": counts,
        });
        if let (Some(object), Value::Object(detail)) = (record.as_object_mut(), sampler.surge()) {
            object.extend(detail);
        }
        trace(app, record);
    }

    #[cfg(not(target_os = "linux"))]
    fn check(&mut self, _: &tauri::AppHandle, _: &mut crate::vitals::Sampler) {
        let _ = (self.baseline, self.made);
    }
}

/// Records `value` in the diagnostics log from anywhere, verbose logging or not, once
/// [`install`] ran: for rare events a report must always carry, like a library's own errors.
pub fn record_now(value: Value) {
    if let Some(app) = APP.get() {
        if let Some(service) = app.try_state::<Shared>() {
            crate::record(app, &service, value);
        }
    }
}

/// [`trace`] from anywhere, once [`install`] ran.
pub fn trace_now(value: Value) {
    if let Some(app) = APP.get() {
        trace(app, value);
    }
}

/// [`trace_now`], but only when `value` differs from the last one recorded under `key`: for
/// state a poll reads every few hundred milliseconds.
pub fn trace_changed(key: &'static str, value: Value) {
    if !verbose() {
        return;
    }
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let last = last.get_or_insert_with(Default::default);
        if last.get(key) == Some(&value) {
            return;
        }
        last.insert(key, value.clone());
    }
    trace_now(value);
}

/// `debug_verbose_set(enabled?) -> bool`: turns verbose logging on, for a day and across
/// restarts, or off; without `enabled`, only answers whether it is on.
#[tauri::command]
pub fn debug_verbose_set(app: tauri::AppHandle, state: tauri::State<Shared>, enabled: Option<bool>) -> bool {
    let Some(enabled) = enabled else { return verbose() };
    if VERBOSE.swap(enabled, Ordering::Relaxed) != enabled {
        let until = enabled.then(|| now_ms() + VERBOSE_FOR_MS);
        if let Some(file) = verbose_file(&app) {
            let _ = match until {
                Some(until) => std::fs::write(file, until.to_string()),
                None => std::fs::remove_file(file),
            };
        }
        crate::record(&app, &state, json!({ "check": "verbose-logging", "enabled": enabled, "until": until }));
        let _ = app.emit("verbose-logging", enabled);
        if enabled {
            start_heartbeat(&app, None);
        }
    }
    enabled
}

/// `debug_report() -> DebugReport` (COMMANDS.md → Debug info), redacted.
#[tauri::command]
pub async fn debug_report(app: tauri::AppHandle, state: tauri::State<'_, Shared>) -> Result<Value, String> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || collect(&app, &service)).await.map_err(|e| e.to_string())
}

/// `debug_bundle_save(markdown) -> {saved, path?}`: asks where to save, then writes
/// `kimochi-debug-<time>.zip` with `report.md` (the page's Markdown, redacted again here),
/// `report.json` and the tail of each log in `LOGS`. `path` is where it was written: the place
/// chosen, or the user's Downloads (…) when that place is read-only (save_location.rs).
#[tauri::command]
pub async fn debug_bundle_save(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Shared>,
    markdown: String,
) -> Result<Value, String> {
    use tauri_plugin_dialog::DialogExt;
    let service = state.inner().clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Save debug bundle")
        .set_file_name(format!("kimochi-debug-{}.zip", stamp()))
        .add_filter("Zip archive", &["zip"])
        .set_parent(&window);
    // Not the working directory, which for an AppImage is its read-only mount.
    if let Some(dir) = crate::save_location::start_dir(&app) {
        dialog = dialog.set_directory(dir);
    }
    dialog.save_file(move |path| {
        let _ = tx.send(path);
    });
    let Some(path) = rx.await.map_err(|e| format!("native: {e}"))? else {
        return Ok(json!({ "saved": false }));
    };
    let chosen = path.into_path().map_err(|e| format!("native: {e}"))?;
    let path = tauri::async_runtime::spawn_blocking(move || -> Result<std::path::PathBuf, String> {
        let zip = bundle(&app, &service, &markdown)?;
        crate::save_location::write(&app, &chosen, &zip)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(json!({ "saved": true, "path": path.to_string_lossy() }))
}

/// The debug bundle as zip bytes: `report.md` (the page's Markdown, redacted again here),
/// `report.json` and the tail of each log in `LOGS`. Saved by `debug_bundle_save`, sent by
/// `bug_report_send`. Blocking: call it off the async runtime.
pub fn bundle(app: &tauri::AppHandle, service: &Shared, markdown: &str) -> Result<Vec<u8>, String> {
    let report = collect(app, service);
    let mut files = vec![
        ("report.md".to_string(), redact_text(markdown).into_bytes()),
        ("report.json".to_string(), serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?),
    ];
    let directory = crate::data_dir(app)?;
    for name in LOGS {
        if let Some(tail) = log_tail(&directory.join(name), TAIL_BYTES) {
            files.push((format!("logs/{name}"), tail.into_bytes()));
        }
    }
    #[cfg(target_os = "macos")]
    files.extend(crash_reports());
    zip(&files)
}

// ---------------------------------------------------------------- crash reports

/// How many of Kimochi's own crash reports a bundle carries (the newest), and how old they may be.
#[cfg(target_os = "macos")]
const CRASH_REPORTS: usize = 3;
#[cfg(target_os = "macos")]
const CRASH_REPORT_DAYS: u64 = 30;

/// What a crash report keeps: where it crashed and why, the threads' frames and the images they
/// are in (with their UUIDs, which symbolicate a stripped release). Not the machine's identifiers
/// (`crashReporterKey`, `bootSessionUUID`, `sleepWakeUUID`, `userID`) or anything else.
#[cfg(any(target_os = "macos", test))]
const CRASH_HEADER_FIELDS: &[&str] =
    &["app_name", "app_version", "build_version", "os_version", "timestamp", "bug_type"];
#[cfg(any(target_os = "macos", test))]
const CRASH_BODY_FIELDS: &[&str] = &[
    "procName",
    "procPath",
    "cpuType",
    "translated",
    "osVersion",
    "captureTime",
    "uptime",
    "exception",
    "termination",
    "asi",
    "vmRegionInfo",
    "ktriageinfo",
    "lastExceptionBacktrace",
    "faultingThread",
    "threads",
    "usedImages",
];

/// Kimochi's crash reports from the last `CRASH_REPORT_DAYS`, newest first, as
/// `crash-reports/<name>.json`. A crash leaves no error of its own behind (#379: choosing a
/// game's window crashed with `EXC_BAD_ACCESS` every time), and the report macOS writes says
/// where it happened, even in a stripped release.
#[cfg(target_os = "macos")]
fn crash_reports() -> Vec<(String, Vec<u8>)> {
    let Some(home) = std::env::var_os("HOME") else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(Path::new(&home).join("Library/Logs/DiagnosticReports")) else {
        return Vec::new();
    };
    let oldest = std::time::SystemTime::now() - std::time::Duration::from_secs(CRASH_REPORT_DAYS * 24 * 60 * 60);
    let mut found: Vec<_> = entries
        .flatten()
        .filter(|entry| is_own_crash_report(&entry.file_name().to_string_lossy()))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .filter(|(modified, _)| *modified >= oldest)
        .collect();
    found.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    found
        .into_iter()
        .take(CRASH_REPORTS)
        .filter_map(|(_, path)| {
            let text = std::fs::read_to_string(&path).ok()?;
            let summary = crash_summary(&text)?;
            let stem = path.file_stem()?.to_string_lossy().into_owned();
            Some((format!("crash-reports/{stem}.json"), serde_json::to_vec_pretty(&summary).ok()?))
        })
        .collect()
}

/// `kimochi-<time>.ips`: the app's own process (and its game pause guard, the same binary), not a
/// test binary that happens to start with the name.
#[cfg(any(target_os = "macos", test))]
fn is_own_crash_report(name: &str) -> bool {
    name.starts_with("kimochi-") && name.ends_with(".ips")
}

/// A macOS crash report (`.ips`: a JSON header line, then the report as JSON) cut down to
/// `CRASH_HEADER_FIELDS` and `CRASH_BODY_FIELDS`, with the user's name taken out of its paths.
/// Not `redact`: its long-opaque-string rule would take the image UUIDs symbolication needs.
#[cfg(any(target_os = "macos", test))]
fn crash_summary(text: &str) -> Option<Value> {
    let (header, body) = text.split_once('\n')?;
    let header: Value = serde_json::from_str(header).ok()?;
    let body: Value = serde_json::from_str(body).ok()?;
    let pick = |from: &Value, fields: &[&str]| -> Value {
        fields.iter().filter_map(|key| Some(((*key).to_string(), from.get(key)?.clone()))).collect::<Map<_, _>>().into()
    };
    let mut summary = json!({ "header": pick(&header, CRASH_HEADER_FIELDS), "report": pick(&body, CRASH_BODY_FIELDS) });
    redact_user_paths(&mut summary);
    Some(summary)
}

#[cfg(any(target_os = "macos", test))]
static USER_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)([A-Z]:[\\/]+Users[\\/]+|/Users/|/home/)[^\\/\s:]+").expect("user path pattern"));

#[cfg(any(target_os = "macos", test))]
fn redact_user_paths(value: &mut Value) {
    match value {
        Value::Object(map) => map.values_mut().for_each(redact_user_paths),
        Value::Array(items) => items.iter_mut().for_each(redact_user_paths),
        Value::String(text) if USER_PATH.is_match(text) => *text = USER_PATH.replace_all(text, "$1<user>").into_owned(),
        _ => {}
    }
}

// ---------------------------------------------------------------- the report

fn collect(app: &tauri::AppHandle, service: &Shared) -> Value {
    let capabilities = crate::capabilities_value(app, service);
    let settings = {
        let mut picked = Map::new();
        for key in SETTINGS {
            if let Ok(Some(value)) = service.settings.get(key) {
                picked.insert((*key).to_string(), value);
            }
        }
        Value::Object(picked)
    };
    let dictionary = json!({
        "selected": crate::extensions::dictionary_engine(&service.settings),
        "downloads": crate::extension_store::IDS
            .iter()
            .filter_map(|id| crate::extension_store::status(app, id))
            .collect::<Vec<_>>(),
    });
    let models = [crate::model_store::Engine::Meiki, crate::model_store::Engine::Manga]
        .into_iter()
        .map(|engine| crate::model_store::status(app, engine))
        .collect::<Vec<_>>();
    let (session, recent) = {
        let view = service.view.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let source = service.selection.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let session = json!({
            // The kind of source only (`window:…`, `screen:…`): a window's name can be anything.
            "sourceKind": source.as_deref().map(|id| id.split(':').next().unwrap_or("")),
            "sourceFocus": view.source_focus,
            "autoOcr": view.auto_ocr,
            "scanning": view.scanning,
            "status": view.status,
            "overlayVisible": view.overlay_visible,
            "textOverlayVisible": view.text_overlay_visible,
            "overlayThrottled": view.overlay_throttled,
            "frontmostApp": view.frontmost_app,
        });
        let skip = view.logs.len().saturating_sub(RECENT_EVENTS);
        (session, view.logs.iter().skip(skip).cloned().collect::<Vec<_>>())
    };
    let mut report = json!({
        "generatedAt": now_rfc3339(),
        "app": {
            "version": app.package_info().version.to_string(),
            // Set by CI; a local build has none.
            "commit": option_env!("GITHUB_SHA").map(|sha| &sha[..sha.len().min(10)]),
            "build": if cfg!(debug_assertions) { "debug" } else { "release" },
            "tauri": tauri::VERSION,
            "webview": tauri::webview_version().ok(),
        },
        "os": {
            "name": capabilities["os"],
            "version": capabilities["osVersion"],
            "arch": capabilities["arch"],
            "session": capabilities["session"],
        },
        "hardware": hardware(),
        "displays": crate::platform::desktop_display_infos(),
        "capture": capture_summary(&capabilities["capture"]),
        "ocr": {
            "selected": settings.get("ocrMode").cloned().unwrap_or(Value::Null),
            "engines": capabilities["ocrEngines"],
            "models": models,
            "cloudAccess": capabilities["cloudAccess"],
        },
        "observer": capabilities["observer"],
        "dictionary": dictionary,
        "session": session,
        "settings": settings,
        "windows": windows(app),
        "input": input_devices(),
        "verboseLogging": verbose(),
        "recentEvents": recent,
    });
    redact(&mut report);
    report
}

/// The pointing devices besides the mouse (Windows: pens, touchscreens and tablets in
/// Windows Ink mode), which reach the webviews as pointers of their own.
#[cfg(target_os = "windows")]
fn input_devices() -> Value {
    crate::platform::pointer_devices()
}
#[cfg(not(target_os = "windows"))]
fn input_devices() -> Value {
    Value::Null
}

/// Kimochi's webview windows: which exist, which are shown, where. Each one is a WebView2 (or
/// WKWebView, WebKitGTK) renderer, which is what a Task Manager count is made of.
fn windows(app: &tauri::AppHandle) -> Vec<Value> {
    let mut windows: Vec<Value> = app
        .webview_windows()
        .into_iter()
        .map(|(label, window)| {
            let position = window.outer_position().ok();
            let size = window.outer_size().ok();
            json!({
                "label": label,
                "visible": window.is_visible().ok(),
                "minimized": window.is_minimized().ok(),
                "focused": window.is_focused().ok(),
                "scale": window.scale_factor().ok(),
                "bounds": position.zip(size).map(|(p, s)| json!({
                    "x": p.x, "y": p.y, "width": s.width, "height": s.height,
                })),
            })
        })
        .collect();
    windows.sort_by(|a, b| a["label"].as_str().cmp(&b["label"].as_str()));
    windows
}

fn hardware() -> Value {
    let probe = hardware::probe();
    json!({
        "cpu": probe.cpu,
        "cores": std::thread::available_parallelism().ok().map(|n| n.get()),
        "memoryBytes": probe.memory,
        "gpus": probe.gpus,
    })
}

#[derive(Default)]
struct Hardware {
    cpu: Option<String>,
    memory: Option<u64>,
    gpus: Vec<String>,
}

#[cfg(target_os = "macos")]
mod hardware {
    use super::Hardware;
    use std::process::Command;

    fn sysctl(name: &str) -> Option<String> {
        let out = Command::new("/usr/sbin/sysctl").args(["-n", name]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !text.is_empty()).then_some(text)
    }

    pub fn probe() -> Hardware {
        let gpus = Command::new("/usr/sbin/system_profiler")
            .args(["SPDisplaysDataType", "-json", "-detailLevel", "mini"])
            .output()
            .ok()
            .and_then(|out| serde_json::from_slice::<serde_json::Value>(&out.stdout).ok())
            .and_then(|value| {
                value["SPDisplaysDataType"].as_array().map(|items| {
                    items.iter().filter_map(|item| item["sppci_model"].as_str().map(str::to_string)).collect()
                })
            })
            .unwrap_or_default();
        Hardware {
            cpu: sysctl("machdep.cpu.brand_string"),
            memory: sysctl("hw.memsize").and_then(|v| v.parse().ok()),
            gpus,
        }
    }
}

#[cfg(target_os = "windows")]
mod hardware {
    use super::Hardware;
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    /// The display adapters' device class.
    const DISPLAY_CLASS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

    fn registry_string(key: &str, value: &str) -> Option<String> {
        let (key, value) = (HSTRING::from(key), HSTRING::from(value));
        let mut size = 0u32;
        unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &key, &value, RRF_RT_REG_SZ, None, None, Some(&mut size)) }
            .ok()
            .ok()?;
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                &key,
                &value,
                RRF_RT_REG_SZ,
                None,
                Some(data.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        let text = String::from_utf16_lossy(&data).trim_end_matches('\0').trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    pub fn probe() -> Hardware {
        let mut status =
            MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let memory = unsafe { GlobalMemoryStatusEx(&mut status) }.ok().map(|_| status.ullTotalPhys);
        // Adapters are numbered subkeys (0000, 0001, …); a gap ends the list in practice.
        let gpus = (0..16)
            .map(|index| format!(r"{DISPLAY_CLASS}\{index:04}"))
            .filter_map(|key| {
                let name = registry_string(&key, "DriverDesc")?;
                Some(match registry_string(&key, "DriverVersion") {
                    Some(version) => format!("{name} (driver {version})"),
                    None => name,
                })
            })
            .collect();
        Hardware {
            cpu: registry_string(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString"),
            memory,
            gpus,
        }
    }
}

#[cfg(target_os = "linux")]
mod hardware {
    use super::Hardware;

    fn field(text: &str, name: &str) -> Option<String> {
        text.lines()
            .find(|line| line.starts_with(name))
            .and_then(|line| line.split_once(':'))
            .map(|(_, value)| value.trim().to_string())
    }

    pub fn probe() -> Hardware {
        let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let memory = field(&meminfo, "MemTotal")
            .and_then(|value| value.trim_end_matches("kB").trim().parse::<u64>().ok())
            .map(|kb| kb * 1024);
        let gpus = std::process::Command::new("lspci")
            .output()
            .ok()
            .map(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .filter(|line| {
                        line.contains("VGA compatible controller")
                            || line.contains("3D controller")
                            || line.contains("Display controller")
                    })
                    .filter_map(|line| line.splitn(3, ':').nth(2).map(|name| name.trim().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        Hardware { cpu: field(&cpuinfo, "model name").or_else(|| field(&cpuinfo, "Model")), memory, gpus }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod hardware {
    pub fn probe() -> super::Hardware {
        super::Hardware::default()
    }
}

// ---------------------------------------------------------------- logs

/// The last `limit` bytes of a log, from its first whole line, each line redacted. JSON lines
/// are redacted as values, so a key that names a secret hides it whatever it holds.
fn log_tail(path: &Path, limit: u64) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(limit);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let whole = if start > 0 { text.split_once('\n').map_or("", |(_, rest)| rest) } else { &text };
    let mut out = String::with_capacity(whole.len());
    for line in whole.lines() {
        match serde_json::from_str::<Value>(line) {
            Ok(mut value) => {
                redact(&mut value);
                out.push_str(&value.to_string());
            }
            Err(_) => out.push_str(&redact_text(line)),
        }
        out.push('\n');
    }
    Some(out)
}

// ---------------------------------------------------------------- redaction

/// A key whose value is a secret whatever it looks like.
fn secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase().replace(['-', '_'], "");
    const WORDS: &[&str] = &[
        "token",
        "secret",
        "password",
        "passwd",
        "apikey",
        "authorization",
        "cookie",
        "credential",
        "privatekey",
        "sessionid",
        "jwt",
        "bearer",
        "signature",
    ];
    WORDS.iter().any(|word| key.contains(word)) || key == "key" || key == "auth" || key.ends_with("key")
}

/// Redacts a report or a log record in place: secret keys' values, and every string.
fn capture_summary(capture: &Value) -> Value {
    json!({
        "permission": capture["authorization"],
        "windowCapture": capture["windowCapture"],
        "excludesOwnWindows": capture["excludesOwnWindows"],
    })
}

pub fn redact(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if secret_key(key) && !item.is_null() && !item.is_boolean() {
                    *item = Value::String("[redacted]".into());
                } else {
                    redact(item);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::String(text) => *text = redact_text(text),
        _ => {}
    }
}

static PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]+", "Bearer [redacted]"),
        (r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}", "[redacted-jwt]"),
        // A URL's query often carries a token or a signed key: keep where it went, not what.
        (r#"((?:https?|kimochi|wss?)://[^\s?#"'<>]+)\?[^\s#"'<>]*"#, "$1?[redacted]"),
        (
            r#"(?i)\b(access_token|refresh_token|id_token|token|api[_-]?key|apikey|secret|password|key)=[^&\s"']+"#,
            "$1=[redacted]",
        ),
        (r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}", "[email]"),
        // The user's name in a path.
        (r"(?i)([A-Z]:[\\/]+Users[\\/]+|/Users/|/home/)[^\\/\s:]+", "$1<user>"),
        // Long opaque strings: keys, tokens, base64 blobs (32+ characters with a digit in them).
        // `/` is left out so a file path is not taken for one.
        (r"\b[A-Za-z0-9_+=-]*[0-9][A-Za-z0-9_+=-]*", ""),
    ]
    .into_iter()
    .map(|(pattern, replacement)| (Regex::new(pattern).expect("redaction pattern"), replacement))
    .collect()
});

/// Redacts secrets from free text (a log line, an error message, the report's Markdown).
pub fn redact_text(text: &str) -> String {
    let mut out = text.to_string();
    let (opaque, rest) = PATTERNS.split_last().expect("patterns");
    for (pattern, replacement) in rest {
        if pattern.is_match(&out) {
            out = pattern.replace_all(&out, *replacement).into_owned();
        }
    }
    // Opaque strings only when long: a word with a digit in it ("MeikiOCR v2", "x86_64") stays.
    opaque
        .0
        .replace_all(&out, |caps: &regex::Captures| {
            let found = &caps[0];
            if found.len() >= 32 {
                "[redacted]".to_string()
            } else {
                found.to_string()
            }
        })
        .into_owned()
}

// ---------------------------------------------------------------- zip

/// A zip of `files` (deflated; no ZIP64, so each must be under 4 GiB, which a bundle is).
fn zip(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    use flate2::{write::DeflateEncoder, Compression};
    let (time, date) = dos_time();
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).map_err(|e| e.to_string())?;
        let compressed = encoder.finish().map_err(|e| e.to_string())?;
        let crc = crc32fast::hash(data);
        let offset = u32::try_from(out.len()).map_err(|_| "bundle too large")?;
        let name = name.as_bytes();
        let fields = |buf: &mut Vec<u8>| {
            buf.extend_from_slice(&8u16.to_le_bytes()); // deflate
            buf.extend_from_slice(&time.to_le_bytes());
            buf.extend_from_slice(&date.to_le_bytes());
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(name.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes()); // extra field
        };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
        fields(&mut out);
        out.extend_from_slice(name);
        out.extend_from_slice(&compressed);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        fields(&mut central);
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        central.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let start = out.len() as u32;
    let count = files.len() as u16;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

/// In UTC (the time crate's local offset is not enabled here); the report says so.
fn now() -> time::OffsetDateTime {
    time::OffsetDateTime::now_utc()
}

fn now_rfc3339() -> String {
    now().format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

/// `20261027-1742` (UTC), for the bundle's file name.
fn stamp() -> String {
    let t = now();
    format!("{:04}{:02}{:02}-{:02}{:02}", t.year(), u8::from(t.month()), t.day(), t.hour(), t.minute())
}

fn dos_time() -> (u16, u16) {
    let t = now();
    let time = (u16::from(t.hour()) << 11) | (u16::from(t.minute()) << 5) | (u16::from(t.second()) / 2);
    let year = (t.year() - 1980).clamp(0, 127) as u16;
    let date = (year << 9) | (u16::from(u8::from(t.month())) << 5) | u16::from(t.day());
    (time, date)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_survives_redaction_but_authorization_does_not() {
        let mut report = json!({
            "capture": capture_summary(&json!({"authorization": "granted", "windowCapture": true})),
            "authorization": "Bearer private-token",
        });
        redact(&mut report);
        assert_eq!(report["capture"]["permission"], "granted");
        assert_eq!(report["authorization"], "[redacted]");
    }

    #[test]
    fn secret_keys_are_hidden_whatever_they_hold() {
        let mut value = json!({
            "check": "account",
            "accessToken": "abc",
            "nested": [{ "apiKey": "x", "authorization": "Basic Zm9v", "enabled": true }],
            "settings": { "ankiConnectKey": "k", "signedIn": true },
            "monkey": null,
        });
        redact(&mut value);
        assert_eq!(value["accessToken"], "[redacted]");
        assert_eq!(value["nested"][0]["apiKey"], "[redacted]");
        assert_eq!(value["nested"][0]["authorization"], "[redacted]");
        assert_eq!(value["nested"][0]["enabled"], true);
        assert_eq!(value["settings"]["ankiConnectKey"], "[redacted]");
        assert_eq!(value["check"], "account");
        assert_eq!(value["monkey"], Value::Null);
    }

    #[test]
    fn free_text_loses_tokens_queries_addresses_and_user_names() {
        // Generate a synthetic provider token instead of storing a live-key-shaped literal.
        let stripe = ["sk", "live", &"a1".repeat(12)].join("_");
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        let text = format!(
            "GET https://kimochiapp.com/api/ocr?token=s3cr3t&x=1 failed; Authorization: Bearer abc.def-123 \
             {jwt} mail hamish@example.com at C:\\Users\\Nadekai\\AppData\\Roaming and /Users/hamstu/Library \
             key=deadbeef {stripe}"
        );
        let out = redact_text(&text);
        assert!(out.contains("https://kimochiapp.com/api/ocr?[redacted]"), "{out}");
        assert!(out.contains("Bearer [redacted]"), "{out}");
        assert!(out.contains("[redacted-jwt]"), "{out}");
        assert!(out.contains("[email]"), "{out}");
        assert!(out.contains(r"C:\Users\<user>\AppData"), "{out}");
        assert!(out.contains("/Users/<user>/Library"), "{out}");
        assert!(out.contains("key=[redacted]"), "{out}");
        for secret in ["s3cr3t", "abc.def-123", "hamish@", "Nadekai", "hamstu", "deadbeef", "sk_live"] {
            assert!(!out.contains(secret), "{secret} leaked: {out}");
        }
    }

    #[test]
    fn ordinary_words_and_versions_survive() {
        let text = "MeikiOCR 0.3.1 on x86_64, Windows 10.0.26100, WebView2 131.0.2903.70, 1920×1080 @150%";
        assert_eq!(redact_text(text), text);
    }

    #[test]
    fn a_tail_starts_at_a_whole_line_and_is_redacted() {
        let dir = std::env::temp_dir().join(format!("kimochi-debug-tail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("evidence.jsonl");
        let mut body = String::new();
        for i in 0..50 {
            body.push_str(&format!("{{\"check\":\"line\",\"i\":{i},\"token\":\"t{i}\"}}\n"));
        }
        body.push_str("not json: Bearer xyz\n");
        std::fs::write(&path, &body).unwrap();
        let tail = log_tail(&path, 200).unwrap();
        let first = tail.lines().next().unwrap();
        assert!(first.starts_with('{') || first.starts_with("not json"), "{first}");
        assert!(tail.contains("\"token\":\"[redacted]\""), "{tail}");
        assert!(tail.ends_with("not json: Bearer [redacted]\n"), "{tail}");
        assert!(!tail.contains("\"t49\""));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_crash_report_keeps_where_it_crashed_and_loses_who_it_was() {
        let header = r#"{"app_name":"kimochi","app_version":"1.3.0","os_version":"macOS 14.7.6 (23H626)","bug_type":"309","incident_id":"8F2D21E3-1806-4547-A9D1-FFE7D8501B97"}"#;
        let body = r#"{
          "procName":"kimochi","procPath":"/Users/alice/Applications/Kimochi.app/Contents/MacOS/kimochi",
          "crashReporterKey":"D3B8E1E0-0000-1111-2222-333344445555","userID":501,
          "exception":{"type":"EXC_BAD_ACCESS","signal":"SIGSEGV","subtype":"KERN_INVALID_ADDRESS at 0x0000000000000010"},
          "faultingThread":7,
          "threads":[{"id":1,"frames":[{"imageOffset":1234,"imageIndex":0}]}],
          "usedImages":[{"uuid":"1100520b-a788-307c-ae24-fc44c746d39b","name":"kimochi","path":"/Users/alice/Applications/Kimochi.app/Contents/MacOS/kimochi","base":4294967296}]
        }"#;
        let summary = crash_summary(&format!("{header}\n{body}")).unwrap();
        let text = summary.to_string();
        assert_eq!(summary["report"]["exception"]["type"], "EXC_BAD_ACCESS");
        assert_eq!(summary["report"]["faultingThread"], 7);
        assert_eq!(summary["header"]["os_version"], "macOS 14.7.6 (23H626)");
        assert!(text.contains("1100520b-a788-307c-ae24-fc44c746d39b"), "image UUIDs symbolicate the report");
        assert!(text.contains("/Users/<user>/Applications/Kimochi.app"));
        assert!(!text.contains("alice"));
        assert!(!text.contains("crashReporterKey") && !text.contains("incident_id") && !text.contains("userID"));
        assert!(crash_summary("not a report").is_none());
    }

    #[test]
    fn only_kimochis_own_crash_reports_are_taken() {
        assert!(is_own_crash_report("kimochi-2026-12-09-101112.ips"));
        assert!(!is_own_crash_report("kimochi_capture-2249d8c8fefa698a-2026-12-09-104033.ips"));
        assert!(!is_own_crash_report("Steam-2026-12-09-101112.ips"));
        assert!(!is_own_crash_report("kimochi-2026-12-09-101112.diag"));
    }

    #[test]
    fn the_bundle_is_a_zip_the_engine_reader_accepts() {
        let files = vec![
            ("report.md".to_string(), b"# Kimochi debug info\n".repeat(50)),
            ("logs/evidence.jsonl".to_string(), b"{}\n".to_vec()),
        ];
        let bytes = zip(&files).unwrap();
        let entries = crate::extension_store::zip_entries(&bytes).unwrap();
        let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["report.md", "logs/evidence.jsonl"]);
    }
}
