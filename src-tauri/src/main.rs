// A release build on Windows is a GUI app: no console window behind it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// settings.rs `defaults()` is one `json!` literal of every setting, past the default 128 levels
// of macro expansion `serde_json::json!` takes for it.
#![recursion_limit = "256"]
mod boot;
mod boot_log;
mod browser_bridge;
mod cli;
mod evidence;
mod reader;
use base64::Engine;
use capture_unavailable::UnavailableBackend;

mod account;
mod actions;
mod activity;
mod anki_cards;
mod app_location;
mod bug_report;
mod capture_unavailable;
mod card_tags;
mod chrome_storage;
mod cloud;
mod compact;
mod cover;
mod debug_report;
mod dictionary_runtime;
mod dictionary_switch;
mod download_mirror;
mod elevation;
mod engine_probe;
mod extension_store;
mod extensions;
mod flatpak;
mod game_cursor;
mod game_pause;
mod gamepad;
mod google_lens;
mod history_merge;
mod hotkeys;
mod incremental;
mod language;
mod letterbox;
#[cfg(target_os = "macos")]
#[path = "platform/macos/livetext.rs"]
mod livetext;
mod log_lines;
mod loopback;
mod manga_ocr;
mod meiki_ocr;
mod model_store;
mod mouse_buttons;
mod native_log;
mod ocr_resize;
mod ocr_result;
#[cfg(target_os = "windows")]
#[path = "platform/windows/oneocr.rs"]
mod oneocr;
mod panels;
mod platform;
mod pp_ocr;
mod profile;
mod reading_history;
mod relay_link;
mod relay_ws;
mod save_location;
mod scan_trace;
mod screen_ai;
mod screenshots;
mod sentence_audio;
mod settings;
mod sources;
mod startup_failure;
mod state;
mod stats_api;
mod stats_store;
mod steam_library;
mod surface;
mod sync;
mod sync_core;
mod sync_log;
mod text_hook;
mod text_observer;
mod texthooker;
mod tray;
mod updater;
mod vitals;
mod vocr;
mod webview_scale;
mod window_content;

use kimochi_capture::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use settings::Settings;
use state::{
    classify_pointer, dismissed, source_focus, Image, Modifiers, PointerHistory, Region, Service, Shared, SourceFocus,
    View,
};
use std::{
    collections::HashMap,
    sync::{atomic::AtomicBool, atomic::Ordering, Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager, State};

type Reply<T> = std::result::Result<T, String>;

/// The POC's preference shape, retained so its existing UI keeps working. It is a
/// typed view over the generic settings store, not a second source of truth.
#[derive(Clone, Serialize, Deserialize)]
struct Prefs {
    endpoint: String,
    source: Option<Value>,
    crop: Option<Crop>,
    controller_pin: bool,
    log_pin: bool,
}

fn err(e: CaptureError) -> String {
    sources::err(e)
}

/// Settings-backed store for the xdg-desktop-portal ScreenCast restore token.
struct PortalTokens(Arc<Settings>);

const PORTAL_TOKEN_KEY: &str = "capture.portalRestoreToken";
/// The screen Quick Shot last shared through the portal, restored for the next one without the dialog.
const QUICK_SHOT_TOKEN_KEY: &str = "capture.quickShotRestoreToken";
/// The reader's portal session while Quick Shot borrows the portal for a screen (its restore token).
static BORROWED_PORTAL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

impl kimochi_capture::TokenStore for PortalTokens {
    fn get(&self) -> Option<String> {
        Some(self.0.get_or::<String>(PORTAL_TOKEN_KEY, String::new())).filter(|t| !t.is_empty())
    }

    fn set(&self, token: Option<&str>) {
        let _ = self.0.set(PORTAL_TOKEN_KEY, token.map_or(Value::Null, |t| json!(t)));
    }
}

fn path(app: &tauri::AppHandle, name: &str) -> Reply<std::path::PathBuf> {
    let d = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d.join(name))
}

/// The app data directory, created if needed.
fn data_dir(app: &tauri::AppHandle) -> Reply<std::path::PathBuf> {
    let d = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

#[tauri::command]
fn reader_settings_patch(app: tauri::AppHandle, state: State<Shared>, patch: Value) -> Reply<()> {
    let mut patch = patch.as_object().ok_or("invalid: expected settings object")?.clone();
    // Dictionary settings are authoritative; legacy reader presets cannot replace them.
    patch.remove("yomitanApiUrl");
    patch.remove("dictionaryMode");
    let value = state.settings.update_path(&["superTexthooker"], |old| {
        let mut value = old.and_then(Value::as_object).cloned().unwrap_or_default();
        value.remove("yomitanApiUrl");
        value.remove("dictionaryMode");
        value.extend(patch.clone());
        Value::Object(value)
    })?;
    app.emit("settings:changed", json!({"key":"superTexthooker", "value":value})).map_err(|e| e.to_string())?;
    sync::local_changed();
    browser_bridge::on_setting("superTexthooker");
    if let Some(pinned) = patch.get("alwaysOnTop").and_then(Value::as_bool) {
        panels::act_existing(&app, &state.settings, panels::MAIN, if pinned { "pin" } else { "unpin" }, None)?;
    }
    Ok(())
}

#[tauri::command]
fn reader_notebook_ack(app: tauri::AppHandle, state: State<Shared>, request_id: String) -> Reply<bool> {
    let matched = acknowledge_notebook_request(&state.settings, &request_id)?;
    if matched {
        app.emit("settings:changed", json!({"key":"notebookEditRequest", "value": Value::Null}))
            .map_err(|e| e.to_string())?;
    }
    Ok(matched)
}

fn acknowledge_notebook_request(settings: &Settings, request_id: &str) -> Reply<bool> {
    let mut matched = false;
    settings.update_path(&["notebookEditRequest"], |stored| {
        if stored.and_then(|value| value.get("requestId")).and_then(Value::as_str) == Some(request_id) {
            matched = true;
            Value::Null
        } else {
            stored.cloned().unwrap_or(Value::Null)
        }
    })?;
    Ok(matched)
}

// ---------------------------------------------------------------- settings

#[tauri::command]
fn settings_get(state: State<Shared>, key: String) -> Reply<Option<Value>> {
    state.settings.get(&key)
}

#[tauri::command]
fn settings_set(app: tauri::AppHandle, state: State<Shared>, key: String, value: Value) -> Reply<()> {
    apply_setting(&app, &state.settings, &key, value)
}

/// One settings write as a window makes it: stored, announced (`settings:changed`), its side
/// effects set in motion, and Sync told. Shared with the command line (cli/server.rs).
pub(crate) fn apply_setting(app: &tauri::AppHandle, settings: &Arc<Settings>, key: &str, value: Value) -> Reply<()> {
    settings.set(key, value.clone())?;
    let changed = changed_settings(settings, key, value);
    for (key, value) in &changed {
        let _ = app.emit("settings:changed", json!({ "key": key, "value": value }));
    }
    // The whole setting, last: side effects match top-level keys (`sentenceAudio`, `appearance`).
    if let Some((key, value)) = changed.last() {
        setting_side_effects(app, settings, key, value);
    }
    sync::local_changed();
    Ok(())
}

/// What `settings:changed` announces for a write of `key`. A dotted key (`kimochi settings set
/// overlayStyle.appearance light`, Settings → Browser's `browserExtension.enabled`) changes part
/// of a top-level setting: it is announced as written, for a window that follows that very key,
/// and then as the whole top-level setting, which is what most windows follow
/// (`key === 'overlayStyle'`), as Sync announces its writes.
fn changed_settings(settings: &Settings, key: &str, value: Value) -> Vec<(String, Value)> {
    let mut changed = vec![(key.to_owned(), value)];
    if let Some((top, _)) = key.split_once('.') {
        let whole = settings.get(top).ok().flatten().unwrap_or(Value::Null);
        changed.push((top.to_owned(), whole));
    }
    changed
}

/// What a settings write sets in motion beyond `settings:changed`: shared by `settings_set` and
/// by Sync putting another computer's preferences (or another account's) in place.
pub(crate) fn setting_side_effects(app: &tauri::AppHandle, settings: &Arc<Settings>, key: &str, value: &Value) {
    browser_bridge::on_setting(key);
    if key.starts_with("texthookerSettings") {
        if let Some(texthooker) = app.try_state::<Arc<texthooker::Texthooker>>() {
            texthooker.settings_changed();
        }
    }
    // A game's Line delay, or the default's, applies to a game hooked now.
    if key.starts_with("textHookerDefaults") || key.starts_with("textHookerGames") {
        text_hook::settings_changed();
    }
    // Text hooking turned on or off (the Log's input): the voice hook follows it.
    if key == "superTexthooker" {
        text_hook::refresh_voice_hook();
    }
    if key.starts_with(stats_api::SETTING) {
        if let Some(api) = app.try_state::<Arc<stats_api::StatsApi>>() {
            api.settings_changed();
        }
    }
    if key == "sentenceAudio" {
        if let Some(service) = app.try_state::<Arc<sentence_audio::SentenceAudio>>() {
            service.settings_changed();
        }
    }
    if key == screenshots::KEY {
        if let Some(service) = app.try_state::<Arc<screenshots::Screenshots>>() {
            service.settings_changed();
        }
    }
    if key.starts_with("hotkeys") {
        hotkeys::apply(app, settings);
    }
    if key == "appearance" {
        apply_appearance(app, Some(value));
    }
    // Pinning over full-screen games turned on or off: the watch reports the source again, so a
    // game already full screen is pinned over, or let go, now rather than at its next change.
    if key == compact::PIN_OVER_FULLSCREEN {
        WATCH_ASKED.fetch_add(1, Ordering::Relaxed);
    }
    if key == game_pause::SETTING {
        game_pause::send(game_pause::Input::SetEnabled(value.as_bool().unwrap_or(false)));
    }
    if key == settings::EXCLUDE_FROM_CAPTURE {
        apply_capture_exclusion(app, settings);
    }
    // Choosing a local engine whose models are missing starts their download (the pickers
    // only save that choice after the user confirms the download).
    if key == "ocrMode" {
        if let Some(mode) = value.as_str() {
            model_store::on_engine_selected(app, mode);
            remember_engine(app, settings, &language::current(settings).code, mode);
            // Set to an engine that cannot read the language (`kimochi settings set`, Sync, a
            // hand-edited file; the pickers never offer one): the language's engine instead.
            if !language::engine_supports(mode, &language::current(settings).code) {
                repick_engine(app, settings);
            }
        }
        manga_ocr::prewarm(app);
        release_scan_engines(app);
    }
    if key == "language" {
        follow_language(app, settings, false);
        // A hooked game's ANSI text is read in the new language's code page.
        text_hook::language_changed();
        // 10ten reads Japanese only, Hachidori the languages it has packs for: the reader windows
        // move to the engine the new language has (`extensions::selected_engine`), and back.
        follow_effective_engine(app);
    }
}

/// The scan engine last used for each language (`{code: ocrMode}`, a machine key), so that
/// switching back to a language brings its engine back.
const OCR_MODE_BY_LANGUAGE: &str = "ocrModeByLanguage";

/// The language the app was last reading, to know which language a change of `language` leaves.
static LANGUAGE_IN_USE: Mutex<Option<String>> = Mutex::new(None);

/// Record `engine` as the one used for `language` (when it can read it), announced like any write.
fn remember_engine(app: &tauri::AppHandle, settings: &Arc<Settings>, language: &str, engine: &str) {
    if !language::engine_supports(engine, language)
        || settings.get_path(&[OCR_MODE_BY_LANGUAGE, language]).ok().flatten() == Some(json!(engine))
    {
        return;
    }
    if settings.set_path(&[OCR_MODE_BY_LANGUAGE, language], json!(engine)).is_ok() {
        let value = settings.get_path(&[OCR_MODE_BY_LANGUAGE]).ok().flatten().unwrap_or(Value::Null);
        let _ = app.emit("settings:changed", json!({ "key": OCR_MODE_BY_LANGUAGE, "value": value }));
    }
}

/// The scan engine follows the language: after a change of `language` (Settings, the welcome
/// flow, Sync, an account switch), the engine last used for the new language comes back, and an
/// engine that cannot read it is replaced by the first usable one that can
/// (`language::engine_for`); at `startup`, only the second. The change is an ordinary `ocrMode`
/// write, so every window hears it. Japanese is read by every engine, so a Japanese reader's
/// engine never changes here.
fn follow_language(app: &tauri::AppHandle, settings: &Arc<Settings>, startup: bool) {
    let code = language::current(settings).code.clone();
    let previous = LANGUAGE_IN_USE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).replace(code.clone());
    let changed = previous.as_ref().is_some_and(|previous| *previous != code);
    if !startup && !changed {
        return;
    }
    let current = settings.get_or::<String>("ocrMode", "googlelens".into());
    // The engine the language being left was read with, for when it comes back.
    if let Some(previous) = previous.as_deref().filter(|_| changed) {
        remember_engine(app, settings, previous, &current);
    }
    let remembered = if changed {
        settings
            .get_path(&[OCR_MODE_BY_LANGUAGE, code.as_str()])
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_string))
    } else {
        None
    };
    let (app, settings) = (app.clone(), settings.clone());
    // Off the caller's thread: the watcher's lock waits for a read in progress, and the engines'
    // availability may probe them.
    std::thread::spawn(move || {
        let Some(service) = app.try_state::<Shared>().map(|state| state.inner().clone()) else { return };
        // The Live Text watcher reads in the language it was built for.
        if changed {
            service.observer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).close_engine("livetext");
        }
        if remembered.as_deref().is_none_or(|r| r == current) && language::engine_supports(&current, &code) {
            return;
        }
        let capabilities = capabilities_value(&app, &service);
        let usable = |engine: &str| capabilities["ocrEngines"][engine]["available"] == json!(true);
        if let Some(engine) = language::engine_for(&code, &current, remembered.as_deref(), usable) {
            debug_report::trace(
                &app,
                json!({ "check": "ocr-engine-language", "language": code, "from": current, "to": engine }),
            );
            let _ = apply_setting(&app, &settings, "ocrMode", json!(engine));
        }
    });
}

/// The selected engine cannot read the language: the first usable engine that can replaces it
/// (`language::engine_for`, the language's remembered engine first), as an ordinary `ocrMode`
/// write. Nothing usable reads it: the engine stays, and scans say why they fail.
fn repick_engine(app: &tauri::AppHandle, settings: &Arc<Settings>) {
    let (app, settings) = (app.clone(), settings.clone());
    // Off the caller's thread, as in `follow_language`: the engines' availability may probe them.
    std::thread::spawn(move || {
        let Some(service) = app.try_state::<Shared>().map(|state| state.inner().clone()) else { return };
        let code = language::current(&settings).code.clone();
        let current = settings.get_or::<String>("ocrMode", "googlelens".into());
        if language::engine_supports(&current, &code) {
            return;
        }
        let remembered = settings
            .get_path(&[OCR_MODE_BY_LANGUAGE, code.as_str()])
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_string));
        let capabilities = capabilities_value(&app, &service);
        let usable = |engine: &str| capabilities["ocrEngines"][engine]["available"] == json!(true);
        if let Some(engine) = language::engine_for(&code, &current, remembered.as_deref(), usable) {
            debug_report::trace(
                &app,
                json!({ "check": "ocr-engine-language", "language": code, "from": current, "to": engine }),
            );
            let _ = apply_setting(&app, &settings, "ocrMode", json!(engine));
        }
    });
}

/// Whether `engine` is the selected scan engine (`ocrMode`; "local" is MeikiOCR's old name).
pub(crate) fn scans_with(app: &tauri::AppHandle, engine: &str) -> bool {
    app.try_state::<Shared>().is_some_and(|service| {
        let mode = service.settings.get_or::<String>("ocrMode", String::new());
        mode == engine || engine == "meikiocr" && mode == "local"
    })
}

/// Unload the local scan engines the selected one replaced. Each keeps its model in memory once
/// it has scanned (Manga OCR's can pass 2 GB), and choosing another engine never needs it
/// again; choosing it back loads it again on the first scan. PaddleOCR stays while it is what
/// Auto OCR watches with. Off the caller's thread: an unload waits for a scan in progress.
fn release_scan_engines(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if !scans_with(&app, "mangaocr") {
            manga_ocr::unload(&app);
        }
        if !scans_with(&app, "meikiocr") {
            meiki_ocr::unload(&app);
        }
        let watching = app
            .try_state::<Shared>()
            .and_then(|service| service.observer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).watching());
        if !scans_with(&app, "ppocr") && watching != Some("ppocr") {
            pp_ocr::unload(&app);
        }
        if !scans_with(&app, "vocr") {
            vocr::unload(&app);
        }
        // glibc keeps what the engines freed in its arenas; give it back to the system
        // (Manga OCR's own unload already does, for its other callers).
        #[cfg(target_os = "linux")]
        // SAFETY: malloc_trim only returns free heap pages; it touches no live allocation.
        unsafe {
            libc::malloc_trim(0);
        }
    });
}

/// Kimochi's Appearance setting, applied to the app itself rather than to each page: every
/// window's `prefers-color-scheme` then answers with it, so the dictionaries' pop-ups (Yomitan,
/// Hachidori, 10ten, Kimochi's own), which read that, follow Kimochi rather than the system
/// without any change to them. "system" (or no setting) hands the choice back to the OS.
fn apply_appearance(app: &tauri::AppHandle, value: Option<&Value>) {
    let theme = match value.and_then(Value::as_str) {
        Some("light") => Some(tauri::Theme::Light),
        Some("dark") => Some(tauri::Theme::Dark),
        _ => None,
    };
    // On Linux the desktop's scheme is written over Tauri's choice with every new window.
    #[cfg(target_os = "linux")]
    platform::appearance::apply(app, theme);
    #[cfg(not(target_os = "linux"))]
    app.set_theme(theme);
}

#[tauri::command]
fn settings_all(state: State<Shared>) -> Value {
    state.settings.all()
}

// ---------------------------------------------------------------- POC compat

#[tauri::command]
fn preferences(state: State<Shared>) -> Prefs {
    let s = &state.settings;
    Prefs {
        // The resolved endpoint, so the POC UI shows what a scan will actually use.
        endpoint: settings::resolve_endpoint(s),
        source: s.get("lastSelectedSource").ok().flatten(),
        crop: current_crop(&state),
        controller_pin: s.get_or("nativeWindowPinned.controller", true),
        log_pin: s.get_or("nativeWindowPinned.log", true),
    }
}

/// Rules shared by every service URL, whoever configured it: an `http`/`https` scheme,
/// no credentials, and no query string — a query is how an API key ends up in a URL,
/// and nothing here has a reason to put one there.
fn validate_url_basics(raw: &str) -> Reply<reqwest::Url> {
    let url = reqwest::Url::parse(raw).map_err(|_| "invalid: not a URL")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("invalid: use an http:// or https:// URL".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("invalid: remove the credentials from the URL".into());
    }
    if url.query().is_some() {
        return Err("invalid: remove the query string from the URL".into());
    }
    if url.host_str().is_none() {
        return Err("invalid: the URL has no host".into());
    }
    Ok(url)
}

/// The OCR endpoint, which the app will call on its own schedule during auto-OCR.
/// Plain HTTP is confined to loopback so a background scan cannot ship captured pixels
/// across a network in the clear.
fn validate_service_url(raw: &str) -> Reply<reqwest::Url> {
    let url = validate_url_basics(raw)?;
    let loopback = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "::1"));
    if url.scheme() == "http" && !loopback {
        return Err("invalid: use HTTPS, or HTTP on localhost".into());
    }
    Ok(url)
}

/// A dictionary API address the user typed into the Dictionary tab.
///
/// Plain HTTP to any host is allowed here, including a LAN address, which is what the
/// Electron build did. This is the user pointing the app at their own server, not
/// unsolicited outbound browsing: it is reachable only from our own panels, carries no
/// captured pixels, and only ever sends the term being looked up.
fn validate_configured_api_url(raw: &str) -> Reply<reqwest::Url> {
    validate_url_basics(raw)
}

#[tauri::command]
fn save_preferences(app: tauri::AppHandle, state: State<Shared>, prefs: Prefs) -> Reply<()> {
    validate_service_url(&prefs.endpoint).map_err(|e| e.replace("invalid: ", "invalid: OCR endpoint — "))?;
    state.settings.set_many(&[
        (&["endpoint"], json!(prefs.endpoint)),
        (&["nativeWindowPinned", "controller"], json!(prefs.controller_pin)),
        (&["nativeWindowPinned", "log"], json!(prefs.log_pin)),
    ])?;
    if let Some(crop) = prefs.crop {
        if let Some((kind, name, app_name)) = selected_descriptor(&state) {
            let key = state::descriptor_key(&kind, &name, app_name.as_deref());
            let key = state::shaped_crop_key(key, &kind, state.source_fullscreen.load(Ordering::Relaxed));
            state.settings.set_path(&["cropRegions", &key], serde_json::to_value(crop).unwrap())?;
        }
    }
    let _ =
        panels::act_existing(&app, &state.settings, panels::MAIN, if prefs.log_pin { "pin" } else { "unpin" }, None);
    Ok(())
}

fn selected_descriptor(service: &Service) -> Option<(String, String, Option<String>)> {
    let record = service.settings.get("lastSelectedSource").ok().flatten()?;
    Some((
        // Records written before this normalisation may still say "display".
        state::descriptor_type(record.get("type")?.as_str()?).to_string(),
        record.get("name")?.as_str()?.to_string(),
        record.get("appName").and_then(Value::as_str).map(str::to_string),
    ))
}

fn current_crop(service: &Service) -> Option<Crop> {
    let (kind, name, app) = selected_descriptor(service)?;
    sources::saved_crop(service, &kind, &name, app.as_deref())
}

// ---------------------------------------------------------------- view state

// Dispatch IPC on Tauri's worker pool while keeping direct Rust callers synchronous.
#[tauri::command(async)]
fn report(app: tauri::AppHandle, state: State<Shared>, mut value: Value) {
    boot::complete(&mut value);
    record(&app, &state, value);
}

/// Put one diagnostic in the in-memory log *and* on disk.
///
/// Extension diagnostics contain dictionary metadata; OCR/user screen text is never
/// logged by scan, and captured pixels are never logged at all. Native callers use
/// this rather than `Service::log`, which only feeds the Debug panel and so cannot
/// record anything that happens before a window is there to read it.
fn record(app: &tauri::AppHandle, service: &Shared, mut value: Value) {
    if dictionary_runtime::update(&mut value) {
        let _ = app.emit("dictionary-readiness", &value);
    } else if dictionary_runtime::update_profiles(&value) {
        let _ = app.emit("yomitan-profiles", &value);
    }
    // When it happened, for anyone reading the log from a bug report.
    if let Some(object) = value.as_object_mut() {
        object.entry("at").or_insert_with(|| json!(now_ms() as u64));
    }
    service.log(value.clone());
    if let Ok(p) = path(app, "evidence.jsonl") {
        let _ = evidence::append(&p, &value, EVIDENCE_MAX_BYTES);
    }
}

/// Where `evidence.jsonl` is rotated to `evidence.1.jsonl`.
const EVIDENCE_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// `chrome.storage` persistence. No `extension` is Yomitan's `chrome-local.json`; an
/// extension engine id (`[a-z0-9-]{1,32}`) gets its own `chrome-local-<id>.json`. A file that
/// does not parse is set aside and its previous good copy loaded; it is never answered with `{}`
/// (`chrome_storage`).
#[tauri::command]
async fn storage_load(app: tauri::AppHandle, state: State<'_, Shared>, extension: Option<String>) -> Reply<Value> {
    let file = extensions::storage_file(extension.as_deref())?;
    let dir = data_dir(&app)?;
    // A dev build with a store of its own starts from the installed app's settings once; what
    // the list says of dictionaries its store lacks is then reset in its own copy only.
    if extensions::SEPARATE_EXTENSION_STORAGE {
        if let Some(id) = extension.as_deref() {
            let shared = format!("chrome-local-{id}.json");
            let own = dir.join(&file);
            let prev = dir.join(chrome_storage::prev_name(&file));
            if !own.exists() && !prev.exists() && dir.join(&shared).exists() {
                let _ = std::fs::copy(dir.join(&shared), &own);
            }
        }
    }
    let loaded = chrome_storage::load(&dir, &file, now_ms()).inspect_err(|e| {
        record(&app, &state, json!({ "check": "storage-load-failed", "file": file, "error": e }));
    })?;
    if let Some(recovered) = loaded.recovered {
        record(&app, &state, recovered);
    }
    Ok(loaded.value)
}

/// Writes atomically and durably, keeping the replaced version as `<file>.prev`.
/// Runs on a blocking worker thread so disk fsyncs never stall Tauri's IPC/main thread.
#[tauri::command]
async fn storage_save(app: tauri::AppHandle, extension: Option<String>, value: Value) -> Reply<()> {
    let dir = data_dir(&app)?;
    let file = extensions::storage_file(extension.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || chrome_storage::save(&dir, &file, &value))
        .await
        .map_err(|e| format!("native: storage save failed: {e}"))?
}

/// Copies an extension engine's `chrome-local-<id>.json` to `chrome-local-<id>.json.bak-<ms>`
/// and answers the backup's file name; `null` when there is no file to back up. The extension
/// host calls it before resetting metadata that describes data missing from this launch's
/// WebKit store (DICTIONARY_ENGINES.md §5.4.1). An extension id is required: Yomitan's file is
/// never backed up or rewritten by this path. Only the newest `chrome_storage::KEEP_COPIES`
/// backups of a file are kept.
#[tauri::command]
fn storage_backup(app: tauri::AppHandle, state: State<Shared>, extension: String) -> Reply<Option<String>> {
    let name = extensions::backup_file(&extension, now_ms())?;
    let file = extensions::storage_file(Some(&extension))?;
    let made = chrome_storage::backup(&data_dir(&app)?, &file, &name)?;
    if made.is_some() {
        record(&app, &state, json!({ "check": "storage-backup", "extension": extension, "file": name }));
    }
    Ok(made)
}

/// The windows that run a dictionary extension host, in the order a switch reloads them.
const EXTENSION_HOST_WINDOWS: &[&str] = &[OVERLAY, panels::MAIN, "dictionary", POPUP_HOST, "welcome"];

/// Switches the dictionary engine in place: reloads every extension-hosting window that
/// exists, so its document-start scripts run again and read the new engine (the Settings
/// page has already saved `yomitanSettings.popupType` and written the `localStorage`
/// mirror). Windows not built yet need nothing: their prelude reads the store when they
/// are. The Log reloads too; Settings records its route in `sessionStorage` first, so it
/// comes back on Settings → Dictionary (DICTIONARY_ENGINES.md §2.1). Settings is the only
/// caller on a switch, and only once the chosen engine is downloaded: a switch to an engine
/// whose files are missing is refused rather than reloading every window into a dead host.
/// The overlay calls this with `repair` from its startup mirror check, which reloads into the
/// effective engine (possibly none) whatever the setting says.
#[tauri::command]
async fn dictionary_engine_apply(app: tauri::AppHandle, repair: Option<bool>) -> Reply<()> {
    panels::on_main_turn(&app, move |app, turn| {
        let state = app.state::<Shared>();
        let selected = extensions::selected_engine(&state.settings);
        // `none` is the Yomitan API, which has no files to be missing.
        if !repair.unwrap_or(false) && selected != extensions::NONE && !extension_store::is_ready(&selected) {
            return Err(format!("invalid: {selected} is not downloaded"));
        }
        reload_engine_windows(turn, app, &state, &extensions::dictionary_engine(&state.settings))
    })
    .await
}

/// The engine the windows were last built or reloaded for, so a download finishing (or one
/// being removed) that changes the effective engine moves them once, and only then.
static APPLIED_ENGINE: Mutex<Option<String>> = Mutex::new(None);

fn needs_popup_host(engine: &str, exists: bool) -> bool {
    !exists && extension_store::APP_ORIGIN_ENGINES.contains(&engine)
}

/// Builds the hidden `popup-host` WebView window when a Yomitan-hosted engine needs it.
/// Takes `&panels::MainTurn` so window creation never runs inside a synchronous command or event
/// callback (preventing WebView2 deadlocks on Windows). Returns `Ok(true)` if newly built,
/// `Ok(false)` if it already existed.
fn ensure_popup_host(
    _turn: &panels::MainTurn,
    app: &tauri::AppHandle,
    service: &Shared,
    engine: &str,
) -> std::result::Result<bool, Box<dyn std::error::Error>> {
    if !needs_popup_host(engine, app.get_webview_window(POPUP_HOST).is_some()) {
        return Ok(false);
    }
    let store = &service.settings;
    let script = |asset| extensions::init_script(app, POPUP_HOST, asset).map_err(std::io::Error::other);
    let shim = script("/spike/panel-shim.js")?.unwrap_or_default();
    let ext_host = script(extensions::EXT_HOST)?;
    let window_builder =
        tauri::WebviewWindowBuilder::new(app, POPUP_HOST, tauri::WebviewUrl::App("ui/popup-host.html".into()))
            .title("Dictionary")
            // Hidden between pop-ups, and the Log's Yomitan frontend calls into it all the while
            // (`popupFactoryHide`, `…ShowContent`) over a cross-frame port that gives up after 3 s
            // without an acknowledgement. WebKit's default suspends a hidden view (macOS 14+), so
            // after a pause every call timed out and Log lookups stopped (#97).
            .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
            .decorations(false)
            .transparent(true)
            .accept_first_mouse(true)
            .resizable(false)
            .shadow(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .visible(false)
            .inner_size(400., 250.)
            .initialization_script_for_all_frames(platform::platform_prelude())
            .initialization_script_for_all_frames(panels::label_prelude(POPUP_HOST, engine) + &shim);
    let window_builder = match ext_host {
        Some(script) => window_builder.initialization_script_for_all_frames(script),
        None => window_builder,
    };
    #[cfg(target_os = "linux")]
    let window_builder = window_builder.focusable(platform::wayland_overlay_unavailable());
    let window = window_builder.build()?;
    boot::mark("popup-host-built");
    let _ = window.set_content_protected(settings::exclude_from_capture(store));
    // The dictionary is hovered and clicked while the reader stays in their
    // game; a panel is what lets it be used without activating this app.
    make_panel(app, service, &window);
    Ok(true)
}

/// Create the host before reloading its clients. On a later switch keep the window
/// and reload it as before, so no destroy/recreate race can lose the Log's frame band.
fn reload_engine_windows(turn: &panels::MainTurn, app: &tauri::AppHandle, state: &Shared, engine: &str) -> Reply<()> {
    let previous = extension_store::app_origin_engine();
    extension_store::set_app_origin_engine(engine);
    let created = ensure_popup_host(turn, app, state, engine).map_err(|error| {
        extension_store::set_app_origin_engine(previous);
        format!("native: could not build popup host: {error}")
    })?;
    *APPLIED_ENGINE.lock().unwrap_or_else(|p| p.into_inner()) = Some(engine.to_string());
    let engine = engine.to_string();
    let mut reloaded = Vec::new();
    let mut failed = Vec::new();
    for label in EXTENSION_HOST_WINDOWS {
        if *label == POPUP_HOST && created {
            continue;
        }
        let Some(window) = app.get_webview_window(label) else {
            continue;
        };
        // The dictionary window may have left its panel page: Yomitan's host answers an
        // `openOptionsPage` by navigating the top document to `/settings.html`. Reloading
        // that page under a new engine would run it with no `chrome.*` at all, so it is sent
        // back to the panel, which shows the new engine's own page.
        let script = if *label == "dictionary" {
            format!("location.replace(location.origin + '/{}')", panels::PANEL_PAGE)
        } else {
            "location.reload()".to_string()
        };
        match window.eval(&script) {
            Ok(()) => reloaded.push(*label),
            Err(e) => failed.push(json!({ "window": label, "error": e.to_string() })),
        }
    }
    // The engine's extension window (DICTIONARY_ENGINES.md §5.4): any other engine's is
    // closed, this engine's reloads with the rest or, when there is none yet, is created in a
    // later main-thread turn (creating a window from a synchronous command deadlocks
    // WebView2). The overlay's hub also asks for it when it starts, which is idempotent.
    for label in panels::close_extension_windows(app, Some(engine.as_str())) {
        record(
            app,
            state,
            json!({ "check": "extension-window", "engine": engine, "label": label, "action": "closed" }),
        );
    }
    if extensions::IDS.contains(&engine.as_str()) {
        let label = extensions::window_label(&engine);
        if let Some(window) = app.get_webview_window(&label) {
            match window.eval("location.reload()") {
                Ok(()) => {
                    record(
                        app,
                        state,
                        json!({ "check": "extension-window", "engine": engine, "label": label, "action": "reloaded" }),
                    );
                }
                Err(e) => failed.push(json!({ "window": label, "error": e.to_string() })),
            }
        } else {
            let id = engine.clone();
            panels::later(app, move |app, turn| {
                let result = panels::extension_window(turn, app, &id, false);
                let _ = record_extension_window(app, &id, "apply", result);
            });
        }
    }
    record(
        app,
        state,
        json!({ "check": "dictionary-engine-apply", "engine": engine, "reloaded": reloaded, "failed": failed }),
    );
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("native: could not reload {failed:?}"))
    }
}

