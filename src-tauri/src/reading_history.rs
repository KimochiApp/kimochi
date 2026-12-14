//! The reading history: every line read, kept for stats and export (GitHub issue "Stats: store
//! per-line timestamp and full sentence").
//!
//! The Log's transcript (`sessions/<sid>/lines.json`) is a view the person trims, clears and
//! syncs; this is the record of what was read, in the shape reading-stats tools keep (GSM's
//! `game_lines`, exSTATic's per-line store, SubMiner's immersion tracker): when, the exact text,
//! what it came from, how it was captured. Screenshot and audio retention never touch it.
//!
//! On disk, `<profile>/reading-history/`:
//! - `YYYY-MM.jsonl`: one [`Event`] per line, appended in the order they arrive (UTC month of
//!   `at`). Only appended to: a crash loses at most the line being written.
//! - `backfill.jsonl`: the Log's lines from before the history existed, written once
//!   ([`ensure_backfilled`]); its presence marks the backfill done.
//!
//! [`lines`] folds the events into one [`HistoryLine`] per line uid: an `edit` replaces the text,
//! a `delete` (a misreading deleted from the Log, or fragments a fuller reading replaced) drops
//! the line. Clearing the Log, its line limit and deleting a session do not delete history.
//!
//! The Log (frontend/texthooker/core/history.ts) records. Export writes JSON and a CSV with every
//! field, and exSTATic's two CSVs: its lines CSV (`uuid,given_identifier,name,line,time`) is the
//! one per-line format other tools read (exSTATic, and GameSentenceMiner's exSTATic import), and
//! its stats CSV names the media and carries the daily totals.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The folder in a profile.
pub const DIR: &str = "reading-history";
const BACKFILL_FILE: &str = "backfill.jsonl";
/// Longest text kept for one line, in characters: far past any sentence, and short enough that a
/// pasted page cannot bloat the history.
const TEXT_LIMIT: usize = 5_000;

static LOCK: Mutex<()> = Mutex::new(());

/// Where the text came from, as the Log knew it (frontend `HistorySource`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
}

impl Source {
    fn is_empty(&self) -> bool {
        self.window.is_none() && self.app.is_none() && self.exe.is_none()
    }
}

/// One change to the history, as the Log sends it and as each `.jsonl` line stores it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// `add`, `edit` or `delete`.
    pub op: String,
    pub uid: String,
    /// When the change was made, epoch ms.
    pub at: u64,
    /// When the line was read, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
    /// How it was captured: `ocr`, `hook`, `clipboard`, `websocket`, `webhook`, `cli`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// The Log session it was read in (one per game or book, usually).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Minutes east of UTC where it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<i32>,
    /// Copied from the Log by the one-time backfill, not recorded as it was read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub backfilled: bool,
    // A stats entry (`op: entry`, src-tauri/src/stats_store.rs): reading told rather than read
    // line by line, from the command line or the local stats API. `ts` is when it started.
    /// Characters read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chars: Option<u64>,
    /// Time spent, ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Lines read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What wrote it: `cli`, or the API client's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

/// A line read, as the history ends up with it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryLine {
    pub uid: String,
    /// When it was read, epoch ms.
    pub ts: u64,
    /// Minutes east of UTC where it was read (0 when unknown).
    pub tz: i32,
    pub text: String,
    /// The text as captured, when it was corrected afterwards.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
    /// [`count_chars`] of `text`.
    pub chars: usize,
    pub via: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    pub session: String,
    /// The session's name now (as it was, if the session has since been deleted).
    pub session_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub backfilled: bool,
    /// Time spent on it, ms ([`with_read_time`]). Worked out at export from the timestamps; 0
    /// until then.
    pub read_ms: u64,
    /// Skipped, not read ([`with_read_time`]): it counts no characters, line or time.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
}

// A byte per common code point keeps the inner loop to a single lookup.
// 0 excludes it, 1 counts it, 2 asks the original Unicode regex.
const fn category(cp: u32) -> u8 {
    if cp < 128 {
        return (cp as u8).is_ascii_alphanumeric() as u8;
    }
    // Fast paths for Japanese/CJK text (verified against `[\p{P}\p{S}\p{Z}\p{Cc}]` across all
    // Unicode scalar values in unit tests): CJK ideographs, Hiragana/Katakana letters, fullwidth
    // alphanumerics, and halfwidth Katakana.
    if matches!(
        cp,
        0x3005
            | 0x3007
            | 0x3041..=0x3096
            | 0x3099..=0x309A
            | 0x309D..=0x309F
            | 0x30A1..=0x30FA
            | 0x30FC..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xFF10..=0xFF19
            | 0xFF21..=0xFF3A
            | 0xFF41..=0xFF5A
            | 0xFF66..=0xFF9F
    ) {
        return 1;
    }
    // Common CJK/Japanese punctuation, whitespace and symbols.
    if matches!(
        cp,
        0x2000..=0x200A
            | 0x2010..=0x2027
            | 0x2030..=0x205E
            | 0x25A0..=0x25FF
            | 0x2669..=0x266F
            | 0x3000..=0x3004
            | 0x3008..=0x301F
            | 0x3030
            | 0x30FB
            | 0xFF01..=0xFF0F
            | 0xFF1A..=0xFF20
            | 0xFF3B..=0xFF40
            | 0xFF5B..=0xFF65
    ) {
        return 0;
    }
    2
}

static CATEGORIES: [u8; 65536] = {
    let mut table = [0; 65536];
    let mut i = 0;
    while i < table.len() {
        table[i] = category(i as u32);
        i += 1;
    }
    table
};

#[cold]
fn is_read_char_slow(c: char) -> bool {
    static NOT_READ: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[\p{P}\p{S}\p{Z}\p{Cc}]").expect("a valid pattern"));
    let mut buf = [0u8; 4];
    !NOT_READ.is_match(c.encode_utf8(&mut buf))
}

/// Characters read, the way the Japanese reading trackers count them (GameSentenceMiner,
/// exSTATic, Rubi): every character but punctuation, symbols, spaces and line breaks, by code
/// point. The same rule as `countChars` (frontend/texthooker/core/charCount.ts), which the Log's
/// footer counts with. `text` itself is kept, so a different count can always be re-run.
pub fn count_chars(text: &str) -> usize {
    let mut count = 0;
    let mut bytes = text.as_bytes();
    while let Some(&lead) = bytes.first() {
        // The input is valid UTF-8. Decode just the common one- and three-byte
        // cases here, keeping the regex as the authority for everything else.
        if lead.is_ascii() {
            count += CATEGORIES[lead as usize] as usize;
            bytes = &bytes[1..];
        } else if (0xe0..=0xef).contains(&lead) {
            let cp = ((lead as u16 & 15) << 12) | ((bytes[1] as u16 & 63) << 6) | (bytes[2] as u16 & 63);
            let n = CATEGORIES[cp as usize];
            count += if n == 2 { is_read_char_slow(char::from_u32(cp.into()).unwrap()) as usize } else { n as usize };
            bytes = &bytes[3..];
        } else {
            let c = text[text.len() - bytes.len()..].chars().next().unwrap();
            count += is_read_char_slow(c) as usize;
            bytes = &bytes[c.len_utf8()..];
        }
    }
    count
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn month_file(at: u64) -> String {
    let date =
        time::OffsetDateTime::from_unix_timestamp((at / 1000) as i64).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format!("{:04}-{:02}.jsonl", date.year(), u8::from(date.month()))
}

fn clip(text: &str) -> String {
    if text.chars().count() <= TEXT_LIMIT {
        return text.to_string();
    }
    text.chars().take(TEXT_LIMIT).collect()
}

/// An event worth storing, tidied; None when it says nothing.
fn tidy(mut event: Event) -> Option<Event> {
    if event.uid.trim().is_empty() || event.uid.len() > 200 {
        return None;
    }
    match event.op.as_str() {
        "delete" => {
            return Some(Event { op: event.op, uid: event.uid, at: event.at, ..Default::default() });
        }
        "add" | "edit" => {}
        // Checked in full where it is made (stats_store::validate); here only what it needs to count.
        "entry" => {
            event.ts?;
            event.chars?;
            event.duration_ms?;
            event.text = None;
            event.original_text = None;
            event.note = event.note.as_deref().map(|n| n.chars().take(500).collect());
            return Some(event);
        }
        _ => return None,
    }
    let text = event.text.as_deref().map(str::trim).filter(|t| !t.is_empty())?;
    event.text = Some(clip(text));
    event.original_text = event.original_text.as_deref().map(clip);
    event.ts?;
    if event.source.as_ref().is_some_and(Source::is_empty) {
        event.source = None;
    }
    Some(event)
}

fn append_to(path: &Path, events: &[Event]) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut body = Vec::new();
    for event in events {
        serde_json::to_writer(&mut body, event).map_err(|e| e.to_string())?;
        body.push(b'\n');
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| e.to_string())?;
    file.write_all(&body).map_err(|e| e.to_string())
}

