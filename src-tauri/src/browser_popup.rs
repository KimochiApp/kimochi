//! Kimochi's pop-up in the browser extension: the lookups and cards it asks for over the bridge
//! (browser_bridge.rs, `popup`). Off until switched on in Settings → Browser Extension.
//!
//! It uses the dictionary and the Anki setup the reader already has:
//!
//! - **Yomitan and OwOtan** run in the overlay, which answers `browser-dictionary` events
//!   (ui/browser-dictionary.js), and the card setup is the one in Yomitan's own settings.
//! - **The Yomitan API** is asked over HTTP as the desktop pop-up does, with Settings → Anki's setup.
//! - The other engines bring their own pop-ups, which can't leave Kimochi's windows.
//!
//! Cards go through the same commands as the desktop pop-up's, so the Anki tab's log, tags, sentence
//! audio and screenshots all follow. Endpoints, keys, deck and note type always come from this
//! computer's settings, never from the browser.
use crate::extension_store::APP_ORIGIN_ENGINES;
use crate::reader::{ankiconnect as anki, yomitan};
use crate::settings::Settings;
use crate::state::Shared;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{Emitter, Listener, Manager};

/// The switch (Settings → Browser Extension).
const POPUP_KEY: &str = "browserExtension.popup";
/// Longer than the overlay waits for its dictionary to start (`BACKEND_WAIT_MS` in ui/overlay.js).
const ANSWER_TIMEOUT: Duration = Duration::from_secs(40);

/// Who looks words up for the browser.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Source {
    /// Yomitan or OwOtan, in the overlay.
    Overlay,
    /// The browser's Yomitan, over the Yomitan API.
    Api,
}

fn source(settings: &Settings) -> Option<Source> {
    match crate::extensions::selected_engine(settings).as_str() {
        crate::extensions::NONE => Some(Source::Api),
        engine if APP_ORIGIN_ENGINES.contains(&engine) => Some(Source::Overlay),
        _ => None,
    }
}

/// Whether pages should look words up in Kimochi's pop-up: switched on, with a dictionary that can.
pub fn enabled(settings: &Settings) -> bool {
    settings.get_or(POPUP_KEY, false) && source(settings).is_some()
}

/// Ask the dictionary in the overlay, and wait for its answer.
async fn ask_overlay(app: &tauri::AppHandle, action: &str, body: Value) -> Result<Value, String> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let reply = format!("browser-dictionary-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let (tx, rx) = tokio::sync::oneshot::channel();
    let listener = app.once(reply.clone(), move |event| {
        let _ = tx.send(serde_json::from_str::<Value>(event.payload()));
    });
    let sent = app
        .emit_to("overlay", "browser-dictionary", json!({"action": action, "body": body, "reply": reply}))
        .map_err(|e| e.to_string());
    let answer = match sent {
        Ok(()) => {
            tokio::time::timeout(ANSWER_TIMEOUT, rx).await.map_err(|_| "The dictionary took too long".to_string())
        }
        Err(error) => Err(error),
    };
    app.unlisten(listener);
    let mut answer = answer?.map_err(|_| "The dictionary stopped")?.map_err(|e| e.to_string())?;
    match answer["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(answer["value"].take()),
    }
}

/// The card setup and word audio: `{anki: {deck, model, modelFields, mappings, tags} | null, audio,
/// autoplay, volume, bold}`.
async fn setup(app: &tauri::AppHandle, settings: &Settings, source: Source) -> Result<Value, String> {
    match source {
        Source::Overlay => {
            let mut setup = ask_overlay(app, "setup", json!({})).await?;
            // Whether and how the word is marked is up to the Yomitan card's own template.
            setup["bold"] = json!(true);
            Ok(setup)
        }
        Source::Api => {
            let reader = settings.get_or("superTexthooker", Value::Null);
            Ok(api_setup(&reader, settings.get_or("cardBoldWord", true)))
        }
    }
}