/// Whether a write of `key` can change the pop-up engine (`yomitanSettings`, whole or dotted).
pub(crate) fn names_dictionary_engine(key: &str) -> bool {
    key == "yomitanSettings" || key.starts_with("yomitanSettings.")
}

/// The pop-up engine was written by something other than a window (`kimochi settings set`):
/// nobody else will apply it, as Settings and onboarding do after their own write, so native
/// does what a choice in Settings does. A chosen engine that is not downloaded starts
/// downloading, as at launch, and the windows run the effective engine meanwhile; the download
/// finishing moves them onto it (`follow_effective_engine`). It is machine-only, so Sync and an
/// account switch never write it.
pub(crate) fn follow_dictionary_setting(app: &tauri::AppHandle) {
    let Some(state) = app.try_state::<Shared>() else { return };
    let chosen = extensions::chosen_engine(&state.settings);
    if extension_store::ensure_selected(app, &chosen) {
        record(app, &state, json!({ "check": "dictionary-engine-download", "engine": chosen, "from": "setting" }));
    }
    follow_effective_engine(app);
}

/// A download finished or an engine was removed: when that changes the engine the windows can
/// run (an engine the user already chose became usable, or the one in use went away), move
/// them to it. The mirror is written first, in the overlay (it shares `localStorage` with every
/// app-origin window and takes precedence over the prelude), so the reload lands on the right
/// host. A download the user started from Settings or onboarding for a different engine changes
/// nothing here: those pages save the choice and apply it themselves once it is ready.
fn follow_effective_engine(app: &tauri::AppHandle) {
    panels::later(app, |app, turn| {
        let Some(state) = app.try_state::<Shared>() else { return };
        let engine = extensions::dictionary_engine(&state.settings);
        let applied = APPLIED_ENGINE.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if applied.as_deref() == Some(engine.as_str()) {
            return;
        }
        if let Some(overlay) = app.get_webview_window(OVERLAY) {
            let key = serde_json::to_string(&engine).unwrap_or_default();
            let _ = overlay.eval(format!("try{{localStorage.setItem('kimochi.dictionaryEngine',{key})}}catch(e){{}}"));
        }
        record(app, &state, json!({ "check": "dictionary-engine-follow", "from": applied, "engine": engine }));
        if let Err(error) = reload_engine_windows(turn, app, &state, &engine) {
            record(app, &state, json!({"check":"dictionary-engine-reload-failed", "engine":engine, "error":error}));
        }
    });
}

/// A background update finished and the engine now serves its new release: when the windows run
/// that engine, they reload onto it, as on a switch (their dictionaries and settings are in the
/// origin's storage, which the reload keeps). Until then they ran the earlier release throughout,
/// so no window ever mixes the two.
fn follow_engine_update(app: &tauri::AppHandle, id: &str) {
    let id = id.to_owned();
    panels::later(app, move |app, turn| {
        let Some(state) = app.try_state::<Shared>() else { return };
        let engine = extensions::dictionary_engine(&state.settings);
        let applied = APPLIED_ENGINE.lock().unwrap_or_else(|p| p.into_inner()).clone();
        record(
            app,
            &state,
            json!({ "check": "dictionary-engine-updated", "engine": id, "effective": engine, "applied": applied }),
        );
        if engine == id && applied.as_deref() == Some(id.as_str()) {
            if let Err(error) = reload_engine_windows(turn, app, &state, &engine) {
                record(app, &state, json!({"check":"dictionary-engine-reload-failed", "engine":engine, "error":error}));
            }
        }
    });
}

/// The dictionary engine as the windows should run it: `selected` (the setting's host engine),
/// `effective` (it, when downloaded; else `none`) and which engines are ready. The overlay mirrors
/// `effective`; Settings and onboarding draw the download states from it.
#[tauri::command]
fn dictionary_engine_effective(state: State<Shared>) -> Value {
    let ready: serde_json::Map<String, Value> =
        extension_store::IDS.iter().map(|id| (id.to_string(), json!(extension_store::is_ready(id)))).collect();
    json!({
        "selected": extensions::selected_engine(&state.settings),
        "chosen": extensions::chosen_engine(&state.settings),
        "effective": extensions::dictionary_engine(&state.settings),
        "ready": ready,
    })
}

#[tauri::command]
fn dictionary_runtime_status(engine: String) -> Value {
    dictionary_runtime::status(&engine)
}

/// Built-in Yomitan's profiles and the active account's link, as the overlay last published them
/// (null before Yomitan has run). Settings → Account shows them.
#[tauri::command]
fn yomitan_profiles() -> Value {
    dictionary_runtime::profiles()
}

/// Makes sure the active extension engine's hidden window exists (DICTIONARY_ENGINES.md
/// §5.4), for the overlay's hub when it starts: native creates it at startup and on a switch,
/// so this is usually `kept`. `reload` (a retry after a failed start) reloads it. Refused for
/// any engine but the active one, so an overlay still running the previous engine cannot
/// bring that engine's window back.
#[tauri::command]
async fn extension_window_ensure(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    engine: String,
    reload: Option<bool>,
) -> Reply<Value> {
    let active = extensions::dictionary_engine(&state.settings);
    if !extensions::IDS.contains(&engine.as_str()) {
        return Err(format!("invalid: {engine:?} is not an extension engine"));
    }
    if engine != active {
        return Err(format!("invalid: {engine} is not the active dictionary engine ({active} is)"));
    }
    let id = engine.clone();
    let result =
        panels::on_main_turn(&app, move |app, turn| panels::extension_window(turn, app, &id, reload.unwrap_or(false)))
            .await;
    let action = record_extension_window(&app, &engine, "ensure", result)?;
    Ok(json!({ "label": extensions::window_label(&engine), "action": action }))
}

/// Records what happened to an extension window (`{check:'extension-window', engine, action}`)
/// and hands the action back.
fn record_extension_window(
    app: &tauri::AppHandle,
    engine: &str,
    cause: &str,
    result: std::result::Result<panels::ExtensionWindowAction, String>,
) -> std::result::Result<&'static str, String> {
    let label = extensions::window_label(engine);
    let (value, out) = match result {
        Ok(action) => (
            json!({ "check": "extension-window", "engine": engine, "label": label, "action": action.as_str(), "cause": cause }),
            Ok(action.as_str()),
        ),
        Err(error) => (
            json!({ "check": "extension-window", "engine": engine, "label": label, "action": "failed", "cause": cause, "error": error }),
            Err(error),
        ),
    };
    eprintln!("kimochi: {value}");
    if let Some(service) = app.try_state::<Shared>() {
        record(app, &service, value);
    }
    out
}

/// Refuses an app command an extension window may not invoke
/// ([`extensions::command_allowed`]), recording each refused command once per launch.
fn refuse_extension_command(app: &tauri::AppHandle, label: &str, command: &str) {
    static REFUSED: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    let first = REFUSED
        .get_or_init(Default::default)
        .lock()
        .map(|mut seen| seen.insert(format!("{label}:{command}")))
        .unwrap_or(false);
    if first {
        let value = json!({ "check": "extension-window-command-refused", "window": label, "command": command });
        eprintln!("kimochi: {value}");
        if let Some(service) = app.try_state::<Shared>() {
            record(app, &service, value);
        }
    }
}

/// The always-present window that owns the Yomitan backend and the OCR text.
const OVERLAY: &str = "overlay";

/// The window the original dictionary popup is rendered in.
///
/// Borderless, transparent and always on top, sized to the popup rather than to a
/// display: the popup is a small floating thing, and a screen-sized invisible window
/// that swallowed clicks whenever its hit regions were wrong would be a much worse
/// failure than a misplaced popup.
const POPUP_HOST: &str = "popup-host";

fn snapshot_value(service: &Service) -> Value {
    let crop = selected_descriptor(service)
        .and_then(|(kind, name, app)| sources::saved_crop(service, &kind, &name, app.as_deref()));
    let anki_crop = sources::current_crop_key(service).and_then(|key| sources::anki_crop_for_key(service, &key));
    // `lastSelectedSource` is a hint for the next launch; the UI shows a source only once it is
    // the live selection. Until `spawn_source_restore` finds the saved window again, or when it
    // is gone, the main window shows its empty "Choose a source" state instead of a stale card.
    let selected = service.selection.lock().unwrap().is_some();
    let source = if selected { saved_selection(service) } else { None };
    let session_source = if selected { session_source(service) } else { None };
    let v = service.view.lock().unwrap();
    json!({
        "revision": v.revision,
        "scan": v.scan,
        "status": v.status,
        "logs": v.logs,
        "interactive": v.interactive,
        "regions": v.regions,
        "sourceFocus": v.source_focus,
        "origin": v.origin,
        "dictionary": v.dictionary,
        "dismiss": v.dismiss,
        "source": source.map(with_source_kind),
        "sessionSource": session_source,
        "crop": crop,
        "cropEnabled": crop.is_some(),
        // The part of the source that goes on Anki cards; null means the whole source.
        "ankiCrop": anki_crop,
        "isScanning": v.scanning,
        "autoOcrEnabled": v.auto_ocr,
        "overlayVisible": v.overlay_visible,
        "textOverlayVisible": v.text_overlay_visible,
        "debugOverlayVisible": v.debug_overlay_visible,
        "overlayThrottled": v.overlay_throttled,
        // Raw and unfiltered: consumers decide what our own windows mean.
        "frontmostApp": v.frontmost_app,
        "action": v.last_action.as_ref().map(|name| json!({"name": name, "seq": v.action_seq})),
    })
}

/// The saved descriptor of the chosen source (`{sourceId, type, name, appName}`).
fn saved_selection(service: &Service) -> Option<Value> {
    service.settings.get("lastSelectedSource").ok().flatten()
}

/// The source the Log files a reading under when that is not the chosen one: in Gaming Mode
/// with the screen chosen, the game being played (`gaming_sources::session_source`).
fn session_source(service: &Service) -> Option<Value> {
    #[cfg(target_os = "linux")]
    {
        let selected = service.selection.lock().unwrap_or_else(|e| e.into_inner()).clone();
        platform::gaming_sources::session_source(selected.as_deref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = service;
        None
    }
}

#[tauri::command]
fn snapshot(state: State<Shared>) -> Value {
    snapshot_value(&state)
}

#[tauri::command]
fn select_source(state: State<Shared>, id: String) {
    let mut selection = state.selection.lock().unwrap();
    if selection.as_ref() != Some(&id) {
        game_pause::send(game_pause::Input::ForceResume("the selection changed".into()));
        let mut v = state.view.lock().unwrap();
        v.scan = None;
        v.regions.clear();
        v.revision += 1;
    }
    *selection = Some(id);
}

#[tauri::command]
fn selected_source(state: State<Shared>) -> Option<String> {
    state.selection.lock().unwrap().clone()
}

/// Publish the calling window's interactive rectangles, replacing its previous set.
///
/// Keyed by the caller rather than global: the overlay owns the words it drew and the
/// popup host owns the dictionary, and a press has to be attributable to one of them.
#[tauri::command]
fn regions(window: tauri::WebviewWindow, state: State<Shared>, rects: Vec<Region>) {
    let usable: Vec<Region> = rects.into_iter().filter(Region::usable).take(2000).collect();
    #[cfg(target_os = "linux")]
    let usable =
        if window.label() == OVERLAY && platform::wayland_overlay_unavailable() && !platform::gnome::shared_overlay() {
            let _ = window.hide();
            Vec::new()
        } else {
            usable
        };
    #[cfg(target_os = "linux")]
    if window.label() == OVERLAY && !platform::gnome::shared_overlay() {
        // Linux overlays start hidden. Map X11 panels as well as native Wayland
        // layers when they publish words or editor regions, and hide empty surfaces.
        let visible = !usable.is_empty()
            // Only the crop editor shows on a hidden overlay, not Read along or the controller menu.
            && (state.view.lock().unwrap().overlay_visible || platform::crop_editing())
            && !platform::capture::suppressed();
        if visible && platform::wayland_overlay_unavailable() {
            // A hide action disables input; restore whole-window input on show.
            let _ = window.set_ignore_cursor_events(false);
        }
        if platform::gamescope::out_of_step(&window, visible) {
            let result = if visible {
                platform::gamescope::show(&window)
            } else {
                platform::capture::mark_hidden();
                platform::gamescope::hide(&window)
            };
            if let Err(error) = result {
                eprintln!("Linux overlay visibility: {error}");
            } else if visible && !platform::wayland_layer_overlay() {
                // GTK can discard a hidden X11 window's requested size on first map.
                // Reapply its already resolved display bounds after showing it.
                let origin = state.view.lock().unwrap().origin;
                if let Some(rect) = origin {
                    if let Err(error) = platform::desktop_place(&window, rect) {
                        eprintln!("Linux overlay placement: {error}");
                    }
                }
            }
        }
    }
    let mut v = state.view.lock().unwrap();
    if usable.is_empty() {
        v.regions.remove(window.label());
    } else {
        v.regions.insert(window.label().to_string(), usable);
    }
}

#[tauri::command]
fn dictionary(state: State<Shared>, open: bool) {
    state.view.lock().unwrap().dictionary = open;
}

/// Where the overlay's text is, in desktop points, whether or not it is drawn. Compared
/// with Kimochi's own window frames (`cover`) so the text can stay up while Kimochi is
/// in front but off it. Only the overlay's own answer counts.
#[tauri::command]
fn overlay_text_boxes(window: tauri::WebviewWindow, rects: Vec<Rect>) {
    if window.label() == OVERLAY {
        cover::set_text(rects);
    }
}

/// The settings key that remembers Auto OCR between launches. Not synced and not swapped with
/// the profile (`profile::MACHINE_KEYS`): like the chosen source, it is this computer's session.
const AUTO_OCR_KEY: &str = "autoOcrEnabled";

/// Auto OCR as the reader left it when Kimochi last ran; off on a first launch.
fn restored_auto_ocr(settings: &Settings) -> bool {
    settings.get_or(AUTO_OCR_KEY, false)
}

/// Apply the overlay's switches to the shared view. Returns Auto OCR's new state when it
/// changed, for the caller to remember once the view is unlocked.
fn apply_view_flags(v: &mut View, flags: HashMap<String, bool>) -> Option<bool> {
    let mut auto_ocr_changed = None;
    for (name, value) in flags {
        match name.as_str() {
            "autoOcrEnabled" => {
                if v.auto_ocr != value {
                    auto_ocr_changed = Some(value);
                }
                v.auto_ocr = value;
            }
            "textOverlayVisible" => v.text_overlay_visible = value,
            "debugOverlayVisible" => v.debug_overlay_visible = value,
            "overlayVisible" => {
                v.overlay_visible = value;
                if !value {
                    game_pause::send(game_pause::Input::ForceResume("the overlay was hidden".into()));
                }
            }
            "overlayThrottled" => v.overlay_throttled = value,
            _ => {}
        }
    }
    auto_ocr_changed
}

#[tauri::command]
fn view_flags(state: State<Shared>, flags: HashMap<String, bool>) {
    let auto_ocr_changed = apply_view_flags(&mut state.view.lock().unwrap(), flags);
    if let Some(enabled) = auto_ocr_changed {
        // Not remembered is not fatal: Auto OCR is still on (or off) for this session.
        if let Err(e) = state.settings.set(AUTO_OCR_KEY, Value::Bool(enabled)) {
            eprintln!("kimochi: could not remember Auto OCR: {e}");
        }
    }
    browser_bridge::on_view_flags();
}

#[tauri::command]
fn clear(state: State<Shared>) {
    let mut v = state.view.lock().unwrap();
    v.revision += 1;
    v.scan = None;
    v.regions.clear();
    drop(v);
    state.images.lock().unwrap().clear();
}

// ---------------------------------------------------------------- windows

#[tauri::command]
fn panel_pointer(window: tauri::WebviewWindow) -> Reply<Option<(f64, f64)>> {
    // Window-local CSS pixels straight from the OS module on every platform (macOS
    // points are CSS pixels; Windows divides by the window's DPI itself), so no desktop
    // conversion applies here.
    platform::panel_pointer(&window)
}

#[tauri::command]
fn panel_cursor(window: tauri::WebviewWindow, kind: String) -> Reply<()> {
    platform::panel_cursor(&window, &kind)
}

// Async, so a panel built on first use is never created inside the IPC callback that asked
// for it (WebView2 deadlocks there). The work itself still runs on the main thread, in a
// loop turn of its own; see `panels::MainTurn`.
#[tauri::command]
async fn panel(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    label: String,
    action: String,
    rect: Option<Rect>,
) -> Reply<Value> {
    #[cfg(target_os = "linux")]
    if platform::capture::suppressed()
        && platform::capture::annotation_window(&label)
        && matches!(action.as_str(), "show" | "show_inactive")
    {
        return Err("busy: annotations are temporarily hidden for capture".into());
    }
    #[cfg(target_os = "linux")]
    if label == OVERLAY
        && platform::wayland_overlay_unavailable()
        && matches!(action.as_str(), "show" | "show_inactive")
    {
        return Err("Native overlay is unavailable on this Wayland compositor".into());
    }
    #[cfg(target_os = "linux")]
    if platform::capture::annotation_window(&label)
        && action == "hide"
        && app.get_webview_window(&label).is_some_and(|w| w.is_visible().unwrap_or(false))
    {
        platform::capture::mark_hidden();
    }
    let settings = state.settings.clone();
    // The title bar's tile / float button on Hyprland, and whether the window floats for it. Asked
    // here, off the main thread (Hyprland can be slow to answer), and only for the title bar: not
    // on every drag or pin.
    #[cfg(target_os = "linux")]
    if matches!(action.as_str(), "inspect" | "float") {
        let title = app.get_webview_window(&label).and_then(|w| w.title().ok()).unwrap_or_default();
        let ask = title.clone();
        let floating = if action == "float" {
            let floats =
                tauri::async_runtime::spawn_blocking(move || platform::hyprland_windows::toggle_floating(&ask))
                    .await
                    .map_err(|e| e.to_string())??;
            Some(floats)
        } else {
            tauri::async_runtime::spawn_blocking(move || platform::hyprland_windows::floating(&ask))
                .await
                .ok()
                .flatten()
        };
        let mut info = panels::act_async(&app, &settings, label, "inspect".into(), rect).await?;
        info["floating"] = json!(floating);
        return Ok(info);
    }
    panels::act_async(&app, &settings, label, action, rect).await
}

/// Start a native window drag. Synchronous on purpose: tao's macOS `drag_window` turns
/// `NSApp.currentEvent` into the drag, and that is only the title-bar mouse-down while
/// this IPC callback is still running. Dragging never creates a window, so it does not
/// need the deferred creation path that `panel` uses.
#[tauri::command]
fn panel_drag(app: tauri::AppHandle, state: State<'_, Shared>, label: String) -> Reply<Value> {
    panels::act_existing(&app, &state.settings, &label, "drag", None)
}

#[tauri::command]
async fn panel_content_height(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    label: String,
    height: f64,
) -> Reply<()> {
    let settings = state.settings.clone();
    panels::set_content_height_async(&app, &settings, label, height).await
}

#[tauri::command]
fn place_overlay(app: tauri::AppHandle, state: State<Shared>, rect: Rect) -> Reply<()> {
    // `rect` and the stored origin are desktop points, the space the cursor poll compares
    // hit regions in.
    platform::desktop_place(&app.get_webview_window(OVERLAY).ok_or("native: overlay missing")?, rect)?;
    state.view.lock().unwrap().origin = Some(rect);
    Ok(())
}

/// niri's global shortcut setup (Settings → Shortcuts & Controls): `status` re-reads whether
/// niri's config includes Kimochi's binds, `append` adds the include line. Linux only.
#[tauri::command]
async fn niri_shortcuts(app: tauri::AppHandle, state: State<'_, Shared>, operation: String) -> Reply<Value> {
    #[cfg(target_os = "linux")]
    {
        let service = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let result = match operation.as_str() {
                "status" => platform::shortcuts::niri::refresh(),
                "append" => platform::shortcuts::niri::append(),
                other => Err(format!("invalid: unknown operation {other:?}")),
            };
            record(&app, &service, json!({"check":"niri-shortcuts","operation":operation,"result":result.as_ref().map_err(|e| e.as_str())}));
            let _ = app.emit("platform-capabilities", capabilities_value(&app, &service));
            result
        })
        .await
        .map_err(|e| format!("native: {e}"))?
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, state, operation);
        Err("not applicable: niri runs on Linux only".into())
    }
}

#[tauri::command]
async fn gnome_overlay(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    operation: String,
    payload: Value,
) -> Reply<Value> {
    #[cfg(target_os = "linux")]
    {
        let service = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let result = platform::gnome::request(&operation, payload.clone())?;
            if operation == "status" && result["windowPolicy"] == true {
                if let Some(revision) = result["revision"].as_str() {
                    platform::gnome::restore_pins(&app, &service.settings, revision)?;
                }
            }
            if operation == "surface" {
                let window = app.get_webview_window(OVERLAY).ok_or("native: overlay missing")?;
                if payload["operation"] == "close" {
                    platform::capture::mark_hidden();
                    window.hide().map_err(|e| e.to_string())?;
                } else {
                    let rect: Rect = serde_json::from_value(result["rect"].clone()).map_err(|e| e.to_string())?;
                    let hidden = !window.is_visible().unwrap_or(false);
                    // The overlay asks again every second. Only a new place, or a hidden window,
                    // is placed: placing resets the surface's input region to the whole window
                    // (GTK), and until the poll put it back the overlay took every click on the
                    // desktop, over the Log too.
                    let moved = service
                        .view
                        .lock()
                        .unwrap()
                        .origin
                        .is_none_or(|o| [o.x, o.y, o.width, o.height] != [rect.x, rect.y, rect.width, rect.height]);
                    if moved || hidden {
                        platform::desktop_place(&window, rect)?;
                        reshape_soon();
                    }
                    service.view.lock().unwrap().origin = Some(rect);
                    if !platform::capture::suppressed() && hidden {
                        // The native empty region is committed before mapping.
                        window.set_ignore_cursor_events(false).map_err(|e| e.to_string())?;
                        platform::set_input_regions(&window, Some(&[]))?;
                        debug_report::count("overlay-shown");
                        window.show().map_err(|e| e.to_string())?;
                        // The poll still thinks the words' regions are applied.
                        reshape_soon();
                    }
                }
            }
            if operation == "track" && payload["operation"] == "match" && !result.is_null() {
                if let Some(id) = payload["sourceId"].as_str() {
                    platform::gnome::refresh_identity(&service, id);
                }
            }
            if matches!(operation.as_str(), "update" | "install") && result["live"] == true {
                platform::gnome::invalidate_pins();
                hotkeys::apply(&app, &service.settings);
                let _ = app.emit("platform-capabilities", capabilities_value(&app, &service));
            }
            Ok(result)
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (app, state, operation, payload);
        Err("GNOME overlay is Linux-only".into())
    }
}

#[tauri::command]
fn desktop() -> Vec<Rect> {
    platform::desktop_displays()
}

/// Explicit pairing when a Wayland portal stream cannot uniquely identify its window.
#[tauri::command]
async fn linux_window_geometry(
    state: State<'_, Shared>,
    operation: String,
    source_id: String,
    window_address: Option<String>,
) -> Reply<Value> {
    #[cfg(target_os = "linux")]
    {
        let service = state.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            if operation == "pointer" {
                return Ok(platform::tracking::pointer().unwrap_or(Value::Null));
            }
            if !source_id.starts_with("portal:window:")
                || service.selection.lock().unwrap().as_deref() != Some(source_id.as_str())
            {
                return Err("The shared window changed. Choose its source again.".into());
            }
            if operation == "status" {
                return Ok(platform::tracking::status(&source_id));
            }
            let frame = sources::hover_preview(&service, &source_id)?;
            let width = frame["width"].as_u64().ok_or("Missing shared frame width")? as u32;
            let height = frame["height"].as_u64().ok_or("Missing shared frame height")? as u32;
            match operation.as_str() {
                "candidates" => platform::tracking::candidates(width, height),
                "link" => {
                    if service.selection.lock().unwrap().as_deref() != Some(source_id.as_str()) {
                        return Err("The shared window changed while linking. Try again.".into());
                    }
                    platform::tracking::link(
                        &source_id,
                        window_address.as_deref().ok_or("Choose the shared window")?,
                        width,
                        height,
                    )?;
                    Ok(platform::tracking::status(&source_id))
                }
                _ => Err("Unknown window geometry operation".into()),
            }
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (state, operation, source_id, window_address);
        Err("Wayland window linking is Linux-only".into())
    }
}

/// Whether the overlay page has the region editor's keys (`region_keys`).
static REGION_KEYS_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The overlay page is going away (a dictionary change reloads it): give back the keys its region
/// editor or controller menu had. The page can't any more, and they would stay taken from every
/// other app.
fn release_overlay_keys(app: &tauri::AppHandle) {
    let region = REGION_KEYS_ON.load(std::sync::atomic::Ordering::SeqCst);
    let navigation = gamepad::navigating();
    if !region && !navigation {
        return;
    }
    if region {
        if let Err(error) = region_keys(app.clone(), false) {
            eprintln!("Region editor keys: {error}");
        }
    }
    if navigation {
        gamepad::set_navigation(app, false, false);
    }
    if let Some(service) = app.try_state::<Shared>() {
        record(app, &service, json!({ "check": "overlay-keys-released", "region": region, "navigation": navigation }));
    }
}

/// Route Escape and Return to the region editor while it is open; see `hotkeys::set_region_keys`.
#[tauri::command]
fn region_keys(app: tauri::AppHandle, on: bool) -> Reply<Value> {
    REGION_KEYS_ON.store(on, std::sync::atomic::Ordering::SeqCst);
    game_pause::send(if on {
        game_pause::Input::Hold(game_pause::Reason::RegionEditor)
    } else {
        game_pause::Input::Release(game_pause::Reason::RegionEditor)
    });
    #[cfg(target_os = "windows")]
    crate::compact::crop(&app, on)?;
    #[cfg(target_os = "linux")]
    if platform::wayland_layer_overlay() || platform::gamescope::active() {
        let window = app.get_webview_window("overlay").ok_or("overlay unavailable")?;
        platform::region_keyboard(&window, on)?;
        return Ok(json!({ "page": platform::gamescope::settled_page(on) }));
    }
    hotkeys::set_region_keys(&app, on)?;
    Ok(Value::Null)
}

/// Open (`true`) or close the controller menu's navigation mode; see
/// `gamepad::set_navigation`. `take_focus` (default on) takes activation from the game so it
/// stops reading the controller; the application that had it is reactivated on close.
#[tauri::command]
fn controller_nav(app: tauri::AppHandle, active: bool, take_focus: Option<bool>) -> Value {
    #[cfg(target_os = "linux")]
    if platform::gamescope::active() {
        // Read along renews its input lease while open. Keep renewing on every heartbeat,
        // but only collect the Gamescope diagnostics on entry or a failed renewal.
        let opening = active && !gamepad::navigating();
        let previous = gamepad::set_navigation(&app, active, false);
        let lease = platform::gamescope::refresh_input_lease();
        let result = lease
            .clone()
            .and_then(|()| app.get_webview_window("overlay").ok_or_else(|| "overlay unavailable".to_owned()))
            .and_then(|window| platform::gamescope::keyboard(&window, active));
        if opening || (active && result.is_err()) {
            debug_report::record_now(platform::gamescope::nav_opened(&lease, &result));
        }
        return json!({
            "previousPid": previous,
            "gamescopeInput": result.is_ok(),
            "error": result.err(),
            "page": platform::gamescope::settled_page(active),
        });
    }
    let previous = gamepad::set_navigation(&app, active, take_focus.unwrap_or(true));
    json!({ "previousPid": previous })
}

/// Heartbeat for the focused Gaming Mode controls; never changes overlay navigation.
#[tauri::command]
fn panel_controller_input(app: tauri::AppHandle, label: String) -> std::result::Result<(), String> {
    #[cfg(target_os = "linux")]
    if platform::gamescope::active() {
        let window = app.get_webview_window(&label).ok_or("control window unavailable")?;
        return platform::gamescope::control_heartbeat(&window);
    }
    let _ = (app, label);
    Ok(())
}

/// A text field was tapped in Gaming Mode: show Steam's on-screen keyboard (host/gaming-input.js).
/// The field's place is in fractions of the window, which fills the screen there.
#[tauri::command]
fn gaming_keyboard_show(x: f64, y: f64, width: f64, height: f64, multiline: bool) -> std::result::Result<(), String> {
    #[cfg(target_os = "linux")]
    return platform::gamescope::show_keyboard(Some(platform::gamescope::FieldRect { x, y, width, height }), multiline);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (x, y, width, height, multiline);
        Ok(())
    }
}

/// Return from Gaming Mode controls to the game without opening another menu.
#[tauri::command]
fn return_to_game(app: tauri::AppHandle) {
    #[cfg(target_os = "linux")]
    if platform::gamescope::active() {
        gamepad::set_navigation(&app, false, false);
        platform::gamescope::return_to_game(&app);
    }
    let _ = app;
}

/// The display under the pointer, for Quick Shot: the region is drawn where the
/// reader is looking, not on whichever display holds the chosen source.
#[tauri::command]
fn pointer_display() -> Option<platform::DisplayInfo> {
    let platform::PointerSample { x, y, .. } = platform::desktop_cursor()?;
    let displays = platform::desktop_display_infos();
    displays
        .iter()
        .find(|d| {
            let b = &d.bounds;
            x >= b.x && y >= b.y && x < b.x + b.width && y < b.y + b.height
        })
        .or_else(|| displays.first())
        .cloned()
}

/// Bring a window source to the front. Window ids carry the owning process
/// (`macos:window:<window>:<pid>`); a display has nothing to bring forward.
#[tauri::command]
async fn activate_source(app: tauri::AppHandle, source_id: String) -> Reply<()> {
    #[cfg(target_os = "linux")]
    if platform::gamescope::active() && source_id.starts_with("portal:") {
        return_to_game(app);
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    if source_id.starts_with("gamescope:") {
        return platform::gaming_sources::activate(&app, &source_id);
    }
    #[cfg(target_os = "linux")]
    if source_id.starts_with("portal:window:") && platform::gnome::eligible_popup_session() {
        return platform::gnome::request("track", json!({"operation":"activate","sourceId":source_id})).map(|_| ());
    }
    // KDE Plasma: KWin raises the window the portal stream is linked to.
    #[cfg(target_os = "linux")]
    if source_id.starts_with("portal:window:") {
        // Not linked yet (nothing has been read from it since it was chosen): link it from its
        // current frame first, as a scan would, rather than failing the click.
        if platform::tracking::can_activate() && platform::tracking::linked_pid(&source_id).is_none() {
            let service = app.state::<Shared>().inner().clone();
            let id = source_id.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let frame = sources::hover_preview(&service, &id).ok()?;
                let (width, height) = (frame["width"].as_u64()?, frame["height"].as_u64()?);
                platform::tracking::frame_bounds(&id, width as u32, height as u32)
            })
            .await;
        }
        if let Some(result) = platform::tracking::activate(&source_id) {
            let service = app.state::<Shared>().inner().clone();
            record(
                &app,
                &service,
                json!({ "check": "activate-source", "sourceId": source_id, "backend": "kwin", "error": result.as_ref().err() }),
            );
            return result;
        }
    }
    let window = SourceId::parse(&source_id)
        .filter(|id| id.is_window() && id.is_local() && id.pid().is_some_and(|pid| pid > 0))
        .ok_or("invalid: only a window source can be brought to the front")?;
    // A paused game runs again before it is brought forward (it must never be activated stopped).
    let resumed = tauri::async_runtime::spawn_blocking(|| {
        game_pause::app::resume_before_activating("source brought to the front")
    })
    .await
    .unwrap_or(false);
    if !resumed {
        return Err("busy: the game is still paused".into());
    }
    let (tx, rx) = std::sync::mpsc::channel();
    // The window itself, switching to its Space or desktop: a full-screen app is in one of
    // its own, and its application may have other windows elsewhere.
    app.run_on_main_thread(move || {
        let _ = tx.send(platform::activate_window(&window));
    })
    .map_err(|e| e.to_string())?;
    let result = rx.recv().map_err(|e| e.to_string())?;
    let service = app.state::<Shared>().inner().clone();
    record(
        &app,
        &service,
        json!({ "check": "activate-source", "sourceId": source_id, "report": result.as_ref().ok(), "error": result.as_ref().err() }),
    );
    result.map(|_| ())
}

/// Where the pointer is, in desktop points, and the display it is on. Quick Shot polls this to
/// keep its hint beside the cursor and to follow the cursor onto another display: the overlay
/// covers one display and sees no pointer events outside it.
#[tauri::command]
fn pointer_location() -> Option<Value> {
    let (x, y) = platform::desktop_pointer_location()?;
    let display = platform::desktop_display_infos().into_iter().find(|d| {
        let b = &d.bounds;
        x >= b.x && y >= b.y && x < b.x + b.width && y < b.y + b.height
    });
    Some(json!({ "x": x, "y": y, "display": display }))
}

