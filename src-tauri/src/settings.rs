//! Generic dotted-key settings store, the replacement for Electron's `electron-store`.
//! Defaults mirror `src/main/settings.ts` plus the keys that are only ever written
//! through `useSetting`, so renderer code ports across unchanged.
use serde_json::{json, Map, Value};
use std::{path::PathBuf, sync::Mutex};

/// Every default in one place. Values that Electron writes only through `useSetting`
/// (and so never appear in its `StoreType`) are taken from their call sites.
pub fn defaults() -> Value {
    json!({
        "hasCompletedOnboarding": false,
        // The language being learned and read: a code from `ui/languages.ts`.
        "language": "ja",
        "windowPositions": {},
        "nativeWindowBounds": {},
        "nativeWindowPinned": {},
        "cropRegions": {},
        "cropScanEnabled": {},
        // The part of each source that goes on Anki cards as the screenshot, keyed like
        // `cropRegions`; none means the whole source.
        "ankiCropRegions": {},
        "hotkeys": {},
        "scannedTextFontSize": 14,
        "scannedTextHistory": [],
        "audioSettings": { "voiceId": "j210dv0vWm7fCknyQpbA" },
        "autoOcrEnabled": false,
        "autoScanSettings": { "enabled": false, "scanDelay": 500 },
        // `lookupButton`: held, it stands in for the lookup key (`gamepad::lookup_held`). On a
        // Steam Deck the upper left back grip (L4), beside the controller menu's R4; elsewhere none.
        "gamepadSettings": {
            "enabled": true,
            "lookupButton": if crate::steam_library::is_steam_deck() { json!(DECK_LOOKUP_BUTTON) } else { Value::Null },
        },
        // Standard button indices for the buttons of the overlay's controller menu and word
        // mode: A, B, Y, X, LB, RB, View. `null` unbinds one.
        "controllerButtons": {
            "confirm": 0,
            "back": 1,
            "toggleUnit": 3,
            "playAudio": 2,
            "previousDefinition": 4,
            "nextDefinition": 5,
            "showControls": 8
        },
        // How Read along shows the dictionary: "popup" or "fullscreen" (any engine;
        // ui/game-dictionary.js).
        "gameModeSettings": { "dictionaryView": "popup" },
        // Read along's control bar: shown, its position counter, and which hints ("all",
        // "basic" or "none"; ui/read-along-bar.js).
        "readAlongBar": { "shown": true, "counter": true, "hints": "all" },
        "autoOCRSettings": {
            "pollInterval": 2000,
            "imageHashThreshold": 5,
            "localOCRSimilarityThreshold": 0.85,
            // Disabled by default: The native observer gate is configured independently.
            "localOCRGateEnabled": false,
            "adaptivePollingEnabled": true,
            "adaptivePollMin": 500,
            "adaptivePollMax": 5000
        },
        "texthookerSettings": {
            "copyToClipboard": false,
            "copyHookedLines": false,
            "sendToWebSocket": false,
            "webSocketUrl": "ws://localhost:6677"
        },
        "yomitanSettings": { "popupType": "builtin", "customApiUrl": "", "fushiUrl": "", "prefetchScreen": false },
        // A dictionary engine waiting for its download before it is switched to ("Use when
        // downloaded"): `dictionary_switch.rs`.
        "dictionaryEnginePending": null,
        // An object, not a flat scalar: `useSetting<ServerSettings>('serverSettings')`.
        "serverSettings": { "mode": "cloud" },
        "textOverlayGrouping": {
            "enabled": false,
            "proximityThreshold": 100,
            "filterSmallText": true,
            "filterSmallTextThreshold": 0.75
        },
        "overlayOpacity": 80,
        "liveOverlayEnabled": false,
        // Whether what Kimochi draws over the source (the overlay, the dictionary pop-ups) hides
        // from screen capture where a capture could read it back (`exclude_from_capture`).
        "excludeOverlayFromCapture": true,
        // Clicks on the overlay's text and the hook card go to the game unless Shift is held
        // (`Region::shift`); off, they take the mouse as before. Text drawn Transparent lets clicks
        // through whatever this says (ui/settings.ts `clickThroughLocked`).
        "overlayClickThrough": true,
        // On text drawn Transparent, a faint outline over what the open pop-up's lookup matched
        // (ui/overlay.js `syncMatchOutline`).
        "overlayMatchOutline": true,
        // Underline matched Notebook entries on the overlay (ui/overlay-text.css).
        "overlayNotebookUnderlines": true,
        // The key held to look up through the overlay while click-through is on: "shift", "ctrl",
        // "alt" or "meta" (macOS only). Only modifiers: the pointer poll reads them globally.
        "overlayLookupKey": "shift",
        // Look up the overlay's words by resting the pointer on them, no key held
        // (`state::HoverIntent`). Lookups only: clicks still go to the game unless the lookup
        // key is held. Off by default. Not on Wayland, where positions follow the key.
        "overlayHoverLookup": false,
        // Suspend the game while the reader is busy with the overlay (game_pause/). Opt-in: online
        // games may time out and some engines jump on resume. This computer's choice.
        "pauseGameWhileReading": false,
        // Keep the mouse cursor visible in the selected game (game_cursor.rs, Windows): loads a
        // small hook into the game. Opt-in. This computer's choice.
        "showGameCursor": false,
        // The dictionary pop-up takes the foreground while the pointer is on it (Windows,
        // platform/windows/mouseguard.rs), so a game reading raw input or DirectInput doesn't
        // advance on its wheel and clicks. Opt-in: some games pause, mute or minimise when they
        // lose focus. This computer's choice.
        "popupTakesFocus": false,
        // Keep Kimochi pinned on top when the watched game goes full screen on Kimochi's display
        // (compact.rs). When off, Kimochi stays behind full-screen apps and never enters auto-mini.
        "pinOverFullscreen": true,
        // Mini mode when the watched game goes full screen on Kimochi's display (compact.rs).
        // Off: Kimochi is kept on top over the game instead, at its own size.
        "autoMiniMode": false,
        // The overlay's highlight colour, its cards' appearance and the highlight's opacity
        // (ui/settings.ts DEFAULT_OVERLAY_STYLE); `app` follows Kimochi's own appearance.
        "overlayStyle": { "color": "#3e63dd", "appearance": "app", "opacity": 40 },
        // How opaque every engine's dictionary pop-up is drawn (Settings → Overlay), 10–100.
        "dictionaryPopupOpacity": 100,
        // The radial menu's colour (Settings → Overlay → Radial menu); null until chosen, when it
        // keeps the overlay's highlight colour (ui/settings.ts `radialMenuColorOf`).
        "radialMenuColor": null,
        // The radial menu's ring: its base colour and how opaque (10–100), ui/settings.ts
        // `radialMenuBaseOf`.
        "radialMenuBase": { "color": "#111113", "opacity": 70 },
        // Sentence audio (sentence_audio/): off until the user turns it on.
        "sentenceAudio": {
            "voiceHook": true,
            "enabled": false,
            "seconds": 30,
            "field": "SentenceAudio",
            "wordField": "",
            "clips": 15,
            "startOffsetMs": 0,
            "endOffsetMs": 0,
            "trim": true
        },
        // Card enhancement's tags, on every new card (card_tags.rs).
        "cardTags": { "enabled": true, "tags": crate::card_tags::DEFAULT_TAGS },
        // Card enhancement's screenshot (screenshots.rs).
        "cardScreenshot": { "enabled": true, "field": "Picture", "kept": 50, "cropBars": true, "quality": "high" },
        // Card enhancement's bold word, in the Yomitan API pop-up's cards (frontend boldWord.ts).
        "cardBoldWord": true,
        "screenshotAnnotations": true,
        // The browser extension's connection (browser_bridge.rs): on unless turned off in
        // Settings → Sources, so the extension works as soon as it is installed. `popup`: words are
        // looked up in Kimochi's own pop-up (browser_popup.rs), with `lookupKey`; off, in the
        // browser's dictionary extension.
        "browserExtension": { "enabled": true, "popup": false, "lookupKey": "alt" },
        // The local stats API (stats_api.rs): off until switched on in Settings → Stats; this
        // computer only unless `lan`; `apiKey` empty for none (a secret: never synced).
        "statsApi": { "enabled": false, "port": 4649, "lan": false, "apiKey": "" },
        // New installs only: `load` keeps an existing settings file on the engine it had.
        "ocrMode": "googlelens"
        // `endpoint` is intentionally absent: an unset endpoint follows
        // serverSettings.mode. See `resolve_endpoint`.
    })
}

