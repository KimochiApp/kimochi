// yomitan.rs — invoke wrappers around the local yomitan-api host.
//
// We don't try to type the responses on the Rust side — we pass through serde_json::Value
// so the frontend can deal with the field shapes it cares about. This keeps the Rust code
// simple and resilient to host version differences.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const HTTP_TIMEOUT: Duration = Duration::from_secs(6);

/// /ankiFields returns one entry per (match length, reading) — longest match
/// first, then progressively shorter sub-terms down to single characters,
/// mirroring the Yomitan extension's own popup. 32 comfortably covers the
/// deepest real-world compounds.
pub const MAX_ENTRIES: u32 = 32;

/// What `/ankiFields` renders for each entry. Only markers of Yomitan's standard templates: it fails
/// the whole request on one it has no template for, so a dictionary's own (`single-glossary-…`) is
/// taken from `glossary` instead (frontend/texthooker/lib/ankiMarkers.ts).
const ANKI_MARKERS: &[&str] = &[
    "expression",
    "reading",
    "furigana",
    "furigana-plain",
    "glossary",
    "dictionary",
    "frequencies",
    "frequency-harmonic-rank",
    "pitch-accents",
    "pitch-accent-positions",
    "pitch-accent-categories",
    "part-of-speech",
    "tags",
    "conjugation",
    "audio",
    "sentence",
    "sentence-furigana",
];

#[derive(Deserialize)]
pub struct TokenizeBody {
    pub text: String,
    #[serde(default = "default_scan_length")]
    pub scan_length: u32,
}

fn default_scan_length() -> u32 {
    10
}

#[derive(Serialize)]
struct TokenizeRequest<'a> {
    text: &'a str,
    #[serde(rename = "scanLength")]
    scan_length: u32,
}

#[derive(Serialize)]
struct AnkiFieldsRequest<'a> {
    markers: &'a [&'a str],
    #[serde(rename = "maxEntries")]
    max_entries: u32,
    #[serde(rename = "type")]
    field_type: &'a str,
    #[serde(rename = "includeMedia")]
    include_media: bool,
    text: &'a str,
}

/// One shared client so requests reuse pooled keep-alive connections to the
/// local host. Building a client per request forced a fresh TCP connection
/// each time, which the rapid-fire scan mode turned into connection churn.
fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(HTTP_TIMEOUT)
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .expect("reqwest client")
    })
}

/// Evict expired entries and, if still at or above `max`, drop the oldest quarter so caches
/// stay warm instead of wiping everything at once. Returns dropped values so callers can drop
/// large trees outside the mutex.
fn prune_timed_cache<K: Eq + std::hash::Hash + Clone, V>(
    cache: &mut HashMap<K, (std::time::Instant, V)>,
    ttl: Duration,
    max: usize,
) -> Vec<V> {
    let mut dropped = Vec::new();
    let expired: Vec<K> = cache.iter().filter(|(_, (at, _))| at.elapsed() >= ttl).map(|(k, _)| k.clone()).collect();
    for k in expired {
        if let Some((_, v)) = cache.remove(&k) {
            dropped.push(v);
        }
    }
    if cache.len() >= max {
        let mut by_age: Vec<(std::time::Instant, K)> = cache.iter().map(|(k, (at, _))| (*at, k.clone())).collect();
        by_age.sort_unstable_by_key(|(at, _)| *at);
        let remove_count = (cache.len() / 4).max(1);
        for (_, k) in by_age.into_iter().take(remove_count) {
            if let Some((_, v)) = cache.remove(&k) {
                dropped.push(v);
            }
        }
    }
    dropped
}

type TokenizeCell = Arc<tokio::sync::OnceCell<Result<Value, String>>>;
type TokenizeCache = Mutex<HashMap<(String, String, u32), (std::time::Instant, TokenizeCell)>>;
const TOKENIZE_MAX: usize = 512;

fn tokenize_cache() -> &'static TokenizeCache {
    static CACHE: OnceLock<TokenizeCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

#[tauri::command]
pub async fn yomitan_tokenize(base_url: String, body: TokenizeBody) -> Result<Value, String> {
    lane(&base_url).touch();
    tokenize(&base_url, &body.text, body.scan_length).await
}

async fn tokenize(base_url: &str, text: &str, scan_length: u32) -> Result<Value, String> {
    let base = base_url.trim_end_matches('/');
    let key = (base.to_string(), text.to_string(), scan_length);
    let (cell, _dropped) = {
        let mut cache = tokenize_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dropped = prune_timed_cache(&mut cache, ENTRIES_KEPT, TOKENIZE_MAX);
        let cell = cache
            .entry(key.clone())
            .or_insert_with(|| (std::time::Instant::now(), Arc::new(tokio::sync::OnceCell::new())))
            .1
            .clone();
        (cell, dropped)
    };
    let result = cell
        .get_or_init(|| async {
            let url = format!("{}/tokenize", key.0);
            let req = TokenizeRequest { text: &key.1, scan_length: key.2 };
            let res = client().post(&url).json(&req).send().await.map_err(|e| e.to_string())?;
            if !res.status().is_success() {
                return Err(format!("HTTP {}", res.status()));
            }
            let mut value = res.json::<Value>().await.map_err(|e| e.to_string())?;
            trim_tokenize(&mut value);
            Ok(value)
        })
        .await
        .clone();
    if result.is_err() {
        let mut cache = tokenize_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.get(&key).is_some_and(|(_, kept)| Arc::ptr_eq(kept, &cell)) {
            cache.remove(&key);
        }
    }
    result
}

/// What the scanner (`wordAtStart` in ui/scan-text.ts) and the word cursor (`tokensFromParse` in
/// ui/word-nav.js) read of a `/tokenize` answer: each chunk's `source`, each segment's `text` and
/// `reading`, whether a token has `headwords`, and each headword's `term`, `reading` and
/// `sources`. Yomitan also puts every frequency and pitch dictionary's data on every candidate
/// headword: with many dictionaries a 16-character window's answer runs to hundreds of KB, all
/// of it crossing to the webview for nothing. Those are dropped here.
fn trim_tokenize(value: &mut Value) {
    let Some(chunks) = value.as_array_mut() else { return };
    for chunk in chunks {
        let Some(content) = chunk.get_mut("content").and_then(Value::as_array_mut) else { continue };
        for token in content.iter_mut().filter_map(Value::as_array_mut) {
            for segment in token.iter_mut() {
                let Some(groups) = segment.get_mut("headwords").and_then(Value::as_array_mut) else { continue };
                for headword in groups.iter_mut().filter_map(Value::as_array_mut).flatten() {
                    if let Some(fields) = headword.as_object_mut() {
                        fields.retain(|key, _| matches!(key.as_str(), "term" | "reading" | "sources"));
                    }
                }
            }
        }
    }
}

