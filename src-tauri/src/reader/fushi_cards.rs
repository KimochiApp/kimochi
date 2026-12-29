//! What Kimochi does with Anki around a Fushi card. Fushi adds the card itself and never names the
//! note, so the note is found through Kimochi's own AnkiConnect (Settings → Anki): the one that is
//! new since the card was asked for and holds its word. It then goes through the same steps as a
//! card any other dictionary adds (`ankiconnect::after_added`). A card Fushi keeps elsewhere (its
//! own reviews, or a `fushi-server`'s collection, which reaches Anki by syncing) is not found, and
//! is left as Fushi made it.
use super::ankiconnect::{action, after_added, configured};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Anki closed answers at once; one that hangs must not hold the card up.
const PATIENCE: Duration = Duration::from_secs(2);

/// Kimochi's AnkiConnect: its address and key.
type Anki = (String, Option<String>);

fn anki(app: &AppHandle) -> Option<Anki> {
    Some(configured(&app.try_state::<crate::state::Shared>()?.settings))
}

async fn ask((url, key): &Anki, name: &str, params: Value) -> Option<Value> {
    tokio::time::timeout(PATIENCE, action(url, key.as_deref(), name, params)).await.ok()?.ok()
}

fn ids(found: &Value) -> Vec<u64> {
    found.as_array().map(|ids| ids.iter().filter_map(Value::as_u64).collect()).unwrap_or_default()
}

async fn today(anki: &Anki) -> Option<HashSet<u64>> {
    Some(ids(&ask(anki, "findNotes", json!({ "query": "added:1" })).await?).into_iter().collect())
}

/// The notes added today, before Fushi is asked for another; None when Anki doesn't answer.
pub async fn added_today(app: &AppHandle) -> Option<HashSet<u64>> {
    today(&anki(app)?).await
}

/// The word a request of the extension's is about.
fn expression(request: &str) -> Option<String> {
    let request: Value = serde_json::from_str(request).ok()?;
    let word = request.pointer("/fields/expression").or_else(|| request.get("expression"))?.as_str()?.trim();
    (!word.is_empty()).then(|| word.to_string())
}

/// The one note of `notes` (`notesInfo`) with `word` in a field, as `addNote` would have sent it:
/// its id and the request. None when several have it, since any could be the card.
fn added(notes: &Value, word: &str, deck: Option<&str>) -> Option<(u64, Value)> {
    let fields = |note: &Value| -> serde_json::Map<String, Value> {
        let fields = note.get("fields").and_then(Value::as_object);
        fields.into_iter().flatten().map(|(name, field)| (name.clone(), field["value"].clone())).collect()
    };
    let mut found = notes
        .as_array()?
        .iter()
        .filter(|note| fields(note).values().any(|value| value.as_str().is_some_and(|text| text.contains(word))));
    let note = found.next().filter(|_| found.next().is_none())?;
    let sent =
        json!({ "deckName": deck, "modelName": note["modelName"], "fields": fields(note), "tags": note["tags"] });
    Some((note["noteId"].as_u64()?, json!({ "action": "addNote", "version": 6, "params": { "note": sent } })))
}

/// After Fushi answered `/api/mine`: if it added a card to the Anki Kimochi knows, the card gets
/// what card enhancement adds, and is listed in the session. Returns at once.
pub fn after_mine(app: &AppHandle, before: HashSet<u64>, request: &str, reply: &[u8]) {
    let reply: Value = serde_json::from_slice(reply).unwrap_or_default();
    let (Some(word), Some(anki)) = (expression(request), anki(app)) else { return };
    if reply["result"] != "success" {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(now) = today(&anki).await else { return };
        let new: Vec<u64> = now.difference(&before).copied().collect();
        if new.is_empty() {
            return;
        }
        let Some(notes) = ask(&anki, "notesInfo", json!({ "notes": new })).await else { return };
        let Some((id, mut sent)) = added(&notes, &word, reply["deckName"].as_str()) else { return };
        let (url, key) = anki;
        if let Some(key) = key {
            sent["key"] = json!(key);
        }
        after_added(&app, &url, &sent, 200, &json!({ "result": id, "error": null }).to_string());
    });
}

/// Show the word's cards in Anki's browser, as the Fushi app's own API does: `opened`, `noMatch`
/// or `failed`.
pub async fn open(app: &AppHandle, request: &str) -> &'static str {
    match (anki(app), expression(request)) {
        (Some(anki), Some(word)) => open_in(&anki, &word).await,
        _ => "failed",
    }
}

async fn open_in(anki: &Anki, word: &str) -> &'static str {
    // Anki's search reads these in a phrase; the rest of a word is only text.
    let escaped: String =
        word.chars().flat_map(|c| ['\\'].into_iter().filter(move |_| "\\\"*_:".contains(c)).chain([c])).collect();
    // A field that is just the word, whatever the note type calls it.
    let Some(found) = ask(anki, "findNotes", json!({ "query": format!("\"*:{escaped}\"") })).await else {
        return "failed";
    };
    let notes: Vec<String> = ids(&found).iter().map(u64::to_string).collect();
    if notes.is_empty() {
        return "noMatch";
    }
    let query = format!("nid:{}", notes.join(","));
    ask(anki, "guiBrowse", json!({ "query": query })).await.map_or("failed", |_| "opened")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u64, expression: &str) -> Value {
        json!({ "noteId": id, "modelName": "Lapis", "tags": ["fushi"], "fields": {
            "Expression": { "value": expression, "order": 0 }, "Sentence": { "value": "", "order": 1 } } })
    }

    #[test]
    fn the_new_note_with_the_word_is_the_card() {
        let notes = json!([note(1, "犬"), note(2, "<b>猫</b>"), {}]);
        let (id, sent) = added(&notes, "猫", Some("Mining")).unwrap();
        assert_eq!((id, sent["params"]["note"]["deckName"].as_str()), (2, Some("Mining")));
        let body = json!({ "result": id, "error": null }).to_string();
        let (_, id, fields) = crate::sentence_audio::added_card("http://a", &sent, 200, &body).unwrap();
        assert_eq!(id, 2);
        assert!(fields.contains(&("Expression".into(), "<b>猫</b>".into())));
        assert!(added(&notes, "鳥", None).is_none());
        assert!(added(&json!([note(1, "猫"), note(2, "猫")]), "猫", None).is_none(), "either could be it");
    }

    #[test]
    fn a_request_names_its_word() {
        assert_eq!(expression(r#"{"fields":{"expression":" 猫 "}}"#).as_deref(), Some("猫"));
        assert_eq!(expression(r#"{"expression":"猫","reading":"ねこ"}"#).as_deref(), Some("猫"));
        for none in [r#"{"expression":""}"#, "{}", "x"] {
            assert_eq!(expression(none), None, "{none}");
        }
    }

    /// Against a running AnkiConnect that has a note for 難易度:
    /// `KIMOCHI_ANKI_URL=http://127.0.0.1:8765 cargo test opens_in_anki_live -- --ignored`
    #[tokio::test]
    #[ignore = "needs a running AnkiConnect"]
    async fn opens_in_anki_live() {
        let anki = (std::env::var("KIMOCHI_ANKI_URL").unwrap(), None);
        assert_eq!(open_in(&anki, "難易度").await, "opened");
        assert_eq!(open_in(&anki, "無い\"言葉").await, "noMatch");
        assert_eq!(open_in(&("http://127.0.0.1:9".into(), None), "猫").await, "failed");
    }
}