/// `setup` from Settings → Anki, with `buildAnkiConfigForPopover`'s rules for when it is complete.
fn api_setup(reader: &Value, bold: bool) -> Value {
    let named = |key: &str| reader[key].as_str().filter(|v| !v.is_empty());
    let fields = reader["ankiModelFields"].as_array().filter(|fields| !fields.is_empty());
    let card = match (reader["ankiEnabled"] == true, named("ankiDeckName"), named("ankiModelName"), fields) {
        (true, Some(deck), Some(model), Some(fields)) => json!({
            "deck": deck,
            "model": model,
            "modelFields": fields,
            "mappings": reader["ankiFieldMappings"].as_array().cloned().unwrap_or_default(),
            "tags": [],
        }),
        _ => Value::Null,
    };
    let audio = reader["audioEnabled"] != false;
    json!({
        "anki": card,
        "audio": audio,
        "autoplay": audio && reader["audioAutoplay"] != false,
        "volume": reader["audioVolume"].as_f64().unwrap_or(0.9),
        "bold": bold,
    })
}

/// One request from the pop-up: `{command, args}`, the command being one the desktop pop-up invokes.
pub async fn invoke(app: tauri::AppHandle, message: Value) -> Result<Value, String> {
    let state = app.try_state::<Shared>().ok_or("Kimochi is starting")?;
    let settings = &state.settings;
    if !settings.get_or(POPUP_KEY, false) {
        return Err("Kimochi’s pop-up is off in Settings → Browser Extension".into());
    }
    let source = source(settings).ok_or("This dictionary has no pop-up for the browser")?;
    let args = &message["args"];
    let string = |key: &str| args[key].as_str().map(String::from).ok_or_else(|| format!("Missing {key}"));
    let optional = |key: &str| args[key].as_str().map(String::from);
    let command = message["command"].as_str().unwrap_or_default();
    match command {
        "browser_popup_config" => {
            let mut config = setup(&app, settings, source).await?;
            config["appearance"] = settings.get_or("appearance", json!("system"));
            config["language"] = settings.get_or("language", json!("ja"));
            config["opacity"] = settings.get_or("dictionaryPopupOpacity", json!(100));
            Ok(config)
        }
        _ if command.starts_with("yomitan_") => look_up(&app, settings, source, command, args).await,
        "anki_find_notes" => {
            let (url, _) = anki::configured(settings);
            Ok(json!(anki::anki_find_notes(state, url, string("query")?).await?))
        }
        "anki_gui_browse" => {
            let (url, _) = anki::configured(settings);
            Ok(json!(anki::anki_gui_browse(state, url, string("query")?).await?))
        }
        "anki_store_media_file" => {
            let (url, _) = anki::configured(settings);
            Ok(json!(anki::anki_store_media_file(state, url, string("filename")?, string("dataBase64")?).await?))
        }
        "anki_add_note" => {
            let (url, _) = anki::configured(settings);
            let setup = setup(&app, settings, source).await?;
            let card = &setup["anki"];
            let (Some(deck), Some(model)) = (card["deck"].as_str(), card["model"].as_str()) else {
                return Err("Set up Anki in Kimochi first".into());
            };
            if args["deck"] != deck || args["model"] != model {
                return Err("Your Anki setup changed. Look the word up again".into());
            }
            let fields = serde_json::from_value(args["fields"].clone()).map_err(|e| e.to_string())?;
            let tags = serde_json::from_value(card["tags"].clone()).unwrap_or_default();
            let (deck, model) = (deck.to_string(), model.to_string());
            let (term, reading) = (optional("term"), optional("reading"));
            let id = anki::anki_add_note(state, url, deck, model, fields, tags, Some(false), term, reading).await?;
            Ok(json!(id))
        }
        "sentence_audio_attach" => {
            let (url, _) = anki::configured(settings);
            crate::sentence_audio::sentence_audio_attach(
                app.state(),
                state,
                url,
                args["noteId"].as_u64().ok_or("Missing noteId")?,
                optional("sentence"),
                optional("field"),
                optional("word"),
                optional("wordField"),
                optional("reading"),
            );
            Ok(Value::Null)
        }
        "screenshot_attach" => {
            let (url, _) = anki::configured(settings);
            crate::screenshots::screenshot_attach(
                app.clone(),
                app.state(),
                state,
                url,
                args["noteId"].as_u64().ok_or("Missing noteId")?,
                optional("sentence"),
                optional("scan"),
                optional("field"),
            );
            Ok(Value::Null)
        }
        _ => Err("Unknown pop-up request".into()),
    }
}

