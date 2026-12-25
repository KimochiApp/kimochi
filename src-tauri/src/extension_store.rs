//! The dictionary engines (Yomitan, Hachidori, 10ten, Fushi, OwOtan), downloaded on demand instead of bundled.
//!
//! Kimochi's binary carries no engine. Each is pinned to one upstream GitHub release by
//! `extensions/<id>.source.json` (asset URL, SHA-256, size) and `extensions/<id>.sha256.json`
//! (every file of the unpacked release and its SHA-256), both compiled in here. When the user
//! chooses an engine the release zip is downloaded with the OCR models' resumable transfer
//! (`download_mirror::download_file`: the mirror, then upstream), checked against the pinned hash, unpacked with the same rules
//! as `scripts/sync-extension.mjs`, and every file is checked against the pinned map before the
//! tree is moved into place. See EXTENSION_DOWNLOADS.md.
//!
//! # Layout
//!
//! ```text
//! <app local data>/extensions/
//!   updates.json           {<id>: {pin, failures}}: updates under way (see "Updates")
//!   tenten/
//!     1.28.0/              the verified tree, exactly the zip's files (its existence is the commit)
//!     1.28.0.zip.part      while downloading (resumable)
//!     1.28.0.zip           downloaded and verified, not yet unpacked
//!     .staging-1.28.0-…    while unpacking; removed at start-up if found
//!     1.27.0/              an earlier pin's tree, kept and served until 1.28.0 is installed
//!     installed.json       {version, assetSha256, verifiedAt}: what was last installed
//! ```
//!
//! # Serving
//!
//! [`read`] answers a file of an engine for the schemes (`hachidori://`, `tenten://`, in
//! `extensions.rs`) and for Yomitan at the app origin root ([`EngineAssets`], which replaces the
//! context's asset provider so Yomitan keeps `tauri://localhost/` and its users' IndexedDB). Only
//! paths in the pinned map are answered; the tree is the ready download, or under `tauri dev` the
//! developer cache `extensions/<id>/` (unless `KIMOCHI_EXTENSIONS_NO_DEV_TREE` is set); no path
//! component may be a link. Every disk read is checked against the map before the final bytes
//! enter the bounded cache.
//!
//! # State machine
//!
//! The OCR models' (`model_store.rs`): absent → downloading → verifying (the zip, then
//! "unpacking") → ready, with paused and failed, one worker per engine, pause and cancel checked
//! between reads. Quitting pauses and keeps the `.part`.
//!
//! # Updates
//!
//! An app update that moves a pin must not take the user's engine away. Each build compiles in
//! the maps of the last few pins (`extensions/<id>.previous.json`), so a download of one of those
//! is still served, and still checked file by file, while the new release downloads in the
//! background ([`ExtensionStore::start_updates`], at launch, once per app update per engine,
//! [`plan_update`]). One release per engine is served per session ([`ExtensionStore::serving`]);
//! the switch to a verified update moves it and reloads the engine's windows (`on_switch`), and
//! the tree it left goes at the next start-up. Failures retry with a back-off and then wait for
//! the user; the earlier release stays in use throughout. Nothing is ever downloaded for an
//! engine the user never downloaded, or removed.
use crate::model_store::{
    self, percent, remove_dir, sha256_file, Fetch, HttpFetch, ModelFile, Phase, Progress, Stop, CANCEL, PAUSE,
    PROGRESS_INTERVAL, RUN,
};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc, Mutex, OnceLock, RwLock,
    },
    time::{Duration, Instant},
};

/// Every engine the store can download, in the order onboarding offers them.
pub const IDS: &[&str] = &["yomitan", "hachidori", "tenten", "fushi", "owotan"];

/// The engines served at the app origin root, one at a time: Yomitan, and OwOtan, a Yomitan fork
/// that Kimochi's Yomitan host runs (ui/settings.ts `isYomitanHosted`). Their releases share
/// paths (`sw.js`, `popup.html`…), so [`EngineAssets`] answers them from the one the windows were
/// built or last reloaded for ([`set_app_origin_engine`]).
pub const APP_ORIGIN_ENGINES: &[&str] = &["yomitan", "owotan"];

/// The compiled-in pins: `(id, source.json, sha256.json, previous.json)`.
const PINS: &[(&str, &str, &str, &str)] = &[
    (
        "yomitan",
        include_str!("../../extensions/yomitan.source.json"),
        include_str!("../../extensions/yomitan.sha256.json"),
        include_str!("../../extensions/yomitan.previous.json"),
    ),
    (
        "hachidori",
        include_str!("../../extensions/hachidori.source.json"),
        include_str!("../../extensions/hachidori.sha256.json"),
        include_str!("../../extensions/hachidori.previous.json"),
    ),
    (
        "tenten",
        include_str!("../../extensions/tenten.source.json"),
        include_str!("../../extensions/tenten.sha256.json"),
        include_str!("../../extensions/tenten.previous.json"),
    ),
    (
        "fushi",
        include_str!("../../extensions/fushi.source.json"),
        include_str!("../../extensions/fushi.sha256.json"),
        include_str!("../../extensions/fushi.previous.json"),
    ),
    (
        "owotan",
        include_str!("../../extensions/owotan.source.json"),
        include_str!("../../extensions/owotan.sha256.json"),
        include_str!("../../extensions/owotan.previous.json"),
    ),
];

const INSTALLED: &str = "installed.json";
/// `<root>/updates.json`: the pin each engine's update was last started for, and how often it
/// failed (see [`plan_update`]).
const UPDATES: &str = "updates.json";
const STAGING: &str = ".staging-";
/// Set to test the real download under `tauri dev`, which otherwise serves `extensions/<id>/`.
pub const NO_DEV_TREE: &str = "KIMOCHI_EXTENSIONS_NO_DEV_TREE";

// ---------------------------------------------------------------------------- pins

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct Unpack {
    #[serde(rename = "stripPrefix", default)]
    pub strip_prefix: String,
}

/// `extensions/<id>.source.json`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Pin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub asset: Asset,
    #[serde(default)]
    pub unpack: Unpack,
}

/// An earlier pin's release: `extensions/<id>.previous.json`, newest first, written by
/// `scripts/sync-extension.mjs` when the pin moves. A download of one is still served, against
/// this compiled-in map, while the current pin's download is under way (an app update), so the
/// engine keeps working until the new release is verified.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub files: BTreeMap<String, String>,
}

/// One engine: its pin, the hash of every file of its release, and the earlier releases it may
/// still serve.
#[derive(Debug, Clone)]
pub struct Engine {
    pub pin: Pin,
    pub files: BTreeMap<String, String>,
    previous_json: &'static str,
    previous: OnceLock<Vec<Release>>,
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A version is a plain directory name.
fn plain(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.starts_with('.')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
}

/// A file map lists a manifest, and only paths the unpacker would write, each with a SHA-256.
#[cfg(any(test, debug_assertions))]
fn check_files(what: &str, files: &BTreeMap<String, String>) -> Result<(), String> {
    if files.is_empty() || !files.contains_key("manifest.json") {
        return Err(format!("{what} lists no manifest.json"));
    }
    for (name, hash) in files {
        if safe_entry_path(name).as_deref() != Ok(name.as_str()) || name == INSTALLED {
            return Err(format!("{what}: {name:?} is not a safe relative path"));
        }
        if !is_sha256(hash) {
            return Err(format!("{what}: {name} has no valid SHA-256"));
        }
    }
    Ok(())
}

impl Engine {
    /// Parse and check a pin, its file map and its earlier releases, as `loadSource` does in Node:
    /// the id matches, the URL is https, the hash is a SHA-256, the size is known, every version
    /// is a plain directory name (an earlier one never the pinned one), and every file path is one
    /// the unpacker would accept.
    pub fn parse(id: &str, source: &str, files: &str, previous: &'static str) -> Result<Self, String> {
        let pin: Pin = serde_json::from_str(source).map_err(|e| format!("{id}.source.json: {e}"))?;
        let files: BTreeMap<String, String> =
            serde_json::from_str(files).map_err(|e| format!("{id}.sha256.json: {e}"))?;
        if pin.id != id {
            return Err(format!("{id}.source.json has id {:?}", pin.id));
        }
        if !pin.asset.url.starts_with("https://") {
            return Err(format!("{id}.source.json: asset.url must be https"));
        }
        if !is_sha256(&pin.asset.sha256) {
            return Err(format!("{id}.source.json: asset.sha256 is not a sha256"));
        }
        if pin.asset.size == 0 {
            return Err(format!("{id}.source.json: asset.size is missing"));
        }
        if !plain(&pin.version) {
            return Err(format!("{id}.source.json: version {:?} is not a plain name", pin.version));
        }
        // The compiled-in maps are validated by the pin tests on every change.
        #[cfg(any(test, debug_assertions))]
        check_files(&format!("{id}.sha256.json"), &files)?;
        Ok(Engine { pin, files, previous_json: previous, previous: OnceLock::new() })
    }

    fn previous(&self) -> &[Release] {
        self.previous.get_or_init(|| {
            self.parse_previous(self.previous_json).expect("compiled-in previous pins checked by tests")
        })
    }

    fn parse_previous(&self, previous: &str) -> Result<Vec<Release>, String> {
        let id = &self.pin.id;
        let previous: Vec<Release> = serde_json::from_str(previous).map_err(|e| format!("{id}.previous.json: {e}"))?;
        for (i, release) in previous.iter().enumerate() {
            let what = format!("{id}.previous.json {:?}", release.version);
            if !plain(&release.version) || release.version == self.pin.version {
                return Err(format!("{what}: not a plain name, or the pinned version"));
            }
            if previous[..i].iter().any(|r| r.version == release.version) {
                return Err(format!("{what}: listed twice"));
            }
            #[cfg(any(test, debug_assertions))]
            check_files(&what, &release.files)?;
        }
        Ok(previous)
    }

    fn zip_file(&self) -> ModelFile {
        ModelFile {
            name: format!("{}.zip", self.pin.version),
            repository: self.pin.id.clone(),
            revision: self.pin.version.clone(),
            url: self.pin.asset.url.clone(),
            sha256: self.pin.asset.sha256.clone(),
            size: self.pin.asset.size,
            platforms: Vec::new(),
            unpack: false,
        }
    }
}

/// The compiled-in engines, by id.
pub fn engines() -> &'static Arc<BTreeMap<String, Engine>> {
    static ENGINES: OnceLock<Arc<BTreeMap<String, Engine>>> = OnceLock::new();
    ENGINES.get_or_init(|| {
        Arc::new(
            PINS.iter()
                .map(|(id, source, files, previous)| {
                    let engine = Engine::parse(id, source, files, previous)
                        .expect("the extensions/ pins are checked by the tests");
                    (id.to_string(), engine)
                })
                .collect(),
        )
    })
}

pub fn engine(id: &str) -> Option<&'static Engine> {
    engines().get(id)
}

// ---------------------------------------------------------------------------- unzip

/// The relative path a zip entry may be written to, or why not. The same rules as
/// `safeEntryPath` in `scripts/sync-extension.mjs`: no NUL, no backslash, nothing absolute, no
/// drive letter, no `..`; empty and `.` segments are dropped.
pub fn safe_entry_path(name: &str) -> Result<String, String> {
    if name.is_empty() {
        return Err("Zip entry has an empty name".into());
    }
    if name.contains('\0') {
        return Err(format!("Zip entry name contains NUL: {name:?}"));
    }
    if name.contains('\\') {
        return Err(format!("Zip entry name contains a backslash: {name}"));
    }
    let bytes = name.as_bytes();
    if name.starts_with('/') || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':') {
        return Err(format!("Zip entry is absolute: {name}"));
    }
    let parts: Vec<&str> = name.split('/').collect();
    if parts.contains(&"..") {
        return Err(format!("Zip entry escapes the target: {name}"));
    }
    Ok(parts.into_iter().filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/"))
}

const EOCD: u32 = 0x0605_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

/// One central-directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    /// The safe relative path (`safe_entry_path`).
    pub name: String,
    pub directory: bool,
    method: u16,
    crc: u32,
    compressed: usize,
    size: usize,
    local: usize,
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, String> {
    b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| "Corrupt zip (truncated)".to_string())
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| "Corrupt zip (truncated)".to_string())
}

/// The central directory, checked: stored and deflate only, no ZIP64, no encryption, no
/// symlinks, no unsafe names. A port of `readZip` in `scripts/sync-extension.mjs`.
pub fn zip_entries(zip: &[u8]) -> Result<Vec<ZipEntry>, String> {
    if zip.len() < 22 {
        return Err("Not a zip file (no end-of-central-directory record)".into());
    }
    let last = zip.len() - 22;
    let first = last.saturating_sub(0xffff);
    let eocd = (first..=last)
        .rev()
        .find(|&i| u32_at(zip, i) == Ok(EOCD))
        .ok_or("Not a zip file (no end-of-central-directory record)")?;
    let count = u16_at(zip, eocd + 10)?;
    let start = u32_at(zip, eocd + 16)?;
    if count == 0xffff || start == 0xffff_ffff {
        return Err("ZIP64 archives are not supported".into());
    }
    let mut offset = start as usize;
    let mut entries = Vec::with_capacity(count as usize);
    for _ in 0..count {
        if u32_at(zip, offset)? != CENTRAL {
            return Err("Corrupt zip central directory".into());
        }
        let made_by = u16_at(zip, offset + 4)? >> 8;
        let flags = u16_at(zip, offset + 8)?;
        let method = u16_at(zip, offset + 10)?;
        let crc = u32_at(zip, offset + 16)?;
        let compressed = u32_at(zip, offset + 20)? as usize;
        let size = u32_at(zip, offset + 24)? as usize;
        let name_len = u16_at(zip, offset + 28)? as usize;
        let extra_len = u16_at(zip, offset + 30)? as usize;
        let comment_len = u16_at(zip, offset + 32)? as usize;
        let external = u32_at(zip, offset + 38)?;
        let local = u32_at(zip, offset + 42)? as usize;
        let raw = zip.get(offset + 46..offset + 46 + name_len).ok_or("Corrupt zip (truncated)")?;
        let raw = String::from_utf8_lossy(raw).into_owned();
        offset += 46 + name_len + extra_len + comment_len;
        if flags & 0x1 != 0 {
            return Err(format!("Encrypted zip entry: {raw}"));
        }
        // Unix "made by" (3) carries st_mode in the high 16 bits; 0o120000 is a symlink.
        let mode = if made_by == 3 { external >> 16 } else { 0 };
        if mode & 0o170000 == 0o120000 {
            return Err(format!("Zip entry is a symlink: {raw}"));
        }
        let name = safe_entry_path(&raw)?;
        let directory = raw.ends_with('/');
        if !directory && method != 0 && method != 8 {
            return Err(format!("Unsupported zip compression method {method}: {raw}"));
        }
        entries.push(ZipEntry { name, directory, method, crc, compressed, size, local });
    }
    Ok(entries)
}

/// The entry's bytes, inflated, size- and CRC-checked.
pub(crate) fn entry_data(zip: &[u8], entry: &ZipEntry) -> Result<Vec<u8>, String> {
    if u32_at(zip, entry.local)? != LOCAL {
        return Err(format!("Corrupt local header: {}", entry.name));
    }
    let start = entry.local + 30 + u16_at(zip, entry.local + 26)? as usize + u16_at(zip, entry.local + 28)? as usize;
    let raw =
        zip.get(start..start + entry.compressed).ok_or_else(|| format!("Corrupt zip (truncated): {}", entry.name))?;
    let data = if entry.method == 0 {
        raw.to_vec()
    } else {
        let mut out = Vec::with_capacity(entry.size);
        // Never inflate past the declared size: a zip bomb stops at size + 1.
        flate2::read::DeflateDecoder::new(raw)
            .take(entry.size as u64 + 1)
            .read_to_end(&mut out)
            .map_err(|e| format!("Could not inflate {}: {e}", entry.name))?;
        out
    };
    if data.len() != entry.size {
        return Err(format!("Size mismatch for {}", entry.name));
    }
    if crc32fast::hash(&data) != entry.crc {
        return Err(format!("CRC mismatch for {}", entry.name));
    }
    Ok(data)
}