/// How many entries a word's first answer carries. Yomitan renders every marker of every entry it
/// returns, so its time (and the answer's size) grows with the entries: a word with many shorter
/// sub-term matches (この先, そんな) across many dictionaries takes it hundreds of milliseconds
/// for 32 and a quarter of that for 4 (over 40 common words: 59 ms median for 32, 54 for 4, 35
/// for 2). A pop-up shows one or two entries before it scrolls, so it opens on two; the rest
/// follow (`Stage::All`) once it is showing.
pub const FIRST_ENTRIES: u32 = 2;

/// Which of a word's entries a lookup asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    /// The first `FIRST_ENTRIES`: what the pop-up opens on.
    First,
    /// Every entry, up to `MAX_ENTRIES`.
    All,
}

impl Stage {
    fn max_entries(self) -> u32 {
        match self {
            Stage::First => FIRST_ENTRIES,
            Stage::All => MAX_ENTRIES,
        }
    }
}

/// Why a lookup was not sent: something newer was asked while it waited its turn.
pub const DROPPED: &str = "dropped: a newer word was asked for first";

/// One lookup at a time per Yomitan API, and only lookups still wanted.
///
/// Yomitan does a lookup's work as soon as it arrives, and nothing can stop it once it has: the
/// helpers that carry it (the official one, and the one Kimochi installs) relay one message at a
/// time, and even one that relays them all at once leaves Yomitan sharing one thread between them.
/// A glide over a line used to ask for every word it crossed (the scanner's prefetch, and a
/// pop-up per word), so the word the pointer came to rest on waited behind all of them: seconds,
/// with many dictionaries. Here a lookup waits its turn (`gate`) without being sent, and when its
/// turn comes it is sent only if it is still wanted; otherwise it is dropped, never reaching
/// Yomitan. A prefetch is wanted while it is the newest one (`latest`) or its word is the newest
/// pop-up's (`showing`); a pop-up's lookup while that pop-up is the newest at its level.
struct Lane {
    gate: tokio::sync::Semaphore,
    latest: std::sync::atomic::AtomicU64,
    showing: Mutex<Option<String>>,
    /// When the reader last caused a request (a tokenize, a prefetch, a pop-up): warming
    /// (`yomitan_warm`) waits until they have been quiet for `WARM_IDLE`.
    touched: Mutex<std::time::Instant>,
    /// The newest warm: an older one stops at its next word.
    warm: std::sync::atomic::AtomicU64,
}

impl Lane {
    fn touch(&self) {
        *self.touched.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = std::time::Instant::now();
    }

    fn quiet_for(&self) -> Duration {
        self.touched.lock().unwrap_or_else(std::sync::PoisonError::into_inner).elapsed()
    }
}

fn lane(base_url: &str) -> Arc<Lane> {
    static LANES: OnceLock<Mutex<HashMap<String, Arc<Lane>>>> = OnceLock::new();
    let mut lanes = LANES.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    lanes
        .entry(base_url.trim_end_matches('/').to_string())
        .or_insert_with(|| {
            Arc::new(Lane {
                gate: tokio::sync::Semaphore::new(1),
                latest: std::sync::atomic::AtomicU64::new(0),
                showing: Mutex::new(None),
                touched: Mutex::new(std::time::Instant::now()),
                warm: std::sync::atomic::AtomicU64::new(0),
            })
        })
        .clone()
}

/// The newest pop-up's word: its prefetch is never dropped, since the pop-up is waiting for it.
pub fn set_showing(base_url: &str, term: &str) {
    let lane = lane(base_url);
    lane.touch();
    *lane.showing.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(term.to_string());
}

/// A word's entries at `stage`, from the cache or asked for in turn; `wanted` says, when the
/// lookup's turn comes, whether it is still worth sending. If another caller's lookup of the same
/// word was dropped while this one waited on it, this one asks again (when still wanted).
pub async fn entries(
    base_url: &str,
    text: &str,
    stage: Stage,
    wanted: &(dyn Fn() -> bool + Send + Sync),
) -> Result<Value, String> {
    loop {
        match entries_once(base_url, text, stage, wanted).await {
            Err(error) if error == DROPPED && wanted() => continue,
            result => return result,
        }
    }
}

/// A word's entries at `stage` if they are already here (asked for and answered).
pub fn entries_ready(base_url: &str, text: &str, stage: Stage) -> Option<Value> {
    let key = (base_url.trim_end_matches('/').to_string(), text.to_string(), stage);
    let cache = entries_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (at, cell) = cache.get(&key)?;
    if at.elapsed() >= ENTRIES_KEPT {
        return None;
    }
    cell.get().and_then(|result| result.as_ref().ok().cloned())
}

async fn entries_once(
    base_url: &str,
    text: &str,
    stage: Stage,
    wanted: &(dyn Fn() -> bool + Send + Sync),
) -> Result<Value, String> {
    let key = (base_url.trim_end_matches('/').to_string(), text.to_string(), stage);
    let (cell, _dropped) = {
        let mut cache = entries_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dropped = prune_timed_cache(&mut cache, ENTRIES_KEPT, ENTRIES_MAX);
        let cell = cache
            .entry(key.clone())
            .or_insert_with(|| (std::time::Instant::now(), Arc::new(tokio::sync::OnceCell::new())))
            .1
            .clone();
        (cell, dropped)
    };
    let result = cell
        .get_or_init(|| async {
            let lane = lane(&key.0);
            let _turn = lane.gate.acquire().await.map_err(|e| e.to_string())?;
            if !wanted() {
                return Err(DROPPED.to_string());
            }
            ankifields_first(&key.0, &key.1, false, stage.max_entries()).await
        })
        .await
        .clone();
    if result.is_err() {
        // Not kept: the API may answer the next time, and a dropped lookup was never asked.
        let mut cache = entries_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.get(&key).is_some_and(|(_, kept)| Arc::ptr_eq(kept, &cell)) {
            cache.remove(&key);
        }
    }
    result
}