/// Whether the overlay is dragging something (`overlay_drag`): the pointer poll then sends it
/// every move rather than every other one.
static OVERLAY_DRAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The overlay started or stopped dragging something (the Text Hooker's card).
#[tauri::command]
fn overlay_drag(active: bool) {
    OVERLAY_DRAG.store(active, std::sync::atomic::Ordering::Relaxed);
}

/// The calling window's own bounds, in desktop points.
///
/// The dictionary bridge needs this to translate one window's client coordinates
/// into the desktop, which is the only space two native windows share.
#[tauri::command]
fn window_bounds(window: tauri::WebviewWindow) -> Reply<Rect> {
    #[cfg(target_os = "linux")]
    if matches!(window.label(), "log" | "popup-host") && platform::gnome::eligible_popup_session() {
        return platform::gnome::own_bounds(&window);
    }
    #[cfg(target_os = "linux")]
    if platform::wayland_layer_overlay() {
        if let Some(rect) = reader::popover::window_rect(window.label()) {
            return Ok(rect);
        }
        if !matches!(window.label(), "overlay" | "popup-host") {
            let title = window.title().unwrap_or_default();
            if let Some(rect) = platform::tracking::own_window_bounds(&title) {
                return Ok(rect);
            }
        }
    }
    platform::desktop_bounds(&window)
}

/// Move, size and show the popup window, in desktop points.
///
/// Driven by the popup host itself, from the geometry the original `Popup` computed:
/// Yomitan decides where the popup goes and how big it is, and this is how that
/// decision reaches a window instead of an absolutely positioned iframe. Placement is
/// not clamped here — the original code has already clamped it to the work area of
/// the display the scanned text is on, and clamping again against a different display
/// would fight it.
#[tauri::command]
fn popup_window(app: tauri::AppHandle, rect: Option<Rect>, visible: bool) -> Reply<()> {
    let window = app.get_webview_window(POPUP_HOST).ok_or("native: the popup window is missing")?;
    #[cfg(target_os = "linux")]
    if platform::gnome::eligible_popup_session() {
        if !visible {
            window.hide().map_err(|e| e.to_string())?;
            return Ok(());
        }
        if !platform::gnome::desktop_popup() {
            let _ = window.hide();
            return Err("GNOME dictionary popup integration is unavailable".into());
        }
        if let Some(rect) = rect {
            // Validate bounded placement before resizing/mapping. Shell finishes it
            // when the Wayland surface appears; GTK does not activate it on map.
            platform::gnome::request("own-window", json!({"label":"popup-host","rect":rect}))?;
            window.set_size(tauri::LogicalSize::new(rect.width, rect.height)).map_err(|e| e.to_string())?;
        }
        // GTK show/present can request activation even for an already visible
        // window. Gliding between words must only update content and geometry.
        if !window.is_visible().map_err(|e| e.to_string())? {
            window.show().map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if let Some(rect) = rect {
        if rect.width > 0. && rect.height > 0. {
            platform::desktop_place(&window, rect)?;
        }
    }
    #[cfg(target_os = "linux")]
    if platform::gamescope::handles(&window) {
        return if visible { platform::gamescope::show(&window) } else { platform::gamescope::hide(&window) };
    }
    let shown = window.is_visible().unwrap_or(false);
    if visible && !shown {
        // Ordered front rather than shown: Tauri's `show` is `makeKeyAndOrderFront:`,
        // which would take the keyboard away from the window the reader is scanning
        // the moment a popup opened, and stop them moving to the next word.
        platform::order_front(&window)?;
    } else if !visible && shown {
        window.hide().map_err(|e| format!("native: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
fn displays() -> Vec<platform::DisplayInfo> {
    platform::desktop_display_infos()
}

/// Stops the platform's own threads (mouse guard, shortcuts) before the process ends: on
/// quit, and before an update replaces it (updater.rs).
fn shutdown_platform() {
    #[cfg(target_os = "windows")]
    platform::stop_mouse_guard();
    #[cfg(target_os = "linux")]
    platform::shortcuts::stop();
}

/// Quit as the tray does on `SIGTERM`, `SIGINT` and `SIGHUP` (`flatpak kill`, logging out, a
/// terminal's Ctrl+C), so `RunEvent::Exit` still removes what Kimochi added to the desktop (its
/// Hyprland binds). The handler only writes a byte to a pipe; a thread does the rest.
#[cfg(target_os = "linux")]
fn exit_on_signals(app: tauri::AppHandle) {
    use std::io::Read;
    use std::os::fd::FromRawFd;
    static WRITE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    extern "C" fn note(_: libc::c_int) {
        let fd = WRITE.load(std::sync::atomic::Ordering::Relaxed);
        // SAFETY: write(2) is async-signal-safe.
        unsafe { libc::write(fd, [0u8].as_ptr().cast(), 1) };
    }
    let mut fds = [0; 2];
    // SAFETY: a fresh pipe and handlers installed once, at setup.
    unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return;
        }
        WRITE.store(fds[1], std::sync::atomic::Ordering::Relaxed);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, note as *const () as libc::sighandler_t);
        }
    }
    let mut read = unsafe { std::fs::File::from_raw_fd(fds[0]) };
    std::thread::spawn(move || {
        let mut byte = [0u8; 1];
        if read.read_exact(&mut byte).is_ok() {
            app.exit(0);
        }
    });
}

/// Append every panic to `evidence.jsonl` as well as stderr. A panic on the main thread ends the
/// app without a crash report, and a release build has no terminal: this is the only trace left.
fn record_panics(evidence: std::path::PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let entry = json!({
            "check": "panic",
            "message": message,
            "location": info.location().map(|l| format!("{}:{}", l.file(), l.line())),
            "thread": std::thread::current().name().unwrap_or("unnamed"),
            "at": now_ms(),
        });
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&evidence) {
            let _ = writeln!(file, "{entry}");
        }
        previous(info);
    }));
}

/// Quit, from a window's Quit button. Recorded with the window that asked, so a quit is never
/// mistaken for a crash afterwards (no crash report, nothing else in the log).
#[tauri::command]
fn app_quit(app: tauri::AppHandle, window: tauri::WebviewWindow, state: State<Shared>) {
    record(&app, &state, json!({ "check": "app-quit", "window": window.label(), "at": now_ms() }));
    shutdown_platform();
    app.exit(0);
}

/// `kimochi-ext`: the extension windows' native commands, for a page Tauri sees as a remote
/// origin (Hachidori's loopback origin, loopback.rs), which never reaches app commands. The
/// same functions as the app commands of `extensions::EXTENSION_WINDOW_COMMANDS`, plus the
/// storage copy's (`loopback::MIGRATION_COMMANDS`). Granted to `ext-hachidori` and the copy
/// window for exactly the loopback origin at runtime (`loopback::add_capabilities`), and to the
/// copy window's scheme page in capabilities/extension-migration.json; each window may call only
/// its own commands (`loopback::plugin_command_allowed`).
fn ext_ipc_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    let commands: Box<dyn Fn(tauri::ipc::Invoke) -> bool + Send + Sync> = Box::new(tauri::generate_handler![
        ext_relay,
        ext_relay_listen,
        ext_relay_bytes,
        ext_relay_ws_info,
        report,
        reader::ankiconnect::anki_connect_relay,
        loopback::ext_migration_begin,
        loopback::ext_migration_put,
        loopback::ext_migration_exported,
        loopback::ext_migration_manifest,
        loopback::ext_migration_get,
        loopback::ext_migration_done,
        loopback::ext_migration_failed,
    ]);
    tauri::plugin::Builder::new("kimochi-ext")
        // Not about the extension windows: every webview gets confirm/alert/prompt here, and on
        // Linux keeps its timers running while hidden and owns the resize band of its window's edges.
        .on_webview_ready(|webview| {
            extensions::enable_script_dialogs(&webview);
            #[cfg(target_os = "linux")]
            {
                platform::webkit_timers::install(&webview);
                platform::resize_edges::install(&webview);
            }
        })
        .invoke_handler(move |invoke: tauri::ipc::Invoke| {
            let label = invoke.message.webview_ref().label().to_string();
            if let Err(message) = loopback::plugin_command_allowed(&label, invoke.message.command()) {
                refuse_extension_command(invoke.message.webview_ref().app_handle(), &label, invoke.message.command());
                invoke.resolver.reject(message);
                return true;
            }
            commands(invoke)
        })
        .build()
}

/// Relays JSON between window labels. Deliberately generic: no Yomitan knowledge
/// lives in Rust, and the extension host builds its RPC on top of this.
#[tauri::command]
fn ext_relay_listen(
    window: tauri::WebviewWindow,
    state: State<Shared>,
    channel: tauri::ipc::Channel<tauri::ipc::InvokeResponseBody>,
) {
    let previous = state.relay_channels.lock().unwrap().insert(window.label().into(), channel);
    drop(previous);
}

#[tauri::command]
fn ext_relay_ws_info() -> Reply<relay_ws::WsRelayInfo> {
    relay_ws::info()
}

/// A JSON body stays serialized across native; only the receiving JS context decodes it.
#[tauri::command]
async fn ext_relay_bytes(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, Shared>,
    request: tauri::ipc::Request<'_>,
) -> Reply<()> {
    let target = request
        .headers()
        .get("x-kimochi-target")
        .and_then(|value| value.to_str().ok())
        .ok_or("invalid: relay target missing")?
        .to_string();
    let Some(bytes) = extensions::binary_body(request.body()) else {
        return Err("invalid: relay requires a binary JSON body".into());
    };
    let bytes = &*bytes;
    let channel = state.relay_channels.lock().unwrap().get(&target).cloned();
    let Some(channel) = channel else {
        let payload = serde_json::from_slice(bytes).map_err(|e| format!("invalid: {e}"))?;
        return ext_relay(app, window, state, Some(target), payload).await;
    };
    let seq = {
        let mut counters = state.relay_seq.lock().unwrap();
        let counter = counters.entry(window.label().to_string()).or_insert(0);
        *counter += 1;
        *counter
    };
    let message = relay_envelope(window.label(), &target, seq, bytes)?;
    channel.send(tauri::ipc::InvokeResponseBody::Json(message)).map_err(|e| format!("native: {e}"))
}

fn relay_envelope(from: &str, to: &str, seq: u64, bytes: &[u8]) -> Reply<String> {
    // Validate without allocating a Value tree. Never splice unchecked input into
    // a channel's JSON response (small responses may be evaluated directly).
    let _: serde::de::IgnoredAny = serde_json::from_slice(bytes).map_err(|e| format!("invalid: {e}"))?;
    let payload = std::str::from_utf8(bytes).map_err(|e| format!("invalid: {e}"))?;
    let header = json!({"from":from, "to":to, "seq":seq}).to_string();
    let mut message = String::with_capacity(header.len() + payload.len() + 16);
    message.push_str(&header[..header.len() - 1]);
    message.push_str(",\"payload\":");
    message.push_str(payload);
    message.push('}');
    Ok(message)
}

#[tauri::command]
async fn ext_relay(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, Shared>,
    target: Option<String>,
    payload: Value,
) -> Reply<()> {
    // A sequence per sender, so a receiver can tell a resend from a new message.
    // Event delivery is not guaranteed to be exactly-once, and the extension host's
    // cross-frame ports are not idempotent: a duplicated acknowledgement fails the
    // whole invocation with "already acknowledged".
    let seq = {
        let mut counters = state.relay_seq.lock().unwrap();
        let counter = counters.entry(window.label().to_string()).or_insert(0);
        *counter += 1;
        *counter
    };
    // Scope by event name: Tauri's default JS listeners receive emit_to too.
    // Broadcasting large dictionary results to unrelated WebViews makes each of
    // them parse the payload before its JS address filter can discard it.
    let event = target.as_ref().map(|label| format!("ext-relay:{label}")).unwrap_or_else(|| "ext-relay".into());
    let message = json!({
        "from": window.label(),
        "to": target,
        "seq": seq,
        "payload": payload,
    });
    // Channels transfer large JSON through Tauri's response-body transport rather
    // than evaluating a huge JavaScript event in WebView2 for every dictionary result.
    let channel = target.as_ref().and_then(|label| state.relay_channels.lock().unwrap().get(label).cloned());
    if let Some(channel) = channel {
        let message = serde_json::to_string(&message).map_err(|e| format!("native: {e}"))?;
        return channel.send(tauri::ipc::InvokeResponseBody::Json(message)).map_err(|e| format!("native: {e}"));
    }
    app.emit(&event, message).map_err(|e| format!("native: {e}"))
}

// ---------------------------------------------------------------- source picker

#[tauri::command]
async fn source_catalog(app: tauri::AppHandle, state: State<'_, Shared>, quiet: Option<bool>) -> Reply<Vec<Value>> {
    if quiet.unwrap_or(false) {
        return tauri::async_runtime::spawn_blocking(|| sources::catalog_entries(true))
            .await
            .map_err(|e| e.to_string())?;
    }
    let started = Instant::now();
    let result = tauri::async_runtime::spawn_blocking(sources::catalog).await.map_err(|e| e.to_string())??;
    report(
        app,
        state,
        json!({"check":"source-catalog", "sources":result.len(), "metadataMs":started.elapsed().as_secs_f64()*1000.}),
    );
    Ok(result)
}

#[tauri::command]
async fn source_icon(state: State<'_, Shared>, app_name: String) -> Reply<Value> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sources::icon(&service, &app_name)).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn source_thumbnail(state: State<'_, Shared>, source_id: String) -> Reply<Value> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sources::thumbnail(&service, &source_id))
        .await
        .map_err(|e| e.to_string())?
}

