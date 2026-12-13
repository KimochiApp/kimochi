//! Commands available to the extension's area dictionary. Endpoints and credentials
//! always come from desktop settings, never from the browser.
use crate::reader::{ankiconnect as anki, yomitan};
use crate::state::Shared;
use serde_json::{json, Value};
use std::sync::Arc;
use tauri::{Emitter, Listener, Manager};

async fn embedded(app: &tauri::AppHandle, action: &str, body: Value) -> Result<Value, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let reply = format!("browser-dictionary-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let (tx, rx) = tokio::sync::oneshot::channel();
    let listener = app.once(reply.clone(), move |event| {
        let _ = tx.send(serde_json::from_str::<Value>(event.payload()));
    });
    let result = async {
        app.emit_to("overlay", "browser-dictionary", json!({"action":action,"body":body,"reply":reply}))
            .map_err(|e| e.to_string())?;
        let answer = tokio::time::timeout(std::time::Duration::from_secs(30), rx)
            .await
            .map_err(|_| "Dictionary timed out")?
            .map_err(|_| "Dictionary disconnected")?
            .map_err(|e| e.to_string())?;
        if let Some(error) = answer["error"].as_str() {
            return Err(error.to_owned());
        }
        Ok(answer["value"].clone())
    }
    .await;
    app.unlisten(listener);
    result
}

pub async fn invoke(app: tauri::AppHandle, message: Value) -> Result<Value, String> {
    let state = app.try_state::<Shared>().ok_or("Kimochi is starting")?;
    let settings = &state.settings;
    let reader = settings.get_or("superTexthooker", Value::Null);
    let api = settings.get_or("yomitanSettings", Value::Null);
    let base = api["customApiUrl"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("http://127.0.0.1:19633")
        .to_string();
    let (url, _) = anki::configured(settings);
    let args = &message["args"];
    let string = |key: &str| args[key].as_str().map(String::from).ok_or_else(|| format!("Missing {key}"));
    let deck = reader["ankiDeckName"].as_str().unwrap_or_default();
    let model = reader["ankiModelName"].as_str().unwrap_or_default();
    let mining = reader["ankiEnabled"] == true
        && !deck.is_empty()
        && !model.is_empty()
        && reader["ankiModelFields"].as_array().is_some_and(|fields| !fields.is_empty());
    let command = message["command"].as_str().unwrap_or_default();
    let scan_length = args["scanLength"].as_u64().unwrap_or(16).clamp(1, 32) as u32;
    if api["popupType"] != "custom-api" {
        let request = match command {
            "yomitan_tokenize" => Some(("tokenize", json!({"text": string("text")?, "scanLength":scan_length}))),
            "yomitan_ankifields" => Some((
                "ankiFields",
                json!({
                    "text":string("text")?, "type":"term", "markers":yomitan::ANKI_MARKERS,
                    "maxEntries":yomitan::MAX_ENTRIES, "includeMedia":args["includeMedia"]==true
                }),
            )),
            "yomitan_display_options" => Some(("displayOptions", json!({}))),
            "yomitan_dictionary_info" => Some(("dictionaryInfo", json!({}))),
            // Embedded ankiFields includes dictionary images with the media pass.
            "yomitan_dictionary_media" => return Ok(json!([])),
            _ => None,
        };
        if let Some((action, body)) = request {
            return embedded(&app, action, body).await;
        }
    }
    match command {
        "browser_popup_config" => {
            let audio = reader["audioEnabled"] != false;
            let config = app.state::<Arc<crate::screenshots::Screenshots>>().config();
            let picture = config.enabled
                && reader["ankiModelFields"]
                    .as_array()
                    .is_some_and(|fields| fields.iter().any(|field| field.as_str() == Some(config.field.as_str())));
            Ok(json!({
                "pictureField":picture.then_some(config.field),
                "appearance":settings.get_or("appearance", "system".to_string()),
                "language":settings.get_or("language", "ja".to_string()),
                "opacity":settings.get_or("dictionaryPopupOpacity", 100),
                "audio":audio, "autoplay":audio && reader["audioAutoplay"] != false,
                "volume":reader["audioVolume"].as_f64().unwrap_or(0.9),
                "anki":mining.then(|| json!({
                    "ankiConnectUrl":"kimochi", "deck":deck, "model":model,
                    "modelFields":reader["ankiModelFields"],
                    "mappings":reader["ankiFieldMappings"].as_array().cloned().unwrap_or_default(),
                    "tags":[]
                }))
            }))
        }
        "yomitan_tokenize" => {
            yomitan::yomitan_tokenize(base, yomitan::TokenizeBody { text: string("text")?, scan_length }).await
        }
        "yomitan_ankifields" => {
            yomitan::yomitan_ankifields(base, string("text")?, args["includeMedia"].as_bool(), None).await
        }
        "yomitan_display_options" => Ok(json!(yomitan::yomitan_display_options(base).await?)),
        "yomitan_dictionary_info" => Ok(json!(yomitan::yomitan_dictionary_info(base).await?)),
        "yomitan_dictionary_media" => Ok(json!(yomitan::yomitan_dictionary_media(base, string("term")?).await?)),
        _ if !mining => Err("Set up Anki in Kimochi first".into()),
        "anki_find_notes" => Ok(json!(anki::anki_find_notes(state, url, string("query")?).await?)),
        "anki_gui_browse" => Ok(json!(anki::anki_gui_browse(state, url, string("query")?).await?)),
        "anki_store_media_file" => {
            Ok(json!(anki::anki_store_media_file(state, url, string("filename")?, string("dataBase64")?).await?))
        }
        "sentence_audio_attach" => {
            let optional = |key: &str| args[key].as_str().map(String::from);
            crate::sentence_audio::sentence_audio_attach(
                app.state(),
                state,
                url,
                args["noteId"].as_u64().ok_or("Missing note")?,
                optional("sentence"),
                optional("field"),
                optional("word"),
                optional("wordField"),
                optional("reading"),
            );
            Ok(Value::Null)
        }
        "anki_add_note" => {
            if args["deck"] != deck || args["model"] != model {
                return Err("Anki settings changed. Look up the word again.".into());
            }
            let mut fields: std::collections::HashMap<String, String> =
                serde_json::from_value(args["fields"].clone()).map_err(|e| e.to_string())?;
            let config = app.state::<Arc<crate::screenshots::Screenshots>>().config();
            let picture = fields.get_mut(&config.field).filter(|v| config.enabled && v.trim().is_empty());
            let mut attached = false;
            if let Some(field) = picture {
                let filename = format!(
                    "kimochi_{}.png",
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
                );
                let stored = anki::anki_store_media_file(state.clone(), url.clone(), filename, string("png")?).await?;
                *field = format!("<img src=\"{stored}\">");
                attached = true;
            }
            let id = anki::anki_add_note(
                state,
                url,
                deck.into(),
                model.into(),
                fields,
                vec![],
                Some(false),
                args["term"].as_str().map(String::from),
                args["reading"].as_str().map(String::from),
            )
            .await?;
            if attached {
                crate::anki_cards::enhanced(id, &[crate::screenshots::SCREENSHOT]);
            }
            Ok(json!(id))
        }
        _ => Err("Unknown browser dictionary command".into()),
    }
}