/// Bounded TTL cache for `/ankiFields` with media (first entry and all entries), so re-hovering
/// a recent word skips repeated multi-MB media/audio requests.
type MediaEntriesCache = Mutex<HashMap<(String, String, u32), (std::time::Instant, EntriesCell)>>;
const MEDIA_ENTRIES_MAX: usize = 64;

fn media_entries_cache() -> &'static MediaEntriesCache {
    static CACHE: OnceLock<MediaEntriesCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Cached media-included `/ankiFields` response (`max_entries == 1` or `MAX_ENTRIES`) if already here.
pub fn media_entries_ready(base_url: &str, text: &str, max_entries: u32) -> Option<Value> {
    let key = (base_url.trim_end_matches('/').to_string(), text.to_string(), max_entries);
    let cache = media_entries_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (at, cell) = cache.get(&key)?;
    if at.elapsed() >= ENTRIES_KEPT {
        return None;
    }
    cell.get().and_then(|result| result.as_ref().ok().cloned())
}

/// Cached `/ankiFields` with media (first entry or all entries), deduplicated in flight.
pub async fn ankifields_media_cached(base_url: &str, text: &str, max_entries: u32) -> Result<Value, String> {
    let key = (base_url.trim_end_matches('/').to_string(), text.to_string(), max_entries);
    let (cell, _dropped) = {
        let mut cache = media_entries_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dropped = prune_timed_cache(&mut cache, ENTRIES_KEPT, MEDIA_ENTRIES_MAX);
        let cell = cache
            .entry(key.clone())
            .or_insert_with(|| (std::time::Instant::now(), Arc::new(tokio::sync::OnceCell::new())))
            .1
            .clone();
        (cell, dropped)
    };
    let result = cell.get_or_init(|| async { ankifields_first(&key.0, &key.1, true, key.2).await }).await.clone();
    if result.is_err() {
        let mut cache = media_entries_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.get(&key).is_some_and(|(_, kept)| Arc::ptr_eq(kept, &cell)) {
            cache.remove(&key);
        }
    }
    result
}

/// Every entry of a lookup with their media (audio, dictionary images): cached briefly and outside
/// the lane, since Yomitan may take seconds over it (it downloads each entry's audio).
pub async fn ankifields_media(base_url: &str, text: &str) -> Result<Value, String> {
    ankifields_media_cached(base_url, text, MAX_ENTRIES).await
}

/// A word's entries (without media) asked for in the last `ENTRIES_KEPT`, by (API address, word,
/// stage), or still on their way: the scanner asks for a word's entries as soon as it knows the
/// word (`yomitan_prefetch`), while it waits to see whether the pointer stays, and the pop-up then
/// opens on that answer instead of asking again; going back to a word shows it at once. Kept
/// briefly, so a dictionary changed in Yomitan shows within a minute.
type EntriesCell = Arc<tokio::sync::OnceCell<Result<Value, String>>>;
const ENTRIES_KEPT: Duration = Duration::from_secs(60);
const ENTRIES_MAX: usize = 300;

/// (API address, word, stage) → when asked, and the answer.
type EntriesCache = Mutex<HashMap<(String, String, Stage), (std::time::Instant, EntriesCell)>>;

fn entries_cache() -> &'static EntriesCache {
    static CACHE: OnceLock<EntriesCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Start fetching `term`'s first entries, for the pop-up that may open on it. Sent in turn, and
/// only if, when its turn comes, no newer word has been prefetched since (the pointer has moved on)
/// or it is the word the newest pop-up shows.
#[tauri::command]
pub fn yomitan_prefetch(base_url: String, term: String) {
    let term = term.trim().to_string();
    if term.is_empty() {
        return;
    }
    tauri::async_runtime::spawn(prefetch(base_url, term));
}

/// The prefetch's lookup. Its ticket is taken now, so prefetches asked in order are newest-last
/// however their tasks are scheduled.
fn prefetch(base_url: String, term: String) -> impl std::future::Future<Output = ()> {
    use std::sync::atomic::Ordering;
    let lane = lane(&base_url);
    lane.touch();
    let ticket = lane.latest.fetch_add(1, Ordering::SeqCst) + 1;
    async move {
        let wanted = || {
            lane.latest.load(Ordering::SeqCst) == ticket
                || lane.showing.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_deref() == Some(&term)
        };
        let _ = entries_once(&base_url, &term, Stage::First, &wanted).await;
    }
}

/// How long the reader's requests must have been quiet before warming sends one.
/// Longer than `MEDIA_SETTLE` (600 ms) so warming never wakes up between a popup's steps.
const WARM_IDLE: Duration = Duration::from_millis(800);
/// At most this many words are warmed for one screen of text, and this much text is read.
const WARM_WORDS: usize = 80;
const WARM_CHARS: usize = 1200;

/// Warm the first entries of every word in `texts` (the overlay's boxes, in reading order), so
/// pointing at any of them opens its pop-up from the cache instead of waiting on Yomitan.
///
/// Background work that must never cost the reader anything: each request (a box's `/tokenize`,
/// then each word's first entries) waits until the lane is free and the reader's own requests have
/// been quiet for `WARM_IDLE`, and a newer warm (new text on screen) stops this one at its next
/// step. The most a hover can then wait for warming is the one request already sent.
#[tauri::command]
pub fn yomitan_warm(base_url: String, texts: Vec<String>) {
    use std::sync::atomic::Ordering;
    let lane = lane(&base_url);
    let ticket = lane.warm.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn(warm(base_url, texts, lane, ticket));
}

