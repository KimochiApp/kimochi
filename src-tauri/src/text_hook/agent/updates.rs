//! Newer Agent scripts, straight from upstream (https://github.com/0xDC00/scripts) between
//! releases of Kimochi: games are patched and their scripts fixed more often than Kimochi ships.
//!
//! A check asks GitHub for the newest commit. An update downloads that commit's archive, indexes
//! it here as `scripts/agent-scripts-package.mjs` does for the pinned one, and refuses it unless
//! it is that commit's, whole (each file's CRC) and still looks like the collection
//! ([`validate`]). It is unpacked beside the collection in use and renamed into place, and only
//! then is its index written, atomically: that file is what puts the update in use, so an update
//! that stops halfway changes nothing. A game already hooked keeps the scripts it started with.
//!
//! ```text
//! <app local data>/texthook/
//!   agent-scripts-<commit>/      a collection (`scripts.rs`)
//!   agent-scripts-update.json    the update's index: absent, the pinned scripts are in use
//! ```
//!
//! The pinned scripts come back by themselves when the update cannot be read or is not whole, and
//! once a Kimochi release pins scripts at least as new.
//!
//! With `textHookerAgentScriptsAutoUpdate` on (the default), a release build checks shortly after
//! launch and every six hours, and applies what it finds. Off, nothing is asked of GitHub until
//! the reader presses Check for updates.
use super::index::{self, Archive, Index, Script};
use super::scripts;
use crate::text_hook::store::{Fetch, HttpFetch};
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{Emitter, Manager};

const REPOSITORY: &str = "0xDC00/scripts";
const INDEX_FILE: &str = "agent-scripts-update.json";
const EVENT: &str = "agent-scripts-status";
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(25);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// The most the collection may unpack to (it is about 4 MB).
const MAX_UNPACKED: u64 = 64 * 1024 * 1024;
/// The runtime Kimochi injects, and the libraries emulator scripts need.
const REQUIRED: &[&str] = &["libLoader.js", "libYuzu.js", "libPPSSPP.js", "libPCSX2.js", "libVita3k.js", "LICENSE"];

// ------------------------------------------------------------------------------- indexing

fn regex(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("a valid pattern"))
}
macro_rules! re {
    ($pattern:expr) => {{
        static CELL: OnceLock<Regex> = OnceLock::new();
        regex(&CELL, $pattern)
    }};
}