/// The selected window's pixels for the overlay's hover outline. See `sources::hover_preview`.
#[tauri::command]
async fn source_hover_preview(state: State<'_, Shared>, source_id: String) -> Reply<Value> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let value = sources::hover_preview(&service, &source_id)?;
        #[cfg(target_os = "linux")]
        let value = {
            let mut value = value;
            let bounds = value["width"]
                .as_u64()
                .zip(value["height"].as_u64())
                .and_then(|(width, height)| platform::tracking::frame_bounds(&source_id, width as u32, height as u32))
                .map(|bounds| (bounds, platform::tracking::tracked(&source_id).is_some_and(|(_, visible)| visible)))
                // A native window is named by the compositor: its bounds need no linking, so the
                // crop editor draws over the window itself rather than over a picture of it.
                .or_else(|| {
                    let id = SourceId::parse(&source_id)
                        .filter(|id| id.is_window() && platform::native::is_source(&source_id))?;
                    platform::window_bounds(&id)
                });
            if let Some((bounds, visible)) = bounds {
                value["desktopBounds"] = serde_json::to_value(bounds).map_err(|e| e.to_string())?;
                value["desktopVisible"] = json!(visible);
            }
            value
        };
        Ok(value)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Linux layer-shell outputs for the region editor; see `platform::linux::screens`.
/// `list` -> `{outputs, current, pointer}` (global logical), `move` (`rect`) -> whether it moved.
/// Elsewhere (and without layer-shell) `list` has no outputs.
#[tauri::command]
async fn layer_outputs(operation: String, rect: Option<Rect>) -> Reply<Value> {
    tauri::async_runtime::spawn_blocking(move || -> std::result::Result<Value, String> {
        #[cfg(target_os = "linux")]
        return match (operation.as_str(), rect) {
            ("list", _) => Ok(platform::screens::layout()),
            ("move", Some(rect)) => Ok(json!(platform::screens::move_to(rect))),
            _ => Err("invalid: layer_outputs takes list, or move with a rect".into()),
        };
        #[cfg(not(target_os = "linux"))]
        match (operation.as_str(), rect) {
            ("list", _) => Ok(json!({"outputs": [], "current": null, "pointer": null})),
            ("move", Some(_)) => Ok(json!(false)),
            _ => Err("invalid: layer_outputs takes list, or move with a rect".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The chosen source's current pixels for the sidebar's live preview. See `sources::live_thumbnail`.
#[tauri::command]
async fn source_live_thumbnail(
    state: State<'_, Shared>,
    source_id: String,
    last_token: Option<String>,
) -> Reply<Value> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sources::live_thumbnail(&service, &source_id, last_token.as_deref()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn source_preview(state: State<'_, Shared>, source_id: String) -> Reply<Value> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sources::preview(&service, &source_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn commit_source(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    source_id: String,
    crop: Option<Crop>,
    keep_crop: Option<bool>,
) -> Reply<Value> {
    let service = state.inner().clone();
    let keep = keep_crop.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let result = if keep && crop.is_none() {
            sources::select_keeping_crop(&service, &source_id)
        } else {
            sources::commit(&service, &source_id, crop)
        };
        // A game that runs as administrator hides its keys from Kimochi (#216): offer to restart.
        if result.is_ok() {
            elevation::notify(&app, &service);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The chosen source's rights next to Kimochi's, and whether to offer restarting as
/// administrator (elevation.rs, #216).
#[tauri::command]
fn source_elevation(state: State<Shared>) -> Reply<Value> {
    Ok(elevation::status(&state))
}

/// Start Kimochi again as administrator (Windows' consent prompt), then quit this copy. The new
/// copy waits for this one to exit and restores the same source. `cancelled:` when the reader
/// declined the prompt; this copy keeps running.
#[tauri::command]
async fn relaunch_elevated(app: tauri::AppHandle, state: State<'_, Shared>) -> Reply<()> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(elevation::launch_elevated).await.map_err(|e| e.to_string())??;
    record(&app, &service, json!({ "check": "app-relaunch-elevated", "at": now_ms() }));
    shutdown_platform();
    app.exit(0);
    Ok(())
}

/// Save or clear a source's Anki crop (`ankiCropRegions`); the selection, the OCR crop and
/// the scan stay as they are (see `sources::commit_anki`).
#[tauri::command]
async fn commit_anki_crop(state: State<'_, Shared>, source_id: String, crop: Option<Crop>) -> Reply<Value> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sources::commit_anki(&service, &source_id, crop))
        .await
        .map_err(|e| e.to_string())?
}

/// Deselect the source: nothing is read until one is chosen again (see `sources::clear`).
#[tauri::command]
fn clear_source(state: State<Shared>) -> Reply<Value> {
    sources::clear(&state)
}

/// Choose a new source: the main window comes forward with its sidebar's Change source menu
/// open on the grid of windows and displays. There is no separate picker window; regions are
/// drawn over the source itself (the overlay's `setCropArea`).
#[tauri::command]
fn open_source_picker(app: tauri::AppHandle, state: State<Shared>) -> Reply<Value> {
    choose_source(&app, &state.settings)
}

pub fn choose_source(app: &tauri::AppHandle, settings: &Arc<Settings>) -> Reply<Value> {
    let info = panels::act_existing(app, settings, panels::MAIN, "show", None)?;
    let _ = app.emit("main:choose-source", json!({}));
    Ok(info)
}

// ---------------------------------------------------------------- capture

#[tauri::command]
async fn enumerate(state: State<'_, Shared>) -> Reply<Vec<Source>> {
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        s.backend
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .enumerate()
            .map(|sources| {
                let geometry = platform::DesktopGeometry::current();
                sources.into_iter().map(|s| geometry.source_to_desktop(s)).collect()
            })
            .map_err(err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn permission(state: State<'_, Shared>) -> Reply<bool> {
    let s = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        Ok(s.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner).request_permission())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// "Choose in system picker": opens the system picker (the Wayland ScreenCast portal) and
/// selects what the user shares, as choosing a tile in the grid would.
///
/// Waits as long as the user takes. The backend is out of its mutex meanwhile (see
/// `sources::pick_source`), so other commands answer at once: captures with `busy:`.
/// Replies `{picked: true, source, selection}` or `{picked: false, reason, message}`;
/// `invalid:` on a backend that lists sources itself.
#[tauri::command]
async fn capture_pick_source(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    fresh: Option<bool>,
    borrow: Option<bool>,
) -> Reply<Value> {
    #[cfg(target_os = "linux")]
    if fresh.unwrap_or(true) {
        if platform::gnome::eligible_popup_session() {
            let _ = platform::gnome::request("track", json!({"operation":"clear"}));
        }
        let mut backend = state.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if backend.capabilities().system_picker_required {
            let token = state.settings.get_or::<String>(PORTAL_TOKEN_KEY, String::new());
            let quick = state.settings.get_or::<String>(QUICK_SHOT_TOKEN_KEY, String::new());
            if borrow == Some(true) {
                // Quick Shot borrows the one portal session for a screen: keep the reader's to
                // give back (`capture_restore_source`), and restore the screen it shared last time.
                let mut borrowed = BORROWED_PORTAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if borrowed.is_none() && !token.is_empty() {
                    *borrowed = Some(token);
                }
            }
            backend.close();
            let next = if borrow == Some(true) && !quick.is_empty() { json!(quick) } else { Value::Null };
            let _ = state.settings.set(PORTAL_TOKEN_KEY, next);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (fresh, borrow);
    let service = state.inner().clone();
    let result = tauri::async_runtime::spawn_blocking(move || sources::pick_source(&service))
        .await
        .map_err(|e| e.to_string())??;
    #[cfg(target_os = "linux")]
    let result = if result["picked"] == json!(false) && result["reason"] != "busy" {
        match kimochi_capture::last_portal_pick_error().filter(|error| error != "cancelled") {
            Some(error) => {
                record(&app, &state, json!({"check":"portal-pick-failed","error":error}));
                json!({"picked":false,"reason":"error","message":error})
            }
            None => result,
        }
    } else {
        result
    };
    if result["picked"] == json!(true) {
        // Authorization is `granted` now that a session is live: say so once, here, and
        // record it so `permission_status` does not announce the same change again.
        let (service, handle) = (state.inner().clone(), app.clone());
        let payload = tauri::async_runtime::spawn_blocking(move || {
            let permission =
                service.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner).permission().to_string();
            *LAST_PERMISSION.lock().unwrap_or_else(|p| p.into_inner()) = Some(permission);
            capabilities_value(&handle, &service)
        })
        .await
        .map_err(|e| e.to_string())?;
        let _ = app.emit("platform-capabilities", payload);
    }
    Ok(result)
}

/// Gives the reader back the portal session Quick Shot borrowed (`capture_pick_source` with
/// `borrow`), from its restore token: no dialog. The screen Quick Shot shared is kept for the next
/// one. `{restored: false}` when nothing was borrowed; otherwise what `capture_pick_source` replies.
#[tauri::command]
async fn capture_restore_source(app: tauri::AppHandle, state: State<'_, Shared>) -> Reply<Value> {
    let Some(token) = BORROWED_PORTAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() else {
        return Ok(json!({"restored":false}));
    };
    {
        let mut backend = state.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !backend.capabilities().system_picker_required {
            return Ok(json!({"restored":false}));
        }
        let screen = state.settings.get_or::<String>(PORTAL_TOKEN_KEY, String::new());
        if !screen.is_empty() {
            let _ = state.settings.set(QUICK_SHOT_TOKEN_KEY, json!(screen));
        }
        backend.close();
        let _ = state.settings.set(PORTAL_TOKEN_KEY, json!(token));
    }
    let service = state.inner().clone();
    let mut result = tauri::async_runtime::spawn_blocking(move || sources::pick_source(&service))
        .await
        .map_err(|e| e.to_string())??;
    result["restored"] = json!(result["picked"] == json!(true));
    record(
        &app,
        &state,
        json!({"check":"quick-shot-source-restored","picked":result["picked"],"reason":result["reason"]}),
    );
    let (service, handle) = (state.inner().clone(), app.clone());
    let payload = tauri::async_runtime::spawn_blocking(move || capabilities_value(&handle, &service))
        .await
        .map_err(|e| e.to_string())?;
    let _ = app.emit("platform-capabilities", payload);
    Ok(result)
}

/// How long one local observation may take before it is abandoned.
///
/// Warm observations measure about 35ms on rendered fixtures; this is a fence
/// against a wedged engine, not a working budget. On expiry the analysis is
/// cancelled for real, not merely stopped being waited for.
const OBSERVE_TIMEOUT: Duration = Duration::from_millis(1500);

/// A native capture with no network, no OCR and no view-state mutation.
///
/// This is the primitive the overlay's OCR orchestrator builds on. It deliberately
/// does not touch `revision`, `scan` or `regions`: it runs as often as twice a second
/// and bumping the revision would force the overlay to re-render every word box.
///
/// With `observe`, the same pixels are also hashed and read by the local text
/// observer before this returns, so one round trip answers every question the
/// scheduler has about a frame. That matters for more than speed: the browser
/// side used to fetch the frame's PNG back over the `capture:` protocol to hash
/// it, and something in that fetch-decode-canvas sequence threw `Load failed`,
/// which took change detection with it. The failing step was never identified,
/// so the sequence is gone rather than fixed.
/// A Display source never reads Kimochi's own windows: they are blanked in the frame before
/// anything looks at it (`cover::blank_own_windows`).
fn blank_own_windows(app: &tauri::AppHandle, source_id: &str, frame: &mut kimochi_capture::Frame) {
    if !shows_own_windows(source_id, cfg!(target_os = "macos")) {
        return;
    }
    let info = &frame.info;
    if info.stride != info.width as usize * 4 {
        return;
    }
    let Some(bounds) = platform::desktop_frame_info(info).source_bounds else {
        return;
    };
    let (width, height, full, crop) = (info.width, info.height, (info.full_width, info.full_height), info.crop_pixels);
    // On GNOME the Shell knows where the windows are; the cache only has what GTK was told.
    #[cfg(target_os = "linux")]
    let own = platform::own_frames(app, cover::COVERING).unwrap_or_else(cover::own_rects);
    #[cfg(not(target_os = "linux"))]
    let own = {
        let _ = app;
        cover::own_rects()
    };
    cover::blank_own_windows(&mut frame.pixels, width, height, &bounds, full, crop, &own);
}

/// Whether a capture of `source_id` can have Kimochi's own windows in it: a display's, except on
/// macOS (`compositor_excludes`), where ScreenCaptureKit composites the display without them
/// (`capture-core/src/macos.rs`, `resolve`). What is in their place there is whatever is behind or
/// in front of them, so blanking it erased the app being read (#428).
fn shows_own_windows(source_id: &str, compositor_excludes: bool) -> bool {
    !compositor_excludes && kimochi_capture::SourceId::parse(source_id).is_some_and(|id| id.is_display())
}

#[allow(clippy::too_many_arguments)] // Preserve the existing flat IPC arguments.
#[tauri::command]
async fn capture_frame(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    state: State<'_, Shared>,
    request: CaptureRequest,
    observe: Option<bool>,
    observer_mode: Option<String>,
    observer_engine: Option<String>,
    read_if_still: Option<String>,
    pin: Option<bool>,
    release_prev: Option<u64>,
) -> Reply<Value> {
    if state.scanning.swap(true, Ordering::SeqCst) {
        return Err("busy: a capture is already running; retry shortly".into());
    }
    let _guard = ScanGuard(state.inner().clone());
    let service = state.inner().clone();
    let owner = webview.label().to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let mut backend = service.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // When the frame was taken: sentence audio dates a line's first appearance by it.
        let captured_at = kimochi_capture::audio::now_ms();
        let captured_at_clock = std::time::Instant::now();
        let frame = backend.capture(&request).map_err(|error| {
            let error = sources::err_for(&request.source_id, error);
            sources::stop_auto_if_gone(&service, &request.source_id, &error);
            service.images.lock().unwrap().capture_error = Some(error.clone());
            error
        });
        // Verbose logging: the first capture of a source, and each time its outcome changes.
        debug_report::trace_changed(
            "source-capture",
            json!({
                "check": "source-capture",
                "sourceId": request.source_id,
                "ok": frame.is_ok(),
                "error": frame.as_ref().err(),
                "size": frame.as_ref().ok().map(|f| [f.info.full_width, f.info.full_height]),
            }),
        );
        let frame = frame?;
        // Release the capture lock before observing: an observation must not hold
        // up the next capture, and the frame owns its own pixels from here.
        drop(backend);
        let mut frame = frame;
        blank_own_windows(&app, &request.source_id, &mut frame);

        let info = serde_json::to_value(platform::desktop_frame_info(&frame.info)).map_err(|e| e.to_string())?;
        let image = Image::captured(frame, info.clone());
        let frame = image.frame().expect("a captured image retains its frame");

        let mut observation = Value::Null;
        let mut observer_error = Value::Null;
        let mut observer_unsupported = false;
        let mut observer_busy = false;
        // The scanner asked to read only pixels that match its last look (`read_if_still`), and
        // these don't: they are still moving (a line typing in, a fade), so the read is skipped.
        let mut observer_skipped = false;
        // Live Text watching for itself: its reading of these pixels is the scan's result too.
        #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
        let mut own_scan: Option<(&'static str, Value)> = None;
        let mut hash = Value::Null;
        let mut fingerprint = Value::Null;
        // Where a look's time goes besides the engine, for the capture audit.
        let (mut fingerprint_ms, mut observe_ms) = (0.0, 0.0);
        if observe.unwrap_or(false) {
            let clock = std::time::Instant::now();
            let key = kimochi_capture::hash::content_key(&frame);
            fingerprint = Value::from(format!("{key:016x}"));
            fingerprint_ms = clock.elapsed().as_secs_f64() * 1000.0;
            if read_if_still.as_deref().is_some_and(|still| fingerprint.as_str() != Some(still)) {
                observer_skipped = true;
            } else if observer_mode.as_deref() == Some("image") {
                hash = kimochi_capture::dhash_rgba(&frame.pixels, frame.info.width, frame.info.height)
                    .map_or(Value::Null, Value::from);
            } else {
                let mut observer = service
                    .observer
                    .lock()
                    // A panic during an earlier read leaves the engines usable.
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                // Which engine watches is the overlay's choice (`ui/watcher.ts`), unless it cannot
                // read the language.
                let language = language::current(&service.settings);
                observer.select(text_observer::engine_for(observer_engine.as_deref(), &language.code));
                let clock = std::time::Instant::now();
                let observed = observer.observe_captured(&image, key, OBSERVE_TIMEOUT);
                observe_ms = clock.elapsed().as_secs_f64() * 1000.0;
                match observed {
                    Ok(read) => {
                        sentence_audio::screen_text(&app, &read.text, captured_at);
                        #[cfg(target_os = "macos")]
                        if read.engine == "apple-live-text" {
                            own_scan = Some((
                                "livetext",
                                livetext::value_from_lines(&read.lines, frame.info.width, frame.info.height),
                            ));
                        }
                        observation = serde_json::to_value(&read).map_err(|e| e.to_string())?;
                        // Per line, how strongly its text stands out: what tells text that is
                        // still fading or drawing in from text that has settled.
                        if let Some(lines) = observation["lines"].as_array_mut() {
                            for (value, line) in lines.iter_mut().zip(&read.lines) {
                                value["ink"] =
                                    Value::from(ink_signature(&frame, line.x, line.y, line.width, line.height));
                            }
                        }
                    }
                    Err(error) => {
                        // Two of these codes are standing facts about this session
                        // rather than transient failures, and the scheduler treats
                        // the two kinds very differently: one turns automatic mode
                        // off with an explanation, the other backs off and retries.
                        //
                        // "unsupported" means there is no engine here. "stalled"
                        // means the engine took a request and never gave it back, so
                        // nothing more can safely be started on this observer until
                        // the app restarts — retrying would only report the same
                        // refusal every tick.
                        observer_unsupported = matches!(error.code, "unsupported" | "stalled");
                        // Still reading an earlier frame: a reason to wait, not a failure.
                        observer_busy = error.code == "busy";
                        observer_error = Value::from(error.message);
                    }
                }
            }
        }

        // The watcher's own reading of these pixels, for a scan of this frame by the same engine.
        let observed = match (&observation, fingerprint.as_str()) {
            (Value::Object(_), Some(fingerprint)) => text_observer::scan_for(fingerprint),
            _ => None,
        }
        .or(own_scan);
        // One id space shared with `scan`, so `ocr_frame` can pick this exact frame up.
        // When Auto OCR asks to `pin` the new frame and/or `release_prev`, apply both under the
        // same lock so capturing, pinning and releasing the prior candidate cost one IPC instead
        // of three.
        let (id, pinned, released_prev) = {
            let mut images = service.images.lock().unwrap();
            let id = images.put_latest(image.with_observed(observed));
            let released_prev = release_prev.is_some_and(|prev| images.release_candidate(prev, &owner));
            let pinned = pin.unwrap_or(false) && images.pin_candidate(id, &owner);
            (id, pinned, released_prev)
        };
        if std::env::var_os("KIMOCHI_CAPTURE_AUDIT").is_some() {
            record(
                &app,
                &service,
                json!({"type":"capture-audit", "id":id,
                "at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default().as_millis() as u64,
                "captureMs":info["total_ms"], "width":info["width"], "height":info["height"],
                "observerMs":observation["duration_ms"], "observerError":observer_error,
                "fingerprintMs": fingerprint_ms.round(), "observeMs": observe_ms.round(),
                "commandMs": (captured_at_clock.elapsed().as_secs_f64() * 1000.0).round()}),
            );
        }
        Ok(json!({
            "id": id,
            "info": info,
            "url": platform::capture_url(&id.to_string()),
            "hash": hash,
            "contentFingerprint": fingerprint,
            "observation": observation,
            "observerError": observer_error,
            "observerUnsupported": observer_unsupported,
            "observerBusy": observer_busy,
            "observerSkipped": observer_skipped,
            "pinned": pinned,
            "releasedPrev": released_prev,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Cells along a line in its ink signature.
const INK_CELLS: usize = 8;

/// How strongly the text in a box stands out, cell by cell along the line: the spread of
/// brightness in each cell, rounded to whole levels. A fade-in raises it, a typewriter fills
/// cells one by one, and settled text holds it still, whatever the words read as. Sampled on
/// every other pixel; a line costs microseconds.
fn ink_signature(frame: &kimochi_capture::Frame, x: f64, y: f64, w: f64, h: f64) -> Vec<u8> {
    let (fw, fh) = (frame.info.width as f64, frame.info.height as f64);
    let left = x.max(0.0).min(fw) as usize;
    let top = y.max(0.0).min(fh) as usize;
    let right = (x + w).max(0.0).min(fw) as usize;
    let bottom = (y + h).max(0.0).min(fh) as usize;
    if right <= left || bottom <= top {
        return Vec::new();
    }
    let vertical = (bottom - top) as f64 > (right - left) as f64 * 1.5;
    let stride = frame.info.stride;
    let mut sums = [(0f64, 0f64, 0u32); INK_CELLS];
    for row in (top..bottom).step_by(2) {
        for column in (left..right).step_by(2) {
            let i = row * stride + column * 4;
            let Some(p) = frame.pixels.get(i..i + 3) else { continue };
            let luma = 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
            let along = if vertical {
                (row - top) * INK_CELLS / (bottom - top)
            } else {
                (column - left) * INK_CELLS / (right - left)
            };
            let cell = &mut sums[along.min(INK_CELLS - 1)];
            cell.0 += luma;
            cell.1 += luma * luma;
            cell.2 += 1;
        }
    }
    sums.iter()
        .map(|&(sum, squares, n)| {
            if n == 0 {
                return 0;
            }
            let mean = sum / f64::from(n);
            (squares / f64::from(n) - mean * mean).max(0.0).sqrt().round().min(255.0) as u8
        })
        .collect()
}

/// Read the latest real capture, independent of whether OCR accepted its text.
/// Hidden panels do not retain/encode preview frames and never initiate captures.
#[tauri::command]
fn capture_preview(app: tauri::AppHandle, state: State<'_, Shared>) -> Reply<Value> {
    if !app.get_webview_window("diagnostics").is_some_and(|w| w.is_visible().unwrap_or(false)) {
        return Ok(Value::Null);
    }
    let mut images = state.images.lock().map_err(|e| e.to_string())?;
    let error = images.capture_error.clone();
    let frame = images.live_preview().map(|(id, image)| {
        json!({
            "id": id, "info": image.info, "url": platform::capture_url(&format!("live/{id}"))
        })
    });
    Ok(json!({"frame":frame, "error":error}))
}

/// Keep a settling candidate's frame alive, or let it go.
///
/// The scheduler pins the frame a candidate is settling on and releases it once
/// the recogniser has answered — never before, because the overlay pins what it
/// publishes and an early release would let the next probe evict the image the
/// published scan points at.
///
/// Pins are held for the page that asks (its webview), and given back when that page loads
/// afresh or its window goes (`release_frame_pins`): a page that reloads mid-scan never
/// releases what it pinned.
#[tauri::command]
async fn retain_frame(
    webview: tauri::Webview,
    state: State<'_, Shared>,
    id: u64,
    retain: bool,
    release_id: Option<u64>,
) -> Reply<bool> {
    let mut images = state.images.lock().map_err(|_| "busy: the image store is poisoned".to_string())?;
    let owner = webview.label();
    if let Some(prev) = release_id {
        images.release_candidate(prev, owner);
    }
    Ok(if retain { images.pin_candidate(id, owner) } else { images.release_candidate(id, owner) })
}

/// Gives back every frame the page `label` pinned (it is loading afresh, or its window is gone).
fn release_frame_pins(service: &Shared, label: &str) {
    let released = service.images.lock().map(|mut images| images.release_owner(label)).unwrap_or(0);
    if released > 0 {
        eprintln!("kimochi: {}", json!({"check": "frame-pins-released", "page": label, "frames": released}));
    }
}

/// What the local text observer can do on this machine.
///
/// Read once at startup so the overlay can say "automatic scanning is not
/// available here" in plain words, instead of discovering it one failed tick at a
/// time.
#[tauri::command]
async fn observer_status(state: State<'_, Shared>) -> Reply<Value> {
    let status = state.observer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).status();
    serde_json::to_value(&status).map_err(|e| e.to_string())
}

struct ScanGuard(Shared);
impl Drop for ScanGuard {
    fn drop(&mut self) {
        self.0.scanning.store(false, Ordering::SeqCst);
        self.0.view.lock().unwrap().scanning = false;
    }
}

/// The legacy native scan path also honors local native OCR selections.
fn native_ocr(app: &tauri::AppHandle, settings: &Settings, image: &Image) -> Reply<Value> {
    let mode = settings.get_or::<String>("ocrMode", "googlelens".into());
    let language = language::current(settings);
    refuse_language(&mode, language)?;
    match mode.as_str() {
        #[cfg(target_os = "macos")]
        "livetext" => return livetext::recognize(image, language),
        #[cfg(not(target_os = "macos"))]
        "livetext" => return Err("Apple Live Text is available on macOS only.".into()),
        "meikiocr" | "local" => return meiki_ocr::recognize(app, image),
        "mangaocr" => return manga_ocr::recognize(app, image),
        "ppocr" => return pp_ocr::recognize(app, image),
        "screenai" => return screen_ai::recognize(app, image),
        "vocr" => return vocr::recognize(app, image),
        _ => {}
    }
    let png = image.png()?;
    match mode.as_str() {
        "googlelens" => google_lens::recognize(&png, language),
        #[cfg(target_os = "windows")]
        "oneocr" => oneocr::recognize(app, &png),
        #[cfg(not(target_os = "windows"))]
        "oneocr" => Err("OneOCR is available on Windows only.".into()),
        _ => post_ocr(settings, &png),
    }
}

/// Why `engine` may not read `language`: an engine trained on other languages would read
/// nothing, or nonsense. The pickers and the re-pick on a language change keep this from
/// happening; this is the last guard.
pub(crate) fn refuse_language(engine: &str, language: &language::Language) -> Reply<()> {
    if language::engine_supports(engine, &language.code) {
        Ok(())
    } else {
        Err(format!(
            "invalid: the {engine} OCR engine cannot read this language ({}); choose another engine in Settings",
            language.code
        ))
    }
}

/// POST one PNG using the shared cloud endpoint validation.
fn post_ocr(settings: &Settings, png: &[u8]) -> Reply<Value> {
    let endpoint = settings::resolve_endpoint(settings);
    // Kimochi's own server takes the signed-in account's token; a custom endpoint never sees it.
    let token = if settings::is_builtin_endpoint(&endpoint) {
        Some(account::token().ok_or_else(|| format!("native: {}", cloud::NO_ACCOUNT_OCR))?)
    } else {
        None
    };
    let image = base64::engine::general_purpose::STANDARD.encode(png);
    // Keep the pool across scans: creating a client per image discards TCP/TLS sessions.
    // Endpoint and authorization remain per request, including after a settings change.
    static CLIENT: std::sync::OnceLock<Reply<reqwest::blocking::Client>> = std::sync::OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .user_agent("Kimochi-POC/0.1")
                .timeout(Duration::from_secs(45))
                .build()
                .map_err(|_| "native: could not initialize OCR HTTP client".to_string())
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let mut request = client.post(endpoint);
    if let Some(token) = &token {
        request = request.bearer_auth(token);
    }
    let response = request
        .json(&language::with_language(json!({ "imageBase64": image }), language::current(settings)))
        .send()
        .map_err(|_| "native: OCR network request failed (connection/TLS/timeout)")?;
    if token.is_some() {
        if !response.status().is_success() {
            return Err(cloud::failure(cloud::Feature::Ocr, response));
        }
        account::usage_changed();
    }
    if !response.status().is_success() {
        let status = response.status().as_u16();
        // The server's own explanation (a Vision quota error, say) is the only
        // useful part; the bare status code alone reads as a mystery.
        let detail = response
            .json::<Value>()
            .ok()
            .and_then(|body| body.get("error").and_then(Value::as_str).map(str::to_string));
        return Err(match detail {
            Some(detail) => format!("native: OCR HTTP {status}: {detail}"),
            None => format!("native: OCR HTTP {status}"),
        });
    }
    let value: Value = response.json().map_err(|_| "native: OCR endpoint returned invalid JSON")?;
    if !value.get("textAnnotations").is_some_and(Value::is_array) {
        return Err("native: OCR response missing textAnnotations".into());
    }
    Ok(value)
}

/// The engines `ocr_frame` can dispatch to in this build: the portable ones, plus
/// the OS engine of the OS this was built for.
fn native_engine_known(engine: &str) -> bool {
    matches!(engine, "googlelens" | "cloud" | "meikiocr" | "mangaocr" | "ppocr" | "screenai" | "vocr")
        || (cfg!(target_os = "windows") && engine == "oneocr")
        || (cfg!(target_os = "macos") && engine == "livetext")
}

/// OCR a frame that has already been captured, by id.
///
/// This is what the change-detection loop must use: recapturing after the gate has
/// passed would OCR a *different* image than the one that was compared, and would pair
/// the returned text with geometry it does not belong to.
#[tauri::command]
async fn ocr_frame(app: tauri::AppHandle, state: State<'_, Shared>, id: u64, engine: Option<String>) -> Reply<Value> {
    let engine = engine.unwrap_or_else(|| "cloud".into());
    if !native_engine_known(&engine) {
        return Err(format!("invalid: unknown native OCR engine {engine}"));
    }
    let language = language::current(&state.settings);
    refuse_language(&engine, language)?;
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let image = {
            let images = service.images.lock().unwrap();
            let image = images
                .frame(id)
                .ok_or("gone: that frame has been replaced; capture again before running OCR")?;
            image.clone()
        };
        // Encoding is outside the frame-store lock so observations can continue. Engines that
        // read the pixels themselves don't wait for it: in verbose mode their diagnostic frame
        // (`last-ocr-frame.png`) is encoded and written beside the scan.
        // Auto OCR's watcher already read these exact pixels with this engine: that read is
        // this scan's result, and running the models again would only repeat it.
        let reused = image.observed_by(&engine);
        let pixels_only = reused.is_some()
            || (cfg!(windows) && engine == "oneocr")
            || matches!(
                engine.as_str(),
                "meikiocr" | "local" | "mangaocr" | "ppocr" | "livetext" | "screenai" | "vocr" | "googlelens"
            );
        let png = if pixels_only { None } else { Some(image.png()?) };
        let info = image.info.clone();
        if debug_report::verbose() && screenshots::Config::load(&service.settings).kept > 0 {
            if let Ok(p) = path(&app, "last-ocr-frame.png") {
                match &png {
                    Some(png) => {
                        let _ = std::fs::write(p, png);
                    }
                    None => {
                        let image = image.clone();
                        std::thread::spawn(move || {
                            if let Ok(png) = image.png() {
                                let _ = std::fs::write(p, png);
                            }
                        });
                    }
                }
            }
        }
        let png = png.unwrap_or_default();
        let started = std::time::Instant::now();
        debug_report::trace(&app, json!({
            "check": "scan", "phase": "started", "id": id, "engine": engine,
            "width": info["width"], "height": info["height"],
        }));
        let recognized = match engine.as_str() {
            _ if reused.is_some() => Ok(reused.clone().unwrap_or_default()),
            "meikiocr" | "local" => meiki_ocr::recognize(&app, &image),
            "mangaocr" => manga_ocr::recognize(&app, &image),
            "ppocr" => pp_ocr::recognize(&app, &image),
            "screenai" => screen_ai::recognize(&app, &image),
            "vocr" => vocr::recognize(&app, &image),
            "googlelens" => google_lens::recognize_image(&image, language),
            #[cfg(target_os = "windows")]
            "oneocr" => oneocr::recognize_image(&app, &image),
            #[cfg(target_os = "macos")]
            "livetext" => livetext::recognize(&image, language),
            _ => post_ocr(&service.settings, &png),
        };
        // A failing engine is what a bug report most needs to show, with its own words.
        let value = recognized.inspect_err(|error| {
            debug_report::trace(&app, json!({
                "check": "scan", "phase": "failed", "id": id, "engine": engine,
                "ms": started.elapsed().as_millis() as u64, "error": error,
            }));
            record(
                &app,
                &service,
                json!({
                    "check": "ocr-failed", "id": id, "engine": engine, "info": info,
                    "ms": started.elapsed().as_millis() as u64, "error": error,
                }),
            );
        })?;
        // What each box sits on, for the overlay's Blend cards: read now, from this frame.
        let mut value = value;
        image.with_pixels(|pixels| surface::annotate(&mut value, pixels));
        let count = value["textAnnotations"].as_array().map_or(0, Vec::len);
        if count == 0 {
            record(&app, &service, json!({
                "check": "ocr-empty", "id": id, "engine": engine,
                "width": info["width"], "height": info["height"],
                "backend": value["backend"], "ms": started.elapsed().as_millis() as u64,
            }));
        }
        debug_report::trace(&app, json!({
            "check": "scan", "phase": "complete", "id": id, "engine": engine,
            "backend": value["backend"], "annotations": count, "reused": reused.is_some(),
            "lines": value["fullText"].as_str().map_or(0, |text| text.lines().filter(|line| !line.trim().is_empty()).count()),
            "ms": started.elapsed().as_millis() as u64,
        }));
        record(
            &app,
            &service,
            json!({
                "check": "ocr-debug", "id": id, "info": info,
                "pngBytes": (!pixels_only).then_some(png.len()),
                "ms": started.elapsed().as_millis() as u64, "annotations": count,
                "fullTextLen": value["fullText"].as_str().map_or(0, |t| t.chars().count()),
                "keys": value.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()),
            }),
        );
        let result = json!({ "id": id, "info": info, "ocr": value });
        service.log(json!({
            "check": "ocr-frame",
            "id": id,
            "annotations": count,
            "engine": engine,
            "backend": result["ocr"]["backend"],
        }));
        // Deliberately does NOT publish. A result that arrives after the source
        // changed has to be dropped by the caller's freshness guard, and self-
        // publishing here would resurrect it through the snapshot even when the
        // caller correctly discarded the direct return value.
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Human status line for a finished scan, matching the Rust `scan` path's wording so
/// the controller reads the same whichever backend produced the text.
fn ready_status(count: usize) -> String {
    format!("Scan ready · {count} text annotations")
}

/// A result for a frame already published is a no-op: the overlay may publish more
/// than once for one frame, and bumping the revision would tear down and re-render
/// every word box for no change.
fn should_publish(published: Option<u64>, frame_id: u64) -> bool {
    published != Some(frame_id)
}

/// Publish scan lifecycle state. The caller that ran the scan owns this.
///
/// `capture_frame` and `ocr_frame` are both pure, so without this the controller's
/// `isScanning` and `status` and the capture/debug panels' `snapshot().scan` would
/// never reflect a normal migrated scan. Rust does no OCR here, writes no history and
/// re-runs nothing.
///
/// Publication is the caller's job precisely because only the caller knows whether an
/// OCR followed and whether the result is still current: a result that arrives after
/// the source changed must be dropped by the caller's freshness guard, and it cannot be
/// dropped if Rust already published it.
///
/// Every field is optional and an omitted field leaves its state untouched:
/// - `scanning` — sets the busy flag.
/// - `status` — sets the status line. Separate from `publish`, so a mid-scan status
///   update does not bump the revision and force every window to re-render.
/// - `publish` — when true, replaces `view.scan` with `scan` and bumps the revision.
///   `scan: null` with `publish: true` clears the result, like `clear`.
///
/// `scan` is validated loosely: text-only engines legitimately send
/// `{id, info, ocr: {fullText, textAnnotations: []}}` with no geometry. When it carries
/// a numeric `id`, that frame is pinned so the Capture Preview keeps resolving it, and
/// a repeated publish of the same frame is ignored rather than re-rendering.
#[tauri::command]
fn scan_state(
    app: tauri::AppHandle,
    state: State<Shared>,
    scanning: Option<bool>,
    status: Option<String>,
    scan: Option<Value>,
    publish: Option<bool>,
) -> Reply<Value> {
    let frame_id = scan.as_ref().and_then(|value| value.get("id")).and_then(Value::as_u64);
    if publish == Some(true) {
        if let Some(id) = frame_id {
            // Pin before publishing: the Capture Preview resolves `scan.id` through the
            // `capture:` protocol long after later probe frames have arrived.
            if !state.images.lock().unwrap().pin_published(id) {
                return Err("gone: cannot publish an evicted capture frame".into());
            }
        }
    }
    let mut view = state.view.lock().unwrap();
    let mut published = false;
    if let Some(scanning) = scanning {
        view.scanning = scanning;
    }
    if let Some(status) = status {
        view.status = status;
    }
    if publish == Some(true) {
        let fresh = frame_id.is_none_or(|id| should_publish(view.published_frame, id));
        if fresh {
            view.published_frame = frame_id;
            match scan {
                Some(Value::Null) | None => {
                    view.scan = None;
                    view.regions.clear();
                }
                Some(value) => view.scan = Some(value),
            }
            view.revision += 1;
            published = true;
        }
    }
    let reply = json!({ "revision": view.revision, "published": published });
    let read_something = published && view.scan.is_some();
    drop(view);
    // A display source shows whatever is in front: offer the restart for an elevated game there.
    if read_something {
        elevation::notify_foreground(&app, &state);
    }
    Ok(reply)
}

/// Read-only permission check. Unlike `permission()`, this never prompts, so the
/// welcome flow can render the real state without triggering a system dialog.
#[tauri::command]
fn permission_status(app: tauri::AppHandle, state: State<Shared>) -> Reply<String> {
    let permission = state.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner).permission().to_string();
    // The UI polls this; a Screen Recording grant or revocation is what changes the
    // capabilities.
    let now = permission.clone();
    let changed = {
        let mut last = LAST_PERMISSION.lock().unwrap_or_else(|p| p.into_inner());
        let changed = last.as_ref().is_some_and(|was| *was != now);
        *last = Some(now);
        changed
    };
    if changed {
        let _ = app.emit("platform-capabilities", capabilities_value(&app, &state));
    }
    Ok(permission)
}

/// The capture permission last reported, so a change is announced once.
static LAST_PERMISSION: Mutex<Option<String>> = Mutex::new(None);

/// Why the capture backend could not be created, if it could not.
static CAPTURE_UNAVAILABLE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The persisted source descriptor, plus `kind` ("window" | "display") from its id,
/// so the UI never parses a source id itself.
fn with_source_kind(mut source: Value) -> Value {
    let kind = source
        .get("sourceId")
        .and_then(Value::as_str)
        .and_then(SourceId::parse)
        .map(|id| if id.is_window() { "window" } else { "display" })
        .or_else(|| {
            source.get("type").and_then(Value::as_str).map(|t| match t {
                "window" => "window",
                _ => "display",
            })
        });
    if let (Some(object), Some(kind)) = (source.as_object_mut(), kind) {
        object.insert("kind".into(), json!(kind));
    }
    source
}

/// What this OS and build can do, for the UI to render honestly instead of sniffing
/// the user agent. See CROSS_PLATFORM_PLAN.md §3.3 and `platform::capabilities_payload`.
fn capabilities_value(app: &tauri::AppHandle, service: &Shared) -> Value {
    let (capture_permission, capture) = {
        let backend = service.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        (backend.permission().to_string(), backend.capabilities())
    };
    let observer = service
        .observer
        .lock()
        .ok()
        .and_then(|observer| serde_json::to_value(observer.status()).ok())
        .unwrap_or(Value::Null);
    let mut payload = platform::capabilities_payload(platform::DynamicCapabilities {
        capture_permission,
        capture,
        capture_reason: CAPTURE_UNAVAILABLE.get().cloned(),
        observer,
        meikiocr: meiki_ocr::availability(app),
        mangaocr: manga_ocr::availability(app),
        ppocr: pp_ocr::availability(app),
        vocr: vocr::availability(app),
    });
    #[cfg(target_os = "windows")]
    {
        payload["ocrEngines"]["oneocr"] = oneocr::capability(app);
    }
    #[cfg(target_os = "macos")]
    {
        payload["ocrEngines"]["livetext"] = livetext::capability();
    }
    payload["ocrEngines"]["screenai"] = screen_ai::capability(app);
    // Kimochi cloud needs a signed-in Kimochi account with Kimochi Cloud (a trial, a plan or
    // lifetime). Only whether it has it reaches the webviews, never the token.
    let cloud_access = cloud::access();
    payload["cloudAccess"] = json!(cloud_access);
    if !cloud_access {
        let reason = if account::signed_in() {
            "Kimochi cloud OCR is part of Kimochi Cloud. See Settings → Account to start a free trial."
        } else {
            "Sign in to a Kimochi account (Settings → Account) to use Kimochi cloud OCR."
        };
        payload["ocrEngines"]["cloud"] = json!({ "available": false, "reason": reason });
    }
    // Once an engine's probe has loaded it, the accelerator it actually selected replaces the OS
    // table's guess: DirectML falls back to the CPU on some adapters.
    for (key, verified) in [
        ("meikiocr", meiki_ocr::verification()),
        ("mangaocr", manga_ocr::verification()),
        ("ppocr", pp_ocr::verification()),
        ("vocr", vocr::verification()),
    ] {
        if let Some(engine_probe::Verified { available: true, accelerator: Some(accelerator), .. }) = verified {
            if payload["ocrEngines"][key]["available"] == json!(true) {
                payload["ocrEngines"][key]["accelerator"] = json!(accelerator);
            }
        }
    }
    // An engine held back only by its models stays selectable: choosing it asks to download them.
    for engine in model_store::Engine::OCR {
        if let Some(state) = model_store::gate(app, engine) {
            payload["ocrEngines"][engine.key()]["model"] = json!(state);
        }
    }
    // The languages an engine reads, where it does not read them all (`language::engine_languages`).
    if let Some(engines) = payload["ocrEngines"].as_object_mut() {
        for (key, entry) in engines.iter_mut() {
            if let Some(languages) = language::engine_languages(key) {
                entry["languages"] = json!(languages);
            }
        }
    }
    payload
}

#[tauri::command]
async fn platform_capabilities(app: tauri::AppHandle, state: State<'_, Shared>) -> Reply<Value> {
    let service = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || capabilities_value(&app, &service)).await.map_err(|e| e.to_string())
}

/// Announce the capabilities once the app is up. Later changes are announced by
/// `permission_status` as the UI polls it.
fn spawn_capabilities_watch(handle: tauri::AppHandle, service: Shared) {
    std::thread::spawn(move || {
        let permission =
            service.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner).permission().to_string();
        LAST_PERMISSION.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(permission);
        let payload = capabilities_value(&handle, &service);
        let _ = handle.emit("platform-capabilities", payload);
    });
}

#[tauri::command]
async fn scan(app: tauri::AppHandle, state: State<'_, Shared>, request: CaptureRequest, ocr: bool) -> Reply<Value> {
    if state.scanning.swap(true, Ordering::SeqCst) {
        return Err("busy: a capture is already running; retry shortly".into());
    }
    let _guard = ScanGuard(state.inner().clone());
    let s = state.inner().clone();
    {
        let mut v = s.view.lock().unwrap();
        v.scanning = true;
        v.status = if ocr { "Capturing → OCR…" } else { "Capturing preview…" }.into();
        v.regions.clear();
    }
    let a = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Reply<Value> {
        {
            let mut backend = s.backend.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let start = Instant::now();
            let frame = backend.capture(&request).map_err(|e| sources::err_for(&request.source_id, e))?;
            // The frame owns its pixels: release the backend before encoding and OCR,
            // which take far longer than the capture, so previews are not held up.
            drop(backend);
            let mut frame = frame;
            blank_own_windows(&a, &request.source_id, &mut frame);
            let info = serde_json::to_value(platform::desktop_frame_info(&frame.info)).map_err(|e| e.to_string())?;
            // Pixels are kept (encoded lazily, on the first PNG read): an engine that
            // reads RGBA skips the round trip, and the preview encodes once as before.
            let id = s.images.lock().unwrap().put_latest(Image::captured(frame, info.clone()));
            let mut result = json!({"id": id, "info": info, "ocr": null});
            if ocr {
                let image = {
                    let images = s.images.lock().unwrap();
                    images.frame(id).ok_or("gone: the captured frame was replaced mid-scan")?.clone()
                };
                result["ocr"] = native_ocr(&a, &s.settings, &image)?;
            }
            let count = result["ocr"]["textAnnotations"].as_array().map_or(0, Vec::len);
            s.log(json!({
                "check": "native-capture-ocr",
                "id": id,
                "info": result["info"],
                "ocr": ocr,
                "annotations": count,
                "elapsed_ms": start.elapsed().as_secs_f64() * 1000.,
            }));
            s.images.lock().unwrap().pin_published(id);
            let mut v = s.view.lock().unwrap();
            v.revision += 1;
            v.published_frame = Some(id);
            v.scan = Some(result.clone());
            v.status = if ocr && result["ocr"]["geometry"] == false {
                if result["ocr"]["fullText"].as_str().is_some_and(|t| !t.is_empty()) {
                    "Scan ready · text only, this engine returns no positions".into()
                } else {
                    "Scan ready · no text recognized".into()
                }
            } else if ocr {
                ready_status(count)
            } else {
                "Preview ready · OCR not requested".into()
            };
            Ok(result)
        }
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    match &result {
        Err(e) => {
            {
                let mut v = state.view.lock().unwrap();
                v.status = e.clone();
                v.scan = None;
                v.revision += 1;
                v.published_frame = None;
                v.regions.clear();
            }
            record(
                &app,
                &state,
                json!({
                    "check": "scan-failed",
                    "ocr": ocr,
                    "engine": state.settings.get("ocrMode").ok().flatten(),
                    "error": e,
                }),
            );
        }
        Ok(value) => debug_report::trace(
            &app,
            json!({
                "check": "scan",
                "ocr": ocr,
                "engine": state.settings.get("ocrMode").ok().flatten(),
                "info": value["info"],
                "annotations": value["ocr"]["textAnnotations"].as_array().map_or(0, Vec::len),
            }),
        ),
    }
    result
}

/// Track a source's geometry so the overlay can follow it across moves and displays.
#[tauri::command]
fn watch_source(app: tauri::AppHandle, state: State<Shared>, source_id: Option<String>) {
    *state.watching.lock().unwrap() = source_id;
    // Asked again (a reloaded overlay, or a source watched anew): report it once more, changed or not.
    WATCH_ASKED.fetch_add(1, Ordering::Relaxed);
    let _ = app.emit("source-watch", json!({"watching": state.watching.lock().unwrap().clone()}));
}

// ---------------------------------------------------------------- output

#[tauri::command]
fn texthooker_send(app: tauri::AppHandle, text: String) -> Reply<()> {
    app.try_state::<Arc<texthooker::Texthooker>>().ok_or("native: texthooker unavailable")?.publish(&text);
    Ok(())
}

/// Copies `text` to the system clipboard (Recent text's Copy). Says so first
/// (`clipboard:self-write`), so the Log, when the clipboard is its input, does not take the
/// copy back in as a new line.
#[tauri::command]
fn clipboard_write(app: tauri::AppHandle, text: String) -> Reply<()> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    if text.trim().is_empty() {
        return Err("invalid: nothing to copy".into());
    }
    let _ = app.emit("clipboard:self-write", json!({ "text": text }));
    app.clipboard().write_text(text).map_err(|e| format!("native: clipboard: {e}"))
}

#[tauri::command]
fn trigger_action(app: tauri::AppHandle, state: State<Shared>, name: String) -> Reply<()> {
    if !actions::ACTIONS.contains(&name.as_str()) {
        return Err(format!("invalid: unknown action {name:?}"));
    }
    actions::dispatch(&app, state.inner(), &name);
    Ok(())
}

const HISTORY_LIMIT: usize = 50;
const HISTORY_KEY: [&str; 1] = ["scannedTextHistory"];

/// Monotonic within a run; combined with the launch timestamp and pid it stays unique
/// across restarts too. Wall-clock alone is not enough: two entries added in the same
/// millisecond would collide, and a colliding id makes `history_delete` remove more
/// than the entry the user clicked.
static HISTORY_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_millis() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn history_id() -> String {
    let seq = HISTORY_SEQ.fetch_add(1, Ordering::SeqCst);
    format!("{}-{}-{seq}", std::process::id(), now_millis())
}

/// Add, delete and clear all edit the list inside one held settings lock, so the
/// overlay and the Log panel cannot lose each other's writes to a read-modify-write
/// window.
fn edit_history(app: &tauri::AppHandle, service: &Service, edit: impl FnOnce(&mut Vec<Value>)) -> Reply<Value> {
    let value = service.settings.update_path(&HISTORY_KEY, |current| {
        let mut list = current.and_then(Value::as_array).cloned().unwrap_or_default();
        edit(&mut list);
        list.truncate(HISTORY_LIMIT);
        Value::Array(list)
    })?;
    let _ = app.emit("settings:changed", json!({ "key": "scannedTextHistory", "value": value }));
    Ok(value)
}

/// One reading for the history: `history_add`'s arguments, and an item of `history_add_many`.
#[derive(Deserialize)]
struct HistoryItem {
    text: String,
    detached: Option<bool>,
    groups: Option<Vec<ocr_result::OcrGroup>>,
    engine: Option<String>,
    merge: Option<bool>,
    frame: Option<u64>,
    session: Option<String>,
}

// One argument per field the overlay sends; a Tauri command's arguments are its IPC schema.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
fn history_add(
    app: tauri::AppHandle,
    state: State<Shared>,
    text: String,
    detached: Option<bool>,
    groups: Option<Vec<ocr_result::OcrGroup>>,
    engine: Option<String>,
    merge: Option<bool>,
    frame: Option<u64>,
    session: Option<String>,
) -> Reply<Value> {
    let item = HistoryItem { text, detached, groups, engine, merge, frame, session };
    if let Some(reason) = invalid_reason(&item) {
        return Err(reason.into());
    }
    let mut entries = add_history(&app, &state, vec![item])?;
    Ok(entries.remove(0))
}

/// Several readings, in order, as if each were `history_add`ed after the one before, in one
/// write of the history and one `settings:changed`: a refresh of Auto OCR that publishes a
/// screenful of passages lands in the Log together, rather than a line at a time. An invalid
/// reading is answered `{text, invalid}` and the rest still go in; the overlay sends a longer
/// refresh in batches of `HISTORY_LIMIT` (ui/output.js `addHistoryEntries`).
#[tauri::command]
fn history_add_many(app: tauri::AppHandle, state: State<Shared>, entries: Vec<HistoryItem>) -> Reply<Vec<Value>> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    // No more than the history keeps: a longer batch would push out its own first readings.
    if entries.len() > HISTORY_LIMIT {
        return Err(format!("invalid: at most {HISTORY_LIMIT} history entries at once"));
    }
    add_history(&app, &state, entries)
}

/// Why `item` cannot go into the history, or None.
fn invalid_reason(item: &HistoryItem) -> Option<&'static str> {
    if item.text.trim().is_empty() {
        return Some("invalid: history entries cannot be empty");
    }
    if let Some(groups) = &item.groups {
        let mut ids = std::collections::HashSet::new();
        if groups.len() > 1024 || groups.iter().any(|g| !g.validate() || !ids.insert(&g.id)) {
            return Some("invalid: OCR groups need unique IDs, text and valid boxes");
        }
    }
    None
}

/// The history entry `item` makes, read at `now` from `selection` (the chosen source).
fn history_entry(item: &HistoryItem, selection: &Value, now: u128) -> Value {
    // A Quick Shot is not from the chosen source, so it must not carry that source's
    // name: the reader would switch sessions to match a window nobody scanned.
    let source = if item.detached.unwrap_or(false) { Value::Null } else { selection.clone() };
    let mut entry = json!({
        "id": history_id(),
        "text": item.text,
        "timestamp": now,
        "source": source,
        "groups": item.groups,
        "engine": item.engine,
    });
    // The capture frame this reading came from, so a mining screenshot taken from the Log's line
    // can show that frame while the image store still holds it (`capture_frame_source`).
    if let Some(frame) = item.frame {
        entry["frame"] = json!(frame);
    }
    // The Log session these lines go to, when the reader chose one (the browser extension's
    // tabs): the Log switches to it before adding them (frontend/texthooker/host.ts).
    if let Some(session) = item.session.as_ref().filter(|s| !s.is_empty()) {
        entry["session"] = json!(session);
    }
    entry
}

/// Add `entries` (made from `items`, in order) to `list` (newest first), each against the list
/// as the ones before it left it; see history_merge.rs. A repeat is marked `skipped` on its
/// answer and not added; a fuller reading replaces the fragments it contains and names them in
/// `replaces`, so the reader's log can swap its lines. An entry already marked `invalid` is left
/// out.
fn merge_into_history(list: &mut Vec<Value>, items: &[HistoryItem], entries: &mut [Value], now: u64, forgotten: u64) {
    for (item, entry) in items.iter().zip(entries.iter_mut()) {
        if entry.get("invalid").is_some() {
            continue;
        }
        if item.merge.unwrap_or(false) {
            match history_merge::decide(&item.text, &entry["source"], now, forgotten, list) {
                history_merge::Merge::Skip => {
                    entry["skipped"] = json!(true);
                    continue;
                }
                history_merge::Merge::Replace(ids) => {
                    list.retain(|old| {
                        !old.get("id").and_then(Value::as_str).is_some_and(|id| ids.iter().any(|gone| gone == id))
                    });
                    entry["replaces"] = json!(ids);
                }
                history_merge::Merge::Add => {}
            }
        }
        list.insert(0, entry.clone());
    }
}

/// The entries `items` make, each as `history_add` answers it (`skipped`, `replaces`), after one
/// edit of the history that adds them in order. An invalid item is answered `{text, invalid}`
/// and left out, rather than costing the others their place.
fn add_history(app: &tauri::AppHandle, state: &Shared, items: Vec<HistoryItem>) -> Reply<Vec<Value>> {
    let selection = session_source(state).or_else(|| saved_selection(state)).unwrap_or(Value::Null);
    let now = now_millis();
    let mut entries: Vec<Value> = items
        .iter()
        .map(|item| match invalid_reason(item) {
            Some(reason) => json!({ "text": item.text, "invalid": reason }),
            None => history_entry(item, &selection, now),
        })
        .collect();
    edit_history(app, state, |list| {
        merge_into_history(list, &items, &mut entries, now as u64, history_merge::forgotten_until());
    })?;
    for (item, entry) in items.into_iter().zip(&entries) {
        if entry.get("skipped").is_some() || entry.get("invalid").is_some() {
            continue;
        }
        // The scan's frame is cropped to the OCR crop area: its screenshot is the source, whole.
        let image = {
            let images = state.images.lock().map_err(|e| e.to_string())?;
            images.mining_frame(item.frame).and_then(|(id, _)| images.frame(id)).map(|image| state::Image::clone(image))
        };
        let info = image.as_ref().map(|image| image.info.clone());
        // A picture from the browser extension is the whole of what was read: it is the
        // screenshot, not a new capture of whatever window was last chosen.
        let picture = image.filter(|image| image.info["source"] == json!("browser"));
        screenshots::taken(
            app,
            screenshots::Scan {
                id: entry["id"].as_str().unwrap_or_default().to_string(),
                text: item.text,
                groups: item.groups.unwrap_or_default(),
                info,
                detached: item.detached.unwrap_or(false),
                picture,
            },
        );
    }
    Ok(entries)
}

/// The capture frame a history entry was read from, when it recorded one.
fn history_frame(history: Option<&Value>, id: &str) -> Option<u64> {
    history?
        .as_array()?
        .iter()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(id))?
        .get("frame")?
        .as_u64()
}

/// The captured source frame a dictionary extension's mining screenshot shows
/// (`tabs.captureVisibleTab` in host/ext/hub.js): the frame of the history entry `scan`
/// (a Log line's `ocr.scanId`) while the image store still holds it, else the frame whose
/// text is on screen, else the newest capture; `null` before anything was captured.
///
/// Only the frame's id and `capture:` URL cross the bridge: the pixels are fetched over
/// the protocol like every other frame, and never logged.
#[tauri::command]
fn capture_frame_source(app: tauri::AppHandle, state: State<'_, Shared>, scan: Option<String>) -> Reply<Value> {
    // The scan's kept screenshot: the whole source (or its Anki crop area), not the OCR crop.
    if let Some(shots) = app.try_state::<Arc<screenshots::Screenshots>>() {
        let shot = match scan.as_deref() {
            Some(id) => shots.get(id),
            None => shots.newest(),
        };
        if let Some(shot) = shot {
            return Ok(json!({
                "id": 0,
                "url": platform::capture_url(&format!("shot/{}/card", shot.scan)),
                "info": Value::Null,
                "matched": scan.as_deref() == Some(shot.scan.as_str()),
            }));
        }
    }
    let wanted = match scan.as_deref() {
        Some(id) => history_frame(state.settings.get_path(&HISTORY_KEY)?.as_ref(), id),
        None => None,
    };
    let images = state.images.lock().map_err(|e| e.to_string())?;
    Ok(match images.mining_frame(wanted) {
        Some((id, matched)) => json!({
            "id": id,
            "url": platform::capture_url(&id.to_string()),
            "info": images.frame(id).map(|image| image.info.clone()),
            "matched": matched,
        }),
        None => Value::Null,
    })
}

#[tauri::command]
fn history_delete(app: tauri::AppHandle, state: State<Shared>, id: String) -> Reply<()> {
    edit_history(&app, &state, |list| {
        list.retain(|entry| entry.get("id").and_then(Value::as_str) != Some(id.as_str()));
    })?;
    Ok(())
}

#[tauri::command]
fn history_clear(app: tauri::AppHandle, state: State<Shared>) -> Reply<()> {
    edit_history(&app, &state, Vec::clear)?;
    Ok(())
}

/// The reader cleared its log: what it showed is no longer there to duplicate. Scans merge
/// only with entries written after this (see history_merge.rs), and the automatic scanners
/// are told to forget what they published, so the same text scanned again reaches the log.
#[tauri::command]
fn history_merge_reset(app: tauri::AppHandle) {
    history_merge::forget_before(now_millis() as u64);
    let _ = app.emit("history:merge-reset", ());
}

#[tauri::command]
fn hotkeys_load(state: State<Shared>) -> Value {
    Value::Object(settings::merged_hotkeys(&state.settings))
}

#[tauri::command]
fn hotkeys_save(app: tauri::AppHandle, state: State<Shared>, hotkeys: Value) -> Reply<Value> {
    state.settings.set("hotkeys", hotkeys)?;
    Ok(hotkeys::apply(&app, &state.settings))
}

#[tauri::command]
fn hotkeys_reapply(app: tauri::AppHandle, state: State<Shared>) -> Value {
    hotkeys::apply(&app, &state.settings)
}

/// Pause the action shortcuts and gamepad actions while Settings records a new binding, so
/// pressing a combination that is already bound is captured instead of firing; `false`
/// restores them and returns the registration report. See `hotkeys::suspend`.
#[tauri::command]
fn hotkeys_suspend(app: tauri::AppHandle, state: State<Shared>, suspended: bool) -> Value {
    hotkeys::suspend(&app, &state.settings, suspended)
}

/// POST JSON to a user-configured Yomitan-compatible API and return its JSON.
///
/// Electron fetched these from the main process, so any address worked. Routing them
/// through the HTTP plugin instead would force the capability file to enumerate ports,
/// and the Dictionary tab's URL field is free text. Validation lives here, next to the
/// OCR endpoint's, rather than in an allow-list that cannot express "whatever the user
/// configured".
///
/// Not callable from `overlay`: that window hosts the Yomitan extension's own code, and
/// a general outbound-request command does not belong to third-party script. That
/// panel-only boundary is what makes the permissive URL rule safe — the caller is
/// always our own UI acting on an address the user configured.
#[tauri::command]
async fn yomitan_request(window: tauri::WebviewWindow, url: String, body: Value) -> Reply<Value> {
    if window.label() == OVERLAY {
        return Err("invalid: yomitan_request is not available to the extension host".into());
    }
    let url = validate_configured_api_url(&url)?;
    tauri::async_runtime::spawn_blocking(move || {
        let loopback = url.host_str().is_some_and(|host| {
            host == "localhost"
                || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
        });
        let client = dictionary_client(loopback)?;
        let response = client.post(url).json(&body).send().map_err(|e| format!("native: request failed ({e})"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("native: HTTP {} {}", status.as_u16(), status.canonical_reason().unwrap_or("")));
        }
        response.json().map_err(|_| "native: endpoint returned invalid JSON".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// Created on a blocking worker. Only a local dictionary endpoint bypasses the user's proxy.
fn dictionary_client(loopback: bool) -> Reply<&'static reqwest::blocking::Client> {
    use std::sync::OnceLock;
    static LOCAL: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    static DEFAULT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    let slot = if loopback { &LOCAL } else { &DEFAULT };
    if let Some(client) = slot.get() {
        return Ok(client);
    }
    let builder = reqwest::blocking::Client::builder().user_agent("Kimochi/0.1").timeout(Duration::from_secs(15));
    let client = if loopback { builder.no_proxy() } else { builder }
        .build()
        .map_err(|_| "native: could not initialize HTTP client")?;
    Ok(slot.get_or_init(|| client))
}

/// Largest response `extension_fetch` will hand back: well above any word's audio.
const EXTENSION_FETCH_LIMIT: u64 = 32 * 1024 * 1024;

/// A cross-origin read for the Yomitan backend, as a browser grants an extension's own
/// background page (see `host/audio-bridge.js`): dictionary audio from a local audio server,
/// a custom URL or a custom JSON list, none of which send CORS headers.
///
/// Deliberately narrow. Only the overlay — the one window hosting the backend — may call it.
/// Only GET and HEAD, so it reads and never acts. Anonymous: no cookie store, no credentials
/// in the URL, no page Origin. Bounded in time and size. Unlike `yomitan_request`, any host:
/// an audio source is whatever URL the reader configured in Yomitan, and its query string is
/// the term being looked up.
#[tauri::command]
async fn extension_fetch(
    window: tauri::WebviewWindow,
    url: String,
    method: Option<String>,
) -> Reply<tauri::ipc::Response> {
    if window.label() != OVERLAY {
        return Err("invalid: extension_fetch belongs to the extension host".into());
    }
    let url = reqwest::Url::parse(&url).map_err(|_| "invalid: not a URL")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("invalid: use an http:// or https:// URL".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("invalid: remove the credentials from the URL".into());
    }
    let head = match method.as_deref().unwrap_or("GET") {
        "GET" => false,
        "HEAD" => true,
        other => return Err(format!("invalid: {other} is not a read")),
    };
    tauri::async_runtime::spawn_blocking(move || {
        use std::io::Read as _;
        let client = dictionary_client(false)?;
        let request = if head { client.head(url) } else { client.get(url) };
        let response = request.send().map_err(|e| format!("native: request failed ({e})"))?;
        let status = response.status();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                // Set-Cookie never reaches the page: the request was anonymous.
                if name == reqwest::header::SET_COOKIE {
                    return None;
                }
                Some((name.to_string(), value.to_str().ok()?.to_string()))
            })
            .collect();
        // One binary frame: JSON metadata terminated by LF, then the unmodified body.
        // JSON strings escape line breaks, including those in header values.
        let mut body = serde_json::to_vec(&json!({
            "status": status.as_u16(),
            "statusText": status.canonical_reason().unwrap_or(""),
            "headers": headers,
        }))
        .map_err(|e| e.to_string())?;
        body.push(b'\n');
        let start = body.len();
        if !head {
            response
                .take(EXTENSION_FETCH_LIMIT + 1)
                .read_to_end(&mut body)
                .map_err(|e| format!("native: could not read the response ({e})"))?;
            if (body.len() - start) as u64 > EXTENSION_FETCH_LIMIT {
                return Err("native: the response is too large".into());
            }
        }
        Ok(tauri::ipc::Response::new(body))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn system_state(state: State<Shared>) -> Value {
    let view = state.view.lock().unwrap();
    json!({
        "frontmostApp": view.frontmost_app,
        "displays": platform::desktop_display_infos(),
    })
}

/// Opens the Screen Recording pane. Requesting permission is an explicit user
/// action; nothing in this app probes or prompts on its own.
#[tauri::command]
fn open_screen_capture_preferences() -> Reply<()> {
    platform::open_capture_settings()
}

/// Whether captures can hide the yellow border Windows draws around a captured window:
/// `hidden`, `denied` (turned off in Settings → Privacy & security → Screenshot borders) or
/// `unsupported` (an older Windows, or another OS). A query: Windows answers from Settings
/// without a prompt, so onboarding polls it.
#[tauri::command]
async fn capture_border_status() -> Reply<CaptureBorder> {
    #[cfg(target_os = "windows")]
    return tauri::async_runtime::spawn_blocking(capture_border).await.map_err(|e| format!("native: {e}"));
    #[cfg(not(target_os = "windows"))]
    Ok(CaptureBorder::Unsupported)
}

/// Opens Settings → Privacy & security → Screenshot borders (Windows).
#[tauri::command]
fn open_capture_border_settings() -> Reply<()> {
    #[cfg(target_os = "windows")]
    return std::process::Command::new("explorer.exe")
        .arg("ms-settings:privacy-graphicscapturewithoutborder")
        .spawn()
        .map(drop)
        .map_err(|e| format!("native: could not open Settings: {e}"));
    #[cfg(not(target_os = "windows"))]
    Err("not applicable: only Windows draws a capture border".into())
}

fn main() {
    // The Flatpak's helper on the host (flatpak.rs): Kimochi's binary, started there by the
    // sandboxed app to read and signal other programs' processes.
    #[cfg(target_os = "linux")]
    if flatpak::host::run_if_invoked() {
        return;
    }
    // `kimochi status`, `kimochi scan --wait`, …: the command line runs instead of the app, before
    // anything below could claim the single instance or quit the running app (cli/mod.rs).
    cli::run_if_invoked();
    // Restarted as administrator (`relaunch_elevated`): let the copy being replaced quit before
    // the single-instance check, which would otherwise hand this launch back to it.
    elevation::wait_for_previous_copy();
    // Added to Steam by hand and started in Gaming Mode: run again with the Gaming Mode
    // launcher's environment, before anything starts (platform/linux/gaming_launch.rs).
    // The Flatpak: the compositor's own Wayland socket, before GTK or capture connects (flatpak.rs).
    #[cfg(target_os = "linux")]
    flatpak::use_host_wayland();
    #[cfg(target_os = "linux")]
    platform::gaming_launch::relaunch_if_needed();
    boot::start();
    // A development build's pages come from the Vite dev server over plain HTTP, and WebView2
    // looks for a proxy (WPAD) before its first HTTP request: ~800 ms on every `npm run dev`
    // launch before the main window received a byte. A bundle's pages are on the custom protocol
    // and never wait for it, and keep the system proxy for what the engines fetch from the web.
    // Wry's own defaults are repeated, because the variable takes the place of its arguments.
    #[cfg(all(dev, target_os = "windows"))]
    if std::env::var_os("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").is_none() {
        std::env::set_var(
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --no-proxy-server",
        );
    }
    // Gamescope reports the focused window's host PID. The input watchdog runs in a
    // separate Flatpak process and exits before Tauri setup, so it needs the same host
    // process reader as the app before either checks X11 window ownership.
    #[cfg(target_os = "linux")]
    kimochi_capture::set_process_exe(|pid| flatpak::procfs::read_link(pid, "exe").ok());
    // The game pause guard (game_pause/guard.rs): owns paused games, resumes them if the app dies.
    if game_pause::guard::run_if_invoked() {
        return;
    }
    #[cfg(target_os = "linux")]
    if platform::steam_input::run_watchdog() {
        return;
    }
    #[cfg(target_os = "linux")]
    if platform::dictionary_images::run_check() {
        return;
    }
    if sentence_audio::run_check() {
        return;
    }
    // Debugging aid: Yama's ptrace_scope=1 otherwise lets only the launcher (Steam's reaper)
    // attach a debugger, so a hang in Gaming Mode could not be inspected over SSH.
    #[cfg(target_os = "linux")]
    if std::env::var_os("KIMOCHI_ALLOW_DEBUGGER").is_some() {
        unsafe { libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY) };
    }
    // Before WebKitGTK starts a web process: Hachidori's threaded engine (loopback.rs).
    loopback::prepare_environment();
    // Before anything claims a shortcut, the gamepad or a capture stream: any other copy
    // of Kimochi, of any build, is asked to quit first. See platform/macos/instance.rs.
    #[cfg(target_os = "macos")]
    platform::instance::take_over();
    let builder = tauri::Builder::default();
    // Elsewhere the first instance wins and a second launch just brings back its main
    // panel. Registered before every other plugin, as the plugin requires.
    #[cfg(not(target_os = "macos"))]
    // With its `deep-link` feature, a second launch carrying a `kimochi://` URL is handed to the
    // deep-link plugin's handler below before this runs.
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        if let Some(service) = app.try_state::<Shared>() {
            let settings = service.settings.clone();
            let initial = settings.get("hasCompletedOnboarding").ok().flatten();
            // Built again if needed: an unfinished onboarding window is destroyed when closed.
            let label = onboarding_panel(initial.as_ref());
            panels::with_panel(app, label, move |app, turn| {
                let _ = panels::act(turn, app, &settings, label, "show", None);
            });
        }
    }));
    let builder = builder
        // `kimochi://account` (the website's "Open Kimochi" after signing in); see account.rs.
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_http::init())
        .plugin(ext_ipc_plugin())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        // Self-updates (updater.rs); the check, download and install are our own commands.
        .plugin(tauri_plugin_updater::Builder::new().build())
        // A relay channel belongs to the page that registered it (`ext_relay_listen`), not to
        // its window: once the page reloads or navigates, a channel left behind swallows every
        // relay to that window, because a channel is preferred over the event a page without
        // one listens to. Yomitan's overlay host registers none, so after switching from
        // 10ten or Hachidori back to Yomitan, the panels' backend requests reached the dead
        // 10ten page and lookups outside the overlay never started. Each page registers
        // afresh if it uses one.
        .on_page_load(|webview, payload| {
            if webview.label() == panels::MAIN {
                boot::mark(match payload.event() {
                    tauri::webview::PageLoadEvent::Started => "main-page-started",
                    tauri::webview::PageLoadEvent::Finished => "main-page-finished",
                });
            }
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                if let Some(service) = webview.try_state::<Shared>() {
                    let previous = service.relay_channels.lock().unwrap().remove(webview.label());
                    drop(previous);
                    release_frame_pins(&service, webview.label());
                }
                if webview.label() == OVERLAY {
                    release_overlay_keys(webview.app_handle());
                }
            }
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                if let Some(service) = window.try_state::<Shared>() {
                    let previous = service.relay_channels.lock().unwrap().remove(window.label());
                    drop(previous);
                    release_frame_pins(&service, window.label());
                }
            }
        })
        // Asynchronous, and answered from a worker thread: a captured image is PNG-encoded on
        // request, which for a full-size window takes long enough to stall every window if it
        // ran on the main thread (a region drag stuttered each time the picture refreshed).
        .register_asynchronous_uri_scheme_protocol("capture", move |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                let not_found = || tauri::http::Response::builder().status(404).body(Vec::new()).unwrap();
                let Some(service) = app.try_state::<Shared>() else {
                    responder.respond(tauri::http::Response::builder().status(503).body(Vec::new()).unwrap());
                    return;
                };
                let path = request.uri().path().trim_start_matches('/').to_string();
                // A kept screenshot (screenshots.rs): JPEG from disk.
                if let Some(shot) = path.strip_prefix("shot/") {
                    responder.respond(match screenshots::serve(&app, shot) {
                        Some(jpeg) => tauri::http::Response::builder()
                            .header("Content-Type", "image/jpeg")
                            // A card's picture follows the Anki crop area, which can change.
                            .header(
                                "Cache-Control",
                                if shot.ends_with("/card") { "no-store" } else { "max-age=31536000, immutable" },
                            )
                            .header("Access-Control-Allow-Origin", "*")
                            .body(jpeg)
                            .unwrap(),
                        None => not_found(),
                    });
                    return;
                }
                let found = {
                    let images = service.images.lock().unwrap();
                    match path.strip_prefix("preview/") {
                        Some(token) => token.parse().ok().and_then(|t| images.preview(t)),
                        None => match path.strip_prefix("live/") {
                            Some(id) => id.parse().ok().and_then(|id| images.live_image(id)),
                            None => match path.strip_prefix("hover/") {
                                Some(token) => token.parse().ok().and_then(|t| images.hover_image(t)),
                                None => path.parse().ok().and_then(|id| images.frame(id)),
                            },
                        },
                    }
                    .cloned()
                };
                let response = match found.and_then(|image| image.png().ok()) {
                    Some(png) => tauri::http::Response::builder()
                        .header("Content-Type", "image/png")
                        .header("Cache-Control", "no-store")
                        // Kimochi's own pages are another origin to this scheme; without this
                        // an `<img>` still loads but `fetch` (to keep a copy) is refused.
                        .header("Access-Control-Allow-Origin", "*")
                        .body(png)
                        .unwrap(),
                    None => not_found(),
                };
                responder.respond(response);
            });
        });
    // One origin per dictionary extension (DICTIONARY_ENGINES.md §4), answered off the
    // main thread like `capture`: an extension loads hundreds of files at start.
    let builder = extensions::IDS.iter().fold(builder, |builder, &id| {
        builder.register_asynchronous_uri_scheme_protocol(id, move |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(extensions::respond(&app, id, &request));
            });
        })
    });
    let commands: Box<dyn Fn(tauri::ipc::Invoke) -> bool + Send + Sync> = Box::new(tauri::generate_handler![
        dictionary_engine_apply,
        dictionary_engine_effective,
        loopback::hachidori_origin,
        loopback::hachidori_origin_move,
        dictionary_switch::dictionary_switch_state,
        dictionary_switch::dictionary_switch_queue,
        dictionary_runtime_status,
        yomitan_profiles,
        extension_window_ensure,
        extension_store::extension_status,
        text_hook::texthook_targets,
        text_hook::texthook_custom_scripts,
        text_hook::agent::updates::agent_scripts_status,
        text_hook::agent::updates::agent_scripts_check,
        text_hook::agent::updates::agent_scripts_update,
        text_hook::texthook_start,
        text_hook::texthook_launch,
        text_hook::texthook_engine,
        text_hook::texthook_stop,
        text_hook::texthook_status,
        text_hook::texthook_select,
        text_hook::texthook_insert,
        text_hook::texthook_game_icon,
        text_hook::texthook_processes,
        text_hook::texthook_game,
        text_hook::texthook_forget,
        extension_store::extension_download_start,
        extension_store::extension_download_pause,
        extension_store::extension_download_resume,
        extension_store::extension_download_retry,
        extension_store::extension_download_cancel,
        extension_store::extension_delete,
        reader_settings_patch,
        reader_notebook_ack,
        reader::vndb::vndb_search_vns,
        reader::vndb::vndb_characters_by_vn,
        reader::vndb::vndb_fetch_image,
        reader::yomitan::yomitan_tokenize,
        reader::yomitan::yomitan_prefetch,
        reader::yomitan::yomitan_warm,
        reader::yomitan::yomitan_ankifields,
        reader::yomitan::yomitan_dictionary_media,
        reader::yomitan::yomitan_dictionary_info,
        reader::yomitan::yomitan_display_options,
        reader::yomitan::yomitan_probe,
        reader::translate::deepl_translate,
        reader::explain::explain_cancel,
        reader::explain::explain_run,
        reader::yomitan_install::install_yomitan_native_host,
        reader::yomitan_host::yomitan_host_status,
        reader::yomitan_host::yomitan_api_check,
        reader::fushi::fushi_check,
        reader::fushi::fushi_app_key,
        reader::fushi::fushi_pair_start,
        reader::fushi::fushi_pair_confirm,
        reader::fushi::fushi_forget,
        reader::fushi::fushi_fetch,
        reader::fushi::fushi_dictionaries,
        reader::popover::show_popover,
        reader::popover::reader_popup_ready,
        reader::popover::reader_popup_focus,
        reader::popover::reader_popup_play_pcm,
        reader::popover::reader_popup_stop_audio,
        reader::popover::hide_popover,
        reader::ankiconnect::anki_probe,
        reader::ankiconnect::anki_deck_names,
        reader::ankiconnect::anki_model_names,
        reader::ankiconnect::anki_model_field_names,
        reader::ankiconnect::anki_find_notes,
        reader::ankiconnect::anki_gui_browse,
        reader::ankiconnect::anki_store_media_file,
        reader::ankiconnect::anki_add_note,
        reader::ankiconnect::anki_connect_relay,
        reader::ankiconnect::anki_connect_status,
        anki_cards::anki_cards_list,
        anki_cards::anki_cards_delete,
        sentence_audio::sentence_audio_add_to_note,
        sentence_audio::sentence_audio_status,
        sentence_audio::sentence_audio_line,
        sentence_audio::sentence_audio_lines,
        sentence_audio::sentence_audio_forget,
        sentence_audio::sentence_audio_debug,
        sentence_audio::sentence_audio_clip,
        sentence_audio::sentence_audio_attach,
        screenshots::screenshots_list,
        screenshots::screenshot_status,
        screenshots::screenshot_attach,
        screenshots::screenshot_add_to_note,
        #[cfg(target_os = "linux")]
        platform::dictionary_images::linux_dictionary_image,
        #[cfg(target_os = "linux")]
        platform::speech::linux_speech_voices,
        #[cfg(target_os = "linux")]
        platform::speech::linux_speech_speak,
        #[cfg(target_os = "linux")]
        platform::speech::linux_speech_cancel,
        report,
        scan_trace::scan_trace,
        debug_report::debug_report,
        debug_report::debug_bundle_save,
        save_location::save_default_path,
        debug_report::debug_verbose_set,
        bug_report::bug_report_send,
        webview_scale::webview_scale_sync,
        storage_load,
        storage_save,
        storage_backup,
        snapshot,
        panel_pointer,
        panel_cursor,
        select_source,
        selected_source,
        preferences,
        save_preferences,
        enumerate,
        permission,
        capture_pick_source,
        capture_restore_source,
        regions,
        overlay_text_boxes,
        place_overlay,
        desktop,
        displays,
        panel,
        panel_drag,
        panel_content_height,
        dictionary,
        view_flags,
        clear,
        scan,
        capture_frame,
        capture_frame_source,
        capture_preview,
        retain_frame,
        observer_status,
        ocr_frame,
        scan_state,
        permission_status,
        capture_border_status,
        open_capture_border_settings,
        watch_source,
        settings_get,
        settings_set,
        settings_all,
        source_catalog,
        source_thumbnail,
        source_icon,
        source_preview,
        source_hover_preview,
        layer_outputs,
        source_live_thumbnail,
        source_window_state,
        accessibility_status,
        request_accessibility,
        commit_source,
        source_elevation,
        relaunch_elevated,
        commit_anki_crop,
        clear_source,
        open_source_picker,
        pointer_display,
        pointer_location,
        activate_source,
        extension_fetch,
        region_keys,
        controller_nav,
        game_pause::app::game_pause_status,
        game_cursor::game_cursor_status,
        game_pause::app::game_pause_beat,
        game_pause::app::game_pause_resume_all,
        game_pause::app::game_pause_spans,
        panel_controller_input,
        gaming_keyboard_show,
        return_to_game,
        hotkeys_load,
        hotkeys_save,
        hotkeys_reapply,
        hotkeys_suspend,
        trigger_action,
        texthooker_send,
        clipboard_write,
        browser_bridge::browser_bridge_status,
        browser_bridge::browser_scan_result,
        browser_bridge::browser_rescan,
        browser_bridge::browser_extension_folder,
        browser_bridge::browser_sessions,
        browser_bridge::browser_engines,
        browser_bridge::browser_session_reply,
        history_add,
        history_add_many,
        history_delete,
        history_clear,
        log_lines::log_recent,
        reading_history::reading_history_append,
        reading_history::reading_history_summary,
        reading_history::reading_history_stats,
        reading_history::reading_history_kanji,
        reading_history::reading_history_export,
        stats_api::stats_api_status,
        cli::install::cli_status,
        cli::install::cli_install,
        cli::install::cli_uninstall,
        history_merge_reset,
        ext_relay,
        ext_relay_listen,
        ext_relay_bytes,
        ext_relay_ws_info,
        extensions::ext_save_file,
        window_bounds,
        popup_window,
        overlay_drag,
        yomitan_request,
        cloud::tts_speak,
        cloud::cloud_translate,
        account::account_status,
        account::account_link_start,
        account::account_link_cancel,
        account::account_link_open,
        account::account_sign_out,
        account::account_refresh,
        account::account_open_web,
        account::account_create_local,
        account::account_update_local,
        account::account_set_server,
        account::account_switch,
        account::account_remove,
        account::profile_current,
        boot_log::boot_log_bundle,
        sync::sync_status,
        sync::sync_now,
        sync::sync_log,
        sync::sync_log_clear,
        sync::sync_conflict_resolve,
        sync::sync_hold_ready,
        sync::sync_local_changed,
        sync::sync_export,
        system_state,
        app_quit,
        open_screen_capture_preferences,
        platform_capabilities,
        gnome_overlay,
        niri_shortcuts,
        linux_window_geometry,
        steam_library::steam_library_status,
        steam_library::steam_library_add,
        activity::activity_post,
        model_store::model_status,
        model_store::model_download_start,
        model_store::model_download_pause,
        model_store::model_download_resume,
        model_store::model_download_retry,
        model_store::model_download_cancel,
        model_store::model_delete,
        updater::update_status,
        updater::update_check,
        updater::update_download,
        updater::update_cancel,
        updater::update_install,
        updater::update_retry,
        updater::update_dismiss,
        updater::changelog,
        app_location::app_location,
        app_location::app_move_to_applications,
        app_location::app_location_dismiss,
    ]);
    builder
        // The invoke guard: an extension window (`ext-<id>`) runs extension code in a top
        // document that has Tauri's IPC, so only the commands its host needs get through
        // (`extensions::EXTENSION_WINDOW_COMMANDS`). Plugin commands never reach this handler;
        // capabilities/extension-windows.json limits those.
        .invoke_handler(move |invoke: tauri::ipc::Invoke| {
            let label = invoke.message.webview_ref().label().to_string();
            if let Err(message) = extensions::command_allowed(&label, invoke.message.command()) {
                refuse_extension_command(invoke.message.webview_ref().app_handle(), &label, invoke.message.command());
                invoke.resolver.reject(message);
                return true;
            }
            commands(invoke)
        })
        .setup(move |app| {
            boot::mark("setup-start");
            #[cfg(target_os = "linux")]
            platform::initialize_wayland_overlay();
            // Hyprland (Omarchy's floating workspaces): no compositor title bar over Kimochi's own.
            #[cfg(target_os = "linux")]
            platform::hyprland_windows::hide_titlebars();
            let handle = app.handle().clone();
            debug_report::install(&handle);
            // Before any window is built: why one could not be is only ever logged.
            native_log::install();
            // An older Kimochi Yomitan API helper is brought up to the version this build pins.
            reader::yomitan_install::update_if_outdated(handle.clone());
            // Before any window loads: the WebView must never expire the dictionary engines'
            // website data (IndexedDB, OPFS), wherever it lives. Recorded once the log exists.
            let website_data = platform::keep_website_data();
            #[cfg(target_os = "linux")]
            platform::gnome::start(handle.clone());
            #[cfg(target_os = "linux")]
            exit_on_signals(handle.clone());
            steam_library::start();
            if let Ok(evidence) = path(&handle, "evidence.jsonl") {
                record_panics(evidence);
            }
            let store = Arc::new(Settings::load(path(&handle, "settings.json")?));
            // Resumes whatever an earlier run left paused, then follows the setting.
            game_pause::app::start(&handle, game_pause::app::enabled(&store));
            // "Keep the mouse cursor visible in games": follows the setting and the selected window.
            game_cursor::start(&handle);
            // Before any window is built, so none shows the system's appearance first.
            apply_appearance(&handle, store.get("appearance").ok().flatten().as_ref());
            // Before the first download: the mirror's fallbacks go to the log.
            {
                let reporter = handle.clone();
                download_mirror::set_report(move |value| {
                    if let Some(service) = reporter.try_state::<Shared>() {
                        record(&reporter, &service, value);
                    }
                });
            }
            // Before anything asks whether a local engine's models are ready.
            model_store::install(&handle).map_err(std::io::Error::other)?;
            text_hook::install(&handle);
            // Before any window is built: the windows' engine and Yomitan's files come from it.
            let engine_store = {
                let reporter = handle.clone();
                extension_store::install(
                    &handle,
                    move |value| {
                        if let Some(service) = reporter.try_state::<Shared>() {
                            record(&reporter, &service, value);
                        }
                    },
                    |app, id, _| {
                        // A switch waiting for this download is made first, so the windows move once.
                        dictionary_switch::on_download_change(app, id);
                        follow_effective_engine(app)
                    },
                    follow_engine_update,
                )
                .map_err(std::io::Error::other)?
            };
            // The Wayland portal's restore token lives in settings so the picker is not
            // shown again on every launch. A no-op store everywhere else.
            kimochi_capture::set_portal_token_store(Box::new(PortalTokens(store.clone())));
            // Capture may be unavailable (an OS without a backend yet): the reader,
            // dictionary, texthooker and settings still start, and the UI is told why.
            // KDE Plasma ≤ 6.7 lets only a desktop-file-authorized executable capture natively.
            #[cfg(target_os = "linux")]
            platform::native::authorize_kwin();
            // GNOME: the extension the reader set up (welcome guide) follows the app's version;
            // one from an older Kimochi has no window list yet. Shortcuts are applied after this.
            #[cfg(target_os = "linux")]
            let _ = platform::gnome::keep_current();
            let (backend, capture_unavailable) = match platform_backend() {
                Ok(backend) => (backend, None),
                Err(e) => (
                    Box::new(UnavailableBackend::new(e.message.clone())) as Box<dyn CaptureBackend>,
                    Some(e.message),
                ),
            };
            #[cfg(target_os = "linux")]
            let backend = platform::capture::protect(handle.clone(), backend);
            let service: Shared = Arc::new(Service {
                backend: Mutex::new(backend),
                observer: Mutex::new(text_observer::Observers::new(&handle)),
                images: Mutex::new(Default::default()),
                settings: store.clone(),
                selection: Mutex::new(None),
                watching: Mutex::new(None),
                source_fullscreen: AtomicBool::new(false),
                relay_seq: Mutex::new(HashMap::new()),
                relay_channels: Mutex::new(HashMap::new()),
                scanning: AtomicBool::new(false),
                thumbnails: Mutex::new(HashMap::new()),
                icons: Mutex::new(HashMap::new()),
                view: state::ViewStore::new(View {
                    status: "Choose a source; preview before sending to OCR.".into(),
                    overlay_visible: true,
                    text_overlay_visible: true,
                    auto_ocr: restored_auto_ocr(&store),
                    frontmost_app: platform::frontmost_app(),
                    ..View::default()
                }),
            });
            app.manage(service.clone());
            record(&handle, &service, website_data);
            // Before any window is built: their preludes name Hachidori's origin, the loopback
            // one on macOS and Linux once its storage lives there (loopback.rs).
            let hachidori_origin = loopback::install(&handle);
            eprintln!("kimochi: {hachidori_origin}");
            record(&handle, &service, hachidori_origin);
            {
                // A pending copy of Hachidori's storage to its loopback origin runs once the
                // session has settled, in a hidden window of its own.
                let app = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(15));
                    panels::later(&app.clone(), move |app, turn| {
                        if let Err(error) = loopback::start_migration(turn, app) {
                            if let Some(service) = app.try_state::<Shared>() {
                                record(app, &service, json!({ "check": "hachidori-migration", "phase": "failed-to-start", "error": error }));
                            }
                        }
                    });
                });
            }
            // Before any window is built: the windows ask which profile's files to open.
            account::install(&handle).map_err(std::io::Error::other)?;
            reader::fushi::install(&handle);
            {
                // Self-updates: the shared status every window reads, and (in a bundle) the
                // quiet periodic check. The reporter writes to the evidence log like the engine
                // store's does.
                let reporter = handle.clone();
                updater::install(
                    &handle,
                    move |value| {
                        if let Some(service) = reporter.try_state::<Shared>() {
                            record(&reporter, &service, value);
                        }
                    },
                    shutdown_platform,
                );
            }
            {
                // A switch that was waiting for its download when the app quit ("Use when
                // downloaded"): its download carries on, or the switch is made if it finished
                // (before the windows' engine is worked out, so they are built for it).
                let pending = dictionary_switch::resume_at_launch(&handle, &service);
                // The windows are built below for the effective engine.
                let selected = extensions::selected_engine(&store);
                let effective = extensions::dictionary_engine(&store);
                *APPLIED_ENGINE.lock().unwrap_or_else(|p| p.into_inner()) = Some(effective.clone());
                extension_store::set_app_origin_engine(&effective);
                let onboarded = store.get("hasCompletedOnboarding")?.and_then(|v| v.as_bool()) == Some(true);
                // The one download that starts at launch: the engine the user already chose, when
                // its files are missing (an app update moved its pin, or the build they upgraded
                // from bundled it). Their dictionaries are in the WebView's storage and were never
                // touched; lookups come back when it is ready. A first run chooses in onboarding.
                // The choice itself, not the engine it stands for in another language: a launch
                // never downloads an engine the user did not choose.
                // Before setup is complete, only a download the user started there and a quit
                // paused (onboarding's engine step lets them carry on while it downloads).
                let chosen = extensions::chosen_engine(&store);
                let paused = extension_store::status(&handle, &chosen).is_some_and(|status| status.state == "paused");
                let started = (onboarded || paused) && extension_store::ensure_selected(&handle, &chosen);
                // Engines the user downloaded that this build pins anew update in the background;
                // the selected one keeps working on its earlier release until the new one is
                // verified. Nothing is downloaded that was never downloaded.
                let updating = extension_store::start_updates(&handle, &selected);
                let value = json!({
                    "check": "dictionary-engine-startup",
                    "selected": selected,
                    "effective": effective,
                    "downloading": started,
                    "updating": updating,
                    "pending": pending,
                    "store": engine_store.root().display().to_string(),
                });
                eprintln!("kimochi: {value}");
                service.log(value);
            }
            if let Some(report) = platform::instance_report() {
                service.log(report);
            }
            // Outside Applications the panels offer the move (app_location.rs); a bug report
            // should say where the app was running from.
            let location = app_location::app_location();
            if location.needs_move {
                let mut value = serde_json::to_value(&location).unwrap_or_default();
                value["check"] = json!("app-location");
                record(&handle, &service, value);
            }
            if let Some(reason) = capture_unavailable {
                let _ = CAPTURE_UNAVAILABLE.set(reason.clone());
                service.log(json!({
                    "check": "capture-backend",
                    "status": "unavailable",
                    "detail": reason,
                }));
            }
            app.manage(meiki_ocr::MeikiState::default());
            app.manage(manga_ocr::MangaState::default());
            app.manage(pp_ocr::PpState::default());
            app.manage(vocr::VocrState::default());
            manga_ocr::prewarm(&handle);

            boot::mark("setup-state-ready");
            // The main window first, and shown: it is what the reader is waiting for. Every other
            // window (the reader popup, the overlay, the popup host, an engine's window) and the
            // tray, shortcuts and watchers follow in `finish_setup`, once the main window has
            // painted (boot.rs), so none of them competes with its first frame for the main thread.
            // Without it there is no app. Not an `Err` from here: Tauri panics on one, so Kimochi
            // vanished without a word (#527).
            if let Err(error) = panels::create_eager(&handle, &store) {
                startup_failure::report(&handle, &service, &error);
                handle.exit(1);
                return Ok(());
            }
            boot::mark("main-built");
            // Shared first-run omission: every platform previously ignored the persisted flag.
            let initial_panel = onboarding_panel(store.get("hasCompletedOnboarding")?.as_ref());
            panels::with_panel(&handle, initial_panel, {
                let store = store.clone();
                let initial_panel = initial_panel.to_string();
                move |app, turn| {
                    // Kimochi opens in front and focused, like any app the reader just launched;
                    // shown inactive it sat behind everything, last in the app switcher.
                    let _ = panels::act(turn, app, &store, &initial_panel, "show", None);
                    boot::mark("main-shown");
                }
            });

            let logger = {
                let service = service.clone();
                Arc::new(move |value: Value| service.log(value)) as Arc<dyn Fn(Value) + Send + Sync>
            };
            let hooker = Arc::new(texthooker::Texthooker::new(store.clone(), logger));
            hooker.start();
            app.manage(hooker);
            browser_bridge::install(&handle);

            anki_cards::install(&handle);
            let sentence_audio = sentence_audio::SentenceAudio::new(handle.clone(), store.clone());
            sentence_audio.settings_changed();
            app.manage(sentence_audio);
            app.manage(screenshots::install(&handle, store.clone()));
            // The local stats API (Settings → Stats), when it is switched on.
            app.manage(stats_api::install(&handle, store.clone()));

            spawn_source_restore(handle.clone(), service.clone());

            // Publishing the CLI endpoint syncs the file to disk. Keep that wait off the event loop.
            let publish = {
                let (handle, service) = (handle.clone(), service.clone());
                move || match cli::server::start(&handle) {
                    Ok(listening) => record(&handle, &service, listening),
                    Err(error) => record(&handle, &service, json!({ "check": "cli-listener-failed", "error": error })),
                }
            };
            tauri::async_runtime::spawn_blocking(publish);

            boot::mark("services-started");
            {
                let (service, store) = (service.clone(), store.clone());
                boot::after_main_ready(&handle, move |app| {
                    panels::later(app, move |app, turn| {
                        if let Err(error) = finish_setup(turn, app, &service, &store) {
                            eprintln!("kimochi: startup failed: {error}");
                            record(app, &service, json!({ "check": "startup-failed", "error": error.to_string() }));
                        }
                    });
                });
            }
            boot::mark("setup-end");
            Ok(())
        })
        .build(context())
        .expect("Kimochi runtime")
        .run(|app, event| {
            if let tauri::RunEvent::Ready = event {
                boot::mark("event-loop-ready");
            }
            #[cfg(target_os = "linux")]
            if let tauri::RunEvent::ExitRequested { api, code, .. } = &event {
                if platform::gamescope::prepare_exit(app, code.unwrap_or(0)) { api.prevent_exit(); }
            }
            // Every quit path (tray, menu, main window, app_quit) ends here: pause model
            // downloads so their partial files are kept and resumed next launch.
            if let tauri::RunEvent::Exit = event {
                // Every quit path, not only the few that called it before exiting (tray Quit and
                // closing the main window did not): Hyprland keeps the binds Kimochi added until
                // they are removed, and the dictionary Shift's would outlive Kimochi.
                shutdown_platform();
                // Let an observer read in progress finish before exit tears down its engine's
                // runtime under it (Auto OCR watching at quit crashed in ONNX Runtime).
                let running = text_observer::shutdown(std::time::Duration::from_millis(1500));
                if running > 0 {
                    eprintln!("kimochi: {running} text observer(s) still reading at exit");
                }
                model_store::shutdown(app);
                // The game runs again before Kimochi goes (its guard would do it a moment later).
                game_pause::app::shutdown();
                text_hook::shutdown();
                cli::server::stop();
                extension_store::shutdown(app);
            }
        });
}