fn hex(digest: impl AsRef<[u8]>) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let bytes = digest.as_ref();
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}

fn sha256(bytes: &[u8]) -> String {
    hex(digest(&SHA256, bytes))
}

/// Differences between two hash maps, as `compareHashes` words them; empty when equal.
pub fn compare_hashes(expected: &BTreeMap<String, String>, actual: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, hash) in expected {
        match actual.get(name) {
            None => problems.push(format!("missing: {name}")),
            Some(h) if h != hash => problems.push(format!("changed: {name}")),
            _ => {}
        }
    }
    for name in actual.keys() {
        if !expected.contains_key(name) {
            problems.push(format!("added: {name}"));
        }
    }
    problems
}

/// Unpacks `zip` into `staging` (which must be empty), hashing every file as it is written, and
/// fails unless the files are exactly `expected`. `strip_prefix` is removed from every entry; an
/// entry outside it is an error. `control` is checked between files.
pub fn unpack(
    zip: &[u8],
    staging: &Path,
    strip_prefix: &str,
    expected: &BTreeMap<String, String>,
    control: &AtomicU8,
) -> Result<(), Stop> {
    let failed = |e: String| Stop::Failed(e);
    let prefix = if strip_prefix.is_empty() {
        String::new()
    } else {
        format!("{}/", safe_entry_path(strip_prefix).map_err(failed)?)
    };
    let root = staging.to_path_buf();
    let entries = zip_entries(zip).map_err(failed)?;
    let mut dirs = HashSet::new();
    let mut seen_files = HashSet::with_capacity(entries.len());
    let mut files: Vec<(String, PathBuf, ZipEntry)> = Vec::with_capacity(entries.len());
    for entry in entries {
        match control.load(Ordering::SeqCst) {
            PAUSE => return Err(Stop::Paused),
            CANCEL => return Err(Stop::Cancelled),
            _ => {}
        }
        let mut name = entry.name.clone();
        if !prefix.is_empty() {
            if format!("{name}/") == prefix {
                continue;
            }
            name = name
                .strip_prefix(&prefix)
                .ok_or_else(|| Stop::Failed(format!("Zip entry outside {prefix}: {name}")))?
                .to_string();
        }
        if name.is_empty() {
            continue;
        }
        let target = name.split('/').fold(root.clone(), |p, s| p.join(s));
        // Belt and braces on top of safe_entry_path: never write outside the staging directory.
        if !target.starts_with(&root) || target == root {
            return Err(Stop::Failed(format!("Zip entry escapes the target: {name}")));
        }
        if entry.directory {
            dirs.insert(target);
            continue;
        }
        if !seen_files.insert(name.clone()) {
            return Err(Stop::Failed(format!("could not write {name}: duplicate zip entry")));
        }
        if let Some(parent) = target.parent() {
            if parent != root {
                dirs.insert(parent.to_path_buf());
            }
        }
        files.push((name, target, entry));
    }
    // Pre-create every unique directory once before workers write files.
    for dir in dirs {
        match control.load(Ordering::SeqCst) {
            PAUSE => return Err(Stop::Paused),
            CANCEL => return Err(Stop::Cancelled),
            _ => {}
        }
        fs::create_dir_all(&dir).map_err(|e| Stop::Failed(format!("could not create {}: {e}", dir.display())))?;
    }
    // Distribute the largest modules first. Each worker borrows the same verified zip,
    // writes only its own create-new files and returns its own list of digests.
    files.sort_unstable_by_key(|item| std::cmp::Reverse(item.2.size));
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4).min(files.len());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let aborted = AtomicBool::new(false);
    let worker = || -> Result<Vec<_>, Stop> {
        let mut verified = Vec::new();
        while !aborted.load(Ordering::Relaxed) {
            match control.load(Ordering::SeqCst) {
                PAUSE => return Err(Stop::Paused),
                CANCEL => return Err(Stop::Cancelled),
                _ => {}
            }
            let Some((name, target, entry)) = files.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
            let data = entry_data(zip, entry).map_err(failed)?;
            File::options()
                .write(true)
                .create_new(true)
                .open(target)
                // Catch delayed write errors before the verified tree replaces the old one.
                .and_then(|mut out| {
                    out.write_all(&data)?;
                    out.sync_all()
                })
                .map_err(|e| Stop::Failed(format!("could not write {name}: {e}")))?;
            verified.push((name.clone(), sha256(&data)));
        }
        Ok(verified)
    };
    let run = || {
        let result = worker();
        if result.is_err() {
            aborted.store(true, Ordering::Relaxed);
        }
        result
    };
    let actual = std::thread::scope(|scope| {
        // Use the download worker too. If a helper cannot start, the others take its work.
        let handles: Vec<_> =
            (1..workers).filter_map(|_| std::thread::Builder::new().spawn_scoped(scope, run).ok()).collect();
        let mut actual = BTreeMap::new();
        actual.extend(run()?);
        for handle in handles {
            actual.extend(handle.join().map_err(|_| Stop::Failed("unpack worker panicked".into()))??);
        }
        Ok::<_, Stop>(actual)
    })?;
    let problems = compare_hashes(expected, &actual);
    if problems.is_empty() {
        Ok(())
    } else {
        let more = problems.len().saturating_sub(5);
        Err(Stop::Failed(format!(
            "the download does not match the pinned release ({}{})",
            problems[..problems.len().min(5)].join(", "),
            if more > 0 { format!(", and {more} more") } else { String::new() }
        )))
    }
}

/// `fs::rename`, retried on Windows while the target or source is briefly held: Defender's
/// on-access scan opens freshly written `.js` and `.wasm` files.
pub fn rename_with_retry(from: &Path, to: &Path) -> io::Result<()> {
    let mut delay = Duration::from_millis(50);
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                // ERROR_ACCESS_DENIED (5) and ERROR_SHARING_VIOLATION (32).
                let transient = cfg!(windows) && matches!(e.raw_os_error(), Some(5) | Some(32));
                if !transient || attempt >= 8 {
                    return Err(e);
                }
                attempt += 1;
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_secs(1));
            }
        }
    }
}

// ---------------------------------------------------------------------------- disk

fn version_dir(root: &Path, engine: &Engine) -> PathBuf {
    root.join(&engine.pin.id).join(&engine.pin.version)
}

/// The newest earlier release whose verified tree is on disk, while the pinned one's is not: what
/// an app update left the user with. Its directory, like the pinned one's, only ever came from a
/// rename after every file was verified (by the build that pinned it).
pub fn installed_previous<'a>(root: &Path, engine: &'a Engine) -> Option<&'a Release> {
    if version_dir(root, engine).is_dir() || !root.join(&engine.pin.id).is_dir() {
        return None;
    }
    engine.previous().iter().find(|release| root.join(&engine.pin.id).join(&release.version).is_dir())
}

/// The version `installed.json` names: some release was downloaded once, even one too old to be
/// in `previous` (whose tree [`clean`] removed).
fn recorded_version(root: &Path, engine: &Engine) -> Option<String> {
    let bytes = fs::read(root.join(&engine.pin.id).join(INSTALLED)).ok()?;
    let record: Value = serde_json::from_slice(&bytes).ok()?;
    record.get("version")?.as_str().map(str::to_string)
}

/// Whether the user downloaded this engine at some point and has not removed it: only such an
/// engine is ever updated without being asked.
pub fn previously_installed(root: &Path, engine: &Engine) -> bool {
    installed_previous(root, engine).is_some()
        || recorded_version(root, engine).is_some_and(|v| v != engine.pin.version)
}

/// The engine's phase as found on disk: ready when the pinned version's directory exists (it is
/// only ever created by a rename after every file was verified), paused when part or all of the
/// zip is there, absent otherwise.
pub fn scan_disk(root: &Path, engine: &Engine) -> Phase {
    let dir = root.join(&engine.pin.id);
    if version_dir(root, engine).is_dir() {
        return Phase::Ready;
    }
    let file = engine.zip_file();
    let done = fs::metadata(dir.join(&file.name)).ok().map(|m| m.len().min(file.size));
    let part = fs::metadata(model_store::part_path(&dir, &file.name)).ok().map(|m| m.len().min(file.size));
    match done.or(part) {
        Some(received) => Phase::Paused { overall_received: received },
        None => Phase::Absent,
    }
}

/// Removes everything under `<root>/<id>/` that the pin does not need: other versions, their
/// zips and parts, and leftover staging directories. Keeps the pinned version's tree, zip and
/// part, `installed.json`, the earlier release still in use while the pinned one is not installed
/// ([`installed_previous`]), and `also` (the tree the windows run until they reload onto a
/// finished update). Returns what was removed.
pub fn clean(root: &Path, engine: &Engine, also: Option<&str>) -> Vec<String> {
    let dir = root.join(&engine.pin.id);
    let version = &engine.pin.version;
    let mut keep =
        vec![version.clone(), format!("{version}.zip"), format!("{version}.zip.part"), INSTALLED.to_string()];
    keep.extend(installed_previous(root, engine).map(|release| release.version.clone()));
    keep.extend(also.map(str::to_string));
    let mut removed = Vec::new();
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if keep.contains(&name) {
            continue;
        }
        let path = entry.path();
        // A link (planted, never ours) is removed itself, never followed.
        let result = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => remove_dir(&path),
            Ok(_) => fs::remove_file(&path),
            Err(e) => Err(e),
        };
        if result.is_ok() {
            removed.push(name);
        }
    }
    removed
}

/// Removes the pinned version's download (its tree, zip, part and staging), and nothing else: a
/// cancelled update leaves the earlier release in use.
fn remove_pinned(root: &Path, engine: &Engine) -> io::Result<()> {
    let dir = root.join(&engine.pin.id);
    let version = &engine.pin.version;
    let staging = format!("{STAGING}{version}-");
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if name == *version {
            remove_dir(&path)?;
        } else if name.starts_with(&staging) {
            let _ = remove_dir(&path);
        } else if name == format!("{version}.zip") || name == format!("{version}.zip.part") {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------- updates

/// `updates.json`, one entry per engine with an update outstanding.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRecord {
    /// The pin the update was started for: a later launch with the same pin is the same update.
    pub pin: String,
    /// Failed attempts at it, over every launch.
    pub failures: u32,
}

/// Attempts after which an update waits for the user (Settings → Dictionary → Update): a release
/// that cannot be fetched or verified is not downloaded again on every launch.
pub const MAX_UPDATE_FAILURES: u32 = 5;

/// What launch does about one engine's update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePlan {
    /// Nothing to update (current, never downloaded, or removed).
    None,
    /// Download the pinned release in the background. `new` is the first launch of this app
    /// update; otherwise an unfinished one carries on (a quit mid-download, or offline).
    Start { new: bool },
    /// It failed too often; the user retries it.
    Waiting,
}

/// The update decision for one engine, and its record afterwards. It fires once per app update,
/// when the pin differs from the one last seen for this engine; until the release is installed,
/// later launches carry it on rather than starting it again, and stop after
/// [`MAX_UPDATE_FAILURES`].
pub fn plan_update(
    record: Option<&UpdateRecord>,
    pin: &str,
    previously_installed: bool,
    pinned_ready: bool,
) -> (UpdatePlan, Option<UpdateRecord>) {
    if pinned_ready || !previously_installed {
        return (UpdatePlan::None, None);
    }
    match record {
        Some(record) if record.pin == pin => {
            let plan = if record.failures < MAX_UPDATE_FAILURES {
                UpdatePlan::Start { new: false }
            } else {
                UpdatePlan::Waiting
            };
            (plan, Some(record.clone()))
        }
        _ => (UpdatePlan::Start { new: true }, Some(UpdateRecord { pin: pin.to_string(), failures: 0 })),
    }
}

/// How long the store waits before trying a failed update again this session, by the number of
/// failures so far.
pub const RETRY_DELAYS: &[Duration] =
    &[Duration::from_secs(60), Duration::from_secs(5 * 60), Duration::from_secs(15 * 60), Duration::from_secs(30 * 60)];

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

// ---------------------------------------------------------------------------- store

type Notify = Arc<dyn Fn(&str, bool) + Send + Sync>;
type Switch = Arc<dyn Fn(&str) + Send + Sync>;

struct Slot {
    phase: Phase,
    control: Option<Arc<AtomicU8>>,
    /// The running worker was cancelled by a removal: everything goes, the earlier release too.
    wipe: bool,
}

/// A tree the store serves: its directory, its version and the compiled-in map it is checked
/// against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Serving<'a> {
    pub dir: PathBuf,
    pub version: &'a str,
    pub files: &'a BTreeMap<String, String>,
}

/// The per-engine download state machines over `<app local data>/extensions`, and the background
/// updates of engines an app update re-pinned.
pub struct ExtensionStore {
    root: PathBuf,
    engines: Arc<BTreeMap<String, Engine>>,
    fetch: Arc<dyn Fetch>,
    slots: Mutex<HashMap<String, Slot>>,
    notify: OnceLock<Notify>,
    switch: OnceLock<Switch>,
    closing: AtomicBool,
    cleanup: OnceLock<()>,
    /// The version each engine is served from this session. Chosen the first time it is asked
    /// for, and changed only by a finished update ([`Self::activate`]), so a window that loaded
    /// one release never fetches files of another.
    active: RwLock<HashMap<String, String>>,
    /// `updates.json`.
    updates: Mutex<BTreeMap<String, UpdateRecord>>,
    /// Updates waiting their turn: one runs at a time, the selected engine's first.
    queue: Mutex<std::collections::VecDeque<String>>,
    /// The update running from the queue.
    updating: Mutex<Option<String>>,
    /// When a failed update is tried again (Unix seconds), for the status.
    retry_at: Mutex<HashMap<String, u64>>,
    retry_delays: Vec<Duration>,
}

impl ExtensionStore {
    pub fn new(root: PathBuf, engines: impl Into<Arc<BTreeMap<String, Engine>>>, fetch: Arc<dyn Fetch>) -> Arc<Self> {
        Self::with_retry_delays(root, engines, fetch, RETRY_DELAYS.to_vec())
    }