async fn warm(base_url: String, texts: Vec<String>, lane: Arc<Lane>, ticket: u64) {
    use std::sync::atomic::Ordering;
    let current = || lane.warm.load(Ordering::SeqCst) == ticket;
    // Until the lane is free and the reader quiet; false once a newer warm took over.
    let idle = || async {
        loop {
            if !current() {
                return false;
            }
            let remaining = WARM_IDLE.saturating_sub(lane.quiet_for());
            if !remaining.is_zero() {
                tokio::time::sleep(remaining).await;
            } else if lane.gate.available_permits() > 0 {
                return true;
            } else {
                // Do not queue ahead of interactive requests on the semaphore.
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        }
    };
    let mut seen = std::collections::HashSet::new();
    let mut budget = WARM_CHARS;
    for text in texts {
        let text: String = text.trim().chars().take(budget).collect();
        if text.is_empty() {
            continue;
        }
        budget = budget.saturating_sub(text.chars().count());
        if !idle().await {
            return;
        }
        let Ok(parsed) = tokenize(&base_url, &text, 16).await else { return };
        for word in words_of_parse(&parsed, &text) {
            if seen.len() >= WARM_WORDS {
                return;
            }
            if !seen.insert(word.clone()) || entries_ready(&base_url, &word, Stage::First).is_some() {
                continue;
            }
            if !idle().await {
                return;
            }
            // Sent only if, when its turn comes, the reader is still quiet and no newer warm began.
            let quiet = || current() && lane.quiet_for() >= WARM_IDLE;
            let _ = entries_once(&base_url, &word, Stage::First, &quiet).await;
        }
        if budget == 0 {
            return;
        }
    }
}

/// The words a pointer resting at each token's start would look up, from a `/tokenize` of the
/// whole `text`: per token with headwords, the widest of its text and its headwords'
/// `originalText` that starts there (as `wordAtStart` in ui/scan-text.ts picks).
fn words_of_parse(parsed: &Value, text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut offset = 0;
    for chunk in parsed.as_array().into_iter().flatten() {
        if chunk.get("source").and_then(Value::as_str).is_some_and(|s| s != "scanning-parser") {
            continue;
        }
        for token in chunk.get("content").and_then(Value::as_array).into_iter().flatten() {
            let segments = token.as_array().map(Vec::as_slice).unwrap_or_default();
            let value: String = segments.iter().filter_map(|s| s.get("text").and_then(Value::as_str)).collect();
            if value.is_empty() {
                continue;
            }
            let Some(found) = text[offset..].find(&value) else { break };
            let start = offset + found;
            offset = start + value.len();
            let Some(groups) = segments.first().and_then(|s| s.get("headwords")).and_then(Value::as_array) else {
                continue;
            };
            let rest = &text[start..];
            let mut widest = value.clone();
            for headword in groups.iter().filter_map(Value::as_array).flatten() {
                for source in headword.get("sources").and_then(Value::as_array).into_iter().flatten() {
                    if let Some(original) = source.get("originalText").and_then(Value::as_str) {
                        if original.chars().count() > widest.chars().count()
                            && original.starts_with(&value)
                            && rest.starts_with(original)
                        {
                            widest = original.to_string();
                        }
                    }
                }
            }
            words.push(widest);
        }
    }
    words
}

/// The first `max_entries` entries of a lookup. With media, Yomitan fetches the audio of every
/// entry it returns, trying its audio sources in turn (online ones too) for each, so fewer
/// entries come back much sooner.
pub async fn ankifields_first(
    base_url: &str,
    text: &str,
    include_media: bool,
    max_entries: u32,
) -> Result<Value, String> {
    let url = format!("{}/ankiFields", base_url.trim_end_matches('/'));
    let req = AnkiFieldsRequest { markers: ANKI_MARKERS, max_entries, field_type: "term", include_media, text };
    let res = client().post(&url).json(&req).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status()));
    }
    res.json::<Value>().await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn yomitan_ankifields(
    base_url: String,
    text: String,
    include_media: Option<bool>,
    max_entries: Option<u32>,
) -> Result<Value, String> {
    let max_entries = max_entries.unwrap_or(MAX_ENTRIES).clamp(1, MAX_ENTRIES);
    let include_media = include_media.unwrap_or(false);
    if include_media {
        if let Some(cached) = media_entries_ready(&base_url, &text, max_entries) {
            return Ok(cached);
        }
        return ankifields_media_cached(&base_url, &text, max_entries).await;
    }
    if max_entries == MAX_ENTRIES {
        if let Some(cached) = entries_ready(&base_url, &text, Stage::All) {
            return Ok(cached);
        }
    } else if max_entries == FIRST_ENTRIES {
        if let Some(cached) = entries_ready(&base_url, &text, Stage::First) {
            return Ok(cached);
        }
    }
    ankifields_first(&base_url, &text, false, max_entries).await
}

#[tauri::command]
pub async fn yomitan_probe(base_url: String) -> Result<u64, String> {
    let url = format!("{}/tokenize", base_url.trim_end_matches('/'));
    let started = std::time::Instant::now();
    let res = client()
        .post(&url)
        .json(&TokenizeRequest { text: "テスト", scan_length: 10 })
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status()));
    }
    let _ = res.json::<Value>().await.map_err(|e| e.to_string())?;
    Ok(started.elapsed().as_millis() as u64)
}

// ---------------------------------------------------------------- Yomitan 26.11.25.0+ endpoints

/// How long an HTTP 400 (unsupported endpoint on Yomitan < 26.11.25.0) is remembered per host so
/// lookups do not repeat failing requests, while recovering if the user updates Yomitan.
const UNSUPPORTED_KEPT: Duration = Duration::from_secs(300);