/// Everything `setup` leaves until the main window has painted (`boot::after_main_ready`): the
/// other windows, in the order they were always built, then the menu, tray, shortcuts and
/// watchers. Runs once, in a main-thread turn of its own.
fn finish_setup(
    turn: &panels::MainTurn,
    app: &tauri::AppHandle,
    service: &Shared,
    store: &Arc<Settings>,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let handle = app.clone();
    let (service, store) = (service.clone(), store.clone());
    // Only pre-build the Yomitan API popover window at boot when custom-api is selected (or in
    // the popup smoke test). For Yomitan / Hachidori / 10ten users this avoids spawning an idle
    // ~200 MB WebView process at startup; `show_popover` still creates level 0 lazily on demand
    // via `prepare_level` (e.g. for Notebook popovers or if the user switches to custom-api).
    let prebuild_reader_popup = {
        let custom_api = store
            .get_path(&["yomitanSettings", "popupType"])
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(|s| s == "custom-api"))
            .unwrap_or(false);
        #[cfg(debug_assertions)]
        let smoke = std::env::var_os("KIMOCHI_READER_POPUP_SMOKE").is_some();
        #[cfg(not(debug_assertions))]
        let smoke = false;
        custom_api || smoke
    };
    if prebuild_reader_popup && !reader::popover::framed() {
        let reader_popup = reader::popover::build_window(&handle, 0)?;
        boot::mark("reader-popup-built");
        make_panel(&handle, &service, &reader_popup);
        reader::popover::mark_panel_ready(0);
    }
    // Opt-in native regression: only the API popup, no source restore or OCR.
    #[cfg(debug_assertions)]
    if std::env::var_os("KIMOCHI_READER_POPUP_SMOKE").is_some() {
        let smoke_app = handle.clone();
        tauri::async_runtime::spawn(async move {
            let result = reader::popover::smoke(smoke_app.clone()).await;
            eprintln!("reader-popup-smoke: {result:?}");
            smoke_app.exit(if result.is_ok() { 0 } else { 1 });
        });
        return Ok(());
    }

    // The overlay's Yomitan host, bundled from host/yomitan/ by scripts/prepare.mjs
    // (DICTIONARY_ENGINES.md §11.4) and read through the asset resolver like the panel
    // shim and the generic host, rather than compiled in: a host edit is a `dist/`
    // rebuild, and a bundle without it fails here, loudly, instead of starting an overlay
    // with no dictionary backend.
    let overlay_shim =
        extensions::init_script(&handle, OVERLAY, "/spike/shim.js").map_err(std::io::Error::other)?.unwrap_or_default();
    let overlay_builder =
        tauri::WebviewWindowBuilder::new(app, OVERLAY, tauri::WebviewUrl::App("ui/overlay.html".into()))
            .title("Kimochi OCR Overlay")
            // This WebView owns the automatic observer and dictionary backend even
            // when the reader is in another app. macOS 14+ supports this policy.
            .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
            .decorations(false)
            .transparent(true)
            .accept_first_mouse(true)
            .resizable(false)
            .shadow(false)
            .always_on_top(true)
            .content_protected(settings::exclude_from_capture(&store))
            .focused(false)
            .inner_size(1728., 1117.)
            // Only the overlay hosts the Yomitan backend. Panels get the relay shim
            // instead, so there is never a second writer on the same IndexedDB. The
            // generic extension host follows; exactly one of the two installs. The label
            // prelude names the window but leaves it outside the frame bands (base 0).
            .initialization_script_for_all_frames(platform::platform_prelude())
            .initialization_script_for_all_frames(panels::label_prelude(
                OVERLAY,
                &extensions::dictionary_engine(&store),
            ))
            .initialization_script_for_all_frames(overlay_shim)
            .on_navigation({
                // `tauri dev` loads every page from `build.devUrl` (the Vite dev server in
                // `vite.dev.config.ts`) rather than the `tauri://` protocol, so a dev build must
                // also accept that origin or the overlay's own page is blocked and the
                // dictionary backend never starts.
                // Bundles (custom-protocol) stay locked to the app origin
                // (`tauri://localhost` on macOS; see `platform::app_origin`).
                let dev_origin = if cfg!(dev) { app.config().build.dev_url.as_ref().map(|u| u.origin()) } else { None };
                // The extension engines' background and offscreen documents are iframes on
                // their own origins, and WebKit asks this policy about subframes too.
                move |u| {
                    u.as_str() == "about:blank"
                        || platform::is_app_url(u)
                        || platform::is_extension_url(u)
                        || dev_origin.as_ref().is_some_and(|origin| &u.origin() == origin)
                }
            });
    // After the Yomitan shim, in the same all-frames list.
    let overlay_builder =
        match extensions::init_script(&handle, OVERLAY, extensions::EXT_HOST).map_err(std::io::Error::other)? {
            Some(script) => overlay_builder.initialization_script_for_all_frames(script),
            None => overlay_builder,
        };
    #[cfg(target_os = "linux")]
    let overlay_builder = {
        let overlay_builder = overlay_builder.focusable(false);
        if platform::wayland_layer_overlay() {
            overlay_builder.visible(false).resizable(true).inner_size(1., 1.)
        } else {
            // Unsupported Wayland keeps only the hidden OCR host, never a detached reader.
            overlay_builder.visible(false)
        }
    };
    let overlay = overlay_builder.build()?;
    boot::mark("overlay-built");
    #[cfg(target_os = "linux")]
    let ignore_cursor_events = !platform::wayland_overlay_unavailable();
    #[cfg(not(target_os = "linux"))]
    let ignore_cursor_events = true;
    #[cfg(target_os = "linux")]
    if !platform::wayland_layer_overlay() {
        overlay.set_ignore_cursor_events(ignore_cursor_events)?;
    }
    #[cfg(not(target_os = "linux"))]
    overlay.set_ignore_cursor_events(ignore_cursor_events)?;
    // Pointing at a word must not rearrange the reader's desktop, and clicking
    // one must not take the keyboard out of their game. See `platform::make_panel`.
    make_panel(&handle, &service, &overlay);

    // Only the Log's Yomitan frontend needs a separate native popup window.
    ensure_popup_host(turn, app, &service, &extensions::dictionary_engine(&store))?;

    // The active extension engine's hidden window (DICTIONARY_ENGINES.md §5.4), where
    // its background and offscreen documents keep first-party, persistent storage.
    // Yomitan (and the Yomitan API) need none. A failure is recorded, not fatal: the
    // overlay's hub asks again when it starts and reports why the engine is down.
    {
        let engine = extensions::dictionary_engine(&store);
        if extensions::IDS.contains(&engine.as_str()) {
            let result = panels::in_setup(&handle, |app, turn| panels::extension_window(turn, app, &engine, false));
            let _ = record_extension_window(&handle, &engine, "startup", result);
        }
    }

    // The app menu belongs in the macOS menu bar. Elsewhere a window menu would be
    // attached to every window, including the transparent overlay. A release build
    // has the standard menus, with About Kimochi opening Settings → About in place of
    // the system's about panel, and Settings… (⌘,); a debug build keeps the Panels
    // menu, which reaches every window and the test fixtures.
    #[cfg(target_os = "macos")]
    {
        let menu = tauri::menu::Menu::default(app)?;
        if let Some(tauri::menu::MenuItemKind::Submenu(app_menu)) = menu.items()?.first() {
            // The default menu's first item is the system about panel.
            app_menu.remove_at(0)?;
            let about = tauri::menu::MenuItemBuilder::with_id("app-about", "About Kimochi").build(app)?;
            app_menu.insert(&about, 0)?;
            let settings = tauri::menu::MenuItemBuilder::with_id("app-settings", "Settings…")
                .accelerator("CmdOrCtrl+,")
                .build(app)?;
            // After About and its separator.
            app_menu.insert_items(&[&settings, &tauri::menu::PredefinedMenuItem::separator(app)?], 2)?;
        }
        app.set_menu(menu)?;
    }
    #[cfg(all(target_os = "macos", debug_assertions))]
    {
        let menu = app.menu().ok_or("the app menu is set above")?;
        let panel_menu = tauri::menu::SubmenuBuilder::new(app, "Panels")
            .text("log", "Kimochi")
            .text("choose-source", "Select Source")
            .text("settings", "Settings")
            .text("dictionary", "Dictionary")
            .text("diagnostics", "Diagnostics")
            .text("fixture", "Japanese Fixture")
            .text("fixture-chunks", "Split-Word Fixture")
            .build()?;
        menu.append(&panel_menu)?;
    }
    {
        let store = store.clone();
        app.on_menu_event(move |app, event| {
            let label = event.id().as_ref();
            if label == "app-about" {
                let _ = tray::open_settings(app, Some("about"));
            } else if label == "app-settings" {
                let _ = tray::open_settings(app, None);
            } else if label == "choose-source" {
                let _ = choose_source(app, &store);
            } else if panels::spec(label).is_some() {
                // A lazy panel is built in a later main-thread turn, never inside
                // this callback; an existing one is shown at once, as before.
                let (store, target) = (store.clone(), label.to_string());
                panels::with_panel(app, label, move |app, turn| {
                    let _ = panels::act(turn, app, &store, &target, "show", None);
                });
            }
        });
    }

    tray::setup(&handle).map_err(std::io::Error::other)?;
    let shortcuts = hotkeys::apply(&handle, &store);
    record(&handle, &service, json!({ "check": "hotkeys-applied", "result": shortcuts }));
    #[cfg(target_os = "linux")]
    platform::gamescope::start();
    #[cfg(target_os = "linux")]
    platform::gamescope::watch_shown(&handle);
    gamepad::start(&handle, &service);

    {
        // Sleep and wake: the macOS equivalent of Electron's powerMonitor.
        let sleep_handle = handle.clone();
        let wake_handle = handle.clone();
        let activate_handle = handle.clone();
        let activate_service = service.clone();
        platform::observe_workspace(
            move || {
                let _ = sleep_handle.emit("system-suspend", json!({}));
            },
            move || {
                let _ = wake_handle.emit("system-resume", json!({}));
            },
            move |name| {
                activate_service.view.lock().unwrap().frontmost_app = Some(name.clone());
                let _ = activate_handle
                    .emit("frontmost-app", json!({ "appName": name, "pid": platform::frontmost_pid_for(&name) }));
            },
        );
    }

    spawn_state_broadcast(handle.clone(), service.clone());
    #[cfg(target_os = "windows")]
    match platform::start_mouse_guard(&handle) {
        Ok(()) => service.log(json!({"check": "overlay-click-guard", "installed": true})),
        Err(error) => service.log(json!({"check": "overlay-click-guard", "error": error})),
    }
    spawn_cursor_poll(handle.clone(), service.clone());
    spawn_source_watch(handle.clone(), service.clone());
    spawn_focus_watch(handle.clone(), service.clone());
    #[cfg(target_os = "windows")]
    platform::start_fullscreen_watch(&handle, service.clone());
    // Magpie puts its scaled picture of a game over everything each time the game comes to the
    // front; its broadcast is the moment to put the overlay and pop-ups back over it. Where text
    // is drawn follows by itself (`platform::scaler`).
    #[cfg(target_os = "windows")]
    {
        let scaler_handle = handle.clone();
        let scaler_service = service.clone();
        platform::watch_scaler(move |change| {
            if change == platform::ScalerChange::Front {
                platform::raise_over_fullscreen(&scaler_handle, &scaler_service);
            }
            record(
                &scaler_handle,
                &scaler_service,
                json!({ "check": "magpie", "change": change.name(), "session": platform::scaler_report() }),
            );
        });
    }
    spawn_display_watch(handle.clone(), store.clone());
    // No download starts at launch: a local engine selected before its models were
    // downloaded (an upgrade from a build that bundled them) reports `absent`, and the
    // user starts it from Settings → OCR, where the button names the size.
    spawn_capabilities_watch(handle.clone(), service.clone());
    // A language this computer's engine cannot read (chosen on another computer, or the engine's
    // OS changed) gets one that can.
    follow_language(&handle, &store, true);
    setup_deep_links(&handle);
    boot::mark("deferred-setup-end");
    Ok(())
}