/// Store `events` in profile folder `dir`. Returns how many were kept.
pub fn append(dir: &Path, events: Vec<Event>) -> Result<usize, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_backfilled_locked(dir)?;
    let now = now_ms();
    let mut by_file: BTreeMap<String, Vec<Event>> = BTreeMap::new();
    for event in events.into_iter().filter_map(tidy) {
        let at = if event.at == 0 { now } else { event.at };
        by_file.entry(month_file(at)).or_default().push(Event { at, ..event });
    }
    let mut kept = 0;
    for (name, events) in by_file {
        append_to(&dir.join(DIR).join(name), &events)?;
        kept += events.len();
    }
    Ok(kept)
}

/// The history's files, backfill first, then month by month.
fn files(dir: &Path) -> Vec<PathBuf> {
    let folder = dir.join(DIR);
    let mut months: Vec<PathBuf> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.len() == "YYYY-MM.jsonl".len()
                    && n.ends_with(".jsonl")
                    && n.as_bytes()[..4].iter().all(u8::is_ascii_digit)
            })
        })
        .collect();
    months.sort();
    let mut all = vec![folder.join(BACKFILL_FILE)];
    all.extend(months);
    all
}

type Stamp = (std::time::SystemTime, u64);

/// Parsed files by modification time and size: a quiet Sync cycle or a second export reads
/// nothing again.
type Parsed = HashMap<PathBuf, (Stamp, Arc<Vec<Event>>)>;
static CACHE: Mutex<Option<Parsed>> = Mutex::new(None);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The events in one file: a `.jsonl` of this computer's, or another computer's chunk
/// (`{"events": [...]}`). Anything that does not parse (a write cut short) is passed over.
fn file_events(path: &Path) -> Arc<Vec<Event>> {
    let Some(at) = stamp(path) else {
        if let Some(cache) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            cache.remove(path);
        }
        return Arc::new(Vec::new());
    };
    {
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((seen, events)) = cache.as_ref().and_then(|c| c.get(path)) {
            if *seen == at {
                return Arc::clone(events);
            }
        }
    }
    // Disk I/O and JSON parsing happen outside the global cache mutex.
    let events: Vec<Event> = if path.extension().is_some_and(|e| e == "jsonl") {
        let Ok(file) = std::fs::File::open(path) else { return Arc::new(Vec::new()) };
        std::io::BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str::<Event>(&line).ok())
            .collect()
    } else {
        chunk_events(&crate::profile::read_json(path).unwrap_or(Value::Null))
    };
    let events = Arc::new(events);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.get_or_insert_with(HashMap::new).insert(path.to_path_buf(), (at, Arc::clone(&events)));
    events
}