/// The setting behind `exclude_from_capture`.
pub const EXCLUDE_FROM_CAPTURE: &str = "excludeOverlayFromCapture";

/// Whether the windows drawn over the source (the overlay, the dictionary pop-ups, Linux's
/// controller and crop hosts) may hide from screen capture at all. On by default: a capture of
/// the display would otherwise read them back as text. Off, nothing is hidden, so screenshots and
/// recordings show the pop-ups, and a display source can read them.
pub fn exclude_from_capture(settings: &Settings) -> bool {
    settings.get_or(EXCLUDE_FROM_CAPTURE, true)
}

pub struct Settings {
    path: PathBuf,
    doc: Mutex<Value>,
}

/// Copies an unreadable settings file to `<name>.unreadable-<unix seconds>` beside it, once per
/// distinct content (an identical copy already kept is not made again).
fn keep_unreadable(path: &std::path::Path, bytes: &[u8]) -> Option<PathBuf> {
    let dir = path.parent()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    let prefix = format!("{name}.unreadable-");
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&prefix)
                && std::fs::read(entry.path()).is_ok_and(|kept| kept == bytes)
            {
                return Some(entry.path());
            }
        }
    }
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let copy = dir.join(format!("{prefix}{seconds}"));
    std::fs::write(&copy, bytes).ok().map(|()| copy)
}