/// The generated context with the dictionary engines layered over the embedded `dist/`: Yomitan's
/// paths at the app origin root are answered from its download (`extension_store::EngineAssets`),
/// so Yomitan keeps its origin, and its users' IndexedDB, without being in the binary.
fn context() -> tauri::Context {
    let mut context = tauri::generate_context!();
    // A development build reads `frontendDist` from the machine that built it; one run on another
    // (a Steam Deck loading the UI from a dev server elsewhere, scripts/steam-deck/hot-reload.sh)
    // names the `src-tauri` folder whose `../dist` it reads instead.
    #[cfg(dev)]
    if let Some(parent) = std::env::var_os("KIMOCHI_DEV_CONFIG_PARENT") {
        context.with_config_parent(parent);
    }
    let embedded = context.set_assets(Box::new(extension_store::NoAssets));
    context.set_assets(Box::new(extension_store::EngineAssets::new(embedded)));
    context
}

/// `kimochi://` URLs: those opened while Kimochi runs (forwarded by the single-instance plugin on
/// Windows and Linux) and the one it was launched with.
fn setup_deep_links(app: &tauri::AppHandle) {
    use tauri_plugin_deep_link::DeepLinkExt;
    // A bundle registers the scheme when it is installed (Info.plist, the NSIS installer, the
    // .deb's desktop file). An AppImage and a development build register it themselves.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    if cfg!(debug_assertions) || std::env::var_os("APPIMAGE").is_some() {
        let _ = app.deep_link().register_all();
    }
    let handle = app.clone();
    app.deep_link().on_open_url(move |event| {
        let urls: Vec<String> = event.urls().iter().map(|u| u.to_string()).collect();
        account::handle_urls(&handle, &urls);
    });
    if let Ok(Some(urls)) = app.deep_link().get_current() {
        let urls: Vec<String> = urls.iter().map(|u| u.to_string()).collect();
        account::handle_urls(app, &urls);
    }
}

/// Only an explicitly completed setup skips onboarding; absent or malformed values are first run.
fn onboarding_panel(completed: Option<&Value>) -> &'static str {
    if completed.and_then(Value::as_bool) == Some(true) {
        panels::MAIN
    } else {
        "welcome"
    }
}

/// Resolve the previously selected source against a fresh enumeration, off the UI
/// thread.
///
/// Capture source ids are session-scoped, so the persisted id is a hint, not an
/// address. Copying it straight into the selection would claim a restore that has not
/// happened, and on a recycled id it would silently point at a different window. When
/// the description cannot be resolved unambiguously the app stays unselected and says
/// so, which is the honest outcome.
///
/// Enumeration needs Screen Recording, but does not prompt for it: capture-core
/// preflights the permission and returns an error instead of opening a dialog.
fn spawn_source_restore(app: tauri::AppHandle, service: Shared) {
    std::thread::spawn(move || {
        #[cfg(target_os = "linux")]
        if platform::gamescope::active()
            && service.backend.lock().is_ok_and(|backend| backend.capabilities().system_picker_required)
        {
            // Gamescope shares its composed game screen without a picker UI.
            // Its portal may provide no restore token, so saved source ids alone
            // cannot restore a stream. Reopen sharing even on first launch.
            service.set_status("Selecting the Gaming Mode screen…");
            match sources::pick_source(&service) {
                Ok(result) if result["picked"] == json!(true) => {
                    service.set_status("Gaming Mode screen selected.");
                    service.log(json!({"check":"gaming-mode-source-select","status":"selected"}));
                }
                Ok(result) => {
                    let message = kimochi_capture::last_portal_pick_error().unwrap_or_else(|| {
                        result["message"].as_str().unwrap_or("Screen sharing was not selected.").to_string()
                    });
                    service.set_status(format!("Gaming Mode screen not selected: {message} Choose Source to retry."));
                    service.log(json!({"check":"gaming-mode-source-select","status":"not-selected","reason":result["reason"],"message":message}));
                }
                Err(error) => {
                    service.set_status(format!(
                        "Could not select the Gaming Mode screen: {error}. Choose Source to retry."
                    ));
                    service.log(json!({"check":"gaming-mode-source-select","status":"error","error":error}));
                }
            }
            return;
        }
        let saved = service.settings.get("lastSelectedSource").ok().flatten().filter(|v| v.is_object());
        // Gaming Mode always starts reading something: the saved app if it is running,
        // else the game being played, else the screen.
        #[cfg(target_os = "linux")]
        if platform::gaming_sources::active() {
            let live = platform::gaming_sources::sources();
            let restored = saved.as_ref().and_then(|saved| match sources::resolve_saved_source(saved, &live) {
                sources::Restored::Exact(id) | sources::Restored::Matched(id) => {
                    live.iter().find(|s| s.id == id).cloned()
                }
                _ => None,
            });
            if let Some(source) = restored.or_else(platform::gaming_sources::default_source) {
                let _ = sources::select_keeping_crop(&service, &source.id);
                service.set_status(format!("Reading · {}", source.name));
                service.log(json!({"check":"gaming-mode-source-select","status":"selected","sourceId":source.id}));
            }
            platform::gaming_sources::follow(service.clone());
            return;
        }
        let Some(saved) = saved else {
            return;
        };
        #[cfg(target_os = "linux")]
        if service.backend.lock().is_ok_and(|backend| backend.capabilities().system_picker_required)
            && !service.settings.get_or::<String>(PORTAL_TOKEN_KEY, String::new()).is_empty()
        {
            service.set_status("Restoring the previous screen share…");
            match sources::pick_source(&service) {
                Ok(result) if result["picked"] == json!(true) => {
                    service.set_status("Restored the previous screen share.");
                }
                Ok(result) => service.set_status(format!(
                    "Screen share not restored: {} Choose New Source to share again.",
                    kimochi_capture::last_portal_pick_error()
                        .as_deref()
                        .unwrap_or(result["message"].as_str().unwrap_or("Sharing was cancelled."))
                )),
                Err(error) => service
                    .set_status(format!("Could not restore screen share: {error}. Choose New Source to share again.")),
            }
            return;
        }
        let live = match service.backend.lock() {
            Ok(mut backend) => match backend.enumerate() {
                Ok(live) => live,
                Err(e) => {
                    service
                        .set_status(format!("Could not restore the previous source ({}). Choose a source.", e.message));
                    return;
                }
            },
            Err(_) => return,
        };
        let name = saved.get("name").and_then(Value::as_str).unwrap_or("the previous source").to_string();
        match sources::resolve_saved_source(&saved, &live) {
            sources::Restored::Exact(id) | sources::Restored::Matched(id) => {
                *service.selection.lock().unwrap() = Some(id.clone());
                let source = live.iter().find(|s| s.id == id);
                // Persist the live id so the next launch starts from a current hint.
                if let Some(source) = source {
                    let changes = sources::restored_changes(&service.settings, source);
                    let paths: Vec<Vec<&str>> =
                        changes.iter().map(|(path, _)| path.iter().map(String::as_str).collect()).collect();
                    let writes: Vec<(&[&str], Value)> =
                        paths.iter().zip(&changes).map(|(path, (_, v))| (path.as_slice(), v.clone())).collect();
                    let _ = service.settings.set_many(&writes);
                }
                let name = source.filter(|s| s.kind == "display").map_or(name, |s| s.name.clone());
                service.set_status(format!("Restored source · {name}"));
                // A game that runs as administrator hides its keys from Kimochi (#216).
                elevation::notify(&app, &service);
            }
            sources::Restored::Ambiguous => {
                service.set_status(format!("Several sources match {name}; choose the one you want."))
            }
            sources::Restored::Gone => service.set_status(format!("{name} is no longer available; choose a source.")),
        }
    });
}

/// Re-class a finished window as a non-activating panel, and record the outcome.
///
/// Recorded rather than silently attempted: whether this window activates the app when
/// it is clicked is the difference between a reader's window order staying still and
/// being rewritten under them, and the failure is invisible from the outside.
fn make_panel(app: &tauri::AppHandle, service: &Shared, window: &tauri::WebviewWindow) {
    let value = match platform::make_panel(window) {
        Ok(converted) => json!({
            "check": "window-panel",
            "window": window.label(),
            "panel": converted,
        }),
        Err(error) => json!({
            "check": "window-panel-failed",
            "window": window.label(),
            "error": error,
            "note": "Clicking this window will activate the app, which reorders every window it owns.",
        }),
    };
    record(app, service, value);
}

// Window and CLI writes announce dotted keys and their parent. Sync and
// profile changes announce top-level keys only. Accept either independently.
fn affects_source_state(payload: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Change {
        key: String,
    }
    serde_json::from_str::<Change>(payload)
        .is_ok_and(|change| matches!(change.key.split('.').next(), Some("ankiCropRegions" | "lastSelectedSource")))
}