/// The events a synced chunk holds.
fn chunk_events(chunk: &Value) -> Vec<Event> {
    chunk["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| serde_json::from_value::<Event>(e.clone()).ok())
        .filter_map(tidy)
        .collect()
}

/// The other computers' chunks kept here (`devices/<device>/<chunk>.json`), as `(record id,
/// path)`.
fn device_chunks(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for device in std::fs::read_dir(dir.join(DIR).join(DEVICES_DIR)).into_iter().flatten().flatten() {
        let Some(name) = device.file_name().to_str().map(str::to_string) else { continue };
        if !crate::sync_core::safe_segment(&name) {
            continue;
        }
        for chunk in std::fs::read_dir(device.path()).into_iter().flatten().flatten() {
            let path = chunk.path();
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if path.extension().is_some_and(|e| e == "json") {
                out.push((format!("{name}/{stem}"), path.clone()));
            }
        }
    }
    out.sort();
    out
}

/// Every event in `dir`'s history, this computer's and the other computers' it has from Sync,
/// in the order they were made (`at`; events made at the same moment keep their file order).
pub fn events(dir: &Path) -> Vec<Event> {
    let mut parts: Vec<Arc<Vec<Event>>> = Vec::new();
    let mut total = 0usize;
    for path in files(dir) {
        let evs = file_events(&path);
        total += evs.len();
        parts.push(evs);
    }
    for (_, path) in device_chunks(dir) {
        let evs = file_events(&path);
        total += evs.len();
        parts.push(evs);
    }
    let mut out = Vec::with_capacity(total);
    for evs in parts {
        out.extend(evs.iter().cloned());
    }
    out.sort_by_key(|event| event.at);
    out
}

// --- Sync ---------------------------------------------------------------------------------------
//
// Each computer's events travel as records in the `history` collection, written only by the
// computer that made them, so two never edit one record (like `stats`). A record is a chunk of
// one file's events from one UTC hour, at most CHUNK_EVENTS of them and CHUNK_BYTES long:
// `<device>/<YYYYMMDDHH>.<n>`, or `<device>/b<YYYYMMDDHH>.<n>` from the backfill. The files are
// only appended to, so a new event changes only the last chunk of its hour, and a push sends a
// few kilobytes, not the day. Other computers' chunks are kept as they arrive, in
// `devices/<device>/<chunk>.json`, and fold into `lines` like this computer's own events.

const DEVICES_DIR: &str = "devices";
const CHUNK_EVENTS: usize = 50;
/// Well under the server's 256 KB per record.
const CHUNK_BYTES: usize = 192 * 1024;

struct ByteCounter(usize);

impl Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn json_byte_len(value: &Value) -> usize {
    let mut counter = ByteCounter(0);
    let _ = serde_json::to_writer(&mut counter, value);
    counter.0
}

fn hour_key(at: u64) -> String {
    let date =
        time::OffsetDateTime::from_unix_timestamp((at / 1000) as i64).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format!("{:04}{:02}{:02}{:02}", date.year(), u8::from(date.month()), date.day(), date.hour())
}

/// One file's events as chunks: `(chunk name, events)`.
fn chunks(prefix: &str, events: &[Event]) -> Vec<(String, Vec<Value>)> {
    let mut hours: BTreeMap<u64, (Vec<Vec<Value>>, usize)> = BTreeMap::new();
    for event in events {
        let Ok(value) = serde_json::to_value(event) else { continue };
        let size = json_byte_len(&value);
        let hour_idx = event.at / 3_600_000;
        let (pieces, used) = hours.entry(hour_idx).or_default();
        let full = pieces.last().is_none_or(|last| last.len() >= CHUNK_EVENTS || *used + size > CHUNK_BYTES);
        if full {
            pieces.push(Vec::new());
            *used = 0;
        }
        *used += size;
        pieces.last_mut().expect("a chunk").push(value);
    }
    hours
        .into_iter()
        .flat_map(|(hour_idx, (pieces, _))| {
            let hour = hour_key(hour_idx.saturating_mul(3_600_000));
            pieces
                .into_iter()
                .enumerate()
                .map(move |(n, events)| (format!("{prefix}{hour}.{n}"), events))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Keep the expensive part of a sync scan with the profile's ScanCache. The device
/// prefix is added on each scan, so a new device id never inherits the old id.
type Chunk = (String, String, Arc<Value>);
#[derive(Default)]
pub struct ChunkCache(HashMap<PathBuf, (Stamp, Vec<Chunk>)>);

pub fn sync_records(dir: &Path, device_id: &str, cache: &mut ChunkCache) -> Vec<Chunk> {
    let mut previous = std::mem::take(&mut cache.0);
    let mut out = Vec::new();
    let local = files(dir).into_iter().filter(|_| crate::sync_core::safe_segment(device_id)).map(|p| (None, p));
    let remote = device_chunks(dir)
        .into_iter()
        .filter(|(id, _)| id.split('/').next() != Some(device_id))
        .map(|(id, p)| (Some(id), p));
    for (remote_id, path) in local.chain(remote) {
        let Some(at) = stamp(&path) else { continue };
        let records = if let Some((_, records)) = previous.remove(&path).filter(|(seen, _)| *seen == at) {
            records
        } else if let Some(id) = &remote_id {
            let Some(data) = crate::profile::read_json(&path) else { continue };
            vec![(id.clone(), crate::sync_core::hash(&data), Arc::new(data))]
        } else {
            let prefix = if path.ends_with(BACKFILL_FILE) { "b" } else { "" };
            let events = file_events(&path);
            if events.is_empty() {
                continue;
            }
            chunks(prefix, &events)
                .into_iter()
                .map(|(name, events)| {
                    let mut data = json!({});
                    data["events"] = Value::Array(events);
                    (name, crate::sync_core::hash(&data), Arc::new(data))
                })
                .collect()
        };
        for (name, digest, data) in &records {
            let id = if remote_id.is_some() { name.clone() } else { format!("{device_id}/{name}") };
            out.push((id, digest.clone(), Arc::clone(data)));
        }
        cache.0.insert(path, (at, records));
    }
    out
}

/// Keep (or, with None, drop) another computer's chunk `id` (`<device>/<chunk>`) from Sync.
pub fn write_synced(dir: &Path, id: &str, data: Option<&Value>) -> Result<(), String> {
    let Some((device, chunk)) = id.split_once('/') else { return Ok(()) };
    if !crate::sync_core::safe_segment(device) || !crate::sync_core::safe_segment(chunk) {
        return Ok(());
    }
    let path = dir.join(DIR).join(DEVICES_DIR).join(device).join(format!("{chunk}.json"));
    if let Some(cache) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        cache.remove(&path);
    }
    match data {
        Some(value) => crate::profile::write_json(&path, value),
        None => match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        },
    }
}

/// The sessions' names now, by id.
fn session_names(dir: &Path) -> HashMap<String, String> {
    let manifest = crate::profile::read_json(&dir.join("sessions.json")).unwrap_or(Value::Null);
    manifest["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| Some((s["id"].as_str()?.to_string(), s["name"].as_str()?.trim().to_string())))
        .filter(|(_, name)| !name.is_empty())
        .collect()
}

/// The events folded into the lines read, oldest first. Later events about a line win, except
/// that it keeps the time it was first read.
pub fn fold(events: Vec<Event>, names: &HashMap<String, String>) -> Vec<HistoryLine> {
    // Index only UIDs. Slots keep the first insertion order for equal timestamps,
    // including a UID that was removed and then added again.
    let mut indices = HashMap::<&str, usize>::with_capacity(events.len());
    let mut winners: Vec<Option<(usize, u64)>> = Vec::with_capacity(events.len());
    for (i, event) in events.iter().enumerate() {
        if event.op == "delete" {
            if let Some(&slot) = indices.get(event.uid.as_str()) {
                winners[slot] = None;
            }
            continue;
        }
        let (Some(_), Some(mut ts)) = (&event.text, event.ts) else { continue };
        let slot = *indices.entry(&event.uid).or_insert_with(|| {
            winners.push(None);
            winners.len() - 1
        });
        if let Some((old, first)) = winners[slot] {
            if event.backfilled && !events[old].backfilled {
                continue;
            }
            ts = ts.min(first);
        }
        winners[slot] = Some((i, ts));
    }
    drop(indices);
    let mut events = events;
    let mut out = Vec::with_capacity(winners.iter().flatten().count());
    for (i, ts) in winners.into_iter().flatten() {
        let event = std::mem::take(&mut events[i]);
        let text = event.text.expect("winning event has text");
        let mut line = HistoryLine {
            uid: event.uid,
            ts,
            tz: event.tz.unwrap_or(0),
            chars: count_chars(&text),
            text,
            original_text: event.original_text,
            via: event.via.unwrap_or_default(),
            engine: event.engine,
            session: event.session.unwrap_or_default(),
            session_name: event.session_name.unwrap_or_default(),
            source: event.source,
            language: event.language,
            backfilled: event.backfilled,
            read_ms: 0,
            skipped: false,
        };
        if let Some(name) = names.get(&line.session) {
            line.session_name = name.clone();
        }
        if line.session_name.is_empty() {
            line.session_name = "Untitled".into();
        }
        out.push(line);
    }
    out.sort_by_key(|line| line.ts);
    out
}

type HistoryStamp = Vec<(PathBuf, u64, Option<std::time::SystemTime>)>;

fn history_stamp(dir: &Path) -> HistoryStamp {
    let mut paths = files(dir);
    paths.extend(device_chunks(dir).into_iter().map(|(_, path)| path));
    paths.push(dir.join("sessions.json"));
    paths
        .into_iter()
        .map(|path| {
            let meta = std::fs::metadata(&path).ok();
            let (len, modified) = meta.map_or((0, None), |m| (m.len(), m.modified().ok()));
            (path, len, modified)
        })
        .collect()
}

struct Folded {
    stamp: HistoryStamp,
    rules: Option<(u64, bool)>,
    lines: Arc<Vec<HistoryLine>>,
}
static FOLDED: Mutex<Option<Folded>> = Mutex::new(None);

/// Summary ignores credits. Stats and export share the same fold, replacing
/// just the credits if the rules change. Paths in the stamp include the profile.
fn lines_cached(dir: &Path, rules: Option<(u64, bool)>) -> Arc<Vec<HistoryLine>> {
    if !dir.join(DIR).join(BACKFILL_FILE).exists() {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = ensure_backfilled_locked(dir);
    }
    let before = history_stamp(dir);
    let cached = FOLDED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|entry| entry.stamp == before)
        .map(|entry| (entry.rules, Arc::clone(&entry.lines)));
    let mut lines = match cached {
        Some((old, lines)) if rules.is_none() || rules == old => return lines,
        Some((_, lines)) => (*lines).clone(),
        None => fold(events(dir), &session_names(dir)),
    };
    if let Some((ceiling, skip)) = rules {
        with_read_time(&mut lines, ceiling, skip);
    }
    let lines = Arc::new(lines);
    // An append during the fold must invalidate this result on the next read.
    *FOLDED.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Folded { stamp: before, rules, lines: Arc::clone(&lines) });
    lines
}

/// Folded history for summary queries, independent of reading-time rules.
pub fn lines(dir: &Path) -> Arc<Vec<HistoryLine>> {
    lines_cached(dir, None)
}

/// Copy the Log's lines into the history once, for installs from before it existed: every
/// session's `lines.json`, as `add` events marked `backfilled`. Notes are not reading; lines the
/// Log remembers deleting are gone from its file already. Trimmed or cleared lines are lost.
fn ensure_backfilled_locked(dir: &Path) -> Result<(), String> {
    let marker = dir.join(DIR).join(BACKFILL_FILE);
    if marker.exists() {
        return Ok(());
    }
    let manifest = crate::profile::read_json(&dir.join("sessions.json")).unwrap_or(Value::Null);
    let mut events = Vec::new();
    for session in manifest["sessions"].as_array().into_iter().flatten() {
        let Some(sid) = session["id"].as_str().filter(|s| crate::sync_core::safe_segment(s)) else { continue };
        let name = session["name"].as_str().map(str::to_string);
        let Some(file) = crate::profile::read_json(&dir.join("sessions").join(sid).join("lines.json")) else {
            continue;
        };
        for line in file["lines"].as_array().into_iter().flatten() {
            if line["source"] == json!("note") {
                continue;
            }
            let Some(text) = line["text"].as_str() else { continue };
            let Some(ts) = line["ts"].as_u64() else { continue };
            let uid = line["uid"]
                .as_str()
                .filter(|u| !u.is_empty())
                .map_or_else(|| crate::sync_core::derived_line_uid(sid, line), str::to_string);
            let event = Event {
                op: "add".into(),
                uid,
                at: ts,
                ts: Some(ts),
                text: Some(text.to_string()),
                original_text: line["originalText"].as_str().map(str::to_string),
                via: line["source"].as_str().map(str::to_string),
                engine: line["ocr"]["engine"].as_str().map(str::to_string),
                session: Some(sid.to_string()),
                session_name: name.clone(),
                backfilled: true,
                ..Default::default()
            };
            events.extend(tidy(event));
        }
    }
    events.sort_by_key(|e| e.ts);
    // Written whole and renamed into place: the file's presence is what says the backfill is done.
    let mut body = Vec::new();
    for event in &events {
        serde_json::to_writer(&mut body, event).map_err(|e| e.to_string())?;
        body.push(b'\n');
    }
    crate::profile::write_bytes(&marker, &body)
}

// --- Export -------------------------------------------------------------------------------------

/// What `reading_history_export` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Everything, as `{format, version, exportedAt, lines: [HistoryLine]}`.
    Json,
    /// One row per line, every field: for spreadsheets, scripts and other tools.
    Csv,
    /// exSTATic's lines CSV (`exSTATic_lines.csv`), which exSTATic and GSM import.
    ExstaticLines,
    /// exSTATic's stats CSV (`exSTATic_stats.csv`): per media and day, which names the media.
    ExstaticStats,
}

impl Format {
    pub fn parse(format: &str) -> Result<Self, String> {
        Ok(match format {
            "json" => Format::Json,
            "csv" => Format::Csv,
            "exstatic-lines" => Format::ExstaticLines,
            "exstatic-stats" => Format::ExstaticStats,
            other => return Err(format!("invalid: unknown export format {other}")),
        })
    }
}