    pub fn with_retry_delays(
        root: PathBuf,
        engines: impl Into<Arc<BTreeMap<String, Engine>>>,
        fetch: Arc<dyn Fetch>,
        retry_delays: Vec<Duration>,
    ) -> Arc<Self> {
        // A missing or unreadable record is no outstanding update: launch plans afresh.
        let updates =
            fs::read(root.join(UPDATES)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Arc::new(Self {
            root,
            engines: engines.into(),
            fetch,
            slots: Mutex::new(HashMap::new()),
            notify: OnceLock::new(),
            switch: OnceLock::new(),
            closing: AtomicBool::new(false),
            cleanup: OnceLock::new(),
            active: RwLock::new(HashMap::new()),
            updates: Mutex::new(updates),
            queue: Mutex::new(Default::default()),
            updating: Mutex::new(None),
            retry_at: Mutex::new(HashMap::new()),
            retry_delays,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn on_change(&self, notify: impl Fn(&str, bool) + Send + Sync + 'static) {
        let _ = self.notify.set(Arc::new(notify));
    }

    /// Called once a finished update moves an engine onto its new release: the windows running
    /// that engine reload onto it.
    pub fn on_switch(&self, switch: impl Fn(&str) + Send + Sync + 'static) {
        let _ = self.switch.set(Arc::new(switch));
    }

    fn with_slot<R>(&self, id: &str, f: impl FnOnce(&mut Slot) -> R) -> Option<R> {
        let engine = self.engines.get(id)?;
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        let slot = slots.entry(id.to_string()).or_insert_with(|| Slot {
            phase: scan_disk(&self.root, engine),
            control: None,
            wipe: false,
        });
        Some(f(slot))
    }

    fn emit(&self, id: &str, transition: bool) {
        if let Some(notify) = self.notify.get() {
            notify(id, transition);
        }
    }

    /// The pinned release's phase.
    pub fn phase(&self, id: &str) -> Phase {
        self.with_slot(id, |slot| {
            // A tree removed behind the store's back is not ready any more.
            if slot.phase == Phase::Ready && slot.control.is_none() {
                if let Some(engine) = self.engines.get(id) {
                    if !version_dir(&self.root, engine).is_dir() {
                        slot.phase = scan_disk(&self.root, engine);
                    }
                }
            }
            slot.phase.clone()
        })
        .unwrap_or(Phase::Absent)
    }

    /// The tree an engine is served from: the session's active version while its tree is there,
    /// else the pinned release when installed, else the earlier release an app update left.
    pub fn serving(&self, id: &str) -> Option<Serving<'_>> {
        let engine = self.engines.get(id)?;
        let release = |version: &str| {
            if version == engine.pin.version {
                Some((engine.pin.version.as_str(), &engine.files))
            } else {
                engine.previous().iter().find(|r| r.version == version).map(|r| (r.version.as_str(), &r.files))
            }
        };
        let mut active = self.active.write().unwrap_or_else(|p| p.into_inner());
        if let Some(current) = active.get(id).cloned() {
            if let Some((version, files)) = release(&current) {
                let dir = self.root.join(id).join(version);
                if dir.is_dir() {
                    return Some(Serving { dir, version, files });
                }
            }
            active.remove(id);
        }
        let (version, files) = if version_dir(&self.root, engine).is_dir() {
            (engine.pin.version.as_str(), &engine.files)
        } else {
            let release = installed_previous(&self.root, engine)?;
            (release.version.as_str(), &release.files)
        };
        active.insert(id.to_string(), version.to_string());
        Some(Serving { dir: self.root.join(id).join(version), version, files })
    }

    /// The earlier release an engine is served from while its pinned one downloads, if it is.
    pub fn serving_previous(&self, id: &str) -> Option<String> {
        let engine = self.engines.get(id)?;
        self.serving(id).map(|s| s.version.to_string()).filter(|version| *version != engine.pin.version)
    }

    /// When a failed update is tried again, if it will be this session.
    pub fn retry_at(&self, id: &str) -> Option<u64> {
        self.retry_at.lock().unwrap_or_else(|p| p.into_inner()).get(id).copied()
    }

    /// The pinned version's tree when it is installed.
    #[cfg(test)]
    pub fn ready_dir(&self, id: &str) -> Option<PathBuf> {
        let engine = self.engines.get(id)?;
        let dir = version_dir(&self.root, engine);
        (self.phase(id) == Phase::Ready && dir.is_dir()).then_some(dir)
    }

    /// Removes leftovers for every engine (other versions, staging, stray parts), keeping an
    /// earlier release still in use. Start-up only.
    pub fn clean_all(&self) -> Vec<String> {
        self.engines
            .values()
            .flat_map(|engine| {
                clean(&self.root, engine, None).into_iter().map(move |name| format!("{}/{name}", engine.pin.id))
            })
            .collect()
    }

    // A worker may start immediately after setup. Never let startup cleanup sweep
    // its staging directory or remove an old tree retained during a live switch.
    fn ensure_clean(&self) {
        self.cleanup.get_or_init(|| {
            let removed = self.clean_all();
            if !removed.is_empty() {
                report(json!({ "check": "extension-store-cleaned", "removed": removed }));
            }
        });
    }

    /// Start, resume or retry. A no-op while one runs or once ready.
    pub fn start(self: &Arc<Self>, id: &str) {
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        let Some(engine) = self.engines.get(id) else { return };
        self.retry_at.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
        let control = self.with_slot(id, |slot| {
            if let Some(control) = &slot.control {
                control.store(RUN, Ordering::SeqCst);
                return None;
            }
            if slot.phase == Phase::Ready {
                return None;
            }
            let control = Arc::new(AtomicU8::new(RUN));
            slot.control = Some(control.clone());
            slot.wipe = false;
            slot.phase = Phase::Downloading {
                file: engine.zip_file().name,
                received: 0,
                total: 0,
                overall_received: slot.phase.overall_received(engine.pin.asset.size),
            };
            Some(control)
        });
        let Some(Some(control)) = control else { return };
        self.emit(id, true);
        let store = self.clone();
        let worker = control.clone();
        let owned = id.to_string();
        let spawned = std::thread::Builder::new().name(format!("kimochi-{id}-download")).spawn(move || {
            store.ensure_clean();
            let outcome = store.download(&owned, &worker);
            store.finish(&owned, &worker, outcome);
        });
        if let Err(e) = spawned {
            self.finish(id, &control, Err(Stop::Failed(format!("could not start the download: {e}"))));
        }
    }

    pub fn pause(&self, id: &str) {
        self.with_slot(id, |slot| {
            if let Some(control) = &slot.control {
                control.store(PAUSE, Ordering::SeqCst);
            }
        });
    }

    /// Stops a download and removes what it fetched, unless the engine is ready. An update's
    /// earlier release stays, and stays in use.
    pub fn cancel(&self, id: &str) -> Result<(), String> {
        if self.phase(id) == Phase::Ready {
            return Ok(());
        }
        let keep = self.engines.get(id).is_some_and(|engine| installed_previous(&self.root, engine).is_some());
        self.discard(id, !keep)
    }

    /// Stops any download and removes the engine's files, ready or not, and any earlier release.
    /// Never its dictionaries: those are in the WebView's storage for its origin, and in
    /// `chrome-local-<id>.json`.
    pub fn delete(&self, id: &str) -> Result<(), String> {
        self.discard(id, true)
    }

    fn discard(&self, id: &str, wipe: bool) -> Result<(), String> {
        let Some(engine) = self.engines.get(id) else {
            return Err(format!("unknown engine {id}"));
        };
        let dir = self.root.join(id);
        let result = self.with_slot(id, |slot| {
            if let Some(control) = &slot.control {
                slot.wipe = wipe;
                control.store(CANCEL, Ordering::SeqCst);
                return Ok(());
            }
            let removed = if wipe { remove_dir(&dir) } else { remove_pinned(&self.root, engine) };
            slot.phase = scan_disk(&self.root, engine);
            removed.map_err(|e| format!("could not remove {}: {e}", dir.display()))
        });
        if wipe {
            // Removed: nothing is left to update, now or on a later launch.
            self.forget_update(id);
            self.active.write().unwrap_or_else(|p| p.into_inner()).remove(id);
        }
        forget_verified(id);
        self.emit(id, true);
        result.unwrap_or(Ok(()))
    }

    /// Pauses every worker and waits up to `wait` for them; their `.part` files are kept.
    pub fn shutdown(&self, wait: Duration) {
        self.closing.store(true, Ordering::SeqCst);
        let running = || {
            let slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
            let mut any = false;
            for control in slots.values().filter_map(|s| s.control.as_ref()) {
                control.store(PAUSE, Ordering::SeqCst);
                any = true;
            }
            any
        };
        let deadline = Instant::now() + wait;
        while running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn set_phase(&self, id: &str, phase: Phase, transition: bool) {
        self.with_slot(id, |slot| slot.phase = phase);
        self.emit(id, transition);
    }

    /// The worker: the zip (unless a verified one is already there), then the unpack.
    fn download(&self, id: &str, control: &AtomicU8) -> Result<(), Stop> {
        let engine = self.engines.get(id).ok_or_else(|| Stop::Failed(format!("unknown engine {id}")))?;
        let dir = self.root.join(id);
        fs::create_dir_all(&dir).map_err(|e| Stop::Failed(format!("could not create {}: {e}", dir.display())))?;
        let file = engine.zip_file();
        let zip = dir.join(&file.name);
        let size = file.size;
        if zip.exists() {
            self.set_phase(id, Phase::Verifying { file: file.name.clone(), overall_received: size }, true);
            if sha256_file(&zip).ok().as_deref() != Some(file.sha256.as_str()) {
                let _ = fs::remove_file(&zip);
            }
        }
        if !zip.exists() {
            let mut last: Option<Instant> = None;
            let mut progress = |event: Progress| {
                let (phase, transition) = match event {
                    Progress::Bytes(received) => (
                        Phase::Downloading {
                            file: file.name.clone(),
                            received,
                            total: size,
                            overall_received: received,
                        },
                        false,
                    ),
                    Progress::Verifying => (Phase::Verifying { file: file.name.clone(), overall_received: size }, true),
                };
                if transition || last.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL) {
                    last = Some(Instant::now());
                    self.set_phase(id, phase, transition);
                }
            };
            crate::download_mirror::download_file(self.fetch.as_ref(), &dir, &file, control, &mut progress)?;
        }
        self.set_phase(id, Phase::Verifying { file: "unpacking".into(), overall_received: size }, true);
        self.install(engine, &zip, control)
    }

    /// Unpack the verified zip into a staging directory, verify every file, then rename it into
    /// place, record it, and remove the zip. Leftovers are cleaned once the new tree is the one in
    /// use ([`Self::activate`]): until then an earlier release may still be serving windows.
    fn install(&self, engine: &Engine, zip: &Path, control: &AtomicU8) -> Result<(), Stop> {
        let dir = self.root.join(&engine.pin.id);
        let version = &engine.pin.version;
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(STAGING) {
                let _ = remove_dir(&entry.path());
            }
        }
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let staging = dir.join(format!("{STAGING}{version}-{}-{nanos}", std::process::id()));
        fs::create_dir(&staging).map_err(|e| Stop::Failed(format!("could not create {}: {e}", staging.display())))?;
        let unpacked = fs::read(zip)
            .map_err(|e| Stop::Failed(format!("could not read the download: {e}")))
            .and_then(|bytes| unpack(&bytes, &staging, &engine.pin.unpack.strip_prefix, &engine.files, control));
        if let Err(stop) = unpacked {
            let _ = remove_dir(&staging);
            if matches!(stop, Stop::Failed(_)) {
                // The zip matched its pin, so a mismatch is a pin/map disagreement or local
                // interference (an antivirus quarantine); fetching it again is the only retry.
                let _ = fs::remove_file(zip);
            }
            return Err(stop);
        }
        let target = version_dir(&self.root, engine);
        let _ = remove_dir(&target);
        if let Err(e) = rename_with_retry(&staging, &target) {
            let _ = remove_dir(&staging);
            return Err(Stop::Failed(format!("could not move {} into place: {e}", engine.pin.name)));
        }
        let record = json!({
            "version": version,
            "assetSha256": engine.pin.asset.sha256,
            "verifiedAt": unix_now(),
        });
        let _ = fs::write(dir.join(INSTALLED), serde_json::to_vec_pretty(&record).unwrap_or_default());
        let _ = fs::remove_file(zip);
        forget_verified(&engine.pin.id);
        Ok(())
    }

    /// The pinned release is installed: serve it from now on. When an earlier one was being
    /// served, that one stays on disk until the next launch (a window mid-reload may still ask
    /// for its files) and the switch hook reloads the engine's windows onto the new one.
    fn activate(&self, engine: &Engine) {
        let id = &engine.pin.id;
        let was = self.active.write().unwrap_or_else(|p| p.into_inner()).insert(id.clone(), engine.pin.version.clone());
        forget_verified(id);
        let switched = was.as_deref().filter(|version| *version != engine.pin.version);
        clean(&self.root, engine, switched);
        self.forget_update(id);
        if let Some(from) = switched {
            report(
                json!({ "check": "extension-update-switched", "engine": id, "from": from, "to": engine.pin.version }),
            );
            if let Some(switch) = self.switch.get() {
                switch(id);
            }
        }
    }

    fn finish(self: &Arc<Self>, id: &str, control: &AtomicU8, outcome: Result<(), Stop>) {
        let Some(engine) = self.engines.get(id) else { return };
        let dir = self.root.join(id);
        // Before the slot goes idle, so whoever sees it finished sees the new release served (or
        // the failure counted and its retry scheduled).
        if outcome.is_ok() {
            self.activate(engine);
        }
        if matches!(outcome, Err(Stop::Failed(_))) {
            self.update_failed(id);
        }
        let restart = self
            .with_slot(id, |slot| {
                slot.control = None;
                let stopped = matches!(outcome, Err(Stop::Paused | Stop::Cancelled));
                let wipe = std::mem::take(&mut slot.wipe);
                slot.phase = match outcome {
                    Ok(()) => Phase::Ready,
                    Err(Stop::Cancelled) => {
                        let removed = if wipe || installed_previous(&self.root, engine).is_none() {
                            remove_dir(&dir)
                        } else {
                            remove_pinned(&self.root, engine)
                        };
                        match removed {
                            Ok(()) => Phase::Absent,
                            Err(e) => Phase::Failed {
                                message: format!("could not remove {}: {e}", dir.display()),
                                overall_received: 0,
                            },
                        }
                    }
                    Err(Stop::Paused) => match scan_disk(&self.root, engine) {
                        Phase::Paused { overall_received } => Phase::Paused { overall_received },
                        _ => Phase::Paused { overall_received: 0 },
                    },
                    Err(Stop::Failed(message)) => Phase::Failed {
                        message,
                        overall_received: scan_disk(&self.root, engine).overall_received(engine.pin.asset.size),
                    },
                };
                stopped && control.load(Ordering::SeqCst) == RUN
            })
            .unwrap_or(false);
        self.emit(id, true);
        if restart {
            self.start(id);
            return;
        }
        let mut updating = self.updating.lock().unwrap_or_else(|p| p.into_inner());
        if updating.as_deref() == Some(id) {
            *updating = None;
            drop(updating);
            self.pump();
        }
    }

    // ------------------------------------------------------------ updates

    fn save_updates(&self, updates: &BTreeMap<String, UpdateRecord>) {
        let path = self.root.join(UPDATES);
        let temp = self.root.join(format!("{UPDATES}.tmp"));
        let written = fs::create_dir_all(&self.root)
            .and_then(|()| fs::write(&temp, serde_json::to_vec_pretty(updates).unwrap_or_default()))
            .and_then(|()| rename_with_retry(&temp, &path));
        if let Err(e) = written {
            report(json!({ "check": "extension-update-record", "error": e.to_string() }));
        }
    }

    fn forget_update(&self, id: &str) {
        self.retry_at.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
        self.queue.lock().unwrap_or_else(|p| p.into_inner()).retain(|queued| queued != id);
        let mut updates = self.updates.lock().unwrap_or_else(|p| p.into_inner());
        if updates.remove(id).is_some() {
            self.save_updates(&updates);
        }
    }

    /// The update records.
    #[cfg(test)]
    pub fn update_records(&self) -> BTreeMap<String, UpdateRecord> {
        self.updates.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// At launch: plan every engine's update ([`plan_update`]) and start the ones due, one at a
    /// time and `selected`'s first. Only engines the user downloaded and kept are updated; the
    /// windows keep running an engine's earlier release (when it is one the build still knows)
    /// until the new one is verified. Returns the engines queued.
    pub fn start_updates(self: &Arc<Self>, selected: &str) -> Vec<String> {
        let mut queued = Vec::new();
        {
            let mut updates = self.updates.lock().unwrap_or_else(|p| p.into_inner());
            let before = updates.clone();
            for (id, engine) in self.engines.iter() {
                let (plan, record) = plan_update(
                    updates.get(id),
                    &engine.pin.version,
                    previously_installed(&self.root, engine),
                    version_dir(&self.root, engine).is_dir(),
                );
                match record {
                    Some(record) => updates.insert(id.clone(), record),
                    None => updates.remove(id),
                };
                if let UpdatePlan::Start { new } = plan {
                    report(json!({
                        "check": "extension-update-planned",
                        "engine": id,
                        "to": engine.pin.version,
                        "from": installed_previous(&self.root, engine).map(|r| r.version.clone())
                            .or_else(|| recorded_version(&self.root, engine)),
                        "new": new,
                    }));
                    queued.push(id.clone());
                }
            }
            if *updates != before {
                self.save_updates(&updates);
            }
        }
        queued.sort_by_key(|id| id != selected);
        self.queue.lock().unwrap_or_else(|p| p.into_inner()).extend(queued.iter().cloned());
        self.pump();
        queued
    }

    /// Starts the next queued update, unless one is running. No lock is held across `start`,
    /// whose worker may finish (and pump again) before it returns.
    fn pump(self: &Arc<Self>) {
        loop {
            if self.closing.load(Ordering::SeqCst) {
                return;
            }
            let id = {
                let mut updating = self.updating.lock().unwrap_or_else(|p| p.into_inner());
                if updating.is_some() {
                    return;
                }
                let Some(id) = self.queue.lock().unwrap_or_else(|p| p.into_inner()).pop_front() else {
                    return;
                };
                // Claimed before it starts, so a worker that finishes at once finds it.
                *updating = Some(id.clone());
                id
            };
            self.start(&id);
            // Running now (or already, started by the user): its finish pumps the next one.
            if self.with_slot(&id, |slot| slot.control.is_some()) == Some(true) {
                return;
            }
            let mut updating = self.updating.lock().unwrap_or_else(|p| p.into_inner());
            if updating.as_deref() != Some(id.as_str()) {
                // It finished already, and its finish moved the queue on.
                return;
            }
            // Ready already (the user downloaded it), or it could not start: the next one.
            *updating = None;
        }
    }

    /// A download with an update outstanding failed: count it, and try again later this session
    /// while it has attempts left. The earlier release stays in use throughout.
    fn update_failed(self: &Arc<Self>, id: &str) {
        let failures = {
            let mut updates = self.updates.lock().unwrap_or_else(|p| p.into_inner());
            let Some(record) = updates.get_mut(id) else { return };
            record.failures += 1;
            let failures = record.failures;
            self.save_updates(&updates);
            failures
        };
        if failures >= MAX_UPDATE_FAILURES || self.closing.load(Ordering::SeqCst) {
            return;
        }
        let delay = self
            .retry_delays
            .get(failures as usize - 1)
            .or(self.retry_delays.last())
            .copied()
            .unwrap_or(Duration::from_secs(60));
        self.retry_at.lock().unwrap_or_else(|p| p.into_inner()).insert(id.to_string(), unix_now() + delay.as_secs());
        let store = Arc::downgrade(self);
        let owned = id.to_string();
        let _ = std::thread::Builder::new().name(format!("kimochi-{id}-update-retry")).spawn(move || {
            let due = Instant::now() + delay;
            while Instant::now() < due {
                std::thread::sleep(Duration::from_millis(50).min(delay));
                match store.upgrade() {
                    Some(store) if !store.closing.load(Ordering::SeqCst) => {}
                    _ => return,
                }
            }
            let Some(store) = store.upgrade() else { return };
            // Still failed and still wanted: not retried, removed or finished meanwhile.
            let waiting = store.retry_at.lock().unwrap_or_else(|p| p.into_inner()).remove(&owned).is_some();
            if waiting && matches!(store.phase(&owned), Phase::Failed { .. }) {
                store.queue.lock().unwrap_or_else(|p| p.into_inner()).push_front(owned);
                store.pump();
            }
        });
    }
}

// ---------------------------------------------------------------------------- status

/// The `extension_status` reply and the `extension-download` event payload. The shape of
/// `ModelStatus`, with `engine` an engine id and the pinned `version`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionStatus {
    pub engine: String,
    pub name: String,
    pub version: String,
    /// absent | downloading | paused | failed | verifying | ready
    pub state: &'static str,
    /// Where a ready engine is served from: downloaded | development.
    pub source: Option<&'static str>,
    pub file: Option<String>,
    pub received_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub overall_received: u64,
    pub overall_total: u64,
    pub message: Option<String>,
    /// While the engine runs an earlier release and the pinned one downloads in the background
    /// (an app update moved the pin): that download. The status itself then says `ready`, since
    /// the engine is usable throughout.
    pub update: Option<ExtensionUpdate>,
}

/// An engine's background update: the pinned release's download, beside the earlier release in
/// use. `version` on the status is the release it updates to.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionUpdate {
    /// The release in use until the update is installed.
    pub from: String,
    /// absent (not started, or waiting for the user) | downloading | paused | failed | verifying
    pub state: &'static str,
    pub file: Option<String>,
    pub received_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub overall_received: u64,
    pub overall_total: u64,
    pub message: Option<String>,
    /// When a failed update is tried again this session (Unix seconds).
    pub retry_at: Option<u64>,
}

impl ExtensionStatus {
    pub fn new(engine: &Engine, phase: &Phase, development: bool) -> Self {
        let total = engine.pin.asset.size;
        let (phase, source) = match phase {
            Phase::Ready => (&Phase::Ready, Some("downloaded")),
            Phase::Absent if development => (&Phase::Ready, Some("development")),
            other => (other, None),
        };
        let mut status = ExtensionStatus {
            engine: engine.pin.id.clone(),
            name: engine.pin.name.clone(),
            version: engine.pin.version.clone(),
            state: phase.name(),
            source,
            file: None,
            received_bytes: None,
            total_bytes: None,
            overall_received: phase.overall_received(total),
            overall_total: total,
            message: None,
            update: None,
        };
        match phase {
            Phase::Downloading { file, received, total, .. } => {
                status.file = Some(file.clone());
                status.received_bytes = Some(*received);
                status.total_bytes = Some(*total);
            }
            Phase::Verifying { file, .. } => status.file = Some(file.clone()),
            Phase::Failed { message, .. } => status.message = Some(message.clone()),
            _ => {}
        }
        status
    }