type UnsupportedMap = Mutex<HashMap<(String, &'static str), std::time::Instant>>;

fn unsupported_endpoints() -> &'static UnsupportedMap {
    static MAP: OnceLock<UnsupportedMap> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

fn is_endpoint_unsupported(base_url: &str, endpoint: &'static str) -> bool {
    let key = (base_url.trim_end_matches('/').to_string(), endpoint);
    let mut map = unsupported_endpoints().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(at) = map.get(&key) {
        if at.elapsed() < UNSUPPORTED_KEPT {
            return true;
        }
        map.remove(&key);
    }
    false
}

fn mark_endpoint_unsupported(base_url: &str, endpoint: &'static str) {
    let key = (base_url.trim_end_matches('/').to_string(), endpoint);
    let mut map = unsupported_endpoints().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    map.insert(key, std::time::Instant::now());
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub struct DictionaryMediaTarget {
    pub dictionary: String,
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictionaryMediaItem {
    pub dictionary: String,
    pub path: String,
    pub media_type: String,
    pub content: String,
}

#[derive(Serialize)]
struct TermEntriesRequest<'a> {
    term: &'a str,
}

#[derive(Serialize)]
struct DictionaryMediaRequest<'a> {
    targets: &'a [DictionaryMediaTarget],
}

const MEDIA_CACHE_MAX: usize = 512;
type MediaCache = Mutex<HashMap<(String, String, String), (std::time::Instant, DictionaryMediaItem)>>;

fn media_cache() -> &'static MediaCache {
    static CACHE: OnceLock<MediaCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Maps `(base_url, term)` → ordered image targets per entry so repeat lookups skip `/termEntries`.
const TERM_MEDIA_TARGETS_MAX: usize = 256;
type TermMediaTargetsCache = Mutex<HashMap<(String, String), (std::time::Instant, Vec<Vec<DictionaryMediaTarget>>)>>;

fn term_media_targets_cache() -> &'static TermMediaTargetsCache {
    static CACHE: OnceLock<TermMediaTargetsCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Walks a Yomitan structured-content or glossary node in document order, collecting every
/// dictionary image reference (`{tag: "img", path}` or `{type: "image", path}`). Mirrors
/// Yomitan's `getDictionaryEntryMedia` (`anki-deck-generator-controller.js`).
fn collect_image_paths(node: &Value, dictionary: &str, out: &mut Vec<DictionaryMediaTarget>) {
    match node {
        Value::Array(items) => {
            for item in items {
                collect_image_paths(item, dictionary, out);
            }
        }
        Value::Object(map) => {
            let is_image = map.get("tag").and_then(Value::as_str) == Some("img")
                || map.get("type").and_then(Value::as_str) == Some("image");
            if is_image {
                if let Some(path) = map.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()) {
                    out.push(DictionaryMediaTarget { dictionary: dictionary.to_string(), path: path.to_string() });
                }
            }
            if let Some(content) = map.get("content") {
                collect_image_paths(content, dictionary, out);
            }
        }
        _ => {}
    }
}

/// Ordered image targets for each matched entry in a `/termEntries` answer, aligned with
/// `/ankiFields`'s `fields` array (both call Yomitan's `termsFind` on the active profile).
fn extract_entry_image_targets(term_entries: &Value) -> Vec<Vec<DictionaryMediaTarget>> {
    let Some(entries) = term_entries.get("dictionaryEntries").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .map(|entry| {
            let mut targets = Vec::new();
            for def in entry.get("definitions").and_then(Value::as_array).into_iter().flatten() {
                let Some(dictionary) = def.get("dictionary").and_then(Value::as_str) else { continue };
                if let Some(glosses) = def.get("entries") {
                    collect_image_paths(glosses, dictionary, &mut targets);
                }
            }
            targets
        })
        .collect()
}

/// Fetches dictionary images for a term's entries through Yomitan 26.11.25.0+'s `/dictionaryMedia`
/// endpoint (without running Anki template rendering or downloading audio). Returns an empty list
/// on Yomitan < 26.11.25.0 (HTTP 400), where the pop-up falls back to `/ankiFields`'s media.
pub async fn dictionary_media_for_term(base_url: &str, term: &str) -> Result<Vec<Vec<DictionaryMediaItem>>, String> {
    let base = base_url.trim_end_matches('/');
    let term = term.trim();
    if base.is_empty() || term.is_empty() || is_endpoint_unsupported(base, "dictionaryMedia") {
        return Ok(Vec::new());
    }
    let term_key = (base.to_string(), term.to_string());
    let per_entry = {
        let cached = {
            let cache = term_media_targets_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            cache.get(&term_key).and_then(|(at, v)| (at.elapsed() < ENTRIES_KEPT).then(|| v.clone()))
        };
        if let Some(targets) = cached {
            targets
        } else {
            let term_res = client()
                .post(format!("{base}/termEntries"))
                .json(&TermEntriesRequest { term })
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if !term_res.status().is_success() {
                return Err(format!("HTTP {}", term_res.status()));
            }
            let term_value = term_res.json::<Value>().await.map_err(|e| e.to_string())?;
            let targets = extract_entry_image_targets(&term_value);
            let _dropped = {
                let mut cache = term_media_targets_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let dropped = prune_timed_cache(&mut cache, ENTRIES_KEPT, TERM_MEDIA_TARGETS_MAX);
                cache.insert(term_key, (std::time::Instant::now(), targets.clone()));
                dropped
            };
            targets
        }
    };
    if per_entry.iter().all(Vec::is_empty) {
        return Ok(Vec::new());
    }

    let uncached: Vec<DictionaryMediaTarget> = {
        let cache = media_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut seen = std::collections::HashSet::new();
        let mut missing = Vec::new();
        for targets in &per_entry {
            for target in targets {
                let key = (base.to_string(), target.dictionary.clone(), target.path.clone());
                if !cache.contains_key(&key) && seen.insert(target.clone()) {
                    missing.push(target.clone());
                }
            }
        }
        missing
    };

    if !uncached.is_empty() {
        let res = client()
            .post(format!("{base}/dictionaryMedia"))
            .json(&DictionaryMediaRequest { targets: &uncached })
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if res.status() == reqwest::StatusCode::BAD_REQUEST {
            mark_endpoint_unsupported(base, "dictionaryMedia");
            return Ok(Vec::new());
        }
        if !res.status().is_success() {
            return Err(format!("HTTP {}", res.status()));
        }
        let fetched = res.json::<Vec<DictionaryMediaItem>>().await.map_err(|e| e.to_string())?;
        let _dropped = {
            let mut cache = media_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let dropped = if cache.len() + fetched.len() > MEDIA_CACHE_MAX {
                prune_timed_cache(&mut cache, Duration::from_secs(3600), MEDIA_CACHE_MAX.saturating_sub(fetched.len()))
            } else {
                Vec::new()
            };
            let now = std::time::Instant::now();
            for item in fetched {
                cache.insert((base.to_string(), item.dictionary.clone(), item.path.clone()), (now, item));
            }
            dropped
        };
    }

    let cache = media_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    Ok(per_entry
        .into_iter()
        .map(|targets| {
            targets
                .into_iter()
                .filter_map(|t| cache.get(&(base.to_string(), t.dictionary, t.path)).map(|(_, item)| item.clone()))
                .collect()
        })
        .collect())
}