impl Settings {
    /// Stored values win over defaults; new defaults appear for keys a user never set.
    pub fn load(path: PathBuf) -> Self {
        let mut doc = defaults();
        let existing = std::fs::read(&path);
        if existing.is_err() {
            // First run on the new schema: carry the POC's preferences over rather
            // than silently resetting a user's endpoint, pins and crop.
            if let Some(legacy) = path.parent().map(|dir| dir.join("preferences.json")) {
                if let Ok(bytes) = std::fs::read(&legacy) {
                    if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                        migrate_poc_preferences(&mut doc, &value);
                    }
                }
            }
        }
        if let Ok(bytes) = existing {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(stored) => {
                    let engine_recorded = stored.get("ocrMode").is_some();
                    let lookup_recorded = stored.pointer("/gamepadSettings/lookupButton").is_some();
                    // The Yomitan API's tags became card enhancement's, for every dictionary.
                    let card_tags = match stored.get(crate::card_tags::KEY) {
                        Some(_) => None,
                        None => stored.get("superTexthooker").and_then(crate::card_tags::migrated),
                    };
                    merge(&mut doc, stored);
                    if let Some(card_tags) = card_tags {
                        doc[crate::card_tags::KEY] = card_tags;
                    }
                    // Google Lens is the default for new installs. A file from before then
                    // that never recorded an engine was using Cloud OCR, and keeps it.
                    if !engine_recorded {
                        doc["ocrMode"] = json!("cloud");
                    }
                    // The Deck's default lookup grip is one no shortcut uses already (a reader
                    // may have put the controller menu on L4).
                    if !lookup_recorded {
                        if let Some(preferred) = doc.pointer("/gamepadSettings/lookupButton").and_then(Value::as_u64) {
                            let free = free_lookup_button(preferred as usize, &hotkeys_over(doc.get("hotkeys")));
                            doc["gamepadSettings"]["lookupButton"] = json!(free);
                        }
                    }
                }
                // A corrupt file must not wipe the user's settings silently, and must
                // not stop the app booting. Keep defaults in memory, and keep a copy of the
                // file beside it: the next change writes the defaults over it, and whatever
                // was still readable in it (a hand edit gone wrong, a half-written file) would
                // be lost with nothing to restore from.
                Err(e) => {
                    let kept = keep_unreadable(&path, &bytes);
                    eprintln!(
                        "settings: ignoring unreadable {}: {e}{}",
                        path.display(),
                        kept.map(|copy| format!(" (kept as {})", copy.display())).unwrap_or_default()
                    );
                }
            }
        }
        Self { path, doc: Mutex::new(doc) }
    }

    pub fn get(&self, key: &str) -> Result<Option<Value>, String> {
        self.get_path(&segments(key)?)
    }

    /// Literal path segments. Use this whenever a segment is user data — an
    /// application name may contain a dot ("Node.js"), and splitting it would nest a
    /// new object instead of writing the map entry Electron writes.
    pub fn get_path(&self, path: &[&str]) -> Result<Option<Value>, String> {
        if path.is_empty() || path.iter().any(|p| p.is_empty()) {
            return Err("invalid: settings path has an empty segment".into());
        }
        let doc = self.doc.lock().unwrap();
        let mut cursor = &*doc;
        for part in path {
            match cursor.get(part) {
                Some(next) => cursor = next,
                None => return Ok(None),
            }
        }
        Ok(Some(cursor.clone()))
    }

    pub fn set(&self, key: &str, value: Value) -> Result<(), String> {
        self.set_many(&[(&segments(key)?, value)])
    }

    pub fn set_path(&self, path: &[&str], value: Value) -> Result<(), String> {
        self.set_many(&[(path, value)])
    }

    /// Apply several writes and persist once. Either the whole group reaches disk or
    /// none of it does, so a multi-key commit cannot be left half-applied.
    ///
    /// The mutation, the write and any rollback all happen under a single held lock.
    /// Releasing it around the write would let a concurrent writer interleave, and a
    /// rollback would then discard that other writer's committed update.
    pub fn set_many(&self, updates: &[(&[&str], Value)]) -> Result<(), String> {
        for (path, _) in updates {
            if path.is_empty() || path.iter().any(|p| p.is_empty()) {
                return Err("invalid: settings path has an empty segment".into());
            }
        }
        let mut doc = self.doc.lock().unwrap();
        // Move displaced values into an undo log. Record intermediate nodes too:
        // writing a.b can replace a scalar a or create a previously absent parent.
        let mut undo = Vec::with_capacity(updates.len());
        for (path, value) in updates {
            let mut cursor = &mut *doc;
            for (index, &part) in path[..path.len() - 1].iter().enumerate() {
                if !cursor.get(part).is_some_and(Value::is_object) {
                    let old = cursor.as_object_mut().unwrap().insert(part.into(), json!({}));
                    undo.push((&path[..=index], old));
                }
                cursor = cursor.get_mut(part).unwrap();
            }
            let leaf = path[path.len() - 1];
            let object = cursor.as_object_mut().unwrap();
            let old = if value.is_null() { object.remove(leaf) } else { object.insert(leaf.into(), value.clone()) };
            undo.push((*path, old));
        }
        if let Err(e) = self.persist(&doc) {
            // Reverse order restores overlapping paths and repeated writes to one key.
            for (path, old) in undo.into_iter().rev() {
                let (leaf, parents) = path.split_last().unwrap();
                let mut cursor = &mut *doc;
                for &part in parents {
                    cursor = &mut cursor[part];
                }
                if let Some(value) = old {
                    cursor[*leaf] = value;
                } else {
                    cursor.as_object_mut().unwrap().remove(*leaf);
                }
            }
            return Err(e);
        }
        Ok(())
    }

    /// Read-modify-write under one held lock.
    ///
    /// A caller that reads with `get`, edits, then writes with `set` has a window in
    /// which another window's write lands and is then overwritten. Anything that edits
    /// a collection in place must come through here instead.
    pub fn update_path<F>(&self, path: &[&str], edit: F) -> Result<Value, String>
    where
        F: FnOnce(Option<&Value>) -> Value,
    {
        if path.is_empty() || path.iter().any(|p| p.is_empty()) {
            return Err("invalid: settings path has an empty segment".into());
        }
        let mut doc = self.doc.lock().unwrap();
        let snapshot = doc.clone();
        let current = {
            let mut cursor = Some(&*doc);
            for part in path {
                cursor = cursor.and_then(|value| value.get(part));
            }
            cursor.cloned()
        };
        let next = edit(current.as_ref());
        {
            let mut cursor = &mut *doc;
            for part in &path[..path.len() - 1] {
                if !cursor.get(*part).is_some_and(Value::is_object) {
                    cursor[*part] = json!({});
                }
                cursor = cursor.get_mut(*part).unwrap();
            }
            cursor[path[path.len() - 1]] = next.clone();
        }
        if let Err(e) = self.persist(&doc) {
            *doc = snapshot;
            return Err(e);
        }
        Ok(next)
    }

    pub fn all(&self) -> Value {
        self.doc.lock().unwrap().clone()
    }

    /// Typed read with a fallback, for the many call sites that want one field.
    pub fn get_or<T: serde::de::DeserializeOwned>(&self, key: &str, fallback: T) -> T {
        self.get(key).ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or(fallback)
    }

    /// Takes the document by reference so the caller can keep holding the lock.
    fn persist(&self, doc: &Value) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(doc).map_err(|e| e.to_string())?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // Write-then-rename: a crash mid-write leaves the previous file intact. The
        // temp name carries the pid so a second process cannot delete this one's
        // scratch file out from under it mid-rename.
        let tmp = self.path.with_extension(format!("tmp.{}", std::process::id()));
        std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
}