async fn look_up(
    app: &tauri::AppHandle,
    settings: &Settings,
    source: Source,
    command: &str,
    args: &Value,
) -> Result<Value, String> {
    let text = |key: &str| args[key].as_str().map(String::from).ok_or_else(|| format!("Missing {key}"));
    let scan_length = args["scanLength"].as_u64().unwrap_or(16).clamp(1, 32) as u32;
    if source == Source::Overlay {
        let (action, body) = match command {
            "yomitan_tokenize" => ("tokenize", json!({"text": text("text")?, "scanLength": scan_length})),
            "yomitan_ankifields" => (
                "ankiFields",
                json!({
                    "text": text("text")?,
                    "type": "term",
                    "markers": yomitan::ANKI_MARKERS,
                    "maxEntries": yomitan::MAX_ENTRIES,
                    "includeMedia": args["includeMedia"] == true,
                }),
            ),
            "yomitan_display_options" => ("displayOptions", json!({})),
            "yomitan_dictionary_info" => ("dictionaryInfo", json!({})),
            // They come with the entries' own media (`includeMedia`).
            "yomitan_dictionary_media" => return Ok(json!([])),
            _ => return Err("Unknown pop-up request".into()),
        };
        return ask_overlay(app, action, body).await;
    }
    let base = settings.get_or("yomitanSettings", Value::Null)["customApiUrl"]
        .as_str()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .unwrap_or("http://127.0.0.1:19633")
        .to_string();
    match command {
        "yomitan_tokenize" => {
            yomitan::yomitan_tokenize(base, yomitan::TokenizeBody { text: text("text")?, scan_length }).await
        }
        "yomitan_ankifields" => {
            yomitan::yomitan_ankifields(base, text("text")?, args["includeMedia"].as_bool(), None).await
        }
        "yomitan_display_options" => Ok(json!(yomitan::yomitan_display_options(base).await?)),
        "yomitan_dictionary_info" => Ok(json!(yomitan::yomitan_dictionary_info(base).await?)),
        "yomitan_dictionary_media" => Ok(json!(yomitan::yomitan_dictionary_media(base, text("term")?).await?)),
        _ => Err("Unknown pop-up request".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(name: &str) -> Settings {
        let dir = std::env::temp_dir().join(format!("kimochi-browser-popup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Settings::load(dir.join("settings.json"))
    }

    #[test]
    fn the_pop_up_is_off_until_switched_on() {
        let settings = settings("off");
        assert!(!enabled(&settings));
        settings.set(POPUP_KEY, json!(true)).unwrap();
        assert!(enabled(&settings), "the built-in dictionary can");
    }

    #[test]
    fn only_dictionaries_kimochi_can_ask_are_offered() {
        let settings = settings("engines");
        settings.set(POPUP_KEY, json!(true)).unwrap();
        for (engine, can) in [
            ("builtin", true),
            ("owotan", true),
            ("custom-api", true),
            ("hachidori", false),
            ("tenten", false),
            ("fushi", false),
        ] {
            settings.set("yomitanSettings", json!({"popupType": engine})).unwrap();
            assert_eq!(enabled(&settings), can, "{engine}");
        }
    }

    #[test]
    fn an_unfinished_anki_setup_gives_no_card() {
        let mut reader = json!({
            "ankiEnabled": true, "ankiDeckName": "Mining", "ankiModelName": "Basic",
            "ankiModelFields": ["Front"], "ankiFieldMappings": [{"ankiField": "Front"}],
        });
        let full = api_setup(&reader, true);
        assert_eq!((&full["anki"]["deck"], &full["volume"]), (&json!("Mining"), &json!(0.9)));
        assert_eq!((&full["audio"], &full["autoplay"]), (&json!(true), &json!(true)));
        for (key, value) in [("ankiEnabled", json!(false)), ("ankiDeckName", json!("")), ("ankiModelFields", json!([]))]
        {
            let kept = std::mem::replace(&mut reader[key], value);
            assert!(api_setup(&reader, true)["anki"].is_null(), "{key}");
            reader[key] = kept;
        }
    }
}