    /// The status of an engine served from the earlier release `from` while this one (the pinned
    /// release's download) is not installed: ready, with the download as its `update`.
    pub fn updating_from(self, from: &str, retry_at: Option<u64>) -> Self {
        if self.state == "ready" {
            return self;
        }
        let total = self.overall_total;
        ExtensionStatus {
            update: Some(ExtensionUpdate {
                from: from.to_string(),
                state: self.state,
                file: self.file,
                received_bytes: self.received_bytes,
                total_bytes: self.total_bytes,
                overall_received: self.overall_received,
                overall_total: total,
                message: self.message,
                retry_at: if self.state == "failed" { retry_at } else { None },
            }),
            state: "ready",
            source: Some("downloaded"),
            file: None,
            received_bytes: None,
            total_bytes: None,
            overall_received: total,
            message: None,
            ..self
        }
    }
}

/// What the activity feed hears about one engine's download: each state change once, progress at
/// most once a second.
#[derive(Default)]
pub struct ExtensionTicker {
    /// The last state seen, and whether it was an update's.
    state: Option<(bool, &'static str)>,
    percent: u64,
    posted: Option<Instant>,
}

impl ExtensionTicker {
    pub fn key(id: &str) -> String {
        format!("extension:{id}")
    }

    /// Whether the last status seen was an update's (or this one is): the selected engine's are
    /// posted, the others' kept quiet.
    pub fn in_update(&self, status: &ExtensionStatus) -> bool {
        status.update.is_some() || matches!(self.state, Some((true, _)))
    }

    pub fn next(&mut self, status: &ExtensionStatus, now: Instant) -> Option<(String, crate::activity::Tone)> {
        use crate::activity::Tone;
        let name = &status.name;
        if let Some(update) = &status.update {
            let pct = percent(update.overall_received, update.overall_total);
            let previous = self.state.replace((true, update.state));
            let changed = previous != Some((true, update.state));
            let version = &status.version;
            let post = match update.state {
                "downloading" => {
                    let due = self.posted.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1));
                    (changed || (due && pct != self.percent))
                        .then(|| (format!("Updating {name} to {version}… {pct}%"), Tone::Busy))
                }
                _ if !changed => None,
                "verifying" => Some((format!("Verifying {name} {version}…"), Tone::Busy)),
                "paused" => Some((format!("{name} update paused at {pct}%"), Tone::Info)),
                "failed" => Some((
                    format!(
                        "{name} update failed: {}. Still using {}{}",
                        update.message.as_deref().unwrap_or("unknown error"),
                        update.from,
                        if update.retry_at.is_some() { "; trying again later" } else { "" }
                    ),
                    Tone::Error,
                )),
                _ => None,
            };
            if post.is_some() {
                self.percent = pct;
                self.posted = Some(now);
            }
            return post;
        }
        let pct = percent(status.overall_received, status.overall_total);
        let previous = self.state.replace((false, status.state));
        if let (Some((true, _)), "ready") = (previous, status.state) {
            self.posted = Some(now);
            return Some((format!("{name} updated to {}", status.version), Tone::Ok));
        }
        let previous = previous.map(|(_, state)| state);
        let changed = previous != Some(status.state);
        let post = match status.state {
            "downloading" => {
                let due = self.posted.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1));
                (changed || (due && pct != self.percent)).then(|| (format!("Downloading {name}… {pct}%"), Tone::Busy))
            }
            _ if !changed => None,
            "verifying" => Some((format!("Verifying {name}…"), Tone::Busy)),
            "ready" => previous.is_some().then(|| (format!("{name} ready"), Tone::Ok)),
            "paused" => Some((format!("{name} download paused at {pct}%"), Tone::Info)),
            "failed" => Some((
                format!("{name} download failed: {}", status.message.as_deref().unwrap_or("unknown error")),
                Tone::Error,
            )),
            "absent" => Some(match previous {
                Some("ready") | None => (format!("{name} removed"), Tone::Info),
                Some(_) => (format!("{name} download cancelled"), Tone::Info),
            }),
            _ => None,
        };
        if post.is_some() {
            self.percent = pct;
            self.posted = Some(now);
        }
        post
    }
}

// ---------------------------------------------------------------------------- serving

/// The store, set once at start-up, so serving needs no app handle (the asset provider has none).
static STORE: OnceLock<Arc<ExtensionStore>> = OnceLock::new();
/// Where serving refusals are reported (`record` in main.rs).
static REPORT: OnceLock<Box<dyn Fn(Value) + Send + Sync>> = OnceLock::new();

#[derive(Clone)]
pub struct ServedAsset {
    pub bytes: axum::body::Bytes,
    pub etag: Option<axum::http::HeaderValue>,
    pub mime: axum::http::HeaderValue,
    pub length: axum::http::HeaderValue,
}

impl ServedAsset {
    pub fn new(path: &str, bytes: Vec<u8>, digest: Option<&str>) -> Self {
        let etag =
            digest.map(|hash| axum::http::HeaderValue::from_str(&format!("\"{hash}\"")).expect("quoted SHA-256"));
        let mime = axum::http::HeaderValue::from_static(crate::extensions::mime_for(path));
        let length = axum::http::HeaderValue::from(bytes.len());
        Self { bytes: bytes.into(), etag, mime, length }
    }
}

// Only downloaded pins participate. Never cache development files or host pages.
// The pin maps live for the process lifetime. Borrow their keys instead of allocating
// three strings on every cache hit.
type AssetKey = (&'static str, &'static str, &'static str); // engine, active version, relative path
const CACHE_LIMIT: usize = 48 * 1024 * 1024;

#[derive(Default)]
struct AssetCache<const LIMIT: usize = CACHE_LIMIT> {
    entries: HashMap<AssetKey, ServedAsset>,
    order: VecDeque<AssetKey>,
    size: usize,
    generation: u64,
}

impl<const LIMIT: usize> AssetCache<LIMIT> {
    fn insert(&mut self, key: AssetKey, asset: ServedAsset, generation: u64) {
        let len = asset.bytes.len();
        if self.generation != generation || len > LIMIT || self.entries.contains_key(&key) {
            return;
        }
        while self.size + len > LIMIT {
            let oldest = self.order.pop_front().unwrap();
            self.size -= self.entries.remove(&oldest).unwrap().bytes.len();
        }
        self.size += len;
        self.order.push_back(key);
        self.entries.insert(key, asset);
    }

    fn forget(&mut self, id: &str) {
        // A concurrent miss must not put an evicted release back after a wipe or switch.
        self.generation = self.generation.wrapping_add(1);
        self.order.retain(|key| key.0 != id);
        self.entries.retain(|key, _| key.0 != id);
        self.size = self.entries.values().map(|asset| asset.bytes.len()).sum();
    }
}

fn cache() -> &'static RwLock<AssetCache> {
    static CACHE: OnceLock<RwLock<AssetCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn forget_verified(id: &str) {
    cache().write().unwrap_or_else(|p| p.into_inner()).forget(id);
}

pub fn cached(id: &str, rel: &str) -> Option<ServedAsset> {
    let active = STORE.get()?.active.read().unwrap_or_else(|p| p.into_inner());
    let version = active.get(id)?.as_str();
    cache().read().unwrap_or_else(|p| p.into_inner()).entries.get(&(id, version, rel)).cloned()
}

fn report(value: Value) {
    eprintln!("kimochi: {value}");
    if let Some(report) = REPORT.get() {
        report(value);
    }
}

/// The developer cache `<repo>/extensions/<id>/`, under `tauri dev` only: never in a bundle,
/// debug or release (a bundle never serves code from a compiled-in path of the build machine, and
/// a debug bundle is how the real download is tested), and not with
/// `KIMOCHI_EXTENSIONS_NO_DEV_TREE` set. `tauri dev`'s dev server picks Yomitan's release in the
/// same order as [`serving_files`] (scripts/ext-dev-server.mjs `engineServing`: the pinned
/// download, the earlier release in use, then this cache), so the two agree.
pub fn dev_tree(id: &str) -> Option<PathBuf> {
    if !cfg!(all(dev, debug_assertions)) || std::env::var_os(NO_DEV_TREE).is_some() {
        return None;
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("extensions").join(id);
    dir.join("manifest.json").is_file().then_some(dir)
}

/// The tree an engine is served from and the map its files are checked against: its download
/// (the pinned release, or the earlier one in use while an update downloads), else the debug dev
/// tree.
struct ServingTree {
    dir: PathBuf,
    version: Option<&'static str>,
    files: &'static BTreeMap<String, String>,
    source: &'static str,
}

fn serving_files(id: &str) -> Option<ServingTree> {
    if let Some(serving) = STORE.get().and_then(|store| store.serving(id)) {
        return Some(ServingTree {
            dir: serving.dir,
            version: Some(serving.version),
            files: serving.files,
            source: "downloaded",
        });
    }
    let engine = engine(id)?;
    dev_tree(id).map(|dir| ServingTree { dir, version: None, files: &engine.files, source: "development" })
}

/// The tree an engine is served from: its installed download, else the debug dev tree.
pub fn serving_tree(id: &str) -> Option<(PathBuf, &'static str)> {
    serving_files(id).map(|serving| (serving.dir, serving.source))
}

/// Whether an engine can be served now. `none` and unknown ids never are.
pub fn is_ready(id: &str) -> bool {
    serving_tree(id).is_some()
}

/// `rel` under `tree`, provided no component is a link and the last is a regular file.
pub fn file_without_links(tree: &Path, rel: &str) -> Option<PathBuf> {
    let mut path = tree.to_path_buf();
    let mut segments = rel.split('/').peekable();
    while let Some(segment) = segments.next() {
        path.push(segment);
        let meta = fs::symlink_metadata(&path).ok()?;
        let last = segments.peek().is_none();
        if meta.file_type().is_symlink() || (last && !meta.is_file()) || (!last && !meta.is_dir()) {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // FILE_ATTRIBUTE_REPARSE_POINT: junctions and other reparse points.
            if meta.file_attributes() & 0x400 != 0 {
                return None;
            }
        }
    }
    Some(path)
}

/// Verify every disk read, including a miss after eviction. The cache owns the final
/// representation, so a hit needs neither filesystem access nor another script rewrite.
pub fn read(id: &str, rel: &str) -> Option<ServedAsset> {
    if let Some(asset) = cached(id, rel) {
        return Some(asset);
    }
    let generation = cache().read().unwrap_or_else(|p| p.into_inner()).generation;
    let tree = serving_files(id)?;
    let (path, expected) = tree.files.get_key_value(rel)?;
    let bytes = read_verified(id, &tree.dir, rel, expected)?;
    let (bytes, changed) = if APP_ORIGIN_ENGINES.contains(&id) {
        (bytes, false)
    } else {
        crate::extensions::maybe_transform_js(id, rel, bytes)
    };
    let transformed = changed.then(|| sha256(&bytes));
    let asset = ServedAsset::new(rel, bytes, Some(transformed.as_ref().unwrap_or(expected)));
    if let Some(version) = tree.version {
        let engine = STORE.get()?.engines.get(id)?;
        let key = (engine.pin.id.as_str(), version, path.as_str());
        cache().write().unwrap_or_else(|p| p.into_inner()).insert(key, asset.clone(), generation);
    }
    Some(asset)
}

fn read_verified(id: &str, tree: &Path, rel: &str, expected: &str) -> Option<Vec<u8>> {
    let Some(path) = file_without_links(tree, rel) else {
        if fs::symlink_metadata(tree.join(rel)).is_ok() {
            report(
                json!({ "check": "extension-file-refused", "engine": id, "file": rel, "reason": "not a regular file" }),
            );
        }
        return None;
    };
    let bytes = fs::read(path).ok()?;
    if sha256(&bytes) != expected {
        report(
            json!({ "check": "extension-file-refused", "engine": id, "file": rel, "reason": "does not match the pinned release" }),
        );
        return None;
    }
    Some(bytes)
}

/// The app's asset provider with Yomitan layered in: Yomitan's own paths (exactly the keys of
/// `extensions/yomitan.sha256.json`) are answered by [`read`] from the download, so Yomitan stays
/// at the app origin root, where its users' dictionaries are; every other path (`/app/`, `/ui/`,
/// `/spike/`) is the embedded `dist/`, as before. Installed with `Context::set_assets`.
pub struct EngineAssets<R: tauri::Runtime> {
    embedded: Box<dyn tauri::Assets<R>>,
}

impl<R: tauri::Runtime> EngineAssets<R> {
    pub fn new(embedded: Box<dyn tauri::Assets<R>>) -> Self {
        Self { embedded }
    }
}

/// A placeholder provider, only ever in the context while the real one is being wrapped.
pub struct NoAssets;

impl<R: tauri::Runtime> tauri::Assets<R> for NoAssets {
    fn get(&self, _: &tauri::utils::assets::AssetKey) -> Option<Cow<'_, [u8]>> {
        None
    }
    fn iter(&self) -> Box<tauri::utils::assets::AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }
    fn csp_hashes(
        &self,
        _: &tauri::utils::assets::AssetKey,
    ) -> Box<dyn Iterator<Item = tauri::utils::assets::CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

/// The app-origin engine ([`APP_ORIGIN_ENGINES`]) the windows were built or last reloaded for.
static APP_ORIGIN_ENGINE: Mutex<&'static str> = Mutex::new("yomitan");

/// Records the engine the windows are built or reloaded for: when it is one of
/// [`APP_ORIGIN_ENGINES`], the app origin answers its paths from that engine's download from now
/// on; any other engine (Hachidori, 10ten, none) leaves the choice as it was, since nothing at the
/// app origin loads an engine's files then. Called before the windows are built or reloaded.
pub fn set_app_origin_engine(engine: &str) {
    if let Some(id) = APP_ORIGIN_ENGINES.iter().find(|id| **id == engine) {
        *APP_ORIGIN_ENGINE.lock().unwrap_or_else(|p| p.into_inner()) = id;
    }
}

/// The engine whose files the app origin answers with.
pub fn app_origin_engine() -> &'static str {
    *APP_ORIGIN_ENGINE.lock().unwrap_or_else(|p| p.into_inner())
}