/// Server bases from `src/shared/constants.ts`.
pub const CLOUD_SERVER: &str = "https://kimochiapp.com";
pub const LOCAL_SERVER: &str = "http://localhost:3000";
/// The account-metered OCR endpoint on either built-in base.
const OCR_PATH: &str = "/api/v1/ocr";

/// The environment variable a development build's launcher (`npm run dev:local`) sets to pick the
/// server over `serverSettings.mode`. Release builds ignore it.
pub const SERVER_ENV: &str = "KIMOCHI_SERVER";

/// `local` or `cloud` from a `KIMOCHI_SERVER` value; anything else is no choice.
fn parse_server_mode(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "local" => Some("local"),
        "cloud" => Some("cloud"),
        _ => None,
    }
}

/// The server mode `KIMOCHI_SERVER` forces, in a debug build only.
pub fn server_mode_override() -> Option<&'static str> {
    if !cfg!(debug_assertions) || SERVER_ENV_RELEASED.load(std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    parse_server_mode(&std::env::var(SERVER_ENV).ok()?)
}

/// Set once Settings → Account picks the other server, or an account on it is switched to: from
/// then on `KIMOCHI_SERVER` no longer pins this run (it only chose where the run started).
static SERVER_ENV_RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Stop `KIMOCHI_SERVER` pinning the server for the rest of this run. Returns whether it did.
pub fn release_server_override() -> bool {
    let pinned = server_mode_override().is_some();
    SERVER_ENV_RELEASED.store(true, std::sync::atomic::Ordering::SeqCst);
    pinned
}

/// `serverSettings.mode` as stored: `local` or `cloud` (anything else reads as cloud).
fn configured_server_mode(settings: &Settings) -> &'static str {
    let mode: String = settings.get_or("serverSettings.mode", "cloud".to_string());
    if mode == "local" {
        "local"
    } else {
        "cloud"
    }
}

/// The server mode in use: the environment's in a debug build that sets one, else the setting's.
pub fn server_mode(settings: &Settings) -> &'static str {
    server_mode_override().unwrap_or_else(|| configured_server_mode(settings))
}

pub fn base_for_mode(mode: &str) -> &'static str {
    if mode == "local" {
        LOCAL_SERVER
    } else {
        CLOUD_SERVER
    }
}

pub fn server_base(settings: &Settings) -> String {
    base_for_mode(server_mode(settings)).to_string()
}

/// The OCR endpoint actually used for a request.
///
/// Precedence: a genuinely custom `endpoint` wins; otherwise the URL follows
/// `serverSettings.mode`. An `endpoint` that merely equals one of the two built-in
/// defaults does **not** count as custom — otherwise an inherited cloud default (or
/// one the POC's preferences round-tripped) would permanently pin the app to cloud and
/// make the Local toggle do nothing.
pub fn resolve_endpoint(settings: &Settings) -> String {
    let derived = format!("{}{OCR_PATH}", server_base(settings));
    let configured: Option<String> = settings
        .get("endpoint")
        .ok()
        .flatten()
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|e| !e.trim().is_empty());
    match configured {
        Some(endpoint) if !is_builtin_endpoint(&endpoint) => endpoint,
        _ => derived,
    }
}

/// Whether `endpoint` is one of Kimochi's own servers (cloud or local), which take the signed-in
/// account's token, rather than a custom endpoint, which never receives it. The retired
/// `<base>/detect-text` form still counts as built-in, so a settings file that stored it follows
/// the mode (to `/api/v1/ocr`) instead of pinning a dead URL as custom.
pub fn is_builtin_endpoint(endpoint: &str) -> bool {
    [CLOUD_SERVER, LOCAL_SERVER]
        .iter()
        .any(|base| endpoint == format!("{base}{OCR_PATH}") || endpoint == format!("{base}/detect-text"))
}

/// Map the POC's flat `preferences.json` onto the new schema. Read-only: the old file
/// is left in place, so a downgrade still finds it.
fn migrate_poc_preferences(doc: &mut Value, legacy: &Value) {
    if let Some(endpoint) = legacy.get("endpoint").and_then(Value::as_str) {
        doc["endpoint"] = json!(endpoint);
    }
    for (from, to) in [("controller_pin", "controller"), ("log_pin", "log")] {
        if let Some(pinned) = legacy.get(from).and_then(Value::as_bool) {
            doc["nativeWindowPinned"][to] = json!(pinned);
        }
    }
    let source = legacy.get("source").filter(|v| !v.is_null());
    if let Some(source) = source {
        doc["lastSelectedSource"] = source.clone();
        // The POC held one global crop; the new schema keys it per source descriptor.
        if let Some(crop) = legacy.get("crop").filter(|v| !v.is_null()) {
            let app = source.get("appName").and_then(Value::as_str);
            let name = source.get("name").and_then(Value::as_str).unwrap_or_default();
            let kind = source.get("type").and_then(Value::as_str).unwrap_or("window");
            let key = crate::state::descriptor_key(kind, name, app);
            doc["cropRegions"][&key] = crop.clone();
            doc["cropScanEnabled"][&key] = json!(true);
        }
    }
}