/// `ms` (epoch) as local ISO 8601 with its offset, `tz` minutes east of UTC.
pub fn iso_local(ms: u64, tz: i32) -> String {
    let offset = time::UtcOffset::from_whole_seconds(tz * 60).unwrap_or(time::UtcOffset::UTC);
    let at = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH)
        .to_offset(offset);
    let (h, m) = (tz.abs() / 60, tz.abs() % 60);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{}{:02}:{:02}",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        at.millisecond(),
        if tz < 0 { '-' } else { '+' },
        h,
        m
    )
}

/// One CSV field, quoted when it must be (RFC 4180).
fn csv_field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn csv_row(fields: &[String]) -> String {
    let mut row = fields.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(",");
    row.push_str("\r\n");
    row
}

/// Our CSV's columns.
pub const CSV_HEADER: &[&str] = &[
    "uid",
    "timestamp",
    "time",
    "text",
    "chars",
    "session_id",
    "session_name",
    "via",
    "engine",
    "window",
    "app",
    "exe",
    "language",
    "original_text",
    "backfilled",
    "read_ms",
    "skipped",
];

fn csv(lines: &[HistoryLine]) -> String {
    let mut out = String::from("\u{feff}");
    out.push_str(&csv_row(&CSV_HEADER.iter().map(|h| (*h).to_string()).collect::<Vec<_>>()));
    for line in lines {
        let source = line.source.clone().unwrap_or_default();
        out.push_str(&csv_row(&[
            line.uid.clone(),
            line.ts.to_string(),
            iso_local(line.ts, line.tz),
            line.text.clone(),
            line.chars.to_string(),
            line.session.clone(),
            line.session_name.clone(),
            line.via.clone(),
            line.engine.clone().unwrap_or_default(),
            source.window.unwrap_or_default(),
            source.app.unwrap_or_default(),
            source.exe.unwrap_or_default(),
            line.language.clone().unwrap_or_default(),
            line.original_text.clone().unwrap_or_default(),
            if line.backfilled { "1".into() } else { String::new() },
            line.read_ms.to_string(),
            if line.skipped { "1".into() } else { String::new() },
        ]));
    }
    out
}

fn json_export(lines: &[HistoryLine]) -> Result<String, String> {
    serde_json::to_string_pretty(&json!({
        "format": "kimochi-reading-history",
        "version": 1,
        "exportedAt": now_ms(),
        "lines": lines,
    }))
    .map_err(|e| e.to_string())
}

/// `lines` in `format`.
/// `lines` in `format`, with days starting at `day_start_hour`.
pub fn render(lines: &[HistoryLine], format: Format, day_start_hour: i64) -> Result<String, String> {
    match format {
        Format::Json => json_export(lines),
        Format::Csv => Ok(csv(lines)),
        Format::ExstaticLines => Ok(exstatic_lines(lines)),
        Format::ExstaticStats => Ok(exstatic_stats(lines, day_start_hour)),
    }
}

// --- Reading time -------------------------------------------------------------------------------
//
// The rule every stat uses, as frontend/texthooker/lib/readingTime.ts explains it and implements it
// for the app; scripts/fixtures/reading-time.json holds the cases both are tested with. A line
// counts the time until the next, at most 2.5 x what a line its length takes at the session's
// slower pace (3 s a character before 5 lines are measured), between 2 s and the ceiling; three
// or more fast, long lines in a row were skipped; a day starts at 4 am.

const CAP_FACTOR: f64 = 2.5;
const CAP_FLOOR_MS: f64 = 2_000.0;
const FALLBACK_MS_PER_CHAR: f64 = 3_000.0;
const PACE_MIN_SAMPLES: usize = 5;
const PACE_MIN_CHARS: usize = 5;
const PACE_MIN_GAP_MS: u64 = 1_000;
const PACE_MAX_GAP_MS: u64 = 300_000;
const PACE_WINDOW: usize = 200;
const PACE_PERCENTILE: f64 = 0.25;
const SKIP_MIN_CHARS: usize = 12;
const SKIP_MAX_GAP_MS: u64 = 1_000;
const SKIP_MIN_RUN: usize = 3;
/// A reading day starts at this local hour.
pub const DAY_START_HOUR: i64 = 4;

/// A session's pace: characters a second of its recent measured lines, kept in a sorted sliding
/// window so `cap_ms` reads the 25th percentile in O(1) without allocating or re-sorting.
#[derive(Default)]
struct Pace {
    samples: std::collections::VecDeque<f64>,
    sorted: Vec<f64>,
}

impl Pace {
    fn learn(&mut self, chars: usize, gap_ms: u64) {
        if chars < PACE_MIN_CHARS || !(PACE_MIN_GAP_MS..=PACE_MAX_GAP_MS).contains(&gap_ms) {
            return;
        }
        if self.samples.len() == PACE_WINDOW {
            if let Some(old) = self.samples.pop_front() {
                let pos = self.sorted.binary_search_by(|x| x.total_cmp(&old)).expect("sample in pace window");
                self.sorted.remove(pos);
            }
        }
        let rate = chars as f64 / (gap_ms as f64 / 1000.0);
        self.samples.push_back(rate);
        let pos = self.sorted.partition_point(|x| x.total_cmp(&rate).is_lt());
        self.sorted.insert(pos, rate);
    }

    fn cap_ms(&self, chars: usize, ceiling_ms: u64) -> f64 {
        if chars == 0 {
            return 0.0;
        }
        let expected = if self.sorted.len() >= PACE_MIN_SAMPLES {
            let pace = self.sorted[(PACE_PERCENTILE * (self.sorted.len() - 1) as f64).floor() as usize];
            CAP_FACTOR * (chars as f64 / pace) * 1000.0
        } else {
            chars as f64 * FALLBACK_MS_PER_CHAR
        };
        expected.max(CAP_FLOOR_MS).min(ceiling_ms as f64)
    }
}

/// Which lines, `(ts, chars)` oldest first, were skipped.
fn skipped_lines(lines: &[(u64, usize)]) -> Vec<bool> {
    let mut skipped = vec![false; lines.len()];
    let mut start = 0;
    for i in 1..=lines.len() {
        let fast = i < lines.len()
            && lines[i].0.saturating_sub(lines[i - 1].0) < SKIP_MAX_GAP_MS
            && lines[i].1 >= SKIP_MIN_CHARS
            && lines[i - 1].1 >= SKIP_MIN_CHARS;
        if fast {
            continue;
        }
        if i - start >= SKIP_MIN_RUN {
            skipped[start..i].iter_mut().for_each(|s| *s = true);
        }
        start = i;
    }
    skipped
}

/// The time each line `(ts, chars, session)` (oldest first) counts, and whether it was skipped.
/// `skip_fast`: whether skipping counts nothing (`skipFastLines`).
pub fn credit(lines: &[(u64, usize, &str)], ceiling_ms: u64, skip_fast: bool) -> Vec<(u64, bool)> {
    let skipped = if skip_fast {
        skipped_lines(&lines.iter().map(|l| (l.0, l.1)).collect::<Vec<_>>())
    } else {
        vec![false; lines.len()]
    };
    let mut paces: HashMap<&str, Pace> = HashMap::new();
    (0..lines.len())
        .map(|i| {
            if skipped[i] {
                return (0, true);
            }
            let (ts, chars, session) = lines[i];
            let pace = paces.entry(session).or_default();
            let cap = pace.cap_ms(chars, ceiling_ms);
            let Some(next) = lines.get(i + 1) else { return (cap.round() as u64, false) };
            let gap = next.0.saturating_sub(ts);
            if !skipped[i + 1] {
                pace.learn(chars, gap);
            }
            ((gap as f64).min(cap).round() as u64, false)
        })
        .collect()
}

/// Fill in each line's `read_ms` and `skipped` by the rule above, with `ceiling_ms` the most one
/// line may count. `lines` must be oldest first.
pub fn with_read_time(lines: &mut [HistoryLine], ceiling_ms: u64, skip_fast: bool) {
    let timed: Vec<(u64, usize, &str)> = lines.iter().map(|l| (l.ts, l.chars, l.session.as_str())).collect();
    let credits = credit(&timed, ceiling_ms, skip_fast);
    for (line, (ms, skipped)) in lines.iter_mut().zip(credits) {
        line.read_ms = ms;
        line.skipped = skipped;
    }
}

#[inline]
fn reading_day_num(ms: u64, tz: i32, start_hour: i64) -> i64 {
    (ms as i64 + i64::from(tz) * 60_000 - start_hour * 3_600_000).max(0) / 86_400_000
}

fn format_day_num(day_num: i64) -> String {
    let date = time::OffsetDateTime::from_unix_timestamp(day_num * 86_400).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    format!("{:04}-{:02}-{:02}", date.year(), u8::from(date.month()), date.day())
}