/// The file of `id`'s release an asset key names, if it names one: a path of the release being
/// served (the pinned one when none is).
pub fn engine_path(id: &str, key: &str) -> Option<&'static str> {
    let rel = key.strip_prefix('/').unwrap_or(key);
    let files = match STORE.get().and_then(|store| store.serving(id)) {
        Some(serving) => serving.files,
        None => &engine(id)?.files,
    };
    files.get_key_value(rel).map(|(k, _)| k.as_str())
}

impl<R: tauri::Runtime> tauri::Assets<R> for EngineAssets<R> {
    fn setup(&self, app: &tauri::App<R>) {
        self.embedded.setup(app);
    }

    fn get(&self, key: &tauri::utils::assets::AssetKey) -> Option<Cow<'_, [u8]>> {
        let path: &str = key.as_ref();
        let rel = path.strip_prefix('/').unwrap_or(path);
        if rel.starts_with("app/") || rel.starts_with("ui/") || rel.starts_with("spike/") {
            return self.embedded.get(key);
        }
        let id = app_origin_engine();
        if let Some(asset) = cached(id, rel) {
            return Some(Cow::Owned(settings_host(rel, asset.bytes.to_vec())));
        }
        match engine_path(id, path) {
            Some(rel) => read(id, rel).map(|asset| Cow::Owned(settings_host(rel, asset.bytes.to_vec()))),
            None => self.embedded.get(key),
        }
    }

    fn iter(&self) -> Box<tauri::utils::assets::AssetsIter<'_>> {
        self.embedded.iter()
    }

    fn csp_hashes(
        &self,
        html_path: &tauri::utils::assets::AssetKey,
    ) -> Box<dyn Iterator<Item = tauri::utils::assets::CspHash<'_>> + '_> {
        self.embedded.csp_hashes(html_path)
    }
}

/// WebView2's initial blank frame may receive native initialization without its first
/// navigated document receiving it. Install the relayed host before Yomitan's settings
/// module runs as well; its document-scoped guard makes ordinary initialization a no-op.
fn settings_host(rel: &str, bytes: Vec<u8>) -> Vec<u8> {
    if rel != "settings.html" {
        return bytes;
    }
    let Ok(html) = std::str::from_utf8(&bytes) else {
        return bytes;
    };
    html.replacen("<head>", "<head><script src=\"/spike/panel-shim.js\"></script>", 1).into_bytes()
}

// ---------------------------------------------------------------------------- app glue

fn store(app: &tauri::AppHandle) -> Option<Arc<ExtensionStore>> {
    use tauri::Manager;
    app.try_state::<Arc<ExtensionStore>>().map(|s| s.inner().clone())
}

/// The status the UI shows.
pub fn status(app: &tauri::AppHandle, id: &str) -> Option<ExtensionStatus> {
    let engine = engine(id)?;
    let Some(store) = store(app) else {
        return Some(ExtensionStatus::new(engine, &Phase::Absent, dev_tree(id).is_some()));
    };
    let status = ExtensionStatus::new(engine, &store.phase(id), dev_tree(id).is_some());
    Some(match store.serving_previous(id) {
        Some(from) => status.updating_from(&from, store.retry_at(id)),
        None => status,
    })
}

/// Create the store under `<app local data>/extensions`, clean leftovers, and announce changes
/// (the `extension-download` event, the activity feed, and `on_change`, which main.rs uses to
/// move the windows to a newly usable engine). An update's progress goes to the activity feed
/// only for the engine the dictionary setting names; the others update quietly. `on_switch` is
/// called when a finished update moves an engine onto its new release.
pub fn install(
    app: &tauri::AppHandle,
    report_to: impl Fn(Value) + Send + Sync + 'static,
    on_change: impl Fn(&tauri::AppHandle, &str, bool) + Send + Sync + 'static,
    on_switch: impl Fn(&tauri::AppHandle, &str) + Send + Sync + 'static,
) -> Result<Arc<ExtensionStore>, String> {
    use tauri::{Emitter, Manager};
    let root = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("extensions");
    let _ = REPORT.set(Box::new(report_to));
    let store = ExtensionStore::new(root, Arc::clone(engines()), Arc::new(HttpFetch::default()));
    let _ = STORE.set(store.clone());
    let cleanup = store.clone();
    std::thread::spawn(move || cleanup.ensure_clean());
    let handle = app.clone();
    let tickers: Mutex<HashMap<String, ExtensionTicker>> = Mutex::new(HashMap::new());
    store.on_change(move |id, transition| {
        let Some(current) = status(&handle, id) else { return };
        let selected =
            handle.try_state::<crate::state::Shared>().map(|state| crate::extensions::selected_engine(&state.settings));
        let post = {
            let mut tickers = tickers.lock().unwrap_or_else(|p| p.into_inner());
            let ticker = tickers.entry(id.to_string()).or_default();
            let quiet = ticker.in_update(&current) && selected.as_deref() != Some(id);
            ticker.next(&current, Instant::now()).filter(|_| !quiet)
        };
        if let Some((text, tone)) = post {
            crate::activity::post(&handle, &text, tone, Some(&ExtensionTicker::key(id)));
        }
        let _ = handle.emit("extension-download", current);
        if transition {
            on_change(&handle, id, transition);
        }
    });
    let handle = app.clone();
    store.on_switch(move |id| on_switch(&handle, id));
    app.manage(store.clone());
    Ok(store)
}

/// At launch: update in the background every engine an app update re-pinned that the user had
/// downloaded (`ExtensionStore::start_updates`), `selected`'s first.
pub fn start_updates(app: &tauri::AppHandle, selected: &str) -> Vec<String> {
    store(app).map(|store| store.start_updates(selected)).unwrap_or_default()
}

/// Start the download of an engine the user already chose, when it is not usable: at launch for
/// the selected engine (after a pin bump from a release too old to keep serving, or an upgrade
/// from a build that bundled it; a recent release keeps serving and updates through
/// [`start_updates`]). Paused downloads resume; a failed one waits for Retry.
pub fn ensure_selected(app: &tauri::AppHandle, id: &str) -> bool {
    // `none` (the Yomitan API, which needs no engine) has nothing to download.
    if !IDS.contains(&id) || is_ready(id) {
        return false;
    }
    let Some(store) = store(app) else { return false };
    if !matches!(store.phase(id), Phase::Absent | Phase::Paused { .. }) {
        return false;
    }
    store.start(id);
    true
}

/// Pause every download before the process exits.
pub fn shutdown(app: &tauri::AppHandle) {
    if let Some(store) = store(app) {
        store.shutdown(Duration::from_secs(1));
    }
}

fn id_arg(id: &str) -> Result<&'static str, String> {
    IDS.iter().copied().find(|known| *known == id).ok_or_else(|| format!("invalid: unknown dictionary engine {id}"))
}