/// Reject empty keys and empty segments so `set("a..b")` cannot create a `""` field.
fn segments(key: &str) -> Result<Vec<&str>, String> {
    let parts: Vec<&str> = key.split('.').collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Err(format!("invalid: settings key {key:?} has an empty segment"));
    }
    Ok(parts)
}

/// Deep-merge objects; any other value replaces wholesale.
fn merge(target: &mut Value, source: Value) {
    match (target, source) {
        (Value::Object(t), Value::Object(s)) => {
            for (k, v) in s {
                merge(t.entry(k).or_insert(Value::Null), v);
            }
        }
        (t, s) => *t = s,
    }
}

/// The default hotkeys. Electron shipped five; Scan and the controller menu remain bindable,
/// with the menu's items (unbound until given keys or buttons in Settings → Radial menu), since
/// the menu now reaches the others. Mirrored by `DEFAULT_HOTKEYS` in
/// `frontend/vendor/shared-defaults.ts`.
///
/// `gamepadButtons` is a chord of W3C standard button indices that must all be held; the
/// controller menu defaults to both stick clicks (LS + RS), which few games use together, and on
/// a Steam Deck to the upper right back grip (R4), which games never see unless a Steam layout
/// binds it, so both sticks stay the game's.
pub fn default_hotkeys() -> Map<String, Value> {
    default_hotkeys_for(crate::steam_library::is_steam_deck())
}

/// R4: the back buttons follow the 17 standard ones (platform/linux/steam_hid.rs).
pub const DECK_MENU_BUTTON: usize = 18;
/// L4, the upper left back grip: the Deck's default lookup button (`gamepadSettings.lookupButton`).
pub const DECK_LOOKUP_BUTTON: usize = 17;

/// The lookup button to default to: `preferred` unless a shortcut's controller chord uses it, else
/// the first back grip none uses (L4, R4, L5, R5), else none. A button both held for lookups and
/// pressed for a shortcut would do both.
pub fn free_lookup_button(preferred: usize, hotkeys: &Map<String, Value>) -> Option<usize> {
    let used: Vec<usize> = hotkeys
        .values()
        .filter(|definition| definition.get("enabled") != Some(&Value::Bool(false)))
        .flat_map(gamepad_chord)
        .collect();
    std::iter::once(preferred).chain(17..=20).find(|button| !used.contains(button))
}

/// The default keys: Shift+F8 and Shift+F9 on Windows and Linux, where a Ctrl chord's Ctrl
/// reaches the game first and most visual novels skip text while it is held (#16); ⌘⇧8 and
/// ⌘⇧Space on macOS, where ⌘ never reaches the game and the F-keys are media keys. Quick Shot
/// sits beside Scan: Shift+F7, or ⌘⇧9 (⌘⇧3 to ⌘⇧6 are the system's screenshots).
const DEFAULT_KEYS: (&str, &str) = if cfg!(target_os = "macos") {
    ("CommandOrControl+Shift+8", "CommandOrControl+Shift+Space")
} else {
    ("Shift+F8", "Shift+F9")
};
const QUICK_SHOT_KEY: &str = if cfg!(target_os = "macos") { "CommandOrControl+Shift+9" } else { "Shift+F7" };

fn default_hotkeys_for(steam_deck: bool) -> Map<String, Value> {
    let menu_chord = if steam_deck { json!([DECK_MENU_BUTTON]) } else { json!([10, 11]) };
    let mut hotkeys = Map::new();
    hotkeys.insert(
        "triggerScan".into(),
        json!({
            "name": "Scan",
            "accelerator": DEFAULT_KEYS.0,
            "description": "Read the text on the source",
            "enabled": true,
            "gamepadButtons": []
        }),
    );
    hotkeys.insert(
        "quickShot".into(),
        json!({
            "name": "Quick Shot",
            "accelerator": QUICK_SHOT_KEY,
            "description": "Draw an area anywhere and read it",
            "enabled": true,
            "gamepadButtons": []
        }),
    );
    hotkeys.insert(
        "openControllerMenu".into(),
        json!({
            "name": "Radial menu",
            "accelerator": DEFAULT_KEYS.1,
            "description": "Open the radial menu",
            "enabled": true,
            "gamepadButtons": menu_chord
        }),
    );
    // The menu's items, each runnable without the menu once given keys or buttons.
    for (action, name, description) in crate::actions::MENU_ITEM_ACTIONS {
        hotkeys.insert(
            (*action).into(),
            json!({
                "name": name,
                "accelerator": "",
                "description": description,
                "enabled": true,
                "gamepadButtons": []
            }),
        );
    }
    hotkeys
}

/// A binding's gamepad chord: `gamepadButtons`, or the legacy single `gamepadButton` read
/// as a chord of one. A `gamepadButtons` key that is present always wins, even as `null`, so
/// clearing a chord cannot resurrect an old single button. Anything that is not a button
/// index is dropped; sorted and
/// de-duplicated so two spellings of one chord compare equal.
pub fn gamepad_chord(definition: &Value) -> Vec<usize> {
    let mut chord: Vec<usize> = match definition.get("gamepadButtons") {
        Some(Value::Array(buttons)) => buttons.iter().filter_map(Value::as_u64).map(|b| b as usize).collect(),
        Some(_) => Vec::new(),
        None => definition.get("gamepadButton").and_then(Value::as_u64).map(|b| vec![b as usize]).unwrap_or_default(),
    };
    chord.sort_unstable();
    chord.dedup();
    chord
}