/// The reading day of `ms` (epoch) read `tz` minutes east of UTC, `YYYY-MM-DD`: the local date
/// [`DAY_START_HOUR`] hours earlier.
pub fn reading_day(ms: u64, tz: i32, start_hour: i64) -> String {
    format_day_num(reading_day_num(ms, tz, start_hour))
}

/// Epoch ms as exSTATic's `time`: epoch seconds with a fraction.
fn epoch_seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// What exSTATic calls a media item: `uuid` (the session's id; Kimochi's are UUIDs),
/// `given_identifier` (what it was read from: the hooked game's executable, else the session's
/// name; exSTATic uses the texthooker's process path) and `name`.
fn exstatic_media(lines: &[HistoryLine]) -> HashMap<String, (String, String)> {
    let mut media: HashMap<String, (String, String)> = HashMap::new();
    for line in lines {
        let exe = line.source.as_ref().and_then(|s| s.exe.clone()).filter(|e| !e.trim().is_empty());
        let entry = media.entry(line.session.clone()).or_insert_with(|| (String::new(), line.session_name.clone()));
        if entry.0.is_empty() {
            if let Some(exe) = exe {
                entry.0 = exe;
            }
        }
    }
    for (identifier, name) in media.values_mut() {
        if identifier.is_empty() {
            *identifier = name.clone();
        }
    }
    media
}

fn exstatic_uuid(session: &str) -> String {
    if session.is_empty() {
        "kimochi".into()
    } else {
        session.to_string()
    }
}

/// exSTATic's lines CSV: `uuid,given_identifier,name,line,time` (its `data_extraction.ts`).
fn exstatic_lines(lines: &[HistoryLine]) -> String {
    let media = exstatic_media(lines);
    let mut out = String::from("\u{feff}");
    out.push_str(&csv_row(&["uuid", "given_identifier", "name", "line", "time"].map(String::from)));
    for line in lines {
        let (identifier, name) = media.get(&line.session).cloned().unwrap_or_default();
        out.push_str(&csv_row(&[
            exstatic_uuid(&line.session),
            identifier,
            name,
            line.text.clone(),
            epoch_seconds(line.ts),
        ]));
    }
    out
}

/// `ms` (epoch) as the local date it was read, `YYYY-MM-DD`.
/// exSTATic's stats CSV: per media and reading day ([`reading_day`]), `client,uuid,name,given_identifier,type,date,
/// chars_read,lines_read,time_read,read_speed` (`chars_read` by [`count_chars`], `time_read` in
/// seconds, `read_speed` characters per second), skipped lines left out. Importing it names the media
/// the lines CSV fills. `lines` need [`with_read_time`].
fn exstatic_stats(lines: &[HistoryLine], day_start_hour: i64) -> String {
    let media = exstatic_media(lines);
    // Characters, lines and ms per (local date, session), in the order first read.
    type Day = ((String, String), (usize, usize, u64));
    let mut days: Vec<Day> = Vec::new();
    let mut index: HashMap<(String, String), usize> = HashMap::new();
    for line in lines.iter().filter(|l| !l.skipped) {
        let key = (reading_day(line.ts, line.tz, day_start_hour), line.session.clone());
        let at = *index.entry(key.clone()).or_insert_with(|| {
            days.push((key, (0, 0, 0)));
            days.len() - 1
        });
        let day = &mut days[at].1;
        day.0 += line.chars;
        day.1 += 1;
        day.2 += line.read_ms;
    }
    let mut out = String::from("\u{feff}");
    out.push_str(&csv_row(
        &[
            "client",
            "uuid",
            "name",
            "given_identifier",
            "type",
            "date",
            "chars_read",
            "lines_read",
            "time_read",
            "read_speed",
        ]
        .map(String::from),
    ));
    for ((date, session), (chars, count, ms)) in days {
        let (identifier, name) = media.get(&session).cloned().unwrap_or_default();
        let seconds = ms as f64 / 1000.0;
        let speed = if seconds > 0.0 { (chars as f64 / seconds).to_string() } else { String::new() };
        out.push_str(&csv_row(&[
            "kimochi".into(),
            exstatic_uuid(&session),
            name,
            identifier,
            "vn".into(),
            date,
            chars.to_string(),
            count.to_string(),
            format!("{seconds}"),
            speed,
        ]));
    }
    out
}

// --- Stats --------------------------------------------------------------------------------------
//
// The Stats tab's numbers are worked out here, off the UI thread, by the same rule as the exports
// (`with_read_time`, `reading_day`): the tab gets small sums to add up, never the lines.

/// One session's reading on one reading day in one hour of the day.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bucket {
    pub day: String,
    pub session: String,
    /// The local hour (0–23) where the lines were read.
    pub hour: u8,
    pub chars: u64,
    /// Reading time credited, ms.
    pub ms: u64,
    pub lines: u32,
    /// The latest line's time, epoch ms.
    pub last: u64,
}

/// A line's zone: its own, or `local_tz` for a backfilled line from before the history kept
/// zones (0).
fn zone(line: &HistoryLine, local_tz: i32) -> i32 {
    if line.backfilled && line.tz == 0 {
        local_tz
    } else {
        line.tz
    }
}