#[tauri::command]
pub async fn yomitan_dictionary_media(base_url: String, term: String) -> Result<Vec<Vec<DictionaryMediaItem>>, String> {
    dictionary_media_for_term(&base_url, &term).await
}

/// How long `/dictionaryInfo` and `/displayOptions` stay cached per API host (matching `ENTRIES_KEPT`).
const META_KEPT: Duration = Duration::from_secs(60);

type MetaCache = Mutex<HashMap<String, (std::time::Instant, Value)>>;

fn dictionary_info_cache() -> &'static MetaCache {
    static CACHE: OnceLock<MetaCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Drops `styles` from `/dictionaryInfo` entries: each dictionary's raw CSS can be tens of KB
/// and `/ankiFields` already carries the sanitized stylesheets for displayed definitions.
fn trim_dictionary_info(value: &mut Value) {
    let Some(items) = value.as_array_mut() else { return };
    for item in items {
        if let Some(obj) = item.as_object_mut() {
            obj.remove("styles");
        }
    }
}

/// Installed dictionaries and active-profile options (`alias`, `enabled`, `definitionsCollapsible`)
/// from Yomitan 26.11.25.0+'s `/dictionaryInfo`. Returns `None` on Yomitan < 26.11.25.0 (HTTP 400).
pub async fn dictionary_info(base_url: &str) -> Result<Option<Value>, String> {
    let base = base_url.trim_end_matches('/');
    if base.is_empty() || is_endpoint_unsupported(base, "dictionaryInfo") {
        return Ok(None);
    }
    {
        let cache = dictionary_info_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((at, value)) = cache.get(base) {
            if at.elapsed() < META_KEPT {
                return Ok(Some(value.clone()));
            }
        }
    }
    let res = client()
        .post(format!("{base}/dictionaryInfo"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if res.status() == reqwest::StatusCode::BAD_REQUEST {
        mark_endpoint_unsupported(base, "dictionaryInfo");
        return Ok(None);
    }
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status()));
    }
    let mut value = res.json::<Value>().await.map_err(|e| e.to_string())?;
    trim_dictionary_info(&mut value);
    let mut cache = dictionary_info_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.insert(base.to_string(), (std::time::Instant::now(), value.clone()));
    Ok(Some(value))
}

#[tauri::command]
pub async fn yomitan_dictionary_info(base_url: String) -> Result<Option<Value>, String> {
    dictionary_info(&base_url).await
}

fn display_options_cache() -> &'static MetaCache {
    static CACHE: OnceLock<MetaCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Active-profile display options from Yomitan 26.11.25.0+'s `/displayOptions` (font, glossary
/// layout, compact tags, pitch-accent toggles). Returns `None` on Yomitan < 26.11.25.0 (HTTP 400).
pub async fn display_options(base_url: &str) -> Result<Option<Value>, String> {
    let base = base_url.trim_end_matches('/');
    if base.is_empty() || is_endpoint_unsupported(base, "displayOptions") {
        return Ok(None);
    }
    {
        let cache = display_options_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((at, value)) = cache.get(base) {
            if at.elapsed() < META_KEPT {
                return Ok(Some(value.clone()));
            }
        }
    }
    let res = client()
        .post(format!("{base}/displayOptions"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if res.status() == reqwest::StatusCode::BAD_REQUEST {
        mark_endpoint_unsupported(base, "displayOptions");
        return Ok(None);
    }
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status()));
    }
    let value = res.json::<Value>().await.map_err(|e| e.to_string())?;
    let mut cache = display_options_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.insert(base.to_string(), (std::time::Instant::now(), value.clone()));
    Ok(Some(value))
}