/// Defaults merged with the user's `hotkeys` overrides, matching
/// `mergeHotkeysWithOverrides`. Unknown override keys are ignored, as in Electron, which
/// is also what retires the bindings for actions that are no longer bindable.
///
/// The gamepad binding always comes out as `gamepadButtons`. An override's own
/// `gamepadButtons` wins (an empty array or `null` clears the default); failing that a
/// legacy `gamepadButton` is carried over as a chord of one.
pub fn merged_hotkeys(settings: &Settings) -> Map<String, Value> {
    hotkeys_over(settings.get("hotkeys").ok().flatten().as_ref())
}

/// The default hotkeys with stored `hotkeys` overrides applied (`merged_hotkeys`).
fn hotkeys_over(stored: Option<&Value>) -> Map<String, Value> {
    let overrides = stored.and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let mut merged = default_hotkeys();
    for (name, entry) in merged.iter_mut() {
        let Some(over) = overrides.get(name).and_then(Value::as_object) else {
            continue;
        };
        for field in ["accelerator", "enabled"] {
            if let Some(value) = over.get(field) {
                entry[field] = value.clone();
            }
        }
        if over.contains_key("gamepadButtons") || over.contains_key("gamepadButton") {
            let chord = gamepad_chord(&Value::Object(over.clone()));
            entry["gamepadButtons"] = json!(chord);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each test gets its own file: these run in parallel, and a shared path made
    /// them clobber each other's atomic rename.
    fn store() -> Settings {
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Settings {
            path: std::env::temp_dir().join(format!("kimochi-settings-test-{}-{n}.json", std::process::id())),
            doc: Mutex::new(defaults()),
        }
    }

    #[test]
    fn an_unreadable_file_boots_on_defaults_and_is_kept() {
        let dir = std::env::temp_dir().join(format!("kimochi-settings-unreadable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, b"{\"ocrMode\": \"meikiocr\", oops").unwrap();

        let settings = Settings::load(path.clone());
        assert_eq!(settings.get("ocrMode").unwrap(), Some(defaults()["ocrMode"].clone()));
        let kept = || {
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("settings.json.unreadable-"))
                .count()
        };
        assert_eq!(kept(), 1, "a copy of the unreadable file is kept");
        // Loading the same broken file again keeps no second copy.
        let _ = Settings::load(path.clone());
        assert_eq!(kept(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn google_lens_is_the_default_for_new_installs_only() {
        let dir = std::env::temp_dir().join(format!("kimochi-settings-engine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fresh = Settings::load(dir.join("absent.json"));
        assert_eq!(fresh.get_or::<String>("ocrMode", String::new()), "googlelens");
        let older = dir.join("older.json");
        std::fs::write(&older, r#"{"overlayOpacity": 50}"#).unwrap();
        assert_eq!(Settings::load(older).get_or::<String>("ocrMode", String::new()), "cloud");
        let chosen = dir.join("chosen.json");
        std::fs::write(&chosen, r#"{"ocrMode": "mangaocr"}"#).unwrap();
        assert_eq!(Settings::load(chosen).get_or::<String>("ocrMode", String::new()), "mangaocr");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dotted_reads_and_writes_nest() {
        let s = store();
        assert_eq!(s.get("audioSettings.voiceId").unwrap().unwrap(), "j210dv0vWm7fCknyQpbA");
        {
            let mut doc = s.doc.lock().unwrap();
            let mut cursor = &mut *doc;
            for part in ["nativeWindowBounds", "controls"] {
                if !cursor.get(part).is_some_and(Value::is_object) {
                    cursor[part] = json!({});
                }
                cursor = cursor.get_mut(part).unwrap();
            }
            cursor["x"] = json!(12);
        }
        assert_eq!(s.get("nativeWindowBounds.controls.x").unwrap().unwrap(), 12);
        assert!(s.get("nativeWindowBounds.missing").unwrap().is_none());
    }

    #[test]
    fn map_keys_containing_dots_stay_literal() {
        let s = store();
        s.set_path(&["cropRegions", "Node.js"], json!({"x": 1})).unwrap();
        let regions = s.get("cropRegions").unwrap().unwrap();
        // One literal entry, not a nested {"Node": {"js": ...}} object.
        assert!(regions.get("Node.js").is_some());
        assert!(regions.get("Node").is_none());
        assert_eq!(s.get_path(&["cropRegions", "Node.js", "x"]).unwrap().unwrap(), 1);
    }

    #[test]
    fn null_removes_a_map_entry() {
        let s = store();
        s.set_path(&["cropRegions", "Safari"], json!({"x": 1})).unwrap();
        s.set_path(&["cropRegions", "Safari"], Value::Null).unwrap();
        let regions = s.get("cropRegions").unwrap().unwrap();
        assert!(regions.get("Safari").is_none());
    }

    #[test]
    fn failed_batch_restores_overlapping_paths() {
        let mut s = store();
        s.set("a", json!({"b": 1, "c": 2})).unwrap();
        let before = s.all();
        s.path = s.path.join("not-a-directory");
        assert!(s
            .set_many(&[
                (&["a", "b", "nested"], json!(3)),
                (&["a", "c"], Value::Null),
                (&["a"], json!(4)),
                (&["new", "key"], json!(true)),
                (&["new", "key"], json!(false)),
            ])
            .is_err());
        assert_eq!(s.all(), before);
    }

    #[test]
    fn set_many_applies_every_update() {
        let s = store();
        s.set_many(&[
            (&["cropRegions", "Safari"], json!({"x": 1})),
            (&["cropScanEnabled", "Safari"], json!(true)),
            (&["lastSelectedSource"], json!({"name": "Safari"})),
        ])
        .unwrap();
        assert_eq!(s.get_path(&["cropScanEnabled", "Safari"]).unwrap().unwrap(), true);
        assert_eq!(s.get("lastSelectedSource.name").unwrap().unwrap(), "Safari");
    }

    #[test]
    fn poc_preferences_are_carried_over_not_reset() {
        let mut doc = defaults();
        migrate_poc_preferences(
            &mut doc,
            &json!({
                "endpoint": "https://example.test/detect-text",
                "controller_pin": false,
                "log_pin": true,
                "source": {"sourceId": "macos:window:1:2", "type": "window", "name": "Doc", "appName": "Safari"},
                "crop": {"x": 0, "y": 40, "width": 576, "height": 320,
                         "reference_width": 640, "reference_height": 400}
            }),
        );
        assert_eq!(doc["endpoint"], "https://example.test/detect-text");
        assert_eq!(doc["nativeWindowPinned"]["controller"], false);
        assert_eq!(doc["lastSelectedSource"]["appName"], "Safari");
        // The POC's single global crop becomes a per-descriptor entry.
        assert_eq!(doc["cropRegions"]["Safari"]["width"], 576);
        assert_eq!(doc["cropScanEnabled"]["Safari"], true);
    }

    #[test]
    fn migration_without_a_source_leaves_crops_empty() {
        let mut doc = defaults();
        migrate_poc_preferences(&mut doc, &json!({"endpoint": "https://x.test/y"}));
        assert_eq!(doc["endpoint"], "https://x.test/y");
        assert_eq!(doc["cropRegions"], json!({}));
    }

    #[test]
    fn mode_drives_the_endpoint_unless_it_is_genuinely_custom() {
        let s = store();
        // Unset endpoint: follows the mode.
        assert!(resolve_endpoint(&s).starts_with(CLOUD_SERVER));
        s.set("serverSettings.mode", json!("local")).unwrap();
        assert_eq!(resolve_endpoint(&s), format!("{LOCAL_SERVER}/api/v1/ocr"));
        assert!(is_builtin_endpoint(&resolve_endpoint(&s)));

        // An inherited built-in default must not pin the app to cloud, including the retired
        // `/detect-text` form older settings files stored.
        s.set("endpoint", json!(format!("{CLOUD_SERVER}/api/v1/ocr"))).unwrap();
        assert_eq!(resolve_endpoint(&s), format!("{LOCAL_SERVER}/api/v1/ocr"));
        s.set("endpoint", json!(format!("{CLOUD_SERVER}/detect-text"))).unwrap();
        assert_eq!(resolve_endpoint(&s), format!("{LOCAL_SERVER}/api/v1/ocr"));

        // A real custom endpoint wins over the mode.
        s.set("endpoint", json!("https://ocr.example.test/detect-text")).unwrap();
        assert_eq!(resolve_endpoint(&s), "https://ocr.example.test/detect-text");
        assert!(!is_builtin_endpoint(&resolve_endpoint(&s)));

        // Blank is treated as unset, not as a custom empty endpoint.
        s.set("endpoint", json!("  ")).unwrap();
        assert_eq!(resolve_endpoint(&s), format!("{LOCAL_SERVER}/api/v1/ocr"));
    }

    #[test]
    fn the_server_environment_value_is_read_strictly() {
        assert_eq!(parse_server_mode("local"), Some("local"));
        assert_eq!(parse_server_mode(" Cloud\n"), Some("cloud"));
        assert_eq!(parse_server_mode(""), None);
        assert_eq!(parse_server_mode("staging"), None);
        assert_eq!(base_for_mode("local"), LOCAL_SERVER);
        assert_eq!(base_for_mode("cloud"), CLOUD_SERVER);
        assert_eq!(base_for_mode("anything"), CLOUD_SERVER);
    }

    #[test]
    fn empty_segments_are_rejected() {
        assert!(store().get("a..b").is_err());
        assert!(store().get("").is_err());
    }

    #[test]
    fn stored_values_win_over_defaults_but_new_defaults_survive() {
        let mut doc = defaults();
        merge(&mut doc, json!({"overlayOpacity": 40, "autoOCRSettings": {"pollInterval": 9}}));
        assert_eq!(doc["overlayOpacity"], 40);
        assert_eq!(doc["autoOCRSettings"]["pollInterval"], 9);
        // Untouched sibling default must still be present after a partial merge.
        assert_eq!(doc["autoOCRSettings"]["adaptivePollMax"], 5000);
    }

    #[test]
    fn a_steam_deck_opens_the_controller_menu_with_a_back_grip() {
        assert_eq!(default_hotkeys_for(false)["openControllerMenu"]["gamepadButtons"], json!([10, 11]));
        assert_eq!(default_hotkeys_for(true)["openControllerMenu"]["gamepadButtons"], json!([DECK_MENU_BUTTON]));
        assert_eq!(default_hotkeys_for(true)["triggerScan"]["gamepadButtons"], json!([]));
    }

    #[test]
    fn the_default_lookup_grip_is_one_no_shortcut_uses() {
        let mut hotkeys = default_hotkeys_for(true);
        assert_eq!(free_lookup_button(DECK_LOOKUP_BUTTON, &hotkeys), Some(DECK_LOOKUP_BUTTON));
        // The controller menu moved to L4: the lookup grip is R4, which the menu no longer uses.
        hotkeys["openControllerMenu"]["gamepadButtons"] = json!([DECK_LOOKUP_BUTTON]);
        assert_eq!(free_lookup_button(DECK_LOOKUP_BUTTON, &hotkeys), Some(DECK_MENU_BUTTON));
        // A switched-off shortcut does not count.
        hotkeys["openControllerMenu"]["enabled"] = json!(false);
        assert_eq!(free_lookup_button(DECK_LOOKUP_BUTTON, &hotkeys), Some(DECK_LOOKUP_BUTTON));
        hotkeys["openControllerMenu"]["enabled"] = json!(true);
        hotkeys["triggerScan"]["gamepadButtons"] = json!([18, 19, 20]);
        assert_eq!(free_lookup_button(DECK_LOOKUP_BUTTON, &hotkeys), None);
    }

    #[test]
    fn default_shortcuts_avoid_ctrl_where_it_reaches_the_game() {
        let defaults = default_hotkeys_for(false);
        let (scan, menu) = (&defaults["triggerScan"]["accelerator"], &defaults["openControllerMenu"]["accelerator"]);
        if cfg!(target_os = "macos") {
            assert_eq!(
                (scan.as_str(), menu.as_str()),
                (Some("CommandOrControl+Shift+8"), Some("CommandOrControl+Shift+Space"))
            );
        } else {
            assert_eq!((scan.as_str(), menu.as_str()), (Some("Shift+F8"), Some("Shift+F9")));
        }
    }

    #[test]
    fn quick_shot_has_its_own_key_apart_from_the_others() {
        let defaults = default_hotkeys_for(false);
        let quick = defaults["quickShot"]["accelerator"].as_str().unwrap();
        assert!(!quick.is_empty());
        for (name, definition) in &defaults {
            if name != "quickShot" {
                assert_ne!(definition["accelerator"].as_str(), Some(quick), "{name} shares Quick Shot's key");
            }
        }
    }

    #[test]
    fn menu_items_are_bindable_and_unbound_by_default() {
        let s = store();
        let merged = merged_hotkeys(&s);
        for (action, name, _) in crate::actions::MENU_ITEM_ACTIONS {
            assert_eq!(merged[*action]["name"], *name);
            assert_eq!(merged[*action]["accelerator"], "");
            assert_eq!(merged[*action]["gamepadButtons"], json!([]));
        }
        // An unbound item takes no button from the lookup button's default.
        assert_eq!(free_lookup_button(DECK_LOOKUP_BUTTON, &default_hotkeys_for(true)), Some(DECK_LOOKUP_BUTTON));
        // A binding is kept, keys and chord, as for any shortcut.
        s.doc.lock().unwrap()["hotkeys"] =
            json!({"menuReadAlong": {"accelerator": "Shift+F10", "gamepadButtons": [5, 4]}});
        let merged = merged_hotkeys(&s);
        assert_eq!(merged["menuReadAlong"]["accelerator"], "Shift+F10");
        assert_eq!(merged["menuReadAlong"]["gamepadButtons"], json!([4, 5]));
        assert_eq!(merged["menuReadAlong"]["enabled"], true);
    }

    #[test]
    fn hotkey_overrides_apply_per_field() {
        let s = store();
        s.doc.lock().unwrap()["hotkeys"] = json!({"triggerScan": {"accelerator": "Alt+1", "enabled": false}});
        let merged = merged_hotkeys(&s);
        assert_eq!(merged["triggerScan"]["accelerator"], "Alt+1");
        assert_eq!(merged["triggerScan"]["enabled"], false);
        // Description comes from the default, not the override.
        assert_eq!(merged["triggerScan"]["name"], "Scan");
        assert_eq!(merged["openControllerMenu"]["accelerator"], DEFAULT_KEYS.1);
        assert_eq!(merged["openControllerMenu"]["gamepadButtons"], json!([10, 11]));
    }

    #[test]
    fn retired_actions_are_no_longer_bindable() {
        let s = store();
        s.doc.lock().unwrap()["hotkeys"] = json!({"playAudio": {"accelerator": "Alt+7", "gamepadButton": 2}});
        let merged = merged_hotkeys(&s);
        assert!(!merged.contains_key("playAudio"));
        // What is bindable: Scan, the controller menu and the menu's items.
        let mut names: Vec<&str> = merged.keys().map(String::as_str).collect();
        let mut bindable = crate::actions::HOTKEY_ACTIONS.to_vec();
        names.sort_unstable();
        bindable.sort_unstable();
        assert_eq!(names, bindable);
    }

    #[test]
    fn gamepad_chords_merge_and_read_the_legacy_single_button() {
        let s = store();
        s.doc.lock().unwrap()["hotkeys"] = json!({
            "triggerScan": {"gamepadButton": 3},
            "openControllerMenu": {"gamepadButtons": [9, 8, 9]}
        });
        let merged = merged_hotkeys(&s);
        assert_eq!(merged["triggerScan"]["gamepadButtons"], json!([3]));
        assert!(merged["triggerScan"].get("gamepadButton").is_none());
        assert_eq!(merged["openControllerMenu"]["gamepadButtons"], json!([8, 9]));

        // The chord wins over a stale single button, and empty or null clears the default.
        for cleared in [json!([]), Value::Null] {
            s.doc.lock().unwrap()["hotkeys"] = json!({
                "openControllerMenu": {"gamepadButtons": cleared, "gamepadButton": 4}
            });
            let merged = merged_hotkeys(&s);
            assert_eq!(merged["openControllerMenu"]["gamepadButtons"], json!([]));
        }
        s.doc.lock().unwrap()["hotkeys"] = json!({"openControllerMenu": {"accelerator": "Alt+M"}});
        let merged = merged_hotkeys(&s);
        assert_eq!(merged["openControllerMenu"]["gamepadButtons"], json!([10, 11]));
    }
}