#[test]
fn source_state_settings_include_nested_keys() {
    for key in ["ankiCropRegions", "ankiCropRegions.game.exe", "lastSelectedSource", "lastSelectedSource.sourceId"] {
        assert!(affects_source_state(&json!({"key":key,"value":null}).to_string()));
    }
    assert!(!affects_source_state(r#"{"key":"lastSelectedSourceExtra"}"#));
    assert!(!affects_source_state(r#"{"key":"scannedTextHistory"}"#));
}

/// Emits `state` (the full snapshot) whenever anything a panel renders has changed.
///
/// Panels would otherwise poll `snapshot()` on a timer; a cheap fingerprint means the
/// payload is only built and sent when it would actually differ.
fn spawn_state_broadcast(handle: tauri::AppHandle, service: Shared) {
    use tauri::Listener;

    let changes = service.view.subscribe();
    let weak = Arc::downgrade(&service);
    let settings_changed = Arc::new(AtomicBool::new(true));
    let dirty = settings_changed.clone();
    handle.listen("settings:changed", move |event| {
        if affects_source_state(event.payload()) {
            if let Some(service) = weak.upgrade() {
                // A new source descriptor can have the same Anki crop.
                dirty.store(true, Ordering::Release);
                service.view.notify_state();
            }
        }
    });
    service.view.notify_state();
    std::thread::spawn(move || {
        let mut previous = state::BroadcastState::new(&service.view.lock().unwrap());
        let mut previous_crop = None;
        let mut checked: Option<Instant> = None;
        loop {
            // Backstop for settings writes that bypass settings:changed. No
            // fixed debounce on the first change after a quiet interval.
            let _ = changes.recv_timeout(Duration::from_secs(5));
            if let Some(last) = checked {
                if let Some(rest) = Duration::from_millis(16).checked_sub(last.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
            // A single queued change during the cooldown is covered by this read.
            let _ = changes.try_recv();
            checked = Some(Instant::now());
            // Saving an Anki crop changes nothing in the view, only this settings entry.
            let dirty = settings_changed.swap(false, Ordering::AcqRel);
            let crop = sources::current_crop_key(&service)
                .and_then(|key| sources::anki_crop_for_key(&service, &key))
                .map(|c| (c.x, c.y, c.width, c.height, c.reference_width, c.reference_height));
            let changed = previous.update(&service.view.lock().unwrap());
            if !dirty && !changed && previous_crop == crop {
                continue;
            }
            previous_crop = crop;
            let _ = handle.emit("state", snapshot_value(&service));
        }
    });
}

/// The windows whose published regions can become a native input region.
const NATIVE_INPUT_WINDOWS: [&str; 2] = [OVERLAY, POPUP_HOST];

/// Whether one window's click-through is a native input region or the poll's toggle.
#[derive(Debug)]
enum InputShape {
    /// Not asked yet: the window did not exist when the poll last looked.
    Unknown,
    /// The OS has no native regions (macOS, Windows, Wayland): the poll toggles
    /// `set_ignore_cursor_events`, as it always has.
    Polled,
    /// The window server hit-tests the published regions itself (X11 SHAPE). The poll
    /// never calls `set_ignore_cursor_events` on it: on X11 that setter is an input
    /// shape too, sent on GDK's connection, and would overwrite this one.
    Native {
        /// Window bounds then local rectangles, as last applied, so the shape is only
        /// rewritten when one of them changes.
        applied: Option<Vec<[f64; 4]>>,
        /// The last attempt failed (already logged once).
        failing: bool,
        /// The window's bounds, when they were read, and the regions they were read for. On
        /// GNOME a read is a call into the Shell, which answers on its compositor thread: read
        /// again for new regions and every [`BOUNDS_TTL`], never every tick.
        bounds: Option<(Rect, Instant, Vec<[f64; 4]>)>,
    },
}

/// How long a native-region window's bounds are trusted while its regions stay the same; a
/// window that moves on its own is reshaped within this.
const BOUNDS_TTL: Duration = Duration::from_millis(250);

/// Until when the poll rewrites the native input shapes every few ticks (`reshape_soon`).
static RESHAPE_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// A native-region window was just placed or shown: rewrite the shapes for the next second.
/// Resizing a Wayland window resets its input region to the whole window (GTK), and when the
/// reset lands is GTK's business, so one rewrite might come too early.
#[cfg(target_os = "linux")]
fn reshape_soon() {
    *RESHAPE_UNTIL.lock().unwrap() = Some(Instant::now() + Duration::from_secs(1));
}

/// Bring every native-region window's input shape up to date with what its window
/// published, and return the windows that just turned out to have no native regions
/// after all (the caller hands them back to the poll).
///
/// The poll thread is the only writer, on purpose: regions are replaced by the
/// `regions` command but also cleared from several other places (a new source, `clear`,
/// a lost capture), and the overlay's input also depends on its visibility flag. Reading
/// the settled state here once per frame covers all of them, and one writer cannot apply
/// two updates out of order. Hit-testing itself is native, so the only latency left is
/// up to one frame after the rectangles change.
///
/// `refresh` rewrites the shapes even when unchanged, in case GTK reset a window's
/// input shape behind our back (it does not today; this keeps a wrong shape short-lived).
fn sync_input_shapes(
    handle: &tauri::AppHandle,
    service: &Service,
    shapes: &mut HashMap<&'static str, InputShape>,
    refresh: bool,
) -> Vec<&'static str> {
    let mut fell_back = Vec::new();
    for label in NATIVE_INPUT_WINDOWS {
        let state = shapes.entry(label).or_insert(InputShape::Unknown);
        if matches!(state, InputShape::Polled) {
            continue;
        }
        let Some(window) = handle.get_webview_window(label) else {
            continue;
        };
        if matches!(state, InputShape::Unknown) {
            // Probing with "nothing is interactive" is harmless everywhere: where it is
            // applied, the real regions follow below in the same frame.
            *state = match platform::set_input_regions(&window, Some(&[])) {
                Ok(true) => InputShape::Native { applied: None, failing: false, bounds: None },
                Ok(false) => InputShape::Polled,
                Err(e) => {
                    eprintln!("input regions: {label}: {e}; polling instead");
                    InputShape::Polled
                }
            };
        }
        let InputShape::Native { applied, failing, bounds } = state else {
            continue;
        };
        let wanted: Vec<Region> = {
            let v = service.view.lock().unwrap();
            if label == OVERLAY && !v.overlay_visible {
                Vec::new()
            } else {
                v.live_regions().remove(label).unwrap_or_default()
            }
        };
        // Regions are desktop points; the shape is window-local CSS pixels, which are
        // the same size as desktop points. Without regions the bounds do not matter.
        let read_for: Vec<[f64; 4]> = wanted.iter().map(|r| [r.x, r.y, r.width, r.height]).collect();
        let known = bounds.as_ref().filter(|(_, at, regions)| {
            read_for.is_empty() || !refresh && at.elapsed() < BOUNDS_TTL && *regions == read_for
        });
        let bounds = match known {
            Some((rect, ..)) => *rect,
            None if read_for.is_empty() => Rect { x: 0., y: 0., width: 0., height: 0. },
            None => {
                let Ok(rect) = platform::desktop_bounds(&window) else {
                    continue;
                };
                *bounds = Some((rect, Instant::now(), read_for));
                rect
            }
        };
        let local: Vec<Rect> = wanted
            .iter()
            .map(|r| Rect { x: r.x - bounds.x, y: r.y - bounds.y, width: r.width, height: r.height })
            .collect();
        let key: Vec<[f64; 4]> =
            std::iter::once(bounds).chain(local.iter().copied()).map(|r| [r.x, r.y, r.width, r.height]).collect();
        if !refresh && applied.as_ref() == Some(&key) {
            continue;
        }
        match platform::set_input_regions(&window, Some(&local)) {
            Ok(true) => {
                debug_report::count("input-region");
                *applied = Some(key);
                *failing = false;
            }
            Ok(false) => {
                *state = InputShape::Polled;
                fell_back.push(label);
            }
            Err(e) => {
                // Retried on the next change or refresh; logged once per failing run.
                if !*failing {
                    eprintln!("input regions: {label}: {e}");
                }
                *failing = true;
            }
        }
    }
    fell_back
}

/// The dictionary pop-up under the pointer's watch (`state::PopupInputWatch`): records what the
/// X server makes of it (`platform::input_evidence`) a moment after one appears and when a press
/// starts on it, and, once that press is let go, whether another client had the pointer grabbed.
/// Linux X11 only (elsewhere `input_evidence` is `Null` and nothing is recorded); rare by design.
#[cfg(target_os = "linux")]
fn watch_popup_input(
    handle: &tauri::AppHandle,
    service: &Shared,
    shapes: &HashMap<&'static str, InputShape>,
    watch: &mut state::PopupInputWatch,
    press: &mut Option<Value>,
    (x, y): (f64, f64),
    down: bool,
) {
    if !platform::x11_session() {
        return;
    }
    // A pop-up card some window published (`Region::popup`): the overlay's own pop-ups (Yomitan's
    // frames, 10ten's and Hachidori's shadow hosts, drawn in the overlay on X11) and the pop-up
    // host's (lookups in the Log). The one under the pointer, else the last one; then the Yomitan
    // API pop-up's window (which publishes none).
    let cards: Vec<(String, Region)> = {
        let v = service.view.lock().unwrap();
        let hidden = !v.overlay_visible;
        v.live_regions()
            .into_iter()
            .filter(|(label, _)| !(hidden && label == OVERLAY))
            .flat_map(|(label, rects)| rects.into_iter().filter(|r| r.popup).map(move |r| (label.clone(), r)))
            .collect()
    };
    let card = cards.iter().find(|(_, r)| r.contains(x, y)).or(cards.last());
    let popup = match card {
        Some((label, r)) => {
            Some((label.clone(), Rect { x: r.x, y: r.y, width: r.width, height: r.height }, r.contains(x, y)))
        }
        None => reader::popover::top_card(x, y),
    };
    let Some(step) = watch.update(popup.is_some(), popup.as_ref().is_some_and(|p| p.2), down, Instant::now()) else {
        return;
    };
    let evidence = |label: &str, rect: Rect, event: &str| -> Option<Value> {
        let window = handle.get_webview_window(label)?;
        let mut value = platform::input_evidence(&window, Some(rect));
        let object = value.as_object_mut()?;
        let regions = match shapes.get(label) {
            Some(InputShape::Native { applied, failing, .. }) => {
                json!({ "mode": "native", "applied": applied.as_ref().map(|a| a.len().saturating_sub(1)), "failing": failing })
            }
            Some(InputShape::Polled) => json!({ "mode": "polled" }),
            _ => json!({ "mode": if NATIVE_INPUT_WINDOWS.contains(&label) { "unknown" } else { "whole-window" } }),
        };
        object.insert("check".into(), json!("popup-input"));
        object.insert("event".into(), json!(event));
        object.insert("popup".into(), json!(label));
        object.insert("card".into(), json!({ "x": rect.x, "y": rect.y, "width": rect.width, "height": rect.height }));
        object.insert("regions".into(), regions);
        object.insert("visible".into(), json!(window.is_visible().ok()));
        Some(value)
    };
    match step {
        state::PopupInputStep::Shown => {
            if let Some(value) = popup.and_then(|(label, rect, _)| evidence(&label, rect, "shown")) {
                record(handle, service, value);
            }
        }
        state::PopupInputStep::Pressed => {
            *press = popup.and_then(|(label, rect, _)| evidence(&label, rect, "press"));
        }
        state::PopupInputStep::Released => {
            if let Some(mut value) = press.take() {
                value["grab"] = platform::pointer_grab();
                record(handle, service, value);
            }
        }
    }
}

/// Win the pointer back for a dictionary pop-up from a game holding it in a pointer constraint
/// (`state::PointerRescue`, #541). The pop-up is up (one drawn in the overlay, or a Yomitan API
/// pop-up), the compositor's pointer is over it or over the overlay's click-away area, and none of
/// Kimochi's surfaces hears it: the overlay takes the keyboard for a moment, which on Hyprland
/// ends the game's hold on the pointer.
#[cfg(target_os = "linux")]
fn rescue_pointer(
    handle: &tauri::AppHandle,
    service: &Shared,
    rescue: &mut state::PointerRescue,
    sample: Option<&platform::PointerSample>,
    api_cards: bool,
) -> Rescue {
    if !platform::pointer_rescue_available() {
        return Rescue::default();
    }
    let Some(s) = sample else { return Rescue::default() };
    let heard = platform::own_surface_has_pointer(s.x, s.y);
    let (up, on_card, on_overlay) = {
        let v = service.view.lock().unwrap();
        let live = v.live_regions();
        let overlay = live.get(OVERLAY).filter(|_| v.overlay_visible);
        let up = api_cards || overlay.is_some_and(|rects| rects.iter().any(|r| r.popup));
        let on_card = reader::popover::covers(s.x, s.y)
            || overlay.is_some_and(|rects| rects.iter().any(|r| r.popup && r.contains(s.x, s.y)));
        let on_overlay = overlay.is_some_and(|rects| rects.iter().any(|r| r.contains(s.x, s.y)));
        (up, on_card, on_overlay)
    };
    let over = up && !s.down && (on_card || on_overlay);
    if let Some(step) = rescue.update(over, heard, (s.x, s.y), Instant::now()) {
        let take = step == state::RescueStep::Take;
        if let Some(window) = handle.get_webview_window(OVERLAY) {
            let result = platform::rescue_pointer(&window, take);
            if take {
                record(
                    handle,
                    service,
                    json!({ "check": "pointer-rescue", "error": result.err(), "apiCards": api_cards }),
                );
            }
        }
    }
    Rescue { demand: (up && !heard) || rescue.active(), astray: up && !heard && on_overlay && !on_card }
}

/// What [`rescue_pointer`] tells the cursor poll.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Default)]
struct Rescue {
    /// The pointer's position is wanted at every sample (a pop-up is up and Kimochi does not have
    /// the pointer), which on Wayland is otherwise read only while Shift is held.
    demand: bool,
    /// The pointer is over the overlay's click-away area, off the pop-up's card, and the overlay
    /// does not hear it: a press now reaches whatever holds the pointer, never the overlay, so it
    /// must close the pop-up from here (one made before the pointer moved, which `state::PointerRescue`
    /// waits for).
    astray: bool,
}

/// 16 ms native cursor poll driving overlay click-through. It does not test pixel
/// alpha and does not wait for an unrelated foreground-app event, which is what keeps
/// capture alive through a mouse drag.
///
/// Where the OS supports native input regions (`sync_input_shapes`), the poll keeps the
/// window's shape in step with its regions instead of toggling click-through, and still
/// does everything else: dismissal, focus, and the `pointer` event.
/// Whether the windows drawn over the source must hide from screen capture (#26). A window
/// source is captured from that window alone, so Kimochi's overlay and pop-ups are never in
/// it; a display (and Quick Shot, which captures a display) would read them back as text. So
/// they hide only then: recorders that refuse any capture-excluded window (NVIDIA's) and those
/// that draw it black can record everything while a game window is the source.
///
/// `excluding` is the reader's `excludeOverlayFromCapture`: off, nothing hides, whatever the source.
#[cfg(any(target_os = "windows", test))]
fn needs_capture_protection(selection: Option<&str>, excluding: bool) -> bool {
    excluding && !selection.and_then(SourceId::parse).is_some_and(|id| id.is_window())
}

/// The windows drawn over the source, which `exclude_from_capture` is about.
fn drawn_over_source(label: &str) -> bool {
    label == OVERLAY
        || label == POPUP_HOST
        || label.starts_with("reader-popup")
        || label == "controller-host"
        || label == "crop-host"
}

/// `excludeOverlayFromCapture` changed: the windows already built follow it now. On Windows the
/// cursor poll does it within a tick instead (`sync_capture_protection`, which also narrows it
/// to display sources), so this is macOS and Linux.
fn apply_capture_exclusion(app: &tauri::AppHandle, settings: &Settings) {
    if cfg!(target_os = "windows") {
        return;
    }
    let excluding = settings::exclude_from_capture(settings);
    for (label, window) in app.webview_windows() {
        if drawn_over_source(&label) {
            let _ = window.set_content_protected(excluding);
        }
    }
}

/// Applies `needs_capture_protection` to the overlay and the dictionary pop-ups whenever it,
/// or the set of those windows (a pop-up level built later), changes.
#[cfg(target_os = "windows")]
fn sync_capture_protection(handle: &tauri::AppHandle, service: &Shared, applied: &mut Option<(bool, usize)>) {
    let protect = needs_capture_protection(
        service.selection.lock().unwrap().as_deref(),
        settings::exclude_from_capture(&service.settings),
    );
    let windows: Vec<_> = handle.webview_windows().into_iter().filter(|(label, _)| drawn_over_source(label)).collect();
    if *applied == Some((protect, windows.len())) {
        return;
    }
    *applied = Some((protect, windows.len()));
    for (_, window) in &windows {
        let _ = window.set_content_protected(protect);
    }
    record(handle, service, json!({ "check": "capture-protection", "protected": protect, "windows": windows.len() }));
}

fn spawn_cursor_poll(handle: tauri::AppHandle, service: Shared) {
    std::thread::spawn(move || {
        // The reader popover publishes no regions. Wake as soon as its card appears.
        service.view.register_cursor();
        let cards = {
            use tauri::Listener;
            let visible = Arc::new(AtomicBool::new(false));
            let listener = visible.clone();
            let worker = std::thread::current();
            handle.listen("popover:cards", move |event| {
                listener.store(event.payload() != "[]", Ordering::Relaxed);
                worker.unpark();
            });
            visible
        };
        let mut filtered = Vec::new();
        let mut settings_read = None;
        let mut history: HashMap<String, PointerHistory> = HashMap::new();
        let mut was_down = false;
        let mut was_over_popup_host = false;
        // Gaming Mode: when the pointer was last noted while Read along reads (#326).
        #[cfg(target_os = "linux")]
        let mut nav_pointer_noted: Option<Instant> = None;
        let mut last_point: Option<(f64, f64)> = None;
        let mut was_over_overlay = false;
        let mut noted_focus: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut last_modifiers = Modifiers::default();
        // A move not yet sent (moves go every other tick): sent at the next, so the last place the
        // pointer stopped is never lost.
        let mut unsent_move = false;
        let mut last_buttons = false;
        let mut last_gate = false;
        let mut last_popup_shift = false;
        let mut ticks: u64 = 0;
        let mut shapes: HashMap<&'static str, InputShape> = HashMap::new();
        // X11: what the server makes of the pointer over a dictionary pop-up, now and then (#392).
        #[cfg(target_os = "linux")]
        let mut popup_watch = state::PopupInputWatch::default();
        #[cfg(target_os = "linux")]
        let mut popup_press: Option<Value> = None;
        // Hyprland: the pointer won back from a game that holds it, for a pop-up (#541).
        #[cfg(target_os = "linux")]
        let mut rescue = state::PointerRescue::default();
        #[cfg(target_os = "windows")]
        let mut protection: Option<(bool, usize)> = None;
        let mut gate = state::ShiftGate::default();
        // `overlayLookupKey`, re-read now and then rather than every tick.
        let mut lookup_key = String::from("shift");
        // The mouse button it names, if it names one (#204): held, it is what the dictionary
        // hears as the lookup key, and Shift no longer is.
        let mut lookup_button: Option<mouse_buttons::Button> = None;
        // `overlayHoverLookup`, read with it: the overlay's words are looked up with no key held
        // once the pointer rests on them (`state::HoverIntent`). Lookups only: the gate, and so
        // whether the words take the mouse from the game, still follows the lookup key alone.
        let mut hover_lookup = false;
        let mut hover = state::HoverIntent::default();
        let mut last_hover = false;
        // Shift held at the last sample: a lookup can follow the pointer, so it is read twice as
        // often and every move is sent (below). Reading words feels as quick as the samples are.
        let mut scanning = false;
        // Wayland: whether the pointer feed (`platform::wayland_pointer_feed`) was up, and the Shift
        // last relayed to the overlay's `linux-dictionary-modifier` listeners.
        #[cfg(target_os = "linux")]
        let mut wayland_feed: Option<bool> = None;
        #[cfg(target_os = "linux")]
        let mut relayed_shift = false;
        // Wayland: the overlay's layer surface is placed by the compositor, not `place_overlay`, so
        // the view has no origin; its bounds stand in, re-read about once a second.
        let mut surface_origin: Option<(Rect, Instant)> = None;
        loop {
            let interval = if scanning { 8 } else { 16 };
            // Windows updates capture protection and the mouse guard here,
            // Wayland relays modifiers, and Gamescope tracks its own free cursor.
            #[cfg(target_os = "linux")]
            let can_park = platform::x11_session() && !platform::gamescope::active();
            #[cfg(not(target_os = "linux"))]
            let can_park = cfg!(target_os = "macos");
            let interval = if can_park
                && !scanning
                && !was_down
                && history.is_empty()
                && !cards.load(Ordering::Relaxed)
                && !gamepad::navigating()
                && !OVERLAY_DRAG.load(Ordering::Relaxed)
            {
                let v = service.view.lock().unwrap();
                if v.regions.is_empty() && !v.dictionary {
                    200
                } else {
                    interval
                }
            } else {
                interval
            };
            std::thread::park_timeout(Duration::from_millis(interval));
            ticks = ticks.wrapping_add(1);
            if handle.get_webview_window(OVERLAY).is_none() {
                break;
            }
            // Read first: Shift opens the gate on the overlay's words and the hook card, and
            // the mouse guard and native shapes below must already follow it this tick.
            if settings_read.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(250)) {
                settings_read = Some(Instant::now());
                lookup_key = service.settings.get_or("overlayLookupKey", String::from("shift"));
                // Hyprland's portal relays Shift alone: a key chosen elsewhere (and synced) is Shift there.
                #[cfg(target_os = "linux")]
                if !platform::lookup_keys_readable() {
                    lookup_key = String::from("shift");
                }
                // A button where none can be read (Wayland, or a choice synced from another
                // machine) is Shift, as Settings says there.
                lookup_button = mouse_buttons::lookup_button(&lookup_key);
                if lookup_button.is_some() && platform::lookup_buttons() == "unsupported" {
                    lookup_button = None;
                    lookup_key = String::from("shift");
                }
                mouse_buttons::set_lookup(&handle, lookup_button);
                hover_lookup = service.settings.get_or("overlayHoverLookup", false);
                #[cfg(target_os = "windows")]
                platform::set_popup_takes_focus(service.settings.get_or("popupTakesFocus", false));
            }
            // Wayland layer-shell pointer feed (KDE Plasma / Hyprland): ask the compositor for
            // cursor positions without a held modifier only while `overlayHoverLookup` is on and
            // the overlay actually has visible regions, on every second tick (~31 Hz, matching the
            // overlay's non-scanning move cadence). Idle sessions and hover-off pay zero IPC.
            #[cfg(target_os = "linux")]
            let wayland_hover_feed = platform::wayland_pointer_feed().is_some();
            #[cfg(target_os = "linux")]
            let (wayland_hover_active, wayland_hover_fresh) = {
                let active = hover_lookup && wayland_hover_feed && {
                    let v = service.view.lock().unwrap();
                    v.overlay_visible && v.regions.get(OVERLAY).is_some_and(|r| !r.is_empty())
                };
                let due = active && (ticks.is_multiple_of(2) || scanning);
                platform::hover_pointer_demand(due);
                (active, due)
            };
            // A mouse button chosen as the lookup key is carried as Shift (`Modifiers::holds` reads
            // any button as Shift), so the gate, the scan, the hook card and the pop-ups all follow
            // it exactly as they follow a key; Shift itself is then just Shift, for the game.
            // A controller's lookup button stands in for the lookup key (`gamepad::lookup_held`).
            let sample = platform::desktop_cursor().map(|mut sample| {
                if let Some(button) = lookup_button {
                    sample.modifiers.shift = platform::lookup_button_down(button);
                }
                if gamepad::lookup_held() {
                    sample.modifiers.hold(&lookup_key);
                }
                sample
            });
            let key_held = |modifiers: &Modifiers| modifiers.holds(&lookup_key);
            scanning = sample.as_ref().is_some_and(|s| key_held(&s.modifiers));
            // Not counted as `scanning`: a pointer at rest is most of the time, and the faster
            // poll is for a key held on purpose.
            // On a Wayland pointer feed, skip odd ticks where we didn't refresh the compositor
            // cursor (unless a button went down) so `HoverIntent` never measures velocity across a
            // repeated cached coordinate and half an interval, and ignore the off-screen sentinel.
            let hovering = match &sample {
                Some(s) if hover_lookup && s.x > -1e5 && s.y > -1e5 => {
                    #[cfg(target_os = "linux")]
                    let (keep_hover, sample_fresh) = (
                        !wayland_hover_feed || wayland_hover_active,
                        !wayland_hover_feed || wayland_hover_fresh || s.down || scanning,
                    );
                    #[cfg(not(target_os = "linux"))]
                    let (keep_hover, sample_fresh) = (true, true);
                    if !keep_hover {
                        hover.reset();
                        false
                    } else if sample_fresh {
                        hover.update(s.x, s.y, s.down, Instant::now())
                    } else {
                        last_hover
                    }
                }
                _ => {
                    hover.reset();
                    false
                }
            };
            let gate_open = {
                let mut v = service.view.lock().unwrap();
                // No global pointer (Wayland): Shift cannot be read, so everything takes the
                // mouse as it always has, the surface's own events driving lookups.
                let open = match &sample {
                    None => true,
                    Some(s) => {
                        let over = v.regions.iter().any(|(label, rects)| {
                            (label != OVERLAY || v.overlay_visible)
                                && rects.iter().any(|r| r.shift && r.contains(s.x, s.y))
                        });
                        // A lookup button's press here is kept from the game (`mouse_buttons::lookup_step`):
                        // over the words, the hook card, or any of Kimochi's pop-ups.
                        if lookup_button.is_some() {
                            mouse_buttons::set_over_own(v.regions.iter().any(|(label, rects)| {
                                (label != OVERLAY || v.overlay_visible) && rects.iter().any(|r| r.contains(s.x, s.y))
                            }));
                        }
                        gate.update(key_held(&s.modifiers), s.down, over, Instant::now())
                    }
                };
                if v.shift_gate != open {
                    v.shift_gate = open;
                }
                open
            };
            #[cfg(target_os = "linux")]
            let rescuing =
                rescue_pointer(&handle, &service, &mut rescue, sample.as_ref(), cards.load(Ordering::Relaxed));
            #[cfg(target_os = "linux")]
            {
                // Positions while the gate stays open after Shift is let go (gliding along a line),
                // and while a pop-up is up that the pointer may be kept from.
                platform::pointer_demand(sample.is_some() && (gate_open || rescuing.demand));
                // GNOME's Shell reports the pointer and Shift once its shared overlay is up.
                let feed = platform::wayland_pointer_feed().is_some() || platform::gnome::shared_overlay();
                // Capabilities went out before the feed came up (XWayland, KWin's script), or it
                // changed since: the overlay switches between gated and ungated words.
                if wayland_feed != Some(feed) && (wayland_feed.is_some() || feed) {
                    let _ = handle.emit("platform-capabilities", capabilities_value(&handle, &service));
                }
                wayland_feed = Some(feed);
                let shift = sample.as_ref().is_some_and(|s| s.modifiers.shift);
                if shift != relayed_shift && platform::relays_shift() {
                    let _ = handle.emit("linux-dictionary-modifier", json!({ "shift": shift }));
                }
                relayed_shift = shift;
            }
            #[cfg(target_os = "windows")]
            platform::update_mouse_guard(&handle, &service);
            #[cfg(target_os = "windows")]
            sync_capture_protection(&handle, &service, &mut protection);
            // About every two seconds, rewrite native shapes even when unchanged; every few
            // ticks for a second after a window was placed (`reshape_soon`).
            let reshaping = RESHAPE_UNTIL.lock().unwrap().is_some_and(|until| Instant::now() < until);
            let refresh = ticks.is_multiple_of(125) || reshaping && ticks.is_multiple_of(4);
            for label in sync_input_shapes(&handle, &service, &mut shapes, refresh) {
                // Handed back to the poll: click-through until a verdict says otherwise,
                // and no history, so the next interactive verdict counts as a change.
                history.remove(label);
                if let Some(window) = handle.get_webview_window(label) {
                    let _ = window.set_ignore_cursor_events(true);
                }
            }
            if let Some(platform::PointerSample { x, y, down, modifiers }) = sample {
                #[cfg(target_os = "linux")]
                watch_popup_input(&handle, &service, &shapes, &mut popup_watch, &mut popup_press, (x, y), down);
                if down && !was_down {
                    reader::popover::pointer_down(&handle, x, y);
                }
                let moved = last_point.is_none_or(|(px, py)| px != x || py != y);
                // `shift` there means the lookup key, which is Shift unless the reader chose another.
                let held = key_held(&modifiers);
                if moved || held != last_popup_shift {
                    reader::popover::pointer(&handle, x, y, held);
                }
                last_popup_shift = held;
                last_point = Some((x, y));
                let mut changed: Vec<(String, bool)> = Vec::new();
                let mut focus: Vec<String> = Vec::new();
                {
                    let mut v = service.view.lock().unwrap();
                    // The overlay is the one window whose regions survive being
                    // hidden, because hiding it is a view flag rather than a close.
                    let hidden: &[&str] = if v.overlay_visible { &[] } else { &[OVERLAY] };
                    // The Yomitan API pop-up is a window of its own that publishes no regions:
                    // a press on its card is reading it, not a click away from the dictionary.
                    // A press in one of Kimochi's own windows (the Log, Settings…) is not a
                    // click away from the app either: counting it closed the dictionary and,
                    // through the pop-ups' outside-click relay, stopped the shortcut recorder.
                    // A press the overlay's click-away area should have taken, lost to a game that
                    // holds the pointer (`rescue_pointer`), still closes the pop-up.
                    #[cfg(target_os = "linux")]
                    let astray = rescuing.astray;
                    #[cfg(not(target_os = "linux"))]
                    let astray = false;
                    if down
                        && !was_down
                        && (astray || dismissed(&v.live_regions(), hidden, x, y, down, was_down))
                        && !reader::popover::covers(x, y)
                        && !cover::contains_point(&cover::own_rects(), x, y)
                    {
                        v.dismiss += 1;
                    }
                    let mut interactive_anywhere = false;
                    for (label, rects) in &v.regions {
                        let rects = if v.shift_gate {
                            rects
                        } else {
                            filtered.clear();
                            filtered.extend(rects.iter().copied().filter(|r| !r.shift));
                            &filtered
                        };
                        if rects.is_empty() {
                            continue;
                        }
                        let was = history.get(label).copied().unwrap_or_default();
                        let verdict =
                            classify_pointer(rects, !hidden.contains(&label.as_str()), x, y, down, moved, was);
                        interactive_anywhere |= verdict.interactive;
                        if verdict.interactive != was.interactive {
                            changed.push((label.clone(), verdict.interactive));
                        }
                        if verdict.take_focus {
                            focus.push(label.clone());
                        }
                        let next =
                            PointerHistory { interactive: verdict.interactive, down, over_target: verdict.over_target };
                        if let Some(entry) = history.get_mut(label) {
                            *entry = next;
                        } else {
                            history.insert(label.clone(), next);
                        }
                    }
                    // A window left with no live rectangles must give the mouse back.
                    history.retain(|label, was| {
                        let live =
                            v.regions.get(label).is_some_and(|rects| rects.iter().any(|r| v.shift_gate || !r.shift));
                        if was.interactive && !live {
                            changed.push((label.clone(), false));
                        }
                        live
                    });
                    if v.interactive != interactive_anywhere {
                        v.interactive = interactive_anywhere;
                    }
                }
                was_down = down;
                // What the overlay cannot see for itself: where the pointer is, and
                // which modifiers are held.
                //
                // The reader's own application owns both while they read. The overlay
                // is click-through everywhere except over the words, so it sees no
                // `mousemove`, and it is not the key window, so it sees no `keydown` —
                // which is the whole reason a scan used to need a click first. Sent
                // here instead, the original scanner behaves exactly as it does in a
                // browser and no window has to take focus to make a lookup happen.
                //
                // Bounded rather than streamed: only while the overlay has something
                // to light up, only over the display it covers, and at half the poll's
                // rate while merely moving (every sample while Shift is held: a lookup is
                // following the pointer). A modifier or a button going up or down is
                // sent at once — holding Shift without moving is how a reader asks for
                // the word already under the pointer.
                // While the overlay drags something (the Text Hooker's card), every move is sent, so
                // what is dragged keeps up with the pointer.
                unsent_move |= moved;
                let due = (unsent_move
                    && (ticks.is_multiple_of(2) || scanning || OVERLAY_DRAG.load(std::sync::atomic::Ordering::Relaxed)))
                    || modifiers != last_modifiers
                    || down != last_buttons
                    // The gate can shut with the pointer still (its grace running out), and on
                    // Wayland positions stop being read once it has: the overlay must still hear
                    // it, or it takes the next click for a word's rather than a click away.
                    || gate_open != last_gate
                    // The pointer came to rest on a word: its lookup goes now, not at the next move.
                    || hovering != last_hover;
                if due {
                    unsent_move = false;
                    last_modifiers = modifiers;
                    last_buttons = down;
                    last_gate = gate_open;
                    last_hover = hovering;
                    // Gaming Mode places its overlay itself and keeps no origin; while the
                    // controller reads, the overlay window's own bounds stand in, as a layer
                    // surface's do, so Read along hears the system cursor (#326).
                    #[cfg(target_os = "linux")]
                    let layer =
                        platform::wayland_layer_overlay() || (platform::gamescope::active() && gamepad::navigating());
                    #[cfg(not(target_os = "linux"))]
                    let layer = false;
                    // Copied out first: `desktop_bounds` waits on the main thread, which may be
                    // waiting for this lock (a deadlock seen on Hyprland).
                    let view_origin = service.view.lock().unwrap().origin;
                    let origin = view_origin.or_else(|| {
                        if !layer {
                            return None;
                        }
                        if surface_origin.is_none_or(|(_, at)| at.elapsed() > Duration::from_secs(1)) {
                            let bounds =
                                handle.get_webview_window(OVERLAY).and_then(|w| platform::desktop_bounds(&w).ok());
                            surface_origin = bounds.map(|b| (b, Instant::now()));
                        }
                        surface_origin.map(|(b, _)| b)
                    });
                    let (wanted, over, blocked) = {
                        let v = service.view.lock().unwrap();
                        (
                            v.regions.contains_key(OVERLAY) && v.overlay_visible,
                            origin.is_some_and(|o| x >= o.x && y >= o.y && x < o.x + o.width && y < o.y + o.height),
                            // The dictionary floats above the overlay, so a point
                            // inside it is over the popup's own text, not over the word
                            // underneath. Scanning through it would look up whatever
                            // the popup happens to be covering.
                            v.regions
                                .iter()
                                .any(|(label, rects)| label != OVERLAY && rects.iter().any(|r| r.contains(x, y)))
                                || reader::popover::covers(x, y),
                        )
                    };
                    // Gaming Mode, Read along open: where the pointer is and whether the overlay
                    // hears it, at most every two seconds (#326: the system cursor is the free cursor).
                    #[cfg(target_os = "linux")]
                    if platform::gamescope::active()
                        && gamepad::navigating()
                        && nav_pointer_noted.is_none_or(|at| at.elapsed() > Duration::from_secs(2))
                    {
                        nav_pointer_noted = Some(Instant::now());
                        record(
                            &handle,
                            &service,
                            json!({
                                "check": "controller-pointer-native",
                                "x": x,
                                "y": y,
                                "wanted": wanted,
                                "over": over,
                                "origin": origin.map(|o| json!({ "x": o.x, "y": o.y, "width": o.width, "height": o.height })),
                            }),
                        );
                    }
                    // The Log's Yomitan popups live in a window of their own that never has
                    // the keyboard, so it sees neither the pointer's moves nor Shift: they are
                    // sent to it like the overlay's, and it hands them to the popup under them.
                    let over_popup_host = service
                        .view
                        .lock()
                        .unwrap()
                        .regions
                        .get(POPUP_HOST)
                        .is_some_and(|rects| rects.iter().any(|r| r.contains(x, y)));
                    // And once more as the pointer leaves it, so its pop-ups learn they were left
                    // ("Hide popup on cursor exit", #95).
                    if over_popup_host || was_over_popup_host {
                        let _ = handle.emit_to(
                            POPUP_HOST,
                            "popup-host:pointer",
                            json!({
                                "x": x,
                                "y": y,
                                "over": over_popup_host,
                                "down": down,
                                "shift": modifiers.shift,
                                "ctrl": modifiers.ctrl,
                                "alt": modifiers.alt,
                                "meta": modifiers.meta,
                            }),
                        );
                    }
                    was_over_popup_host = over_popup_host;
                    if wanted && (over || was_over_overlay) {
                        // Only the overlay listens for `pointer`; emitting globally wakes every
                        // other WebView (log, popup-host, dictionary, extension) at up to 125 Hz.
                        let _ = handle.emit_to(
                            OVERLAY,
                            "pointer",
                            json!({
                                "x": x,
                                "y": y,
                                "over": over,
                                "blocked": blocked,
                                // Whether the words and the hook card take the mouse now
                                // (`state::ShiftGate`): they light up only while it is open.
                                "gate": gate_open,
                                // Hover lookup: the pointer rests here, so the overlay's words
                                // look up as if the lookup key were held (`state::HoverIntent`).
                                "hover": hovering,
                                "down": down,
                                "shift": modifiers.shift,
                                "ctrl": modifiers.ctrl,
                                "alt": modifiers.alt,
                                "meta": modifiers.meta,
                            }),
                        );
                    }
                    was_over_overlay = over;
                }
                for (label, interactive) in changed {
                    // A native input region already routes the pointer; toggling here
                    // would overwrite it (see `InputShape::Native`).
                    if matches!(shapes.get(label.as_str()), Some(InputShape::Native { .. })) {
                        continue;
                    }
                    if let Some(window) = handle.get_webview_window(&label) {
                        debug_report::count(if interactive { "click-through-off" } else { "click-through-on" });
                        let _ = window.set_ignore_cursor_events(!interactive);
                    }
                }
                // Arriving on the dictionary is what takes the keyboard — a reader
                // whose pointer has reached it has reached for it. Resting on it does
                // not, scanned text does not ask for focus at all, and nothing else on
                // the transparent desktop does either.
                for label in focus {
                    let app = handle.clone();
                    let service = service.clone();
                    let first = noted_focus.insert(label.clone());
                    let _ = handle.run_on_main_thread(move || {
                        let Some(w) = app.get_webview_window(&label) else {
                            return;
                        };
                        // On macOS a non-activating panel can take the keyboard while
                        // the game stays active, so arriving is enough. Elsewhere taking
                        // the keyboard activates Kimochi, which must stay an explicit
                        // editing action (reader_popup_focus), never a hover.
                        let taken = if platform::HOVER_PROMOTES_KEY { platform::promote_to_key(&w) } else { Ok(false) };
                        // Once per window per session. Whether a non-activating panel
                        // can be given the keyboard while another application stays
                        // active is AppKit's answer, not ours, and "the dictionary
                        // ignores the keyboard" reads identically either way.
                        if first {
                            record(
                                &app,
                                &service,
                                json!({
                                    "check": "window-took-focus",
                                    "window": w.label(),
                                    "taken": taken.as_ref().ok(),
                                    "error": taken.err(),
                                }),
                            );
                        }
                    });
                }
            }
        }
    });
}

/// Watches whether the captured window is still the one in front, and still there.
///
/// Separate from `spawn_source_watch`, which follows where a window *is*: this follows
/// whether its text should be on screen at all. Both are polls because macOS has no
/// notification for "a different window of the same application came forward" — the
/// workspace notification fires per *application*, and a reader with two windows of one
/// app open would keep seeing text from the wrong one.
///
/// Changes are announced immediately rather than waiting for the next view broadcast:
/// text that belongs to a window the reader just left should go at once, and its click
/// targets with it.
fn spawn_focus_watch(handle: tauri::AppHandle, service: Shared) {
    std::thread::spawn(move || {
        let own_pid = crate::flatpak::own_pid();
        let mut previous: Option<SourceFocus> = None;
        #[cfg(target_os = "macos")]
        let mut unwatched = 0_u32;
        loop {
            let watching = service.watching.lock().unwrap().clone();
            let watched = watching.as_deref().and_then(SourceId::parse).filter(|id| id.is_window() && id.is_local());
            // macOS front_window resolves the workspace pid before walking the
            // window list. Without a watched source only the pid is needed most ticks.
            #[cfg(target_os = "macos")]
            let (front, raised) = {
                // Once a second without a source: only Quick Shot needs the answer then.
                unwatched = if watching.is_some() { 0 } else { (unwatched + 1) % 7 };
                let seen = (unwatched == 0).then(platform::front_window).flatten();
                (seen.as_ref().map(|(front, _)| front.clone()), seen.and_then(|(_, layer)| layer))
            };
            // A game that raised itself over everything (CrossOver's full screen) would cover the
            // overlay and the pop-up (#438).
            #[cfg(target_os = "macos")]
            if unwatched == 0 {
                if let Some(level) =
                    platform::raised::follow(&handle, front.as_ref().map(|front| (front.pid, raised)), own_pid)
                {
                    record(
                        &handle,
                        &service,
                        json!({ "check": "over-raised-game", "gameLayer": raised, "windowLevel": level }),
                    );
                }
            }
            #[cfg(target_os = "macos")]
            let pid = front.as_ref().map(|f| f.pid).or_else(platform::frontmost_pid);
            // Not part of the answer without a source, or it would change with every sample.
            #[cfg(target_os = "macos")]
            let front = front.filter(|_| watching.is_some());
            let desktop = || {
                let bounds = watched.as_ref().and_then(platform::window_bounds);
                source_focus(
                    watching.as_deref(),
                    #[cfg(target_os = "macos")]
                    front,
                    #[cfg(not(target_os = "macos"))]
                    platform::front_window(),
                    own_pid,
                    gamepad::panel_focused(),
                    cover::covered_now(),
                    bounds,
                    previous.unwrap_or_default(),
                )
            };
            // Gaming Mode answers from what Gamescope draws in front (gaming_sources::source_focus).
            #[cfg(target_os = "linux")]
            let current = platform::gaming_sources::source_focus(service.selection.lock().unwrap().clone().as_deref())
                .unwrap_or_else(desktop);
            #[cfg(not(target_os = "linux"))]
            let current = desktop();
            // Whose window is on top on the display being read: the frontmost application can be
            // one with no window there (a menu-bar utility, an app on another monitor) (#428).
            #[cfg(target_os = "macos")]
            let current = SourceFocus {
                display_app: watching
                    .as_deref()
                    .and_then(SourceId::parse)
                    .filter(|id| id.is_display() && id.is_local())
                    .and_then(|id| platform::display_front_pid(id.handle_u32()?, own_pid)),
                ..current
            };
            if previous != Some(current) {
                previous = Some(current);
                service.view.lock().unwrap().source_focus = current;
                let _ = handle.emit("source-focus", current);
            }
            // Controller mode's keys are global; switching to any other app ends it.
            let source_pid = watched.as_ref().and_then(SourceId::pid);
            #[cfg(not(target_os = "macos"))]
            let pid = platform::frontmost_pid();
            gamepad::release_if_elsewhere(&handle, pid, source_pid);
            #[cfg(target_os = "linux")]
            let elsewhere_counts = !platform::gamescope::active();
            #[cfg(not(target_os = "linux"))]
            let elsewhere_counts = true;
            if elsewhere_counts {
                game_pause::app::frontmost_changed(pid.filter(|pid| Some(*pid) != source_pid));
            }
            // Woken early when one of Kimochi's windows moves, resizes, hides or takes
            // focus, or the overlay's text moves, so covering and uncovering the text
            // answer at once.
            cover::wait(Duration::from_millis(150));
        }
    });
}

/// Pulls panels back onto a live display when the screen layout changes, so
/// unplugging a monitor cannot strand a window offscreen. AppKit placement has to run
/// on the main thread, hence the hop.
fn spawn_display_watch(handle: tauri::AppHandle, settings: Arc<Settings>) {
    std::thread::spawn(move || {
        let layout = || {
            platform::desktop_displays()
                .iter()
                .map(|r| format!("{},{},{},{}", r.x, r.y, r.width, r.height))
                .collect::<Vec<_>>()
                .join(";")
        };
        let mut previous = layout();
        loop {
            std::thread::sleep(Duration::from_millis(1000));
            let current = layout();
            if current == previous {
                continue;
            }
            previous = current;
            // The popup's window belongs to the work area of the display the scanned
            // text is on, so a rearranged desktop changes where it may be placed.
            let _ = handle.emit("display-layout", json!({}));
            let handle_for_main = handle.clone();
            let settings = settings.clone();
            let _ = handle.run_on_main_thread(move || {
                panels::recover_bounds(&handle_for_main, &settings);
            });
        }
    });
}

/// The tracked window's last announced state, for a page that opens after the announcement
/// (the main window coming back from Settings).
static SOURCE_STATE: Mutex<Option<(String, platform::WindowState)>> = Mutex::new(None);

/// Follows the tracked window: where it is, whether it is on screen, and whether it fills its
/// display (see `platform::WindowState`). Polls the window server for one window id rather
/// than re-enumerating shareable content, which would be far too expensive at this cadence.
///
/// Ten samples a second: text follows a moved window, and comes back after a full-screen
/// app's Space has slid into place, within a tenth of a second rather than a quarter.
///
/// When the window goes full screen or comes back from it, the crop that applies changes
/// with it (`state::shaped_crop_key`) and the text on screen was read from the other shape,
/// so the scan is cleared as a change of crop would clear it.
/// Bumped by each `watch_source`, so the watch reports the window again.
static WATCH_ASKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Clear the chosen source if the backend confirms it has closed (`sources::clear_if_closed`),
/// and record that, with why a portal share's stream ended (#391).
fn clear_closed_source(handle: &tauri::AppHandle, service: &Shared, source_id: &str) -> bool {
    if !sources::clear_if_closed(service, source_id) {
        return false;
    }
    #[cfg(target_os = "linux")]
    let stream = source_id.starts_with("portal:").then(kimochi_capture::last_portal_stream).flatten();
    #[cfg(not(target_os = "linux"))]
    let stream: Option<()> = None;
    record(handle, service, json!({ "check": "source-closed", "sourceId": source_id, "stream": stream }));
    true
}

fn spawn_source_watch(handle: tauri::AppHandle, service: Shared) {
    std::thread::spawn(move || {
        let mut last: Option<(String, platform::WindowState)> = None;
        let mut ticks = 0_u32;
        let mut asked = 0_u64;
        // Since when the window has had no state (closed, or a desktop that can't say), and when
        // the backend was last asked whether it closed.
        let mut missing: Option<(String, std::time::Instant)> = None;
        let mut confirmed = std::time::Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(100));
            ticks = ticks.wrapping_add(1);
            let now_asked = WATCH_ASKED.load(Ordering::Relaxed);
            if now_asked != asked {
                asked = now_asked;
                last = None;
            }
            if ticks.is_multiple_of(5) {
                compact::maintain_pin(&handle);
            }
            let watching = service.watching.lock().unwrap().clone();
            let Some(source_id) = watching else {
                compact::forget_source(&handle);
                last = None;
                continue;
            };
            // A shared screen has no window to query: it is followed through its stream, which
            // says when it ended (#391), and cleared as a closed window is.
            #[cfg(target_os = "linux")]
            if ticks.is_multiple_of(5) {
                let ended = kimochi_capture::last_portal_stream().is_some_and(|stream| stream.ended.is_some());
                if sources::shared_screen_ended(&source_id, ended) && clear_closed_source(&handle, &service, &source_id)
                {
                    last = None;
                    missing = None;
                    continue;
                }
            }
            let Some(window) = SourceId::parse(&source_id).filter(|id| id.is_window()) else {
                compact::forget_source(&handle);
                continue;
            };
            let previous = last.as_ref().filter(|(id, _)| *id == source_id).map(|(_, state)| *state);
            let Some(state) = platform::desktop_window_state(&window, previous.as_ref()) else {
                compact::forget_source(&handle);
                // A closed window clears the source rather than leaving a dead card and overlay.
                let since = match &missing {
                    Some((id, since)) if *id == source_id => *since,
                    _ => {
                        missing = Some((source_id.clone(), std::time::Instant::now()));
                        continue;
                    }
                };
                if since.elapsed() >= Duration::from_millis(600) && confirmed.elapsed() >= Duration::from_secs(2) {
                    confirmed = std::time::Instant::now();
                    if clear_closed_source(&handle, &service, &source_id) {
                        last = None;
                        missing = None;
                    }
                }
                continue;
            };
            missing = None;
            if previous.is_some_and(|p| !p.differs(&state)) {
                continue;
            }
            // The window's own shape: a game Magpie shows full screen is still the window it was,
            // read with the same crop, and the text on screen still belongs to it.
            let shape_fullscreen = state.fullscreen && !state.scaled;
            let was_fullscreen = service.source_fullscreen.swap(shape_fullscreen, Ordering::Relaxed);
            // Its new shape's crop was never saved: it starts at the content area (#235).
            if was_fullscreen != shape_fullscreen && sources::adopt_content_crop(&service, &source_id) {
                record(&handle, &service, json!({ "check": "source-content-crop", "fullscreen": shape_fullscreen }));
            }
            compact::observe_source(&handle, &service, &source_id, &state);
            if previous.is_some_and(|p| p.scaled != state.scaled) {
                record(
                    &handle,
                    &service,
                    json!({ "check": "source-scaled", "scaled": state.scaled, "bounds": state.bounds }),
                );
            }
            if previous.is_some() && was_fullscreen != shape_fullscreen {
                let mut view = service.view.lock().unwrap();
                view.scan = None;
                view.regions.clear();
                view.revision += 1;
                drop(view);
                record(
                    &handle,
                    &service,
                    json!({ "check": "source-shape-changed", "fullscreen": state.fullscreen, "bounds": state.bounds }),
                );
            }
            last = Some((source_id.clone(), state));
            *SOURCE_STATE.lock().unwrap() = last.clone();
            let _ = handle.emit("source-bounds", source_state_payload(&source_id, &state));
        }
    });
}

fn source_state_payload(source_id: &str, state: &platform::WindowState) -> Value {
    let payload = json!({
        "sourceId": source_id,
        "bounds": state.bounds,
        "onScreen": state.on_screen,
        "fullscreen": state.fullscreen,
        "settling": state.settling,
        "display": state.display,
        "scaled": state.scaled,
    });
    #[cfg(target_os = "linux")]
    let payload = {
        let mut payload = payload;
        if let Some(available) = platform::native::geometry_available(source_id) {
            payload["geometryAvailable"] = json!(available);
        }
        payload
    };
    payload
}

/// The tracked window's state as last announced by `source-bounds`, or null when no window is
/// tracked (a display, or nothing chosen).
#[tauri::command]
fn source_window_state(state: State<Shared>) -> Value {
    let watching = state.watching.lock().unwrap().clone();
    match (watching, SOURCE_STATE.lock().unwrap().as_ref()) {
        (Some(id), Some((last, window))) if id == *last => source_state_payload(&id, window),
        _ => Value::Null,
    }
}

/// Whether Kimochi may use Accessibility: true or false on macOS, null where there is no such
/// permission. A query; it never prompts.
#[tauri::command]
fn accessibility_status() -> Option<bool> {
    platform::accessibility_status()
}

/// Ask for Accessibility: the system's prompt and its Privacy & Security pane.
#[tauri::command]
fn request_accessibility() -> Reply<bool> {
    platform::request_accessibility()
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    #[test]
    fn auto_ocr_is_remembered_across_launches() {
        let path = std::env::temp_dir().join(format!("kimochi-auto-ocr-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let flag = |on: bool| std::collections::HashMap::from([("autoOcrEnabled".to_string(), on)]);
        // A first launch, or a settings file from before Auto OCR was remembered: off.
        assert!(!crate::restored_auto_ocr(&crate::Settings::load(path.clone())));
        for on in [true, false] {
            let settings = crate::Settings::load(path.clone());
            let mut view = crate::View { auto_ocr: crate::restored_auto_ocr(&settings), ..Default::default() };
            let changed = crate::apply_view_flags(&mut view, flag(on));
            assert_eq!(changed, Some(on));
            assert_eq!(view.auto_ocr, on);
            settings.set(crate::AUTO_OCR_KEY, Value::Bool(on)).unwrap();
            // The next launch reads the file again.
            assert_eq!(crate::restored_auto_ocr(&crate::Settings::load(path.clone())), on);
        }
        // Repeating the state it is already in changes nothing, so nothing is written.
        let mut view = crate::View { auto_ocr: true, ..Default::default() };
        assert_eq!(crate::apply_view_flags(&mut view, flag(true)), None);
        let mut other = std::collections::HashMap::new();
        other.insert("textOverlayVisible".to_string(), false);
        assert_eq!(crate::apply_view_flags(&mut view, other), None);
        assert!(view.auto_ocr);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn popup_host_follows_the_effective_engine_at_boot_and_on_switch() {
        for engine in ["hachidori", "tenten", "fushi", "custom-api", extensions::NONE] {
            assert!(!needs_popup_host(engine, false));
        }
        for engine in ["yomitan", "owotan"] {
            let pending = extensions::effective(engine, |_| false);
            let installed = extensions::effective(engine, |_| true);
            assert!(!needs_popup_host(&pending, false));
            assert!(needs_popup_host(&installed, false));
            assert!(!needs_popup_host(&installed, true));
        }
    }

    #[test]
    fn the_pop_up_engine_is_written_whole_or_dotted() {
        assert!(crate::names_dictionary_engine("yomitanSettings"));
        assert!(crate::names_dictionary_engine("yomitanSettings.popupType"));
        assert!(!crate::names_dictionary_engine("yomitanSettingsOld"));
        assert!(!crate::names_dictionary_engine("overlayStyle.appearance"));
    }

    fn reading(text: &str, merge: bool) -> crate::HistoryItem {
        crate::HistoryItem {
            text: text.into(),
            detached: None,
            groups: None,
            engine: None,
            merge: Some(merge),
            frame: None,
            session: None,
        }
    }

    /// A batch merged into `list` as `add_history` merges it: entries made at `now`, in order.
    fn merge(list: &mut Vec<Value>, items: &[crate::HistoryItem], now: u64) -> Vec<Value> {
        let mut entries: Vec<Value> = items
            .iter()
            .map(|item| match crate::invalid_reason(item) {
                Some(reason) => json!({ "text": item.text, "invalid": reason }),
                None => crate::history_entry(item, &Value::Null, now as u128),
            })
            .collect();
        crate::merge_into_history(list, items, &mut entries, now, 0);
        entries
    }

    fn texts(list: &[Value]) -> Vec<&str> {
        list.iter().map(|entry| entry["text"].as_str().unwrap()).collect()
    }

    #[test]
    fn a_batch_is_merged_as_one_call_after_another() {
        let mut list = Vec::new();
        // Newest first, as separate calls would leave it; nothing merged without `merge`.
        merge(&mut list, &[reading("目標", false), reading("依頼をこなす", false)], 1000);
        assert_eq!(texts(&list), ["依頼をこなす", "目標"]);
        // Within one batch, a later reading is merged against the earlier ones: a repeat of one
        // is skipped (on its answer only), and a fuller one replaces the fragment it contains.
        let mut list = Vec::new();
        let answers = merge(
            &mut list,
            &[
                reading("今日はいい天気ですね", true),
                reading("今日はいい天気ですね", true),
                reading("今日はいい天気ですね散歩に行きましょう", true),
            ],
            1000,
        );
        assert_eq!(answers[1]["skipped"], json!(true));
        assert_eq!(answers[2]["replaces"], json!([answers[0]["id"]]));
        assert_eq!(texts(&list), ["今日はいい天気ですね散歩に行きましょう"]);
        assert!(list[0].get("skipped").is_none(), "the mark is on the answer, not the history");
    }

    #[test]
    fn an_invalid_reading_is_left_out_and_the_rest_of_its_batch_goes_in() {
        let mut list = Vec::new();
        let answers = merge(
            &mut list,
            &[reading("Misiones activas", true), reading("  ", true), reading("Encargos", true)],
            1000,
        );
        assert_eq!(answers[1]["invalid"], json!("invalid: history entries cannot be empty"));
        assert!(answers[1].get("id").is_none());
        assert_eq!(texts(&list), ["Encargos", "Misiones activas"]);
    }

    #[test]
    fn a_dotted_write_announces_the_whole_top_level_setting_too() {
        use serde_json::json;
        let path = std::env::temp_dir().join(format!("kimochi-changed-settings-{}.json", std::process::id()));
        let settings = crate::settings::Settings::load(path.clone());
        settings.set("overlayStyle", json!({ "appearance": "dark", "opacity": 40 })).unwrap();
        settings.set("overlayStyle.appearance", json!("light")).unwrap();
        assert_eq!(
            super::changed_settings(&settings, "overlayStyle.appearance", json!("light")),
            vec![
                ("overlayStyle.appearance".to_owned(), json!("light")),
                ("overlayStyle".to_owned(), json!({ "appearance": "light", "opacity": 40 })),
            ]
        );
        // A top-level write is announced once, as it was.
        assert_eq!(
            super::changed_settings(&settings, "appearance", json!("dark")),
            vec![("appearance".to_owned(), json!("dark"))]
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn overlay_hides_from_capture_only_when_a_capture_could_read_it() {
        // A window source never contains Kimochi's overlay; a display, Quick Shot (no source)
        // or an unknown id does.
        assert!(!super::needs_capture_protection(Some("windows:window:0x1A2B:42"), true));
        assert!(super::needs_capture_protection(Some("windows:display:0x10001"), true));
        assert!(super::needs_capture_protection(None, true));
        assert!(super::needs_capture_protection(Some("not a source id"), true));
        // Turned off by the reader (excludeOverlayFromCapture): nothing hides, for any source.
        assert!(!super::needs_capture_protection(Some("windows:display:0x10001"), false));
        assert!(!super::needs_capture_protection(None, false));
    }

    #[test]
    fn a_mac_display_frame_is_never_blanked() {
        // Kimochi's window behind the app being read is where that app is: blanking it left a hole
        // in place of the app (#428). ScreenCaptureKit has already left Kimochi out.
        assert!(!super::shows_own_windows("macos:display:1", true));
        assert!(super::shows_own_windows("windows:display:0x10001", false));
        assert!(!super::shows_own_windows("windows:window:0x1A2B:42", false));
        assert!(!super::shows_own_windows("macos:window:723:67278", true));
    }
    #[test]
    fn onboarding_requires_an_explicit_completion_flag() {
        assert_eq!(super::onboarding_panel(None), "welcome");
        assert_eq!(super::onboarding_panel(Some(&serde_json::json!(false))), "welcome");
        assert_eq!(super::onboarding_panel(Some(&serde_json::json!("true"))), "welcome");
        assert_eq!(super::onboarding_panel(Some(&serde_json::json!(true))), crate::panels::MAIN);
    }

    use super::*;

    #[test]
    fn cloud_ocr_reuses_connections_and_reads_endpoint_per_request() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut connections = 0;
            let mut paths = Vec::new();
            while paths.len() < 2 && Instant::now() < deadline {
                let Ok((stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                connections += 1;
                // Accepted sockets inherit the listener's nonblocking mode on Windows.
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut stream = BufReader::new(stream);
                while paths.len() < 2 {
                    let mut line = String::new();
                    if stream.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let path = line.split_whitespace().nth(1).unwrap().to_string();
                    let mut length = 0;
                    loop {
                        line.clear();
                        stream.read_line(&mut line).unwrap();
                        if line == "\r\n" {
                            break;
                        }
                        let lower = line.to_ascii_lowercase();
                        assert!(!lower.starts_with("authorization:"));
                        if let Some(value) = lower.strip_prefix("content-length:") {
                            length = value.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; length];
                    stream.read_exact(&mut body).unwrap();
                    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["imageBase64"], "AQID");
                    paths.push(path);
                    let response = r#"{"textAnnotations":[]}"#;
                    write!(stream.get_mut(), "HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", response.len(), response).unwrap();
                    stream.get_mut().flush().unwrap();
                }
            }
            (connections, paths)
        });
        let file = std::env::temp_dir().join(format!("kimochi-http-pool-{}.json", std::process::id()));
        let settings = Settings::load(file.clone());
        for path in ["/first", "/second"] {
            settings.set("endpoint", json!(format!("http://{address}{path}"))).unwrap();
            assert_eq!(post_ocr(&settings, &[1, 2, 3]).unwrap(), json!({"textAnnotations": []}));
        }
        let (connections, paths) = server.join().unwrap();
        let _ = std::fs::remove_file(file);
        assert_eq!(paths, ["/first", "/second"]);
        assert_eq!(connections, 1, "successive scans reuse the HTTP connection");
    }

    #[test]
    fn relay_envelope_preserves_json_and_escapes_addresses() {
        let payload = json!({"text":"日本語", "nested":[null, true, {"quote":"\"\\\n"}]});
        let bytes = serde_json::to_vec(&payload).unwrap();
        let encoded = relay_envelope("ext-\"source", "overlay", 42, &bytes).unwrap();
        let decoded: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, json!({"from":"ext-\"source", "to":"overlay", "seq":42, "payload":payload}));
        for invalid in [b"null};alert(1);//".as_slice(), b"{} {}", b"{bad}", b"\"\xff\""] {
            assert!(relay_envelope("source", "overlay", 1, invalid).is_err());
        }
    }

    #[test]
    fn the_selected_source_carries_its_kind() {
        let window = with_source_kind(json!({"sourceId": "macos:window:1:2", "type": "window"}));
        assert_eq!(window["kind"], "window");
        let display = with_source_kind(json!({"sourceId": "macos:display:1", "type": "screen"}));
        assert_eq!(display["kind"], "display");
        let legacy = with_source_kind(json!({"type": "screen"}));
        assert_eq!(legacy["kind"], "display");
    }

    #[test]
    fn notebook_ack_cannot_clear_a_newer_request() {
        let path = std::env::temp_dir().join(format!("kimochi-notebook-ack-{}.json", std::process::id()));
        let settings = Settings::load(path.clone());
        settings.set("notebookEditRequest", json!({"requestId":"new", "entryId":"cat", "sessionId":"game"})).unwrap();
        assert!(!acknowledge_notebook_request(&settings, "old").unwrap());
        assert_eq!(settings.get("notebookEditRequest").unwrap().unwrap()["requestId"], "new");
        assert!(acknowledge_notebook_request(&settings, "new").unwrap());
        assert_eq!(settings.get("notebookEditRequest").unwrap(), Some(Value::Null));
        assert!(!acknowledge_notebook_request(&settings, "new").unwrap());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_repeated_result_for_one_frame_is_not_republished() {
        // The overlay may publish more than once for a frame; only the first counts,
        // so an echo cannot bump the revision and force a full re-render.
        assert!(should_publish(None, 7));
        assert!(should_publish(Some(6), 7));
        assert!(!should_publish(Some(7), 7));
    }

    #[test]
    fn a_result_without_a_frame_id_always_publishes() {
        // Text-only engines may send a result with no id; dedup must not swallow it.
        let no_id: Option<u64> = None;
        assert!(no_id.is_none_or(|id| should_publish(Some(7), id)));
    }

    #[test]
    fn ready_status_matches_the_rust_scan_wording() {
        assert_eq!(ready_status(18), "Scan ready · 18 text annotations");
        assert_eq!(ready_status(0), "Scan ready · 0 text annotations");
    }

    #[test]
    fn history_frame_finds_the_frame_an_entry_was_read_from() {
        let history = json!([
            {"id": "a", "text": "x", "frame": 12},
            {"id": "b", "text": "y"},
            {"id": "c", "text": "z", "frame": "not-a-number"},
        ]);
        assert_eq!(history_frame(Some(&history), "a"), Some(12));
        assert_eq!(history_frame(Some(&history), "b"), None, "no frame recorded");
        assert_eq!(history_frame(Some(&history), "c"), None);
        assert_eq!(history_frame(Some(&history), "gone"), None);
        assert_eq!(history_frame(None, "a"), None, "no history yet");
        assert_eq!(history_frame(Some(&json!({})), "a"), None);
    }

    #[test]
    fn history_ids_are_distinct_even_within_one_millisecond() {
        let ids: std::collections::HashSet<String> = (0..2000).map(|_| history_id()).collect();
        // A colliding id would make history_delete remove more than one entry.
        assert_eq!(ids.len(), 2000);
    }

    #[test]
    fn concurrent_history_edits_are_all_preserved() {
        let settings = Arc::new(Settings::load(
            std::env::temp_dir().join(format!("kimochi-history-test-{}.json", std::process::id())),
        ));
        settings.set("scannedTextHistory", json!([])).unwrap();
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let settings = settings.clone();
                std::thread::spawn(move || {
                    for i in 0..5 {
                        settings
                            .update_path(&HISTORY_KEY, |current| {
                                let mut list = current.and_then(Value::as_array).cloned().unwrap_or_default();
                                list.insert(0, json!({"id": format!("{t}-{i}")}));
                                list.truncate(HISTORY_LIMIT);
                                Value::Array(list)
                            })
                            .unwrap();
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let list = settings.get("scannedTextHistory").unwrap().unwrap();
        // 40 writes, none lost to another thread's read-modify-write window.
        assert_eq!(list.as_array().unwrap().len(), 40);
    }

    #[test]
    fn history_is_capped_and_keeps_the_newest() {
        let settings = Arc::new(Settings::load(
            std::env::temp_dir().join(format!("kimochi-history-cap-{}.json", std::process::id())),
        ));
        for i in 0..HISTORY_LIMIT + 10 {
            settings
                .update_path(&HISTORY_KEY, |current| {
                    let mut list = current.and_then(Value::as_array).cloned().unwrap_or_default();
                    list.insert(0, json!({"id": i.to_string()}));
                    list.truncate(HISTORY_LIMIT);
                    Value::Array(list)
                })
                .unwrap();
        }
        let list = settings.get("scannedTextHistory").unwrap().unwrap();
        let list = list.as_array().unwrap();
        assert_eq!(list.len(), HISTORY_LIMIT);
        assert_eq!(list[0]["id"], (HISTORY_LIMIT + 9).to_string());
    }

    #[test]
    fn ocr_endpoint_confines_plain_http_to_loopback() {
        // Auto-OCR calls this on a timer and it carries captured pixels, so plain HTTP
        // off-host stays refused.
        assert!(validate_service_url("https://example.test/detect-text").is_ok());
        assert!(validate_service_url("http://localhost:3000/detect-text").is_ok());
        assert!(validate_service_url("http://127.0.0.1:3000/detect-text").is_ok());
        assert!(validate_service_url("http://192.168.1.50:3000/detect-text").is_err());
        assert!(validate_service_url("https://192.168.1.50:3000/detect-text").is_ok());
    }

    #[test]
    fn configured_dictionary_api_accepts_plain_http_including_lan() {
        // Electron parity: the user is pointing the app at their own server.
        assert!(validate_configured_api_url("http://192.168.1.50:8765/tokenize").is_ok());
        assert!(validate_configured_api_url("http://my-nas.local:19633/tokenize").is_ok());
        assert!(validate_configured_api_url("http://10.0.0.7:5000/termEntries").is_ok());
        assert!(validate_configured_api_url("http://localhost:19633/tokenize").is_ok());
        assert!(validate_configured_api_url("https://dict.example.test/tokenize").is_ok());
    }

    #[test]
    fn every_service_url_rejects_credentials_query_and_odd_schemes() {
        for check in [validate_service_url, validate_configured_api_url] {
            assert!(check("https://user:pw@example.test/x").is_err());
            assert!(check("https://example.test/x?key=secret").is_err());
            assert!(check("ftp://example.test/x").is_err());
            assert!(check("file:///etc/passwd").is_err());
            assert!(check("not a url").is_err());
        }
    }
}