async fn act(
    app: tauri::AppHandle,
    engine: String,
    operation: impl FnOnce(Arc<ExtensionStore>, &'static str) -> Result<(), String> + Send + 'static,
) -> Result<ExtensionStatus, String> {
    let id = id_arg(&engine)?;
    let store = store(&app).ok_or_else(|| "native: the engine store is not running".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        operation(store, id).map_err(|e| format!("native: {e}"))?;
        status(&app, id).ok_or_else(|| "native: unknown engine".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extension_status(app: tauri::AppHandle, engine: String) -> Result<ExtensionStatus, String> {
    let id = id_arg(&engine)?;
    status(&app, id).ok_or_else(|| "native: unknown engine".into())
}

#[tauri::command]
pub async fn extension_download_start(app: tauri::AppHandle, engine: String) -> Result<ExtensionStatus, String> {
    act(app, engine, |store, id| {
        store.start(id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn extension_download_resume(app: tauri::AppHandle, engine: String) -> Result<ExtensionStatus, String> {
    extension_download_start(app, engine).await
}

#[tauri::command]
pub async fn extension_download_retry(app: tauri::AppHandle, engine: String) -> Result<ExtensionStatus, String> {
    extension_download_start(app, engine).await
}

#[tauri::command]
pub async fn extension_download_pause(app: tauri::AppHandle, engine: String) -> Result<ExtensionStatus, String> {
    act(app, engine, |store, id| {
        store.pause(id);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn extension_download_cancel(app: tauri::AppHandle, engine: String) -> Result<ExtensionStatus, String> {
    act(app, engine, |store, id| store.cancel(id)).await
}

/// Removes a downloaded engine. Refused for the engine the dictionary setting names: removing it
/// would leave the reader with no dictionary behind the user's back (switch first).
#[tauri::command]
pub async fn extension_delete(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::state::Shared>,
    engine: String,
) -> Result<ExtensionStatus, String> {
    let selected = crate::extensions::selected_engine(&state.settings);
    if selected == engine {
        return Err(format!(
            "invalid: {engine} is the engine in use; switch to another in Settings → Dictionary first"
        ));
    }
    act(app, engine, |store, id| store.delete(id)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_install_the_host_after_blank_frame_navigation() {
        let html = b"<!doctype html><html><head><title>Settings</title></head></html>".to_vec();
        let patched = settings_host("settings.html", html.clone());
        assert!(String::from_utf8(patched).unwrap().contains("<head><script src=\"/spike/panel-shim.js\"></script>"));
        assert_eq!(settings_host("other.html", html.clone()), html);
        assert_eq!(settings_host("settings.html", vec![255]), vec![255]);
    }
    use crate::model_store::{Body, Opened};
    use std::sync::atomic::AtomicUsize;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "kimochi-extension-store-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// `{name, data, method, mode, flags, crc}`, directories ending in `/`; the test twin of
    /// `makeZip` in scripts/sync-extension.test.mjs.
    #[derive(Clone)]
    struct Item {
        name: &'static str,
        data: Vec<u8>,
        method: u16,
        mode: u32,
        flags: u16,
        crc: Option<u32>,
    }
    fn item(name: &'static str, data: &[u8]) -> Item {
        Item { name, data: data.to_vec(), method: 8, mode: 0o100644, flags: 0, crc: None }
    }

    fn make_zip(items: &[Item]) -> Vec<u8> {
        let mut locals = Vec::new();
        let mut centrals = Vec::new();
        for it in items {
            let stored = if it.method == 8 {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(&it.data).unwrap();
                e.finish().unwrap()
            } else {
                it.data.clone()
            };
            let crc = it.crc.unwrap_or_else(|| crc32fast::hash(&it.data));
            let offset = locals.len() as u32;
            let name = it.name.as_bytes();
            let mut local = vec![0u8; 30];
            local[0..4].copy_from_slice(&LOCAL.to_le_bytes());
            local[6..8].copy_from_slice(&it.flags.to_le_bytes());
            local[8..10].copy_from_slice(&it.method.to_le_bytes());
            local[14..18].copy_from_slice(&crc.to_le_bytes());
            local[18..22].copy_from_slice(&(stored.len() as u32).to_le_bytes());
            local[22..26].copy_from_slice(&(it.data.len() as u32).to_le_bytes());
            local[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
            locals.extend_from_slice(&local);
            locals.extend_from_slice(name);
            locals.extend_from_slice(&stored);
            let mut central = vec![0u8; 46];
            central[0..4].copy_from_slice(&CENTRAL.to_le_bytes());
            central[4..6].copy_from_slice(&((3u16 << 8) | 20).to_le_bytes());
            central[8..10].copy_from_slice(&it.flags.to_le_bytes());
            central[10..12].copy_from_slice(&it.method.to_le_bytes());
            central[16..20].copy_from_slice(&crc.to_le_bytes());
            central[20..24].copy_from_slice(&(stored.len() as u32).to_le_bytes());
            central[24..28].copy_from_slice(&(it.data.len() as u32).to_le_bytes());
            central[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            central[38..42].copy_from_slice(&(it.mode << 16).to_le_bytes());
            central[42..46].copy_from_slice(&offset.to_le_bytes());
            centrals.extend_from_slice(&central);
            centrals.extend_from_slice(name);
        }
        let mut end = vec![0u8; 22];
        end[0..4].copy_from_slice(&EOCD.to_le_bytes());
        end[8..10].copy_from_slice(&(items.len() as u16).to_le_bytes());
        end[10..12].copy_from_slice(&(items.len() as u16).to_le_bytes());
        end[12..16].copy_from_slice(&(centrals.len() as u32).to_le_bytes());
        end[16..20].copy_from_slice(&(locals.len() as u32).to_le_bytes());
        [locals, centrals, end].concat()
    }

    fn sha(bytes: &[u8]) -> String {
        sha256(bytes)
    }

    fn map(items: &[(&str, &[u8])]) -> BTreeMap<String, String> {
        items.iter().map(|(n, d)| (n.to_string(), sha(d))).collect()
    }

    fn run() -> AtomicU8 {
        AtomicU8::new(RUN)
    }

    #[test]
    fn the_compiled_in_pins_parse_and_name_every_engine() {
        let engines = engines();
        assert_eq!(engines.keys().map(String::as_str).collect::<Vec<_>>(), {
            let mut ids = IDS.to_vec();
            ids.sort();
            ids
        });
        assert_eq!(engines["yomitan"].pin.version, "26.11.25.0");
        assert_eq!(engines["yomitan"].files.len(), 422);
        assert!(engines["yomitan"].files.contains_key("js/comm/api.js"));
        for engine in engines.values() {
            engine.previous();
            // Upstream's own release, or (OwOtan and Fushi, which publish no Chrome build to
            // download) the one Kimochi builds from its tag (scripts/build-owotan.mjs,
            // build-fushi.mjs) and hosts beside its mirror.
            let hosted = ["owotan", "fushi"].contains(&engine.pin.id.as_str())
                && engine
                    .pin
                    .asset
                    .url
                    .starts_with(&format!("https://downloads.kimochiapp.com/extensions/{}/", engine.pin.id));
            assert!(hosted || engine.pin.asset.url.starts_with("https://github.com/"));
            assert!(engine.pin.asset.size > 1_000_000);
        }
        // The scheme engines are a subset of the downloadable ones.
        for id in crate::extensions::IDS {
            assert!(engines.contains_key(*id));
        }
    }

    #[test]
    fn pins_with_unsafe_paths_or_missing_fields_are_refused() {
        let good = format!(
            r#"{{"id":"demo","name":"Demo","version":"1.0","asset":{{"url":"https://x/y.zip","sha256":"{}","size":5}}}}"#,
            "a".repeat(64)
        );
        let files = |name: &str| format!(r#"{{"manifest.json":"{0}","{name}":"{0}"}}"#, "b".repeat(64));
        assert!(Engine::parse("demo", &good, &files("js/a.js"), "[]").is_ok());
        for bad in ["../x.js", "/abs.js", "a\\\\b.js", "a//b.js", "./a.js", "installed.json"] {
            assert!(Engine::parse("demo", &good, &files(bad), "[]").is_err(), "{bad}");
        }
        assert!(Engine::parse("other", &good, &files("a.js"), "[]").is_err());
        assert!(Engine::parse("demo", &good.replace("https://", "http://"), &files("a.js"), "[]").is_err());
        assert!(Engine::parse("demo", &good.replace("\"size\":5", "\"size\":0"), &files("a.js"), "[]").is_err());
        assert!(Engine::parse("demo", &good.replace("1.0", "../1"), &files("a.js"), "[]").is_err());
        assert!(Engine::parse("demo", &good, r#"{"a.js":"x"}"#, "[]").is_err());
        // Earlier releases: plain names, never the pinned one, each listed once, safe maps.
        let release = |version: &str, name: &str| format!(r#"{{"version":"{version}","files":{}}}"#, files(name));
        let parsed = Engine::parse("demo", &good, &files("a.js"), "[]").unwrap();
        assert_eq!(parsed.parse_previous(&format!("[{}]", release("0.9", "b.js"))).unwrap()[0].version, "0.9");
        for bad in [
            format!("[{}]", release("1.0", "b.js")),
            format!("[{}]", release("../0", "b.js")),
            format!("[{},{}]", release("0.9", "b.js"), release("0.9", "c.js")),
            format!("[{}]", release("0.9", "../b.js")),
            "{}".to_string(),
        ] {
            assert!(parsed.parse_previous(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn safe_entry_path_matches_the_node_rules() {
        assert_eq!(safe_entry_path("css/options.css").unwrap(), "css/options.css");
        assert_eq!(safe_entry_path("./a//b/").unwrap(), "a/b");
        for bad in ["../x", "a/../../x", "a/..", "/etc/passwd", "C:/x", "c:x", "a\\..\\x", "a\0b", ""] {
            assert!(safe_entry_path(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn unpack_writes_exactly_the_pinned_files() {
        let dir = TempDir::new("unpack");
        let a = b"manifest".to_vec();
        let b = b"console.log(1)".repeat(50);
        let zip = make_zip(&[item("js/", b""), item("manifest.json", &a), Item { method: 0, ..item("js/bg.js", &b) }]);
        let expected = map(&[("manifest.json", &a), ("js/bg.js", &b)]);
        let out = dir.0.join("out");
        fs::create_dir(&out).unwrap();
        unpack(&zip, &out, "", &expected, &run()).unwrap();
        assert_eq!(fs::read(out.join("js/bg.js")).unwrap(), b);
        assert_eq!(fs::read(out.join("manifest.json")).unwrap(), a);
    }

    #[test]
    fn parallel_unpack_checks_every_file_and_rejects_duplicates_and_interruptions() {
        let dir = TempDir::new("parallel");
        let items = [
            item("a/1.js", b"1"),
            item("a/2.js", b"22"),
            item("b/c/3", b"333"),
            item("four", b"4444"),
            item("empty", b""),
        ];
        let expected = items.iter().map(|it| (it.name.to_owned(), sha(&it.data))).collect();
        let zip = make_zip(&items);
        for (signal, stop) in [(PAUSE, Stop::Paused), (CANCEL, Stop::Cancelled)] {
            assert_eq!(unpack(&zip, &dir.0, "", &expected, &AtomicU8::new(signal)), Err(stop));
        }
        let duplicate = make_zip(&[item("a/1.js", b"1"), item("a/1.js", b"1")]);
        assert!(unpack(&duplicate, &dir.0, "", &expected, &run()).is_err());
        unpack(&zip, &dir.0, "", &expected, &run()).unwrap();
        for it in items {
            assert_eq!(fs::read(dir.0.join(it.name)).unwrap(), it.data);
        }
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_parent_is_checked_again_on_disk_reads() {
        let dir = TempDir::new("parent-link");
        let parent = dir.0.join("js");
        fs::create_dir(&parent).unwrap();
        fs::write(parent.join("a.js"), b"ok").unwrap();
        let read = || read_verified("demo", &dir.0, "js/a.js", &sha(b"ok"));
        assert!(read().is_some());
        let moved = dir.0.join("moved");
        fs::rename(&parent, &moved).unwrap();
        std::os::unix::fs::symlink(moved, parent).unwrap();
        assert!(read().is_none());
    }

    #[test]
    fn unpack_strips_a_prefix_and_refuses_entries_outside_it() {
        let dir = TempDir::new("prefix");
        let a = b"{}".to_vec();
        let zip = make_zip(&[item("ext/", b""), item("ext/manifest.json", &a)]);
        let out = dir.0.join("out");
        fs::create_dir(&out).unwrap();
        unpack(&zip, &out, "ext", &map(&[("manifest.json", &a)]), &run()).unwrap();
        assert!(out.join("manifest.json").is_file());
        let zip = make_zip(&[item("ext/manifest.json", &a), item("other.js", b"x")]);
        let out = dir.0.join("out2");
        fs::create_dir(&out).unwrap();
        let Err(Stop::Failed(m)) = unpack(&zip, &out, "ext", &map(&[("manifest.json", &a)]), &run()) else { panic!() };
        assert!(m.contains("outside"), "{m}");
    }

    #[test]
    fn unpack_refuses_traversal_symlinks_encryption_bad_crc_and_odd_methods() {
        let dir = TempDir::new("unsafe");
        let fail = |items: &[Item]| {
            let out = dir.0.join(format!("o{}", items.len() + items[0].name.len()));
            let _ = fs::remove_dir_all(&out);
            fs::create_dir(&out).unwrap();
            match unpack(&make_zip(items), &out, "", &BTreeMap::new(), &run()) {
                Err(Stop::Failed(m)) => {
                    // Nothing escaped the staging directory.
                    assert!(!dir.0.join("evil.js").exists());
                    m
                }
                other => panic!("{other:?}"),
            }
        };
        assert!(fail(&[item("../evil.js", b"x")]).contains("escapes"));
        assert!(fail(&[item("/evil.js", b"x")]).contains("absolute"));
        assert!(fail(&[item("a\\..\\evil.js", b"x")]).contains("backslash"));
        assert!(fail(&[Item { mode: 0o120777, ..item("link", b"/etc/passwd") }]).contains("symlink"));
        assert!(fail(&[Item { flags: 1, ..item("secret.js", b"x") }]).contains("Encrypted"));
        assert!(fail(&[Item { crc: Some(1), ..item("bad.js", b"payload") }]).contains("CRC"));
        assert!(fail(&[Item { method: 12, ..item("bz.js", b"x") }]).contains("compression method"));
        assert!(fail(&[item("a.js", b"x"), item("a.js", b"y")]).contains("a.js"));
    }

    #[test]
    fn unpack_reports_missing_changed_and_added_files() {
        let dir = TempDir::new("compare");
        let out = dir.0.join("out");
        fs::create_dir(&out).unwrap();
        let zip = make_zip(&[item("manifest.json", b"{}"), item("extra.js", b"x"), item("bg.js", b"changed")]);
        let expected = map(&[("manifest.json", b"{}"), ("bg.js", b"original"), ("gone.js", b"y")]);
        let Err(Stop::Failed(m)) = unpack(&zip, &out, "", &expected, &run()) else { panic!() };
        assert!(m.contains("changed: bg.js"), "{m}");
        assert!(m.contains("missing: gone.js"), "{m}");
        assert!(m.contains("added: extra.js"), "{m}");
        assert!(zip_entries(b"not a zip").is_err());
    }

    #[test]
    fn cached_assets_are_versioned_bounded_and_cannot_return_after_invalidation() {
        let mut cache = AssetCache::<4>::default();
        let key = |version: &'static str| ("demo", version, "a.js");
        let asset = ServedAsset::new("a.js", b"test".to_vec(), Some("tag"));
        cache.insert(key("1"), asset.clone(), 0);
        cache.insert(key("1"), asset.clone(), 0);
        assert_eq!(cache.size, 4);
        assert!(!cache.entries.contains_key(&key("2")));
        cache.insert(key("2"), asset.clone(), 0);
        assert!(!cache.entries.contains_key(&key("1")));
        assert!(cache.entries.contains_key(&key("2")));
        assert_eq!(cache.size, 4);
        cache.forget("demo");
        cache.insert(key("1"), asset, 0);
        assert!(cache.entries.is_empty() && cache.order.is_empty());
        assert_eq!(cache.size, 0);
    }

    #[test]
    fn served_files_are_allowlisted_link_free_and_verified_on_disk_reads() {
        let dir = TempDir::new("serve");
        let tree = dir.0.join("tree");
        fs::create_dir_all(tree.join("js")).unwrap();
        fs::write(tree.join("js/a.js"), b"good").unwrap();
        let good = sha(b"good");
        assert_eq!(read_verified("t1", &tree, "js/a.js", &good).as_deref(), Some(&b"good"[..]));
        fs::write(tree.join("js/a.js"), b"tampered").unwrap();
        assert!(read_verified("t1", &tree, "js/a.js", &good).is_none());
        assert!(read_verified("t2", &tree, "js/a.js", &sha(b"other")).is_none());
        assert!(read_verified("t3", &tree, "js/missing.js", &good).is_none());
        assert!(file_without_links(&tree, "js").is_none(), "a directory is not a file");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tree.join("js/a.js"), tree.join("link.js")).unwrap();
            assert!(file_without_links(&tree, "link.js").is_none());
            std::os::unix::fs::symlink(tree.join("js"), tree.join("dirlink")).unwrap();
            assert!(file_without_links(&tree, "dirlink/a.js").is_none());
            assert!(read_verified("t4", &tree, "link.js", &good).is_none());
        }
        // Yomitan's asset keys: exactly the pinned paths.
        assert_eq!(engine_path("yomitan", "/js/comm/api.js"), Some("js/comm/api.js"));
        assert_eq!(engine_path("yomitan", "/settings.html"), Some("settings.html"));
        for other in ["/app/main.html", "/spike/shim.js", "/ui/overlay.html", "/js/", "/", "/installed.json"] {
            assert_eq!(engine_path("yomitan", other), None, "{other}");
        }
    }

    #[test]
    fn the_app_origin_serves_the_yomitan_hosted_engine_the_windows_run() {
        // OwOtan's release answers the same kind of paths, its own files only.
        assert_eq!(engine_path("owotan", "/js/dictionary/hoshidicts.js"), Some("js/dictionary/hoshidicts.js"));
        assert_eq!(engine_path("owotan", "/lib/hoshidicts.wasm"), Some("lib/hoshidicts.wasm"));
        assert_eq!(engine_path("owotan", "/lib/hoshidicts-threads.wasm"), None);
        assert_eq!(engine_path("yomitan", "/js/dictionary/hoshidicts.js"), None);
        for other in ["/app/main.html", "/spike/shim.js", "/ui/overlay.html"] {
            assert_eq!(engine_path("owotan", other), None, "{other}");
        }
        // Only an app-origin engine moves it; the others leave it where it was.
        assert_eq!(app_origin_engine(), "yomitan");
        set_app_origin_engine("owotan");
        assert_eq!(app_origin_engine(), "owotan");
        for engine in ["hachidori", "tenten", "none", "custom-api"] {
            set_app_origin_engine(engine);
            assert_eq!(app_origin_engine(), "owotan", "{engine}");
        }
        set_app_origin_engine("yomitan");
        assert_eq!(app_origin_engine(), "yomitan");
    }

    // ------------------------------------------------------------------ store with a fake server

    #[derive(Default)]
    struct FakeServer {
        files: HashMap<String, Vec<u8>>,
        fail: Mutex<Option<String>>,
        requests: Mutex<Vec<(String, u64)>>,
        drop_after: Mutex<Option<usize>>,
    }

    struct Chunked {
        data: Vec<u8>,
        at: usize,
        stop: Option<usize>,
    }
    impl Read for Chunked {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let end = self.stop.unwrap_or(self.data.len()).min(self.data.len());
            if self.at >= end {
                if self.stop.is_some() && self.at < self.data.len() {
                    return Err(io::Error::new(io::ErrorKind::ConnectionReset, "reset"));
                }
                return Ok(0);
            }
            let n = buf.len().min(end - self.at).min(64);
            buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }

    impl Fetch for FakeServer {
        fn open(&self, url: &str, offset: u64) -> Result<Opened, String> {
            self.requests.lock().unwrap().push((url.into(), offset));
            if let Some(message) = self.fail.lock().unwrap().clone() {
                return Err(message);
            }
            let data = self.files.get(url).cloned().ok_or("github.com answered HTTP 404")?;
            let offset = offset as usize;
            let body = data[offset.min(data.len())..].to_vec();
            Ok(Opened::Body(Body {
                partial: offset > 0,
                length: Some(body.len() as u64),
                reader: Box::new(Chunked { data: body, at: 0, stop: *self.drop_after.lock().unwrap() }),
            }))
        }
    }

    fn demo(version: &str, items: &[(&'static str, &[u8])]) -> (Engine, Vec<u8>) {
        let zip = make_zip(&items.iter().map(|(n, d)| item(n, d)).collect::<Vec<_>>());
        let engine = Engine {
            pin: Pin {
                id: "demo".into(),
                name: "Demo".into(),
                version: version.into(),
                asset: Asset {
                    url: format!("https://github.com/demo/{version}.zip"),
                    sha256: sha(&zip),
                    size: zip.len() as u64,
                },
                unpack: Unpack::default(),
            },
            files: map(items),
            previous_json: "[]",
            previous: OnceLock::new(),
        };
        (engine, zip)
    }

    fn wait_until(store: &ExtensionStore, done: impl Fn(&Phase) -> bool) -> Phase {
        let start = Instant::now();
        loop {
            let idle = store.with_slot("demo", |s| s.control.is_none()).unwrap();
            let phase = store.phase("demo");
            if idle && done(&phase) {
                return phase;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "stuck in {phase:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn store_with(root: &Path, engine: &Engine, server: Arc<FakeServer>) -> Arc<ExtensionStore> {
        ExtensionStore::new(root.to_path_buf(), BTreeMap::from([("demo".to_string(), engine.clone())]), server)
    }

    fn server(engine: &Engine, zip: &[u8]) -> Arc<FakeServer> {
        Arc::new(FakeServer {
            files: HashMap::from([(engine.pin.asset.url.clone(), zip.to_vec())]),
            ..Default::default()
        })
    }

    #[test]
    fn the_store_downloads_verifies_unpacks_and_records_an_engine() {
        let root = TempDir::new("store");
        let (engine, zip) = demo("1.0.0", &[("manifest.json", b"{}"), ("js/bg.js", &b"x".repeat(5000))]);
        let store = store_with(&root.0, &engine, server(&engine, &zip));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let watcher = Arc::downgrade(&store);
        store.on_change(move |id, transition| {
            if let (true, Some(store)) = (transition, watcher.upgrade()) {
                log.lock().unwrap().push(store.phase(id).name());
            }
        });
        assert_eq!(store.phase("demo"), Phase::Absent);
        store.start("demo");
        assert_eq!(wait_until(&store, |p| *p == Phase::Ready), Phase::Ready);
        let tree = root.0.join("demo/1.0.0");
        assert_eq!(store.ready_dir("demo"), Some(tree.clone()));
        assert_eq!(fs::read(tree.join("js/bg.js")).unwrap(), b"x".repeat(5000));
        // Nothing but the tree and the record is left.
        let mut left: Vec<String> = fs::read_dir(root.0.join("demo"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, vec!["1.0.0", "installed.json"]);
        let record: Value = serde_json::from_slice(&fs::read(root.0.join("demo/installed.json")).unwrap()).unwrap();
        assert_eq!(record["assetSha256"], engine.pin.asset.sha256);
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.first(), Some(&"downloading"));
        assert!(seen.contains(&"verifying"));
        assert_eq!(seen.last(), Some(&"ready"));
        // A new store over the same directory finds it ready without the network.
        let again = store_with(&root.0, &engine, Arc::new(FakeServer::default()));
        assert_eq!(again.phase("demo"), Phase::Ready);
        again.delete("demo").unwrap();
        assert_eq!(again.phase("demo"), Phase::Absent);
        assert!(!root.0.join("demo").exists());
    }

    #[test]
    fn an_offline_failure_is_reported_and_retry_resumes_from_the_part() {
        let root = TempDir::new("offline");
        let (engine, zip) = demo("2.0", &[("manifest.json", &b"m".repeat(4000))]);
        let fake = server(&engine, &zip);
        *fake.fail.lock().unwrap() = Some("network error: error sending request".into());
        let store = store_with(&root.0, &engine, fake.clone());
        store.start("demo");
        let Phase::Failed { message, .. } = wait_until(&store, |p| matches!(p, Phase::Failed { .. })) else {
            unreachable!()
        };
        assert!(message.contains("network error"), "{message}");
        let status = ExtensionStatus::new(&engine, &store.phase("demo"), false);
        assert_eq!((status.state, status.engine.as_str()), ("failed", "demo"));
        // Connection dropped half way: the part is kept, and a retry asks for the rest.
        *fake.fail.lock().unwrap() = None;
        *fake.drop_after.lock().unwrap() = Some(zip.len() / 2);
        store.start("demo");
        wait_until(&store, |p| matches!(p, Phase::Failed { .. }));
        *fake.drop_after.lock().unwrap() = None;
        store.start("demo");
        wait_until(&store, |p| *p == Phase::Ready);
        assert_eq!(fake.requests.lock().unwrap().last().unwrap().1, (zip.len() / 2) as u64);
    }

    #[test]
    fn a_release_that_differs_from_the_map_is_never_installed() {
        let root = TempDir::new("mismatch");
        let (mut engine, zip) = demo("1.0", &[("manifest.json", b"{}"), ("a.js", b"a")]);
        engine.files.insert("b.js".into(), sha(b"b"));
        let store = store_with(&root.0, &engine, server(&engine, &zip));
        store.start("demo");
        let Phase::Failed { message, .. } = wait_until(&store, |p| matches!(p, Phase::Failed { .. })) else {
            unreachable!()
        };
        assert!(message.contains("missing: b.js"), "{message}");
        assert!(!root.0.join("demo/1.0").exists());
        // No staging directory and no zip are left behind.
        let left: Vec<String> = fs::read_dir(root.0.join("demo"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_pin_bump_cleans_the_old_version_and_downloads_the_new_one() {
        let root = TempDir::new("bump");
        let (old, old_zip) = demo("1.0", &[("manifest.json", b"{\"v\":1}")]);
        let store = store_with(&root.0, &old, server(&old, &old_zip));
        store.start("demo");
        wait_until(&store, |p| *p == Phase::Ready);
        // The next app version pins 2.0: the old tree is not the pinned one, so not ready.
        let (new, new_zip) = demo("2.0", &[("manifest.json", b"{\"v\":2}")]);
        fs::create_dir_all(root.0.join("demo/.staging-1.0-1-2")).unwrap();
        fs::write(root.0.join("demo/0.9.zip.part"), b"stale").unwrap();
        let store = store_with(&root.0, &new, server(&new, &new_zip));
        assert_eq!(store.phase("demo"), Phase::Absent);
        let mut removed = store.clean_all();
        removed.sort();
        assert_eq!(removed, vec!["demo/.staging-1.0-1-2", "demo/0.9.zip.part", "demo/1.0"]);
        store.start("demo");
        wait_until(&store, |p| *p == Phase::Ready);
        assert_eq!(fs::read(root.0.join("demo/2.0/manifest.json")).unwrap(), b"{\"v\":2}");
        assert!(!root.0.join("demo/1.0").exists());
    }

    #[test]
    fn a_verified_zip_left_by_a_quit_is_unpacked_without_downloading_again() {
        let root = TempDir::new("leftzip");
        let (engine, zip) = demo("1.0", &[("manifest.json", b"{}")]);
        fs::create_dir_all(root.0.join("demo")).unwrap();
        fs::write(root.0.join("demo/1.0.zip"), &zip).unwrap();
        let fake = server(&engine, &zip);
        let store = store_with(&root.0, &engine, fake.clone());
        assert_eq!(store.phase("demo"), Phase::Paused { overall_received: zip.len() as u64 });
        store.start("demo");
        wait_until(&store, |p| *p == Phase::Ready);
        assert!(fake.requests.lock().unwrap().is_empty());
    }

    #[test]
    fn pause_keeps_the_part_and_cancel_removes_everything() {
        let root = TempDir::new("pause");
        let (engine, zip) =
            demo("1.0", &[("manifest.json", &(0..200_000u32).map(|i| (i * 7) as u8).collect::<Vec<_>>())]);
        fs::create_dir_all(root.0.join("demo")).unwrap();
        fs::write(root.0.join("demo/1.0.zip.part"), &zip[..100]).unwrap();
        let store = store_with(&root.0, &engine, server(&engine, &zip));
        assert_eq!(store.phase("demo"), Phase::Paused { overall_received: 100 });
        store.cancel("demo").unwrap();
        assert_eq!(store.phase("demo"), Phase::Absent);
        assert!(!root.0.join("demo").exists());
        store.shutdown(Duration::from_millis(10));
        store.start("demo");
        assert_eq!(store.phase("demo"), Phase::Absent, "nothing starts once closing");
    }

    #[test]
    fn statuses_and_the_activity_feed_read_like_the_models() {
        use crate::activity::Tone;
        let (engine, _) = demo("1.0", &[("manifest.json", b"{}")]);
        let dev = ExtensionStatus::new(&engine, &Phase::Absent, true);
        assert_eq!((dev.state, dev.source), ("ready", Some("development")));
        let json = serde_json::to_value(ExtensionStatus::new(&engine, &Phase::Absent, false)).unwrap();
        assert_eq!(json["state"], "absent");
        assert_eq!(json["version"], "1.0");
        assert_eq!(json["overallTotal"], engine.pin.asset.size);
        let mut ticker = ExtensionTicker::default();
        let now = Instant::now();
        let downloading = ExtensionStatus::new(
            &engine,
            &Phase::Downloading { file: "1.0.zip".into(), received: 0, total: 9, overall_received: 0 },
            false,
        );
        assert_eq!(ticker.next(&downloading, now), Some(("Downloading Demo… 0%".into(), Tone::Busy)));
        assert_eq!(
            ticker.next(&ExtensionStatus::new(&engine, &Phase::Ready, false), now),
            Some(("Demo ready".into(), Tone::Ok))
        );
        assert_eq!(ExtensionTicker::key("tenten"), "extension:tenten");
    }

    // ------------------------------------------------------------------ updates after an app update

    fn wait_for(store: &ExtensionStore, id: &str, done: impl Fn(&Phase) -> bool) -> Phase {
        let start = Instant::now();
        loop {
            let idle = store.with_slot(id, |s| s.control.is_none()).unwrap();
            let phase = store.phase(id);
            if idle && done(&phase) {
                return phase;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "{id} stuck in {phase:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `id` at `version`, as `demo` builds it.
    fn engine_at(id: &str, version: &str, items: &[(&'static str, &[u8])]) -> (Engine, Vec<u8>) {
        let (mut engine, zip) = demo(version, items);
        engine.pin.id = id.into();
        engine.pin.name = format!("Engine {id}");
        engine.pin.asset.url = format!("https://github.com/{id}/{version}.zip");
        (engine, zip)
    }

    /// The next app version's pin of `old`: `version`, remembering `old`'s release.
    fn repinned(old: &Engine, version: &str, items: &[(&'static str, &[u8])]) -> (Engine, Vec<u8>) {
        let (mut engine, zip) = engine_at(&old.pin.id, version, items);
        engine.previous = OnceLock::from(vec![Release { version: old.pin.version.clone(), files: old.files.clone() }]);
        (engine, zip)
    }

    /// Downloads `engine` the way a launch of the build that pinned it did.
    fn download_once(root: &Path, engine: &Engine, zip: &[u8]) {
        let id = engine.pin.id.clone();
        let store = ExtensionStore::new(
            root.to_path_buf(),
            BTreeMap::from([(id.clone(), engine.clone())]),
            server(engine, zip),
        );
        store.start(&id);
        wait_for(&store, &id, |p| *p == Phase::Ready);
    }

    fn quick(root: &Path, engines: &[&Engine], fake: Arc<FakeServer>) -> Arc<ExtensionStore> {
        ExtensionStore::with_retry_delays(
            root.to_path_buf(),
            engines.iter().map(|e| (e.pin.id.clone(), (*e).clone())).collect::<BTreeMap<_, _>>(),
            fake,
            vec![Duration::from_millis(10)],
        )
    }

    #[test]
    fn plan_update_fires_once_per_app_update_and_carries_an_unfinished_one_on() {
        let none = |r: Option<&UpdateRecord>, installed, ready| plan_update(r, "2.0", installed, ready);
        // Never downloaded (or removed), or already current: nothing, and no record kept.
        assert_eq!(none(None, false, false), (UpdatePlan::None, None));
        assert_eq!(none(None, true, true), (UpdatePlan::None, None));
        let stale = UpdateRecord { pin: "1.5".into(), failures: 4 };
        assert_eq!(none(Some(&stale), false, false), (UpdatePlan::None, None));
        // The first launch of a build with a new pin: a new update, counted from zero.
        let fresh = UpdateRecord { pin: "2.0".into(), failures: 0 };
        assert_eq!(none(None, true, false), (UpdatePlan::Start { new: true }, Some(fresh.clone())));
        assert_eq!(none(Some(&stale), true, false), (UpdatePlan::Start { new: true }, Some(fresh.clone())));
        // A later launch of the same build: the same update carries on, until it failed too often.
        let failing = UpdateRecord { pin: "2.0".into(), failures: MAX_UPDATE_FAILURES - 1 };
        assert_eq!(none(Some(&failing), true, false), (UpdatePlan::Start { new: false }, Some(failing.clone())));
        let given_up = UpdateRecord { pin: "2.0".into(), failures: MAX_UPDATE_FAILURES };
        assert_eq!(none(Some(&given_up), true, false), (UpdatePlan::Waiting, Some(given_up.clone())));
    }

    #[test]
    fn an_update_serves_the_earlier_release_until_the_new_one_is_verified_then_switches() {
        let root = TempDir::new("update");
        let (old, old_zip) = engine_at("demo", "1.0", &[("manifest.json", b"{\"v\":1}"), ("js/old.js", b"old")]);
        download_once(&root.0, &old, &old_zip);
        let (new, new_zip) = repinned(&old, "2.0", &[("manifest.json", b"{\"v\":2}"), ("js/new.js", b"new")]);
        let fake = server(&new, &new_zip);
        // The next launch: the earlier tree survives the clean-up and is served, with its own map.
        let store = quick(&root.0, &[&new], fake.clone());
        assert!(store.clean_all().is_empty());
        let serving = store.serving("demo").unwrap();
        assert_eq!((serving.version, serving.dir.clone()), ("1.0", root.0.join("demo/1.0")));
        assert!(serving.files.contains_key("js/old.js") && !serving.files.contains_key("js/new.js"));
        assert_eq!(store.serving_previous("demo").as_deref(), Some("1.0"));
        // Its status is usable, with the update beside it.
        let status = ExtensionStatus::new(&new, &store.phase("demo"), false).updating_from("1.0", None);
        assert_eq!((status.state, status.source, status.version.as_str()), ("ready", Some("downloaded"), "2.0"));
        let update = status.update.clone().unwrap();
        assert_eq!((update.from.as_str(), update.state), ("1.0", "absent"));
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["update"]["from"], "1.0");
        assert_eq!(json["update"]["overallTotal"], new.pin.asset.size);
        // While the new tree is renamed into place, the session keeps serving the earlier one; the
        // switch is the hook, called once.
        let switched = Arc::new(Mutex::new(Vec::new()));
        let log = switched.clone();
        let watcher = Arc::downgrade(&store);
        store.on_switch(move |id| {
            let store = watcher.upgrade().unwrap();
            log.lock().unwrap().push((id.to_string(), store.serving(id).unwrap().version.to_string()));
        });
        assert_eq!(store.start_updates("demo"), vec!["demo".to_string()]);
        assert_eq!(store.update_records()["demo"], UpdateRecord { pin: "2.0".into(), failures: 0 });
        assert_eq!(wait_for(&store, "demo", |p| *p == Phase::Ready), Phase::Ready);
        assert_eq!(*switched.lock().unwrap(), vec![("demo".to_string(), "2.0".to_string())]);
        assert_eq!(store.serving("demo").unwrap().version, "2.0");
        assert_eq!(store.serving_previous("demo"), None);
        assert!(store.update_records().is_empty(), "nothing outstanding");
        // The earlier tree waits for the next launch (a window mid-reload may still ask for it).
        assert!(root.0.join("demo/1.0").is_dir());
        let next = quick(&root.0, &[&new], Arc::new(FakeServer::default()));
        assert_eq!(next.clean_all(), vec!["demo/1.0"]);
        assert!(next.start_updates("demo").is_empty());
        let record: Value = serde_json::from_slice(&fs::read(root.0.join("demo/installed.json")).unwrap()).unwrap();
        assert_eq!(record["version"], "2.0");
    }

    #[test]
    fn a_failing_update_keeps_the_earlier_release_retries_later_and_then_waits_for_the_user() {
        let root = TempDir::new("update-offline");
        let (old, old_zip) = engine_at("demo", "1.0", &[("manifest.json", b"{\"v\":1}")]);
        download_once(&root.0, &old, &old_zip);
        let (new, new_zip) = repinned(&old, "2.0", &[("manifest.json", b"{\"v\":2}")]);
        let fake = server(&new, &new_zip);
        *fake.fail.lock().unwrap() = Some("network error: offline".into());
        let store = quick(&root.0, &[&new], fake.clone());
        store.start_updates("demo");
        // Every failure is tried again a moment later (the test's delay), up to the limit.
        let start = Instant::now();
        while store.update_records()["demo"].failures < MAX_UPDATE_FAILURES {
            assert!(start.elapsed() < Duration::from_secs(10), "{:?}", store.update_records());
            assert_eq!(store.serving("demo").unwrap().version, "1.0", "the earlier release stays in use");
            std::thread::sleep(Duration::from_millis(5));
        }
        let Phase::Failed { message, .. } = wait_for(&store, "demo", |p| matches!(p, Phase::Failed { .. })) else {
            unreachable!()
        };
        assert!(message.contains("offline"), "{message}");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(fake.requests.lock().unwrap().len() as u32, MAX_UPDATE_FAILURES, "no more attempts");
        assert_eq!(store.retry_at("demo"), None);
        assert!(root.0.join("demo/1.0").is_dir());
        // The next launch leaves it to the user; Retry (start) still works and switches over.
        *fake.fail.lock().unwrap() = None;
        let next = quick(&root.0, &[&new], fake.clone());
        assert!(next.start_updates("demo").is_empty());
        assert_eq!(next.serving("demo").unwrap().version, "1.0");
        next.start("demo");
        wait_for(&next, "demo", |p| *p == Phase::Ready);
        assert_eq!(next.serving("demo").unwrap().version, "2.0");
        assert!(next.update_records().is_empty());
    }

    #[test]
    fn a_failed_update_reports_when_it_is_tried_again() {
        let root = TempDir::new("update-retry-at");
        let (old, old_zip) = engine_at("demo", "1.0", &[("manifest.json", b"{\"v\":1}")]);
        download_once(&root.0, &old, &old_zip);
        let (new, new_zip) = repinned(&old, "2.0", &[("manifest.json", b"{\"v\":2}")]);
        let fake = server(&new, &new_zip);
        *fake.fail.lock().unwrap() = Some("network error: offline".into());
        let store = ExtensionStore::with_retry_delays(
            root.0.clone(),
            BTreeMap::from([("demo".to_string(), new.clone())]),
            fake,
            vec![Duration::from_secs(600)],
        );
        store.start_updates("demo");
        wait_for(&store, "demo", |p| matches!(p, Phase::Failed { .. }));
        let at = store.retry_at("demo").unwrap();
        assert!(at >= unix_now() + 590, "{at}");
        let status =
            ExtensionStatus::new(&new, &store.phase("demo"), false).updating_from("1.0", store.retry_at("demo"));
        let update = status.update.unwrap();
        assert_eq!((status.state, update.state, update.retry_at), ("ready", "failed", Some(at)));
        assert!(update.message.unwrap().contains("offline"));
        // Retrying by hand clears the scheduled time.
        store.start("demo");
        assert_eq!(store.retry_at("demo"), None);
        store.shutdown(Duration::from_secs(1));
    }

    #[test]
    fn an_update_interrupted_by_a_quit_resumes_from_its_part_on_the_next_launch() {
        let root = TempDir::new("update-quit");
        let (old, old_zip) = engine_at("demo", "1.0", &[("manifest.json", b"{\"v\":1}")]);
        download_once(&root.0, &old, &old_zip);
        let big = (0..200_000u32).map(|i| (i * 13) as u8).collect::<Vec<_>>();
        let (new, new_zip) = repinned(&old, "2.0", &[("manifest.json", &big)]);
        let fake = server(&new, &new_zip);
        // The connection drops half way and the app quits: the part and the record stay.
        *fake.drop_after.lock().unwrap() = Some(new_zip.len() / 2);
        let store = ExtensionStore::with_retry_delays(
            root.0.clone(),
            BTreeMap::from([("demo".to_string(), new.clone())]),
            fake.clone(),
            vec![Duration::from_secs(600)],
        );
        store.start_updates("demo");
        wait_for(&store, "demo", |p| matches!(p, Phase::Failed { .. }));
        store.shutdown(Duration::from_secs(1));
        assert!(root.0.join("demo/2.0.zip.part").is_file());
        assert_eq!(store.update_records()["demo"], UpdateRecord { pin: "2.0".into(), failures: 1 });
        // Next launch: the same update (not a new one: the count stands), from where it stopped,
        // and the earlier release is served meanwhile.
        *fake.drop_after.lock().unwrap() = None;
        let next = quick(&root.0, &[&new], fake.clone());
        assert!(next.clean_all().is_empty(), "the part and the earlier tree are kept");
        assert_eq!(next.serving("demo").unwrap().version, "1.0");
        assert_eq!(next.start_updates("demo"), vec!["demo".to_string()]);
        wait_for(&next, "demo", |p| *p == Phase::Ready);
        assert_eq!(fake.requests.lock().unwrap().last().unwrap().1, (new_zip.len() / 2) as u64);
        assert_eq!(fs::read(root.0.join("demo/2.0/manifest.json")).unwrap(), big);
    }

    #[test]
    fn cancelling_an_update_keeps_the_earlier_release_and_removing_the_engine_takes_both() {
        let root = TempDir::new("update-cancel");
        let (old, old_zip) = engine_at("demo", "1.0", &[("manifest.json", b"{\"v\":1}")]);
        download_once(&root.0, &old, &old_zip);
        let (new, new_zip) = repinned(&old, "2.0", &[("manifest.json", b"{\"v\":2}")]);
        fs::write(root.0.join("demo/2.0.zip.part"), &new_zip[..10]).unwrap();
        let store = quick(&root.0, &[&new], server(&new, &new_zip));
        store.cancel("demo").unwrap();
        assert!(!root.0.join("demo/2.0.zip.part").exists());
        assert_eq!(store.serving("demo").unwrap().version, "1.0");
        assert_eq!(store.phase("demo"), Phase::Absent);
        // Removing it (another engine selected) takes the earlier release and the record too, so a
        // later launch never downloads it again.
        store.start_updates("other");
        store.delete("demo").unwrap();
        wait_for(&store, "demo", |p| *p == Phase::Absent);
        assert!(!root.0.join("demo").exists());
        assert_eq!(store.serving("demo"), None);
        assert!(store.update_records().is_empty());
        let next = quick(&root.0, &[&new], Arc::new(FakeServer::default()));
        assert!(next.start_updates("demo").is_empty());
    }

    #[test]
    fn engines_never_downloaded_are_never_updated() {
        let root = TempDir::new("update-never");
        let (old, _) = engine_at("demo", "1.0", &[("manifest.json", b"{\"v\":1}")]);
        let (new, new_zip) = repinned(&old, "2.0", &[("manifest.json", b"{\"v\":2}")]);
        let fake = server(&new, &new_zip);
        let store = quick(&root.0, &[&new], fake.clone());
        assert!(store.start_updates("demo").is_empty());
        std::thread::sleep(Duration::from_millis(30));
        assert!(fake.requests.lock().unwrap().is_empty());
        assert_eq!(store.phase("demo"), Phase::Absent);
        assert!(!root.0.join(UPDATES).exists(), "nothing recorded");
    }

    #[test]
    fn a_release_too_old_to_serve_is_still_updated_once_it_was_downloaded() {
        let root = TempDir::new("update-unknown");
        // 0.5 is not among 2.0's earlier releases: its tree cannot be served, so it goes, but the
        // engine was downloaded, so it is downloaded anew.
        let (ancient, ancient_zip) = engine_at("demo", "0.5", &[("manifest.json", b"{\"v\":0}")]);
        download_once(&root.0, &ancient, &ancient_zip);
        let (old, _) = engine_at("demo", "1.0", &[("manifest.json", b"{\"v\":1}")]);
        let (new, new_zip) = repinned(&old, "2.0", &[("manifest.json", b"{\"v\":2}")]);
        let store = quick(&root.0, &[&new], server(&new, &new_zip));
        assert_eq!(store.clean_all(), vec!["demo/0.5"]);
        assert_eq!(store.serving("demo"), None);
        assert_eq!(store.start_updates("demo"), vec!["demo".to_string()]);
        wait_for(&store, "demo", |p| *p == Phase::Ready);
        assert_eq!(store.serving("demo").unwrap().version, "2.0");
    }

    #[test]
    fn updates_run_one_at_a_time_with_the_selected_engine_first() {
        let root = TempDir::new("update-queue");
        let (a1, a1_zip) = engine_at("alpha", "1.0", &[("manifest.json", b"{\"a\":1}")]);
        let (b1, b1_zip) = engine_at("beta", "1.0", &[("manifest.json", b"{\"b\":1}")]);
        download_once(&root.0, &a1, &a1_zip);
        download_once(&root.0, &b1, &b1_zip);
        let (a2, a2_zip) = repinned(&a1, "2.0", &[("manifest.json", b"{\"a\":2}")]);
        let (b2, b2_zip) = repinned(&b1, "2.0", &[("manifest.json", b"{\"b\":2}")]);
        let fake = Arc::new(FakeServer {
            files: HashMap::from([(a2.pin.asset.url.clone(), a2_zip), (b2.pin.asset.url.clone(), b2_zip)]),
            ..Default::default()
        });
        let store = quick(&root.0, &[&a2, &b2], fake.clone());
        let running = Arc::new(Mutex::new((0usize, 0usize)));
        let seen = running.clone();
        let watcher = Arc::downgrade(&store);
        store.on_change(move |_, _| {
            let Some(store) = watcher.upgrade() else { return };
            let now = ["alpha", "beta"]
                .iter()
                .filter(|id| store.slots.lock().unwrap().get(**id).is_some_and(|s| s.control.is_some()))
                .count();
            let mut seen = seen.lock().unwrap();
            seen.0 = seen.0.max(now);
            seen.1 += 1;
        });
        assert_eq!(store.start_updates("beta"), vec!["beta".to_string(), "alpha".to_string()]);
        wait_for(&store, "beta", |p| *p == Phase::Ready);
        wait_for(&store, "alpha", |p| *p == Phase::Ready);
        let urls: Vec<String> = fake.requests.lock().unwrap().iter().map(|(u, _)| u.clone()).collect();
        assert_eq!(urls, vec![b2.pin.asset.url.clone(), a2.pin.asset.url.clone()]);
        assert_eq!(running.lock().unwrap().0, 1, "never two at once");
        assert_eq!(store.serving("alpha").unwrap().version, "2.0");
        assert_eq!(store.serving("beta").unwrap().version, "2.0");
    }

    #[test]
    fn switching_engines_mid_update_carries_the_update_on_for_the_one_left() {
        // An engine the user moves to while it updates is served its earlier release (it is
        // usable), and moves to the new one when that is ready; the engine left keeps updating.
        let root = TempDir::new("update-switch");
        let (a1, a1_zip) = engine_at("alpha", "1.0", &[("manifest.json", b"{\"a\":1}")]);
        let (b1, b1_zip) = engine_at("beta", "1.0", &[("manifest.json", b"{\"b\":1}")]);
        download_once(&root.0, &a1, &a1_zip);
        download_once(&root.0, &b1, &b1_zip);
        let (a2, a2_zip) = repinned(&a1, "2.0", &[("manifest.json", b"{\"a\":2}")]);
        let (b2, b2_zip) = repinned(&b1, "2.0", &[("manifest.json", b"{\"b\":2}")]);
        let fake = Arc::new(FakeServer {
            files: HashMap::from([(a2.pin.asset.url.clone(), a2_zip), (b2.pin.asset.url.clone(), b2_zip)]),
            ..Default::default()
        });
        let store = quick(&root.0, &[&a2, &b2], fake);
        // Both served from 1.0 before anything downloads.
        assert_eq!(store.serving("alpha").unwrap().version, "1.0");
        assert_eq!(store.serving("beta").unwrap().version, "1.0");
        let switched = Arc::new(Mutex::new(Vec::new()));
        let log = switched.clone();
        store.on_switch(move |id| log.lock().unwrap().push(id.to_string()));
        store.start_updates("alpha");
        wait_for(&store, "alpha", |p| *p == Phase::Ready);
        wait_for(&store, "beta", |p| *p == Phase::Ready);
        let mut switched = switched.lock().unwrap().clone();
        switched.sort();
        assert_eq!(switched, vec!["alpha", "beta"], "each engine switches once, whichever is in use");
    }

    #[test]
    fn update_statuses_and_the_activity_feed_name_both_releases() {
        use crate::activity::Tone;
        let (old, _) = engine_at("demo", "1.0", &[("manifest.json", b"{}")]);
        let (new, _) = repinned(&old, "2.0", &[("manifest.json", b"{\"v\":2}")]);
        let at = |phase: Phase| ExtensionStatus::new(&new, &phase, false).updating_from("1.0", Some(99));
        let downloading = at(Phase::Downloading { file: "2.0.zip".into(), received: 0, total: 9, overall_received: 0 });
        assert_eq!(downloading.update.as_ref().unwrap().retry_at, None, "only a failure has a retry time");
        let mut ticker = ExtensionTicker::default();
        let now = Instant::now();
        assert!(ticker.in_update(&downloading));
        assert_eq!(ticker.next(&downloading, now), Some(("Updating Engine demo to 2.0… 0%".into(), Tone::Busy)));
        let failed = at(Phase::Failed { message: "network error".into(), overall_received: 3 });
        assert_eq!(
            ticker.next(&failed, now),
            Some(("Engine demo update failed: network error. Still using 1.0; trying again later".into(), Tone::Error))
        );
        let ready = ExtensionStatus::new(&new, &Phase::Ready, false);
        // The ready status right after an update still counts as the update's (kept quiet for an
        // engine not in use), then the ticker is back to downloads.
        assert!(ticker.in_update(&ready));
        assert_eq!(ticker.next(&ready, now), Some(("Engine demo updated to 2.0".into(), Tone::Ok)));
        assert!(!ticker.in_update(&ready));
        // A ready status is never turned into an update.
        assert_eq!(ready.clone().updating_from("1.0", None), ready);
    }

    /// The real releases through the Rust unpacker, against the compiled-in maps: run with
    /// `KIMOCHI_RELEASE_ZIPS=<dir>` holding `<id>.zip` for each pinned engine (fetched by hand
    /// from the pinned URLs). Skipped otherwise, so `cargo test` never needs the network.
    #[test]
    fn the_pinned_releases_unpack_to_exactly_their_maps() {
        let Some(dir) = std::env::var_os("KIMOCHI_RELEASE_ZIPS") else { return };
        for (id, engine) in engines().iter() {
            let zip = fs::read(Path::new(&dir).join(format!("{id}.zip"))).unwrap();
            assert_eq!(sha(&zip), engine.pin.asset.sha256, "{id}");
            assert_eq!(zip.len() as u64, engine.pin.asset.size, "{id}");
            let out = TempDir::new(id);
            unpack(&zip, &out.0, &engine.pin.unpack.strip_prefix, &engine.files, &run()).unwrap();
        }
    }
}