/// `lines` (credited by [`with_read_time`]) summed by reading day, session and local hour, oldest
/// first; skipped lines count nothing. Also every session's name, `(id, name)`.
pub fn buckets(lines: &[HistoryLine], day_start: i64, local_tz: i32) -> (Vec<Bucket>, Vec<(String, String)>) {
    let mut sums: BTreeMap<(i64, &str, u8), Bucket> = BTreeMap::new();
    let mut names: BTreeMap<&str, &str> = BTreeMap::new();
    let mut last_day: Option<(i64, String)> = None;
    for line in lines {
        names.insert(line.session.as_str(), line.session_name.as_str());
        if line.skipped {
            continue;
        }
        let tz = zone(line, local_tz);
        let day_num = reading_day_num(line.ts, tz, day_start);
        let hour = (((line.ts as i64 + i64::from(tz) * 60_000).rem_euclid(86_400_000)) / 3_600_000) as u8;
        let bucket = sums.entry((day_num, line.session.as_str(), hour)).or_insert_with(|| {
            let day = match &last_day {
                Some((n, s)) if *n == day_num => s.clone(),
                _ => {
                    let s = format_day_num(day_num);
                    last_day = Some((day_num, s.clone()));
                    s
                }
            };
            Bucket { day, session: line.session.clone(), hour, chars: 0, ms: 0, lines: 0, last: 0 }
        });
        bucket.chars += line.chars as u64;
        bucket.ms += line.read_ms;
        bucket.lines += 1;
        bucket.last = bucket.last.max(line.ts);
    }
    (sums.into_values().collect(), names.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
}

/// Whether `c` is a kanji (the Han script: the CJK ideograph blocks, 々 and 〇).
fn is_kanji(c: char) -> bool {
    matches!(c as u32,
        0x3005 | 0x3007 | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3134F)
}

/// The kanji read by `sessions` (all when None) from reading day `since` (all time when None)
/// through reading day `until` (to the end when None): how many different ones, how many of those
/// were never read before `since`, and the `limit` most read.
#[allow(clippy::too_many_arguments)]
pub fn kanji(
    lines: &[HistoryLine],
    sessions: Option<&[String]>,
    since: Option<&str>,
    until: Option<&str>,
    day_start: i64,
    local_tz: i32,
    limit: usize,
) -> Value {
    let wanted: Option<std::collections::HashSet<&str>> = sessions.map(|s| s.iter().map(String::as_str).collect());
    let mut counts: HashMap<char, u64> = HashMap::new();
    let mut before: std::collections::HashSet<char> = std::collections::HashSet::new();
    let mut last_day: Option<(i64, String)> = None;
    let need_day = since.is_some() || until.is_some();
    for line in lines {
        if line.skipped || wanted.as_ref().is_some_and(|w| !w.contains(line.session.as_str())) {
            continue;
        }
        let earlier = if need_day {
            let day_num = reading_day_num(line.ts, zone(line, local_tz), day_start);
            let day: &str = match &last_day {
                Some((n, s)) if *n == day_num => s.as_str(),
                _ => {
                    last_day = Some((day_num, format_day_num(day_num)));
                    last_day.as_ref().unwrap().1.as_str()
                }
            };
            if until.is_some_and(|until| day > until) {
                continue;
            }
            since.is_some_and(|since| day < since)
        } else {
            false
        };
        for c in line.text.chars().filter(|&c| is_kanji(c)) {
            if earlier {
                before.insert(c);
            } else {
                *counts.entry(c).or_default() += 1;
            }
        }
    }
    let fresh = counts.keys().filter(|c| !before.contains(c)).count();
    let mut top: Vec<(char, u64)> = counts.iter().map(|(&c, &n)| (c, n)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    top.truncate(limit);
    json!({
        "distinct": counts.len(),
        "fresh": fresh,
        "top": top.iter().map(|(c, n)| json!({"kanji": c.to_string(), "count": n, "fresh": !before.contains(c)})).collect::<Vec<_>>(),
    })
}

pub(crate) fn credited_lines(dir: &Path, ceiling_ms: u64, skip_fast: bool) -> Arc<Vec<HistoryLine>> {
    lines_cached(dir, Some((ceiling_ms, skip_fast)))
}

/// The Stats tab's settings (Settings → Log) and this computer's zone, minutes east of UTC.
pub(crate) fn stats_rules(
    idle_sec: Option<u64>,
    skip_fast: Option<bool>,
    day_start_hour: Option<u8>,
) -> (u64, bool, i64) {
    (
        idle_sec.unwrap_or(DEFAULT_IDLE_SEC).clamp(10, 3600) * 1000,
        skip_fast.unwrap_or(true),
        day_start_hour.map_or(DAY_START_HOUR, |h| i64::from(h.min(12))),
    )
}

// --- Commands -----------------------------------------------------------------------------------

fn profile_dir() -> Result<PathBuf, String> {
    crate::account::active_profile_dir().ok_or_else(|| "unavailable: no profile is open".to_string())
}

/// The Log's lines read, for the history (frontend/texthooker/core/history.ts).
#[tauri::command]
pub async fn reading_history_append(events: Vec<Event>) -> Result<usize, String> {
    let dir = profile_dir()?;
    tauri::async_runtime::spawn_blocking(move || append(&dir, events)).await.map_err(|e| e.to_string())?
}

/// What the export can say before it is made: how many lines, from when to when.
#[tauri::command]
pub async fn reading_history_summary() -> Result<Value, String> {
    let dir = profile_dir()?;
    tauri::async_runtime::spawn_blocking(move || {
        let lines = lines(&dir);
        json!({
            "lines": lines.len(),
            "chars": lines.iter().map(|l| l.chars).sum::<usize>(),
            "first": lines.first().map(|l| l.ts),
            "last": lines.last().map(|l| l.ts),
        })
    })
    .await
    .map_err(|e| e.to_string())
}

/// The idle limit when none is given: the Log's AFK threshold's default.
const DEFAULT_IDLE_SEC: u64 = 300;

/// `dir`'s history as `format`, with reading time counted up to `idle_sec` per line.
/// What the person chose for the reading stats (Settings → Log): the most one line may count, in
/// seconds; whether skipping counts nothing; the hour a day starts.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rules {
    pub idle_sec: Option<u64>,
    pub skip_fast: Option<bool>,
    pub day_start_hour: Option<u8>,
}

pub fn export(dir: &Path, format: Format, rules: Rules) -> Result<(usize, String), String> {
    let ceiling_ms = rules.idle_sec.unwrap_or(DEFAULT_IDLE_SEC).clamp(10, 3600) * 1000;
    let lines = credited_lines(dir, ceiling_ms, rules.skip_fast.unwrap_or(true));
    let day_start = rules.day_start_hour.map_or(DAY_START_HOUR, |h| i64::from(h.min(12)));
    Ok((lines.len(), render(&lines, format, day_start)?))
}

/// Write the history to `path` as `format` (`json`, `csv`, `exstatic-lines`, `exstatic-stats`),
/// counting at most `idleSec` (the AFK threshold) of reading time per line. Returns the lines
/// written.
#[tauri::command]
pub async fn reading_history_export(
    path: String,
    format: String,
    idle_sec: Option<u64>,
    skip_fast_lines: Option<bool>,
    day_start_hour: Option<u8>,
) -> Result<usize, String> {
    let format = Format::parse(&format)?;
    let dir = profile_dir()?;
    tauri::async_runtime::spawn_blocking(move || {
        let rules = Rules { idle_sec, skip_fast: skip_fast_lines, day_start_hour };
        let (count, body) = export(&dir, format, rules)?;
        std::fs::write(&path, body).map_err(|e| format!("Could not write {path}: {e}"))?;
        Ok(count)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The Stats tab's reading, summed by reading day, session and local hour (see [`buckets`]), with
/// every session's name: `{sessions: [{id, name}], buckets: [Bucket]}`. `tz` is this computer's
/// zone, for lines from before the history kept zones.
#[tauri::command]
pub async fn reading_history_stats(
    idle_sec: Option<u64>,
    skip_fast_lines: Option<bool>,
    day_start_hour: Option<u8>,
    tz: Option<i32>,
) -> Result<Value, String> {
    let dir = profile_dir()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (ceiling_ms, skip_fast, day_start) = stats_rules(idle_sec, skip_fast_lines, day_start_hour);
        let (buckets, names) =
            crate::stats_store::all_buckets(&dir, (ceiling_ms, skip_fast, day_start), tz.unwrap_or(0));
        json!({
            "sessions": names.into_iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
            "buckets": buckets,
        })
    })
    .await
    .map_err(|e| e.to_string())
}

/// The kanji the Stats tab shows (see [`kanji`]): of `sessions` (all when absent), from reading day
/// `since` (all time when absent) through `until` (to the end when absent), the `limit` (default
/// 60) most read.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn reading_history_kanji(
    sessions: Option<Vec<String>>,
    since: Option<String>,
    until: Option<String>,
    limit: Option<usize>,
    idle_sec: Option<u64>,
    skip_fast_lines: Option<bool>,
    day_start_hour: Option<u8>,
    tz: Option<i32>,
) -> Result<Value, String> {
    let dir = profile_dir()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (ceiling_ms, skip_fast, day_start) = stats_rules(idle_sec, skip_fast_lines, day_start_hour);
        let lines = credited_lines(&dir, ceiling_ms, skip_fast);
        let limit = limit.unwrap_or(60).min(500);
        kanji(&lines, sessions.as_deref(), since.as_deref(), until.as_deref(), day_start, tz.unwrap_or(0), limit)
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kimochi-reading-history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn add(uid: &str, ts: u64, text: &str) -> Event {
        Event {
            op: "add".into(),
            uid: uid.into(),
            at: ts,
            ts: Some(ts),
            text: Some(text.into()),
            via: Some("hook".into()),
            session: Some("s1".into()),
            session_name: Some("Game".into()),
            source: Some(Source { window: Some("ゲーム".into()), app: None, exe: Some("game.exe".into()) }),
            language: Some("ja".into()),
            tz: Some(540),
            ..Default::default()
        }
    }

    #[test]
    fn characters_are_counted_as_gsm_and_exstatic_count_them() {
        // The cases where the trackers are compared (Rubi's docs/ocr-history.md).
        for (text, count) in [
            ("「わたしは、見守る。」", 7),
            ("ABC abc!", 6),
            ("……", 0),
            ("♪", 0),
            ("！", 0),
            ("～", 0),
            ("ー", 1),
            ("１２３", 3),
            ("・", 0),
            ("〜", 0),
            ("😀", 0),
            ("𠮟る", 2),
            ("○○さん", 2),
            ("行こう\n明日", 5),
            ("ＡＢＣ１２３ abc!", 9),
        ] {
            assert_eq!(count_chars(text), count, "{text}");
        }
    }

    #[test]
    fn stats_sum_by_day_session_and_hour_and_skip_nothing_twice() {
        // 2026-03-01 10:00 UTC is 19:00 in Tokyo (tz 540).
        let base = 1_772_359_200_000;
        let mut other = add("c", base + 3_600_000, "三行目です");
        other.session = Some("s2".into());
        other.session_name = Some("Other".into());
        let mut lines = fold(vec![add("a", base, "一行目"), add("b", base + 10_000, "二行目"), other], &HashMap::new());
        with_read_time(&mut lines, 300_000, true);
        let (buckets, names) = buckets(&lines, 4, 0);
        assert_eq!(names, vec![("s1".into(), "Game".into()), ("s2".into(), "Other".into())]);
        assert_eq!(buckets.len(), 2);
        assert_eq!(
            (buckets[0].day.as_str(), buckets[0].hour, buckets[0].lines, buckets[0].chars),
            ("2026-03-01", 19, 2, 6)
        );
        assert_eq!(buckets[0].ms, lines[0].read_ms + lines[1].read_ms);
        assert_eq!((buckets[1].session.as_str(), buckets[1].hour), ("s2", 20));
    }

    #[test]
    fn a_session_read_across_the_day_start_counts_on_each_day_by_its_lines() {
        // 03:50 and 04:10 local (UTC+9) on 2 March: the day starts at 04:00, so the first line
        // belongs to 1 March and the second to 2 March, though both are one sitting of one game.
        let midnight = 1_772_377_200_000; // 2026-03-02 00:00 at UTC+9, the zone `add` gives
        let at = |h: u64, m: u64| midnight + (h * 60 + m) * 60_000;
        let mut lines = fold(vec![add("a", at(3, 50), "夜更け"), add("b", at(4, 10), "朝になった")], &HashMap::new());
        with_read_time(&mut lines, 300_000, true);
        let (by_day, _) = buckets(&lines, 4, 0);
        let days: Vec<(&str, u8, u64)> = by_day.iter().map(|b| (b.day.as_str(), b.hour, b.chars)).collect();
        assert_eq!(days, [("2026-03-01", 3, 3), ("2026-03-02", 4, 5)]);
        // With the day starting at midnight both are 2 March.
        let (at_midnight, _) = buckets(&lines, 0, 0);
        assert!(at_midnight.iter().all(|b| b.day == "2026-03-02"));
    }

    #[test]
    fn kanji_are_counted_with_the_ones_new_since_a_day() {
        let day = 86_400_000;
        let base = 1_772_359_200_000;
        let mut lines = fold(vec![add("a", base, "日本語"), add("b", base + day, "日本の夏々")], &HashMap::new());
        with_read_time(&mut lines, 300_000, true);
        let all = kanji(&lines, None, None, None, 4, 0, 60);
        assert_eq!(all["distinct"], 5);
        assert_eq!(all["top"][0], json!({"kanji": "日", "count": 2, "fresh": true}));
        let recent = kanji(&lines, None, Some("2026-03-02"), None, 4, 0, 60);
        assert_eq!(recent["distinct"], 4);
        assert_eq!(recent["fresh"], 2);
        // One day: the later day's lines are left out, the earlier ones still say what is new.
        let first = kanji(&lines, None, Some("2026-03-01"), Some("2026-03-01"), 4, 0, 60);
        assert_eq!(first["distinct"], 3);
        assert_eq!(first["top"][0], json!({"kanji": "日", "count": 1, "fresh": true}));
        let second = kanji(&lines, None, Some("2026-03-02"), Some("2026-03-02"), 4, 0, 60);
        assert_eq!((second["distinct"].clone(), second["fresh"].clone()), (json!(4), json!(2)));
        assert_eq!(kanji(&lines, Some(&["none".to_string()]), None, None, 4, 0, 60)["distinct"], 0);
    }

    #[test]
    fn folding_preserves_ties_and_resets_the_timestamp_after_deletion() {
        let events = vec![
            add("a", 1, "deleted"),
            Event { backfilled: true, ..add("b", 3, "old") },
            Event { op: "delete".into(), uid: "a".into(), ..Default::default() },
            add("a", 3, "live"),
            Event { backfilled: true, ..add("a", 2, "ignore this older backfill") },
            Event { op: "edit".into(), ..add("b", 4, "new") },
            Event { op: "entry".into(), uid: "b".into(), ts: Some(2), ..Default::default() },
        ];
        let result = fold(events, &HashMap::new());
        assert_eq!(
            result.iter().map(|l| (l.text.as_str(), l.ts, l.backfilled)).collect::<Vec<_>>(),
            [("live", 3, false), ("new", 3, false)]
        );
    }

    #[test]
    fn pace_matches_sorting_after_old_samples_expire() {
        let mut pace = Pace::default();
        let mut samples = Vec::new();
        for i in 0..3 * PACE_WINDOW {
            let chars = 5 + i % 31;
            pace.learn(chars, 10_000);
            samples.push(chars as f64 / 10.0);
            let mut recent = samples[samples.len().saturating_sub(PACE_WINDOW)..].to_vec();
            recent.sort_by(f64::total_cmp);
            assert_eq!(pace.sorted, recent);
        }
    }

    #[test]
    fn credits_follow_the_rules_and_new_lines_without_changing_earlier_results() {
        let dir = temp("credits");
        append(&dir, vec![add("a", 1, "一二三四五")]).unwrap();
        let first = credited_lines(&dir, 10_000, false);
        assert_eq!(first[0].read_ms, 10_000);
        assert_eq!(credited_lines(&dir, 20_000, false)[0].read_ms, 15_000);
        append(&dir, vec![add("b", 5_001, "六")]).unwrap();
        let next = credited_lines(&dir, 20_000, false);
        assert_eq!(next.len(), 2);
        assert_eq!(next[0].read_ms, 5_000);
        assert_eq!(first[0].read_ms, 10_000);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn character_fast_paths_match_unicode_categories() {
        for c in (0..=0x10ffff).filter_map(char::from_u32) {
            assert_eq!(count_chars(c.encode_utf8(&mut [0; 4])), usize::from(is_read_char_slow(c)), "{c:?}");
        }
    }

    #[test]
    fn chunks_reuse_data_until_the_file_changes() {
        let dir = temp("reuse");
        let mut cache = ChunkCache::default();
        append(&dir, vec![add("a", 1, "春")]).unwrap();
        write_synced(&dir, "other/part", Some(&json!({"events":[]}))).unwrap();
        let first = sync_records(&dir, "me", &mut cache);
        let second = sync_records(&dir, "me", &mut cache);
        assert_eq!(first.len(), 2);
        for (a, b) in first.iter().zip(&second) {
            assert!(Arc::ptr_eq(&a.2, &b.2));
            assert_eq!(a.1, crate::sync_core::hash(&b.2));
        }
        append(&dir, vec![add("b", 2, "夏")]).unwrap();
        write_synced(&dir, "other/part", None).unwrap();
        let third = sync_records(&dir, "me", &mut cache);
        assert_eq!(third.len(), 1);
        assert_ne!(first[0].1, third[0].1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lines_are_appended_kept_apart_from_the_log_and_folded_by_uid() {
        let dir = temp("append");
        // A Log line limit or clear does not reach this folder; only events do.
        let kept = append(
            &dir,
            vec![
                add("a", 1_000, "わたしは"),
                add("b", 2_000, "沈みゆく地球を。"),
                Event {
                    op: "edit".into(),
                    uid: "a".into(),
                    at: 3_000,
                    ts: Some(1_000),
                    text: Some("わたしは見守る。".into()),
                    original_text: Some("わたしは".into()),
                    ..add("a", 1_000, "")
                },
                add("c", 4_000, "誤読"),
                Event { op: "delete".into(), uid: "c".into(), at: 5_000, ..Default::default() },
                add("d", 6_000, "   "),
                Event { op: "bogus".into(), ..add("e", 7_000, "x") },
            ],
        )
        .unwrap();
        assert_eq!(kept, 5, "blank lines and unknown ops are not stored");
        let lines = lines(&dir);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["わたしは見守る。", "沈みゆく地球を。"]);
        assert_eq!(lines[0].ts, 1_000, "an edit keeps when it was read");
        assert_eq!(lines[0].original_text.as_deref(), Some("わたしは"));
        assert_eq!(lines[0].chars, 7);
        assert_eq!(lines[0].source.as_ref().unwrap().exe.as_deref(), Some("game.exe"));
        // Stored a line per event, in a file per month of the event.
        let raw = std::fs::read_to_string(dir.join(DIR).join("1970-01.jsonl")).unwrap();
        assert_eq!(raw.lines().count(), 5);
        // A torn last write is passed over.
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join(DIR).join("1970-01.jsonl"))
            .unwrap()
            .write_all(b"{\"op\":\"add")
            .unwrap();
        assert_eq!(super::lines(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_log_lines_are_backfilled_once() {
        let dir = temp("backfill");
        std::fs::create_dir_all(dir.join("sessions/s1")).unwrap();
        std::fs::create_dir_all(dir.join("sessions/s2")).unwrap();
        std::fs::write(
            dir.join("sessions.json"),
            r#"{"version":1,"activeId":"s1","sessions":[{"id":"s1","name":"Steins;Gate"},{"id":"s2","name":"Old"},{"id":"../x","name":"Bad"}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("sessions/s1/lines.json"),
            r#"{"version":1,"lines":[
                {"id":1,"uid":"u1","text":"スキャン","source":"ocr","ts":10,"ocr":{"engine":"meiki"}},
                {"id":2,"uid":"n1","text":"my note","source":"note","ts":20},
                {"id":3,"text":"古い行","source":"hook","ts":30}
            ],"deleted":[{"uid":"gone","at":5}]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("sessions/s2/lines.json"),
            r#"{"version":1,"lines":[{"id":1,"uid":"u2","text":"二","source":"clipboard","ts":15}]}"#,
        )
        .unwrap();
        // The live record of a line also in the Log wins over the backfill's copy.
        append(&dir, vec![Event { session: Some("s1".into()), ..add("u1", 10, "スキャン") }]).unwrap();
        let lines = lines(&dir);
        let summary: Vec<(&str, &str, bool)> =
            lines.iter().map(|l| (l.text.as_str(), l.session_name.as_str(), l.backfilled)).collect();
        assert_eq!(summary, [("スキャン", "Steins;Gate", false), ("二", "Old", true), ("古い行", "Steins;Gate", true)]);
        let derived = crate::sync_core::derived_line_uid("s1", &json!({"id":3,"ts":30,"text":"古い行"}));
        assert_eq!(lines[2].uid, derived, "lines without a uid get the one Sync derives");
        assert_eq!(lines[0].via, "hook", "the live record");
        // Once: a line cleared from the Log afterwards stays in the history, and is not copied twice.
        std::fs::write(dir.join("sessions/s2/lines.json"), r#"{"version":1,"lines":[]}"#).unwrap();
        append(&dir, vec![]).unwrap();
        assert_eq!(super::lines(&dir).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_profile_without_a_log_backfills_nothing() {
        let dir = temp("empty");
        assert!(lines(&dir).is_empty());
        assert!(dir.join(DIR).join(BACKFILL_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_session_exports_under_its_new_name() {
        let dir = temp("rename");
        append(&dir, vec![add("a", 1_000, "一")]).unwrap();
        std::fs::write(
            dir.join("sessions.json"),
            r#"{"version":1,"activeId":"s1","sessions":[{"id":"s1","name":"Renamed"}]}"#,
        )
        .unwrap();
        assert_eq!(lines(&dir)[0].session_name, "Renamed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reading_time_follows_the_rule_the_app_uses() {
        // The cases the app's own rule (frontend/texthooker/lib/readingTime.ts) is tested with.
        let fixture: Value = serde_json::from_str(include_str!("../../scripts/fixtures/reading-time.json")).unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let lines: Vec<(u64, usize, &str)> = case["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| {
                    (l["ts"].as_u64().unwrap(), l["chars"].as_u64().unwrap() as usize, l["session"].as_str().unwrap())
                })
                .collect();
            let expected: Vec<(u64, bool)> = case["credits"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| (c["ms"].as_u64().unwrap(), c["skipped"].as_bool().unwrap()))
                .collect();
            let skip_fast = case["skipFast"].as_bool().unwrap_or(true);
            assert_eq!(credit(&lines, case["ceilingMs"].as_u64().unwrap(), skip_fast), expected, "{}", case["name"]);
        }
        for day in fixture["days"].as_array().unwrap() {
            let (ts, tz) = (day["ts"].as_u64().unwrap(), day["tz"].as_i64().unwrap() as i32);
            let start = day["startHour"].as_i64().unwrap_or(DAY_START_HOUR);
            assert_eq!(reading_day(ts, tz, start), day["day"].as_str().unwrap(), "{}", day["why"]);
        }
    }

    #[test]
    fn times_are_local_where_they_were_read() {
        assert_eq!(iso_local(0, 540), "1970-01-01T09:00:00.000+09:00");
        assert_eq!(iso_local(1_500, -330), "1969-12-31T18:30:01.500-05:30");
        assert_eq!(reading_day(15 * 3600 * 1000, 540, 4), "1970-01-01", "00:00 in Tokyo is the day before");
        assert_eq!(reading_day(20 * 3600 * 1000, 540, 4), "1970-01-02");
    }

    #[test]
    fn sync_chunks_are_small_and_only_the_last_of_an_hour_grows() {
        let hour = 3_600_000;
        let events: Vec<Event> = (0..120).map(|i| add(&format!("u{i}"), hour + i, "一")).collect();
        let sizes: Vec<(String, usize)> = chunks("", &events).into_iter().map(|(name, e)| (name, e.len())).collect();
        assert_eq!(
            sizes,
            [("1970010101.0".to_string(), 50), ("1970010101.1".to_string(), 50), ("1970010101.2".to_string(), 20)]
        );
        let mut more = events.clone();
        more.push(add("late", hour + 500, "二"));
        more.push(add("next", 2 * hour, "三"));
        let after = chunks("", &more);
        assert_eq!(after[..2], chunks("", &events)[..2], "full chunks never change");
        assert_eq!(after[2].1.len(), 21);
        assert_eq!(after[3].0, "1970010102.0");
        // Long lines fill a chunk by size before count.
        let long: Vec<Event> = (0..20).map(|i| add(&format!("l{i}"), hour, &"あ".repeat(TEXT_LIMIT))).collect();
        let pieces = chunks("b", &long);
        assert!(pieces.len() > 1 && pieces[0].0.starts_with("b1970010101."));
        assert!(pieces.iter().all(|(_, e)| serde_json::to_string(e).unwrap().len() <= CHUNK_BYTES));
    }

    #[test]
    fn another_computers_chunks_fold_in_and_never_go_back_as_ours() {
        let dir = temp("devices");
        append(&dir, vec![add("a", 1_000, "一")]).unwrap();
        let theirs = json!({ "events": [add("b", 2_000, "二"), Event { op: "delete".into(), uid: "a".into(), at: 3_000, ..Default::default() }] });
        write_synced(&dir, "other/1970010100.0", Some(&theirs)).unwrap();
        write_synced(&dir, "../evil/x", Some(&theirs)).unwrap();
        assert!(!dir.join(DIR).join("evil").exists());
        assert_eq!(lines(&dir).iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["二"]);
        let ids: Vec<String> =
            sync_records(&dir, "me", &mut ChunkCache::default()).into_iter().map(|(id, _, _)| id).collect();
        assert_eq!(ids, ["me/1970010100.0", "other/1970010100.0"]);
        write_synced(&dir, "other/1970010100.0", None).unwrap();
        assert_eq!(lines(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn exported(format: Format) -> String {
        let names = HashMap::new();
        let mut lines = fold(
            vec![
                add("a", 1_731_650_000_123, "「わたしは、見守る。」"),
                add("b", 1_731_650_010_123, "彼は\"そう\"言った, 本当に"),
                Event {
                    session: Some("s2".into()),
                    session_name: Some("Book".into()),
                    source: None,
                    ..add("c", 1_731_740_000_000, "本")
                },
            ],
            &names,
        );
        with_read_time(&mut lines, 60_000, true);
        render(&lines, format, DAY_START_HOUR).unwrap()
    }

    #[test]
    fn the_exstatic_lines_csv_is_what_exstatic_and_gsm_import() {
        let csv = exported(Format::ExstaticLines);
        let rows: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
        assert_eq!(rows[0], "uuid,given_identifier,name,line,time");
        assert_eq!(rows[1], "s1,game.exe,Game,「わたしは、見守る。」,1731650000.123");
        assert_eq!(rows[2], r#"s1,game.exe,Game,"彼は""そう""言った, 本当に",1731650010.123"#);
        assert_eq!(rows[3], "s2,Book,Book,本,1731740000.000", "no game: the session names it");
        assert!(csv.starts_with('\u{feff}'), "a BOM, as exSTATic writes");
    }

    #[test]
    fn the_exstatic_stats_csv_totals_each_media_by_local_day() {
        let csv = exported(Format::ExstaticStats);
        let rows: Vec<&str> = csv.trim_start_matches('\u{feff}').split("\r\n").collect();
        assert_eq!(rows[0], "client,uuid,name,given_identifier,type,date,chars_read,lines_read,time_read,read_speed");
        // 7 + 10 characters; 10 s to the next line, then a break: the line's 30 s (3 s a character).
        assert_eq!(rows[1], "kimochi,s1,Game,game.exe,vn,2024-11-15,17,2,40,0.425");
        assert_eq!(rows[2], "kimochi,s2,Book,Book,vn,2024-11-16,1,1,3,0.3333333333333333");
    }

    #[test]
    fn the_full_exports_carry_every_field() {
        let csv = exported(Format::Csv);
        let mut rows = csv.trim_start_matches('\u{feff}').split("\r\n");
        assert_eq!(rows.next().unwrap(), CSV_HEADER.join(","));
        assert_eq!(
            rows.next().unwrap(),
            "a,1731650000123,2024-11-15T14:53:20.123+09:00,「わたしは、見守る。」,7,s1,Game,hook,,ゲーム,,game.exe,ja,,,10000,"
        );
        let json: Value = serde_json::from_str(&exported(Format::Json)).unwrap();
        assert_eq!(json["format"], "kimochi-reading-history");
        assert_eq!(json["lines"][0]["text"], "「わたしは、見守る。」");
        assert_eq!(json["lines"][0]["source"]["exe"], "game.exe");
        assert_eq!(json["lines"][0]["readMs"], 10_000);
        assert_eq!(json["lines"].as_array().unwrap().len(), 3);
        assert!(Format::parse("xml").is_err());
    }
}