#[tauri::command]
pub async fn yomitan_display_options(base_url: String) -> Result<Option<Value>, String> {
    display_options(&base_url).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const ALWAYS: &(dyn Fn() -> bool + Send + Sync) = &|| true;

    #[tokio::test(flavor = "multi_thread")]
    async fn anki_fields_requests_yomitan_word_furigana_templates() {
        use crate::reader::ankiconnect::tests::serve;

        let (url, seen) = serve(|_| (200, r#"{"fields":[]}"#.into()));
        ankifields_first(&url, "猫", false, 1).await.unwrap();

        let request = seen.lock().unwrap()[0].clone();
        let body = request.split_once("\r\n\r\n").unwrap().1;
        let body: Value = serde_json::from_str(body).unwrap();
        let markers = body["markers"].as_array().unwrap();
        assert!(markers.iter().any(|marker| marker.as_str() == Some("furigana")));
        assert!(markers.iter().any(|marker| marker.as_str() == Some("furigana-plain")));
    }

    /// The scanner's prefetch and the pop-up ask for the same word at almost the same time: one
    /// request answers both, and the answer is kept. A failure is not kept, and media is never.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_words_entries_are_fetched_once_while_kept_and_a_failure_is_not_kept() {
        use crate::reader::ankiconnect::tests::serve;
        let failing = Arc::new(AtomicBool::new(true));
        let fail = failing.clone();
        let (url, seen) = serve(move |_| {
            if fail.swap(false, Ordering::SeqCst) {
                (500, "{}".into())
            } else {
                (200, r#"{"fields":[]}"#.into())
            }
        });
        assert!(entries(&url, "猫", Stage::First, ALWAYS).await.is_err());
        let (a, b) = tokio::join!(entries(&url, "猫", Stage::First, ALWAYS), entries(&url, "猫", Stage::First, ALWAYS));
        assert!(a.is_ok() && b.is_ok());
        assert!(entries(&url, "猫", Stage::First, ALWAYS).await.is_ok());
        assert!(entries_ready(&url, "猫", Stage::First).is_some());
        assert_eq!(seen.lock().unwrap().len(), 2, "the failure, then one request for all three");
        assert!(entries(&url, "猫", Stage::All, ALWAYS).await.is_ok());
        assert_eq!(seen.lock().unwrap().len(), 3, "every entry is its own request");
        assert!(seen.lock().unwrap()[1].contains(r#""maxEntries":2"#));
        assert!(seen.lock().unwrap()[2].contains(r#""maxEntries":32"#));
        let _ = ankifields_media(&url, "猫").await;
        let _ = ankifields_media(&url, "猫").await;
        assert!(media_entries_ready(&url, "猫", MAX_ENTRIES).is_some());
        assert_eq!(seen.lock().unwrap().len(), 4, "with media, cached briefly so re-hovering skips HTTP");
    }

    /// A glide: while one word's lookup runs, the pointer crosses three more. Only the newest of
    /// them is sent; the two it passed are dropped without reaching the API, unless the newest
    /// pop-up shows one of them.
    #[tokio::test(flavor = "multi_thread")]
    async fn prefetches_the_pointer_has_passed_are_never_sent() {
        use crate::reader::ankiconnect::tests::serve;
        let (url, seen) = serve(|_| {
            std::thread::sleep(Duration::from_millis(150));
            (200, r#"{"fields":[]}"#.into())
        });
        let first = tokio::spawn(prefetch(url.clone(), "この".into()));
        tokio::time::sleep(Duration::from_millis(30)).await; // この is in flight
        let passed = [prefetch(url.clone(), "先".into()), prefetch(url.clone(), "に".into())];
        set_showing(&url, "先");
        let newest = prefetch(url.clone(), "進む".into());
        let ([a, b], c) = (passed, newest);
        tokio::join!(a, b, c);
        first.await.unwrap();
        let asked: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.split(r#""text":""#).nth(1).unwrap_or("").split('"').next().unwrap_or("").to_string())
            .collect();
        assert_eq!(asked, ["この", "先", "進む"], "に was passed and dropped; 先 is the pop-up's word");
        assert!(entries_ready(&url, "に", Stage::First).is_none(), "a dropped lookup is not kept");
    }

    /// The scanner and the word cursor's fields stay; every headword's frequencies and pitch go.
    #[test]
    fn a_tokenize_answer_keeps_what_the_scanner_reads() {
        let mut value = serde_json::json!([{
            "id": "scan", "source": "scanning-parser", "dictionary": null, "index": 0,
            "content": [
                [{"text": "書", "reading": "か", "headwords": [[{
                    "term": "書き込む", "reading": "かきこむ",
                    "sources": [{"originalText": "書き込み", "transformedText": "書き込み", "deinflectedText": "書き込む", "matchType": "exact", "matchSource": "term", "isPrimary": true}],
                    "frequencies": [{"dictionary": "JPDB", "frequency": 12000}],
                    "pronunciations": [{"dictionary": "NHK", "pitches": [0]}]
                }]]}, {"text": "き込み", "reading": "きこみ"}],
                [{"text": "、", "reading": ""}]
            ]
        }]);
        trim_tokenize(&mut value);
        let headword = &value[0]["content"][0][0]["headwords"][0][0];
        assert_eq!(headword.as_object().unwrap().keys().collect::<Vec<_>>(), ["reading", "sources", "term"]);
        assert_eq!(headword["sources"][0]["originalText"], "書き込み");
        assert_eq!(value[0]["source"], "scanning-parser");
        assert_eq!(value[0]["content"][0][1]["text"], "き込み");
        assert_eq!(value[0]["content"][1][0]["text"], "、");
    }

    /// One parse of a box gives the words a pointer would look up at each token's start; an
    /// inflected word reads as its whole span, and unmatched runs give none.
    #[test]
    fn a_boxes_words_come_from_one_parse() {
        let text = "書き込みを見た。";
        let parsed = serde_json::json!([{ "source": "scanning-parser", "content": [
            [{"text": "書", "reading": "か", "headwords": [[{"term": "書き込む", "reading": "かきこむ",
                "sources": [{"originalText": "書き込み"}, {"originalText": "書"}]}]]}, {"text": "き込み", "reading": "きこみ"}],
            [{"text": "を", "reading": "", "headwords": [[{"term": "を", "reading": "を", "sources": [{"originalText": "を"}]}]]}],
            [{"text": "見", "reading": "み", "headwords": [[{"term": "見る", "reading": "みる", "sources": [{"originalText": "見た"}]}]]}, {"text": "た", "reading": ""}],
            [{"text": "。", "reading": ""}]
        ]}]);
        assert_eq!(words_of_parse(&parsed, text), ["書き込み", "を", "見た"]);
    }

    /// Warming parses each box, then asks for each new word's first entries, and does nothing more
    /// once newer text has arrived.
    #[tokio::test(flavor = "multi_thread")]
    async fn warming_fetches_each_words_first_entries_and_gives_way_to_newer_text() {
        use crate::reader::ankiconnect::tests::serve;
        let (url, seen) = serve(|body| {
            if body.contains("scanLength") {
                (
                    200,
                    serde_json::json!([{ "source": "scanning-parser", "content": [
                        [{"text": "森", "headwords": [[{"term": "森", "sources": [{"originalText": "森"}]}]]}],
                        [{"text": "の", "headwords": [[{"term": "の", "sources": [{"originalText": "の"}]}]]}],
                        [{"text": "奥", "headwords": [[{"term": "奥", "sources": [{"originalText": "奥"}]}]]}]
                    ]}])
                    .to_string(),
                )
            } else {
                (200, r#"{"fields":[]}"#.into())
            }
        });
        // The lane has been quiet: the warm runs at once.
        let lane = lane(&url);
        *lane.touched.lock().unwrap() = std::time::Instant::now() - WARM_IDLE * 2;
        let ticket = lane.warm.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        warm(url.clone(), vec!["森の奥".into(), "森".into()], lane.clone(), ticket).await;
        let asked: Vec<String> =
            seen.lock().unwrap().iter().map(|r| r.split("\r\n\r\n").nth(1).unwrap_or("").to_string()).collect();
        assert_eq!(asked.len(), 5, "two parses, then 森, の, 奥 once each: {asked:?}");
        assert!(asked[1].contains(r#""text":"森""#) && asked[1].contains(r#""maxEntries":2"#));
        assert!(entries_ready(&url, "奥", Stage::First).is_some());

        // A newer warm began: the older one sends nothing more.
        let stale = lane.warm.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        lane.warm.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        warm(url.clone(), vec!["新しい".into()], lane.clone(), stale + 1).await;
        assert_eq!(seen.lock().unwrap().len(), 5);
    }

    #[test]
    fn extracts_image_targets_from_structured_content_and_image_entries_in_order() {
        let payload = serde_json::json!({
            "dictionaryEntries": [
                {
                    "definitions": [
                        {
                            "dictionary": "Jitendex",
                            "entries": [
                                {
                                    "type": "structured-content",
                                    "content": [
                                        { "tag": "img", "path": "img/a.svg" },
                                        { "tag": "div", "content": { "tag": "img", "path": "img/b.png" } }
                                    ]
                                },
                                { "type": "image", "path": "img/c.gif" }
                            ]
                        },
                        {
                            "dictionary": "Pixiv",
                            "entries": [{ "type": "structured-content", "content": { "tag": "img", "path": "pic.jpg" } }]
                        }
                    ]
                },
                {
                    "definitions": [
                        { "dictionary": "Plain", "entries": ["no images here"] }
                    ]
                }
            ]
        });
        let targets = extract_entry_image_targets(&payload);
        assert_eq!(targets.len(), 2);
        assert_eq!(
            targets[0],
            vec![
                DictionaryMediaTarget { dictionary: "Jitendex".into(), path: "img/a.svg".into() },
                DictionaryMediaTarget { dictionary: "Jitendex".into(), path: "img/b.png".into() },
                DictionaryMediaTarget { dictionary: "Jitendex".into(), path: "img/c.gif".into() },
                DictionaryMediaTarget { dictionary: "Pixiv".into(), path: "pic.jpg".into() },
            ]
        );
        assert!(targets[1].is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn dictionary_media_caches_results_and_falls_back_cleanly_on_400() {
        use crate::reader::ankiconnect::tests::serve;
        let term_body = serde_json::json!({
            "dictionaryEntries": [{
                "definitions": [{
                    "dictionary": "Jitendex",
                    "entries": [{ "type": "structured-content", "content": { "tag": "img", "path": "icon.png" } }]
                }]
            }]
        })
        .to_string();
        let media_body = serde_json::json!([{
            "dictionary": "Jitendex",
            "path": "icon.png",
            "mediaType": "image/png",
            "content": "AAAA"
        }])
        .to_string();
        let (url, seen) =
            serve(
                move |body| {
                    if body.contains("\"targets\"") {
                        (200, media_body.clone())
                    } else {
                        (200, term_body.clone())
                    }
                },
            );
        let first = dictionary_media_for_term(&url, "猫").await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].len(), 1);
        assert_eq!(first[0][0].media_type, "image/png");
        assert_eq!(first[0][0].content, "AAAA");
        assert_eq!(seen.lock().unwrap().len(), 2, "/termEntries then /dictionaryMedia");

        // Second lookup of the same term hits both target and media caches (zero HTTP requests).
        let second = dictionary_media_for_term(&url, "猫").await.unwrap();
        assert_eq!(second, first);
        assert_eq!(seen.lock().unwrap().len(), 2, "same term served completely from cache");

        // A different term sharing the same dictionary image fetches /termEntries but skips /dictionaryMedia.
        let third = dictionary_media_for_term(&url, "子猫").await.unwrap();
        assert_eq!(third, first);
        assert_eq!(seen.lock().unwrap().len(), 3, "only /termEntries, media came from cache");

        // Older Yomitan (< 26.11.25.0) returns HTTP 400 on /dictionaryMedia: returns empty and
        // remembers the host does not support it.
        let (old_url, old_seen) = serve(|body| {
            if body.contains("\"targets\"") {
                (400, "null".into())
            } else {
                (
                    200,
                    r#"{"dictionaryEntries":[{"definitions":[{"dictionary":"D","entries":[{"type":"image","path":"x.png"}]}]}]}"#
                        .into(),
                )
            }
        });
        assert!(dictionary_media_for_term(&old_url, "犬").await.unwrap().is_empty());
        assert_eq!(old_seen.lock().unwrap().len(), 2);
        assert!(dictionary_media_for_term(&old_url, "犬").await.unwrap().is_empty());
        assert_eq!(old_seen.lock().unwrap().len(), 2, "unsupported endpoint is remembered");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn dictionary_info_strips_styles_caches_and_handles_400() {
        use crate::reader::ankiconnect::tests::serve;
        let body = serde_json::json!([
            {
                "title": "Jitendex.org [2026-10-03]",
                "revision": "2026.10.03.0",
                "author": "Stephen Kraus",
                "styles": "body { color: red; }".repeat(50),
                "options": { "alias": "Jitendex", "enabled": true, "definitionsCollapsible": "collapsed" }
            }
        ])
        .to_string();
        let (url, seen) = serve(move |_| (200, body.clone()));
        let first = dictionary_info(&url).await.unwrap().expect("some info");
        assert_eq!(first[0]["title"], "Jitendex.org [2026-10-03]");
        assert_eq!(first[0]["options"]["alias"], "Jitendex");
        assert!(first[0].get("styles").is_none(), "huge styles field is trimmed");
        assert_eq!(seen.lock().unwrap().len(), 1);
        // Cached on the second call.
        assert_eq!(dictionary_info(&url).await.unwrap().unwrap(), first);
        assert_eq!(seen.lock().unwrap().len(), 1);

        let (old_url, old_seen) = serve(|_| (400, "null".into()));
        assert!(dictionary_info(&old_url).await.unwrap().is_none());
        assert!(dictionary_info(&old_url).await.unwrap().is_none());
        assert_eq!(old_seen.lock().unwrap().len(), 1, "400 is remembered");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn display_options_caches_and_handles_400() {
        use crate::reader::ankiconnect::tests::serve;
        let body = serde_json::json!({
            "general": {
                "language": "ja",
                "glossaryLayoutMode": "compact",
                "compactTags": true,
                "fontFamily": "Hiragino Sans",
                "showPitchAccentDownstepNotation": false,
                "showPitchAccentPositionNotation": false,
                "showPitchAccentGraph": false
            },
            "scanning": { "enableSearchTags": false }
        })
        .to_string();
        let (url, seen) = serve(move |_| (200, body.clone()));
        let first = display_options(&url).await.unwrap().expect("some options");
        assert_eq!(first["general"]["glossaryLayoutMode"], "compact");
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(display_options(&url).await.unwrap().unwrap(), first);
        assert_eq!(seen.lock().unwrap().len(), 1, "served from cache");

        let (old_url, old_seen) = serve(|_| (400, "null".into()));
        assert!(display_options(&old_url).await.unwrap().is_none());
        assert!(display_options(&old_url).await.unwrap().is_none());
        assert_eq!(old_seen.lock().unwrap().len(), 1, "400 is remembered");
    }
}