fn is_commit(commit: &str) -> bool {
    commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// GitHub's dates, all UTC in one format, so that they compare as text.
fn is_date(date: &str) -> bool {
    re!(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$").is_match(date)
}

fn archive_urls(commit: &str) -> Vec<String> {
    vec![
        format!("https://codeload.github.com/{REPOSITORY}/zip/{commit}"),
        format!("https://api.github.com/repos/{REPOSITORY}/zipball/{commit}"),
    ]
}

fn normalise_id(id: &str) -> String {
    id.to_uppercase().chars().filter(char::is_ascii_alphanumeric).collect()
}

/// What the index says about one game script, or `None` for a file that is not one: `scriptEntry`
/// of `scripts/agent-scripts-package.mjs`.
fn script_entry(name: &str, source: &str) -> Option<Script> {
    if name.contains('/') || !name.ends_with(".js") || name.to_ascii_lowercase().starts_with("lib") {
        return None;
    }
    let platform = match name.split('_').next()? {
        "NS" => "switch",
        "PSP" => "psp",
        "PS2" => "ps2",
        "PS3" => "ps3",
        "PSVita" => "vita",
        "3DS" => "3ds",
        "PC" => "pc",
        "PC98" => "pc98",
        "Android" => "android",
        _ => return None,
    };
    let block = re!(r"(?s)//\s*==UserScript==(.*?)//\s*==/UserScript==").captures(source)?.get(1)?.as_str();
    let value = |key: &str| {
        block.lines().find_map(|line| {
            let found = re!(r"^\s*//\s*@([0-9A-Za-z_]+)\s*(.*?)\s*$").captures(line)?;
            (&found[1] == key).then(|| found[2].to_string())
        })
    };
    let header_name = value("name")?;
    let mut ids = BTreeSet::new();
    // `[0100A3A00CC7E000] CLANNAD`, `[PCSG00291] Amagami`: the id in the name...
    let bracketed = re!(r"^\s*\[([^\]]+)\]\s*").captures(&header_name);
    if let Some(found) = &bracketed {
        for id in found[1].split(|c: char| c == ',' || c == '/' || c.is_whitespace()) {
            // Multi-disc PSP serials such as ULJM06302-3 name both discs.
            let discs = re!(r"(?i)^([A-Z]{4}[0-9]{4})([0-9])-([0-9])$").captures(id);
            match discs.filter(|d| d[2] <= d[3]) {
                Some(d) => {
                    let (first, last) = (d[2].parse::<u8>().ok()?, d[3].parse::<u8>().ok()?);
                    ids.extend((first..=last).map(|disc| normalise_id(&format!("{}{disc}", &d[1]))));
                }
                None if id.bytes().any(|b| b.is_ascii_digit()) => {
                    ids.insert(normalise_id(id));
                }
                None => {}
            }
        }
    }
    // ...and in the file name (`NS_<title id>_…`, `PS2_SLPM65732_…`).
    let second = name.split('_').nth(1).unwrap_or_default();
    if (platform == "switch" && re!(r"(?i)^[0-9A-F]{16}$").is_match(second))
        || re!(r"(?i)^[A-Z]{4}[0-9]{5}$").is_match(second)
    {
        ids.insert(second.to_uppercase());
    }
    let mut steam: Vec<u64> = Vec::new();
    for found in re!(r"store\.steampowered\.com/app/([0-9]+)").captures_iter(block) {
        if let Ok(id) = found[1].parse() {
            if !steam.contains(&id) {
                steam.push(id);
            }
        }
    }
    let title = header_name[bracketed.as_ref().map_or(0, |b| b[0].len())..].trim();
    let ends = |suffixes: &[&str]| {
        let stem = name.trim_end_matches(".js").to_ascii_uppercase();
        suffixes.iter().any(|s| stem.ends_with(&format!("_{s}")))
    };
    let lang = if ends(&["JP", "JPN", "JAPANESE"]) {
        Some("ja")
    } else if ends(&["EN", "ENG", "ENGLISH"]) {
        Some("en")
    } else if ends(&["CN", "ZH", "CHINESE", "TC", "SC"]) {
        Some("zh")
    } else if ends(&["KR", "KO", "KOREAN"]) {
        Some("ko")
    } else {
        None
    };
    Some(Script {
        file: name.into(),
        title: if title.is_empty() { name.into() } else { title.into() },
        platform: platform.into(),
        ids: ids.into_iter().collect(),
        steam,
        lang: lang.map(String::from),
        version: value("version").filter(|v| !v.is_empty()),
        author: value("author")
            .filter(|a| !a.is_empty())
            .map(|a| a.strip_prefix('[').unwrap_or(&a).to_string())
            .map(|a| a.strip_suffix(']').map(String::from).unwrap_or(a)),
        generic: re!(r"(?i)^PC_(AIO|HCode|JavaScript_Tyrano\+)\.js$").is_match(name),
        path: None,
    })
}

/// The newest commit upstream.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Latest {
    pub commit: String,
    pub date: String,
}

fn latest(fetch: &dyn Fetch) -> Result<Latest, String> {
    let url = format!("https://api.github.com/repos/{REPOSITORY}/commits/HEAD");
    let reply = fetch.get(&url, None).map_err(|e| {
        if e.ends_with("HTTP 403") || e.ends_with("HTTP 429") {
            "GitHub is busy with requests from your network. Try again in an hour.".to_string()
        } else {
            e
        }
    })?;
    let unusual = || "GitHub's answer could not be read".to_string();
    let reply: Value = serde_json::from_slice(&reply).map_err(|_| unusual())?;
    let text = |pointer: &str| reply.pointer(pointer).and_then(Value::as_str).map(String::from);
    let latest =
        Latest { commit: text("/sha").ok_or_else(unusual)?, date: text("/commit/committer/date").ok_or_else(unusual)? };
    if !is_commit(&latest.commit) || !is_date(&latest.date) {
        return Err(unusual());
    }
    Ok(latest)
}

/// The index of `archive`, GitHub's zip of `latest`: every file's size and hash, and every game
/// script's entry.
fn build(archive: &[u8], latest: &Latest) -> Result<Index, String> {
    use crate::extension_store::{entry_data, zip_entries};
    use sha2::{Digest, Sha256};
    let entries = zip_entries(archive)?;
    let top = entries.first().and_then(|e| e.name.split('/').next()).ok_or("the archive is empty")?.to_string();
    // GitHub writes the commit as the zip's comment, and in the name of its one folder.
    if !archive.ends_with(latest.commit.as_bytes()) && !top.ends_with(&latest.commit) {
        return Err("the archive is of another commit".into());
    }
    let prefix = format!("{top}/");
    let (mut files, mut found, mut total) = (Vec::new(), Vec::new(), 0u64);
    for entry in entries.iter().filter(|e| !e.directory) {
        let name = entry.name.strip_prefix(&prefix).ok_or_else(|| format!("unexpected file {}", entry.name))?;
        let data = entry_data(archive, entry)?;
        total += data.len() as u64;
        if total > MAX_UNPACKED {
            return Err("the archive is larger than expected".into());
        }
        let sha: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        files.push((name.to_string(), data.len() as u64, sha));
        found.extend(script_entry(name, &String::from_utf8_lossy(&data)));
    }
    files.sort();
    found.sort_by(|a, b| a.file.cmp(&b.file));
    let index = Index {
        repository: format!("https://github.com/{REPOSITORY}"),
        commit: latest.commit.clone(),
        date: latest.date.clone(),
        archive: Archive { urls: archive_urls(&latest.commit), size: archive.len() as u64 },
        files,
        scripts: found,
    };
    validate(&index)?;
    Ok(index)
}

/// Whether `index` is one of the collection, and safe to take file names and addresses from: also
/// asked of the file on disk, which anything could have changed.
fn validate(index: &Index) -> Result<(), String> {
    if !is_commit(&index.commit) || !is_date(&index.date) || index.archive.urls != archive_urls(&index.commit) {
        return Err("the scripts' index is not valid".into());
    }
    let names: HashSet<&str> = index.files.iter().map(|(name, _, _)| name.as_str()).collect();
    let safe = |name: &str| crate::text_hook::store::safe_relative(name);
    if names.len() != index.files.len() || !names.iter().all(|name| safe(name)) {
        return Err("the scripts' index names files it may not".into());
    }
    if let Some(missing) = REQUIRED.iter().find(|name| !names.contains(*name)) {
        return Err(format!("{missing} is missing from the scripts"));
    }
    // The collection only grows: one that lost most of its games is not something to switch to.
    if index.scripts.len() < index::pinned().scripts.len() / 2
        || !index.scripts.iter().all(|s| names.contains(s.file.as_str()))
    {
        return Err("the scripts' index is incomplete".into());
    }
    Ok(())
}

// ------------------------------------------------------------------------------- on disk

/// Whether upstream has something to update to: neither in use nor older than what this build
/// was released with.
fn is_newer(latest: &Latest, current: &Index) -> bool {
    latest.commit != current.commit && latest.date > index::pinned().date
}

/// Downloads, checks and unpacks `latest`, then writes its index. The caller puts it in use.
fn fetch_update(fetch: &dyn Fetch, root: &Path, latest: &Latest, progress: &dyn Fn(u64)) -> Result<Index, String> {
    let _one = scripts::INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    let mut errors: Vec<String> = Vec::new();
    for url in archive_urls(&latest.commit) {
        let unpacked = fetch.get_streamed(&url, progress).and_then(|archive| {
            let index = build(&archive, latest)?;
            scripts::unpack(&index, &archive, root)?;
            Ok(index)
        });
        match unpacked {
            Ok(index) => {
                let json = serde_json::to_vec(&index).map_err(|e| e.to_string())?;
                crate::chrome_storage::write_atomic(&root.join(INDEX_FILE), &json)?;
                return Ok(index);
            }
            Err(e) if !errors.contains(&e) => errors.push(e),
            Err(_) => {}
        }
    }
    Err(errors.join("; "))
}

/// The update on disk, if it is whole and newer than the pinned scripts.
fn saved(root: &Path) -> Option<Index> {
    let index: Index = serde_json::from_slice(&fs::read(root.join(INDEX_FILE)).ok()?).ok()?;
    validate(&index).ok()?;
    (index.date > index::pinned().date).then_some(())?;
    scripts::installed_fast_of(&index, root)?;
    Some(index)
}

/// Goes back to the pinned scripts, now and at the next launch.
pub(super) fn discard(root: &Path) {
    let _ = fs::remove_file(root.join(INDEX_FILE));
    index::activate(None);
}

/// Removes the collections of earlier commits. Only at launch, before any game is hooked: a hooked
/// one reads from the folder it started with.
fn prune(root: &Path) {
    let keep = [scripts::dir_name(index::pinned()), scripts::dir_name(index::index())];
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if re!(r"^agent-scripts-[0-9a-f]{12}$").is_match(&name) && !keep.contains(&name) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

// ------------------------------------------------------------------------------- the service

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Not checked since launch.
    Idle,
    Checking,
    /// Checked: these are upstream's newest.
    Current,
    Available,
    Updating,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Check,
    Update,
}

#[derive(Debug, Clone)]
struct Inner {
    state: State,
    stage: Option<Stage>,
    message: Option<String>,
    latest: Option<Latest>,
    received: Option<u64>,
    checked_at: Option<u64>,
}

struct Service {
    app: tauri::AppHandle,
    root: PathBuf,
    inner: Mutex<Inner>,
}

static SERVICE: OnceLock<Service> = OnceLock::new();

/// Whether this build checks on its own, as the app's own updater decides it.
const AUTOMATIC: bool = !cfg!(debug_assertions);

/// Loads the update on disk and starts the automatic checks. At launch, before any game is looked at.
pub fn install(app: &tauri::AppHandle, root: PathBuf) {
    match saved(&root) {
        Some(update) => index::activate(Some(update)),
        None => discard(&root),
    }
    let inner =
        Inner { state: State::Idle, stage: None, message: None, latest: None, received: None, checked_at: None };
    if SERVICE.set(Service { app: app.clone(), root, inner: Mutex::new(inner) }).is_err() {
        return;
    }
    std::thread::spawn(|| {
        let Some(service) = SERVICE.get() else { return };
        prune(&service.root);
        if !AUTOMATIC || super::injector(None).is_none() {
            return;
        }
        std::thread::sleep(FIRST_CHECK_DELAY);
        loop {
            if service.setting("textHookerAgentScripts") && service.auto_update() {
                service.check(false);
            }
            std::thread::sleep(CHECK_INTERVAL);
        }
    });
}

impl Service {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A switch that is on unless turned off.
    fn setting(&self, key: &str) -> bool {
        self.app
            .try_state::<crate::Shared>()
            .is_some_and(|service| service.settings.get_path(&[key]).ok().flatten() != Some(json!(false)))
    }

    fn auto_update(&self) -> bool {
        self.setting("textHookerAgentScriptsAutoUpdate")
    }

    fn status(&self) -> Value {
        let inner = self.lock().clone();
        let current = index::index();
        json!({
            "state": inner.state,
            "stage": inner.stage,
            "message": inner.message,
            "commit": current.commit,
            "date": current.date,
            "scripts": current.scripts.len(),
            "bundled": current.commit == index::pinned().commit,
            "latest": inner.latest,
            "receivedBytes": inner.received,
            "checkedAt": inner.checked_at,
            "automatic": AUTOMATIC,
        })
    }

    fn set(&self, change: impl FnOnce(&mut Inner)) {
        change(&mut self.lock());
        let _ = self.app.emit(EVENT, self.status());
    }

    fn report(&self, step: &str, status: &str, detail: Option<&str>) {
        if let Some(shared) = self.app.try_state::<crate::Shared>() {
            let value = json!({
                "check": step, "status": status, "detail": detail, "commit": index::index().commit,
            });
            crate::record(&self.app, &shared, value);
        }
    }

    /// Moves to `state` unless a check or an update is under way.
    fn begin(&self, state: State) -> bool {
        {
            let mut inner = self.lock();
            if matches!(inner.state, State::Checking | State::Updating) {
                return false;
            }
            inner.state = state;
            inner.stage = None;
            inner.message = None;
            inner.received = None;
        }
        self.set(|_| ());
        true
    }

    /// Asks upstream, and updates when that is automatic. Blocks. A failure is shown only for a
    /// check the reader asked for (`manual`): a computer that is offline should not nag.
    fn check(&self, manual: bool) {
        let before = self.lock().clone();
        if self.begin(State::Checking) {
            self.finish_check(manual, before);
        }
    }

    fn finish_check(&self, manual: bool, before: Inner) {
        match HttpFetch::new().and_then(|fetch| latest(&fetch)) {
            Ok(latest) => {
                let newer = is_newer(&latest, index::index());
                self.set(|inner| {
                    inner.state = if newer { State::Available } else { State::Current };
                    inner.latest = newer.then_some(latest);
                    inner.checked_at = Some(now_ms());
                });
                self.report("agent-scripts-check", if newer { "available" } else { "current" }, None);
                if newer && self.auto_update() && self.begin(State::Updating) {
                    self.finish_update(manual);
                }
            }
            Err(e) => {
                self.report("agent-scripts-check", "failed", Some(&e));
                self.set(|inner| {
                    if manual {
                        inner.state = State::Failed;
                        inner.stage = Some(Stage::Check);
                        inner.message = Some(e);
                    } else {
                        *inner = before;
                    }
                });
            }
        }
    }

    /// Fetches the offered scripts and puts them in use. Blocks.
    fn finish_update(&self, manual: bool) {
        let Some(latest) = self.lock().latest.clone() else {
            return self.set(|inner| inner.state = State::Idle);
        };
        let reported = Mutex::new(Instant::now());
        let progress = |received: u64| {
            let mut last = reported.lock().unwrap_or_else(|e| e.into_inner());
            if last.elapsed() >= PROGRESS_INTERVAL {
                *last = Instant::now();
                self.set(|inner| inner.received = Some(received));
            }
        };
        let result = HttpFetch::new().and_then(|fetch| fetch_update(&fetch, &self.root, &latest, &progress));
        match result {
            Ok(index) => {
                index::activate(Some(index));
                self.report("agent-scripts-update", "updated", None);
                self.set(|inner| {
                    inner.state = State::Current;
                    inner.latest = None;
                    inner.received = None;
                });
            }
            // The scripts in use are untouched; the offer stands.
            Err(e) => {
                self.report("agent-scripts-update", "failed", Some(&e));
                self.set(|inner| {
                    inner.received = None;
                    if manual {
                        inner.state = State::Failed;
                        inner.stage = Some(Stage::Update);
                        inner.message = Some(e);
                    } else {
                        inner.state = State::Available;
                    }
                });
            }
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn service() -> Result<&'static Service, String> {
    SERVICE.get().ok_or_else(|| "native: Agent scripts are not available yet".to_string())
}

/// The scripts in use and what is known of newer ones (COMMANDS.md → Agent scripts).
#[tauri::command]
pub fn agent_scripts_status() -> Result<Value, String> {
    Ok(service()?.status())
}

/// The reader's own check. With automatic updates on, what it finds is applied at once.
#[tauri::command]
pub fn agent_scripts_check() -> Result<Value, String> {
    let service = service()?;
    let before = service.lock().clone();
    if service.begin(State::Checking) {
        std::thread::spawn(move || service.finish_check(true, before));
    }
    Ok(service.status())
}

/// Updates to the scripts a check found (again, after a failure).
#[tauri::command]
pub fn agent_scripts_update() -> Result<Value, String> {
    let service = service()?;
    if service.lock().latest.is_none() {
        return Err("invalid: there are no newer scripts to update to".into());
    }
    if service.begin(State::Updating) {
        std::thread::spawn(move || service.finish_update(true));
    }
    Ok(service.status())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn header(lines: &[&str]) -> String {
        let lines: String = lines.iter().map(|l| format!("// {l}\n")).collect();
        format!("// ==UserScript==\n{lines}// ==/UserScript==\nx()")
    }

    #[test]
    fn scripts_are_indexed_as_the_packager_does() {
        let ns = script_entry(
            "NS_0100A3A00CC7E000_CLANNAD_JP.js",
            &header(&["@name [0100A3A00CC7E000] CLANNAD", "@author [DC]", "@version 1.0", "@name second"]),
        )
        .unwrap();
        assert_eq!((ns.title.as_str(), ns.platform.as_str()), ("CLANNAD", "switch"));
        assert_eq!(ns.ids, ["0100A3A00CC7E000"]);
        assert_eq!(ns.lang.as_deref(), Some("ja"));
        assert_eq!((ns.author.as_deref(), ns.version.as_deref()), (Some("DC"), Some("1.0")));
        let psp = script_entry("PSP_ULJM06302-3_Seishun.js", &header(&["@name [ULJM06302-3] Seishun!"])).unwrap();
        assert_eq!(psp.ids, ["ULJM06302", "ULJM06303"]);
        let air =
            script_entry("PC_Steam_Air.js", &header(&["@name AIR", "https://store.steampowered.com/app/2983250/AIR/"]))
                .unwrap();
        assert_eq!((air.steam.as_slice(), air.ids.len()), (&[2983250u64][..], 0));
        assert!(script_entry("PC_AIO.js", &header(&["@name AIO"])).unwrap().generic);
        assert!(script_entry("libYuzu.js", &header(&["@name Yuzu JIT"])).is_none());
        assert!(script_entry("charsets/PC_x.js", &header(&["@name x"])).is_none());
        assert!(script_entry("PC_NoHeader.js", "x()").is_none());
    }

    /// A zip as GitHub writes one: stored files under one folder, the commit as its comment.
    fn zip(commit: &str, files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let (mut body, mut central) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let name = format!("scripts-{commit}/{name}");
            let (at, crc, len) = (body.len() as u32, crc32fast::hash(data), data.len() as u32);
            let mut common = Vec::new();
            common.write_all(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            for n in [crc, len, len, name.len() as u32] {
                common.write_all(&n.to_le_bytes()).unwrap(); // the name's length, then no extra field
            }
            body.extend([b"PK\x03\x04".as_slice(), &common, name.as_bytes(), data].concat());
            central.extend([b"PK\x01\x02\x14\x00".as_slice(), &common, &[0; 10], &at.to_le_bytes()].concat());
            central.extend(name.as_bytes());
        }
        let (count, start, size) = (files.len() as u16, body.len() as u32, central.len() as u32);
        body.extend(central);
        body.extend(b"PK\x05\x06\0\0\0\0");
        body.extend([count.to_le_bytes(), count.to_le_bytes()].concat());
        body.extend([size.to_le_bytes(), start.to_le_bytes()].concat());
        body.extend((commit.len() as u16).to_le_bytes());
        body.extend(commit.as_bytes());
        body
    }

    fn collection() -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<(String, Vec<u8>)> =
            REQUIRED.iter().map(|name| (name.to_string(), b"runtime".to_vec())).collect();
        for n in 0..index::pinned().scripts.len() {
            files.push((format!("PC_Game{n}.js"), header(&[&format!("@name Game {n}")]).into_bytes()));
        }
        files
    }

    fn newest() -> Latest {
        Latest { commit: "ab".repeat(20), date: "2999-01-01T00:00:00Z".into() }
    }

    struct Fake(Result<Vec<u8>, String>);
    impl Fetch for Fake {
        fn get(&self, _: &str, _: Option<(u64, u64)>) -> Result<Vec<u8>, String> {
            self.0.clone()
        }
        fn size(&self, _: &str) -> Result<u64, String> {
            unreachable!()
        }
    }

    fn temp(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("kimochi-agent-updates-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn an_update_is_unpacked_then_found_again_at_the_next_launch() {
        let root = temp("good");
        let index = fetch_update(&Fake(Ok(zip(&newest().commit, &collection()))), &root, &newest(), &|_| ()).unwrap();
        assert_eq!(index.commit, newest().commit);
        assert_eq!(saved(&root).unwrap(), index);
        let dir = root.join(scripts::dir_name(&index));
        assert_eq!(fs::read(dir.join("libLoader.js")).unwrap(), b"runtime");
        // Its files damaged: the pinned scripts are used instead.
        fs::remove_file(dir.join("libLoader.js")).unwrap();
        assert!(saved(&root).is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_bad_download_leaves_what_was_there() {
        let root = temp("bad");
        let good = fetch_update(&Fake(Ok(zip(&newest().commit, &collection()))), &root, &newest(), &|_| ()).unwrap();
        let next = Latest { commit: "cd".repeat(20), date: "2999-01-02T00:00:00Z".into() };
        let mut damaged = zip(&next.commit, &collection());
        let at = damaged.windows(7).position(|w| w == b"runtime").unwrap();
        damaged[at] ^= 1;
        let without_runtime: Vec<_> = collection().into_iter().filter(|(name, _)| name != "libLoader.js").collect();
        let few: Vec<_> = collection().into_iter().take(REQUIRED.len() + 3).collect();
        for (bad, why) in [
            (Ok(damaged), "CRC"),
            (Ok(zip(&newest().commit, &collection())), "another commit"),
            (Ok(zip(&next.commit, &without_runtime)), "libLoader.js is missing"),
            (Ok(zip(&next.commit, &few)), "incomplete"),
            (Ok(b"<html>".to_vec()), "zip"),
            (Err("network error".into()), "network error"),
        ] {
            let error = fetch_update(&Fake(bad), &root, &next, &|_| ()).unwrap_err();
            assert!(error.contains(why), "{error} should say {why}");
            assert_eq!(saved(&root).as_ref(), Some(&good));
        }
        // An index on disk that is not one of the collection is not used.
        fs::write(root.join(INDEX_FILE), b"{").unwrap();
        assert!(saved(&root).is_none());
        let mut elsewhere = good.clone();
        elsewhere.files[0].0 = "../outside.js".into();
        assert!(validate(&elsewhere).is_err());
        elsewhere = good;
        elsewhere.archive.urls[0] = "https://example.com/scripts.zip".into();
        assert!(validate(&elsewhere).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_something_newer_than_the_pinned_scripts_is_an_update() {
        let pinned = index::pinned();
        assert!(is_newer(&newest(), pinned));
        assert!(!is_newer(&Latest { commit: pinned.commit.clone(), date: newest().date }, pinned));
        assert!(!is_newer(&Latest { date: "2020-01-01T00:00:00Z".into(), ..newest() }, pinned));
    }

    #[test]
    fn githubs_answer_is_read_and_checked() {
        let reply = |sha: &str| {
            let commit = json!({ "sha": sha, "commit": { "committer": { "date": "2026-12-25T23:03:13Z" } } });
            latest(&Fake(Ok(commit.to_string().into_bytes())))
        };
        assert_eq!(reply(&newest().commit).unwrap().date, "2026-12-25T23:03:13Z");
        assert!(reply("../../x").is_err());
        let limited = latest(&Fake(Err("api.github.com answered HTTP 403".into()))).unwrap_err();
        assert!(limited.starts_with("GitHub is busy"));
    }

    /// `cargo test agent_scripts_update_from_upstream -- --ignored` (network): the pinned commit,
    /// indexed here, is exactly the packager's index, and upstream's newest passes every check.
    #[test]
    #[ignore = "downloads from GitHub"]
    fn agent_scripts_update_from_upstream() {
        let root = temp("live");
        let fetch = HttpFetch::new().unwrap();
        let pinned = index::pinned();
        let at_pin = Latest { commit: pinned.commit.clone(), date: pinned.date.clone() };
        assert_eq!(&fetch_update(&fetch, &root, &at_pin, &|_| ()).unwrap(), pinned);
        let newest = latest(&fetch).unwrap();
        let update = fetch_update(&fetch, &root, &newest, &|_| ()).unwrap();
        assert!(scripts::installed_of(&update, &root).is_some());
        fs::remove_dir_all(&root).unwrap();
    }
}
