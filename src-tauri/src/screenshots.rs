//! Screenshots: the whole source as it was when a scan was read, kept for the newest scans, so
//! each Log line can show the picture its text came from (with what OCR saw drawn on it) and the
//! cards mined from it can carry that picture.
//!
//! - **Taking**: `history_add` and `history_add_many` hand each new scan here (`taken`). The scan's own frame is cropped
//!   to the OCR crop area, so the source is captured again, whole, straight after; the OCR boxes
//!   are moved from the crop's pixels into the picture's. A Quick Shot's source is its display.
//! - **Keeping**: JPEG files in `<app local data>/screenshots/`, indexed by `shots.json`, the newest
//!   `cardScreenshot.kept`. Served at `capture://localhost/shot/<scan>` (the picture) and
//!   `…/shot/<scan>/card` (what a card gets: the Anki crop area, if the source has one, at card
//!   size, without black bars: `letterbox`). Announced as `screenshot-added`.
//! - **Cards**: after a card is added (a dictionary extension's `addNote` through the AnkiConnect
//!   relay, or Kimochi's own pop-up through `screenshot_attach`), the scan whose text matches the
//!   card's sentence puts its picture in the card's picture field, when that is empty.
//!   Hachidori's own screenshot (`capture_frame_source`) is the same card picture.
//! - **Quality** (`Quality`): how large and how finely both the kept picture and the card's are
//!   encoded. A card's picture is made from the kept one, so it can be no better than that.
//!
//! Settings: `cardScreenshot` `{enabled, field, kept, cropBars, quality}`.
use crate::reader::ankiconnect;
use crate::settings::Settings;
use base64::Engine as _;
use kimochi_capture::audio::now_ms;
use kimochi_speech::timeline;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use tauri::{Emitter, Manager};

pub const KEY: &str = "cardScreenshot";
/// The enhancement's mark on a card in the Anki tab (`anki_cards`).
pub const SCREENSHOT: &str = "screenshot";
/// How recent the newest screenshot must be to go on a card no scan's text matches: a card
/// mined minutes after the line was read still gets it, one mined from elsewhere much later not.
const NEWEST_FOR_CARD_MS: f64 = 10.0 * 60.0 * 1000.0;

/// How a picture is encoded: its longest edge, and its JPEG quality.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Encoding {
    edge: u32,
    quality: u8,
}

/// The screenshot quality setting (`cardScreenshot.quality`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Quality {
    Low,
    /// What every card had before the setting: enough to recognise the scene, in a small file.
    Standard,
    Higher,
    Highest,
    /// The middle of the scale. Also what a value this build does not know reads as, so it does
    /// not take the rest of the setting with it.
    #[default]
    #[serde(other)]
    High,
}

impl Quality {
    /// The picture kept on disk.
    fn kept(self) -> Encoding {
        match self {
            // The Log shows it full size, so it stays sharp however small the cards are.
            Quality::Low | Quality::Standard => Encoding { edge: 1920, quality: 85 },
            Quality::High => Encoding { edge: 1920, quality: 90 },
            // Not the whole of a 4K source: the Log decodes these for its thumbnails too.
            Quality::Higher => Encoding { edge: 2560, quality: 90 },
            Quality::Highest => Encoding { edge: 2560, quality: 95 },
        }
    }

    /// A card's picture, made from the kept one.
    fn card(self) -> Encoding {
        match self {
            Quality::Low => Encoding { edge: 960, quality: 70 },
            Quality::Standard => Encoding { edge: 1280, quality: 80 },
            Quality::High | Quality::Higher | Quality::Highest => self.kept(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub enabled: bool,
    /// The note field the picture goes in.
    pub field: String,
    /// Screenshots kept on disk.
    pub kept: usize,
    /// Cut black letterbox and pillarbox bars from a card's picture (`letterbox`).
    pub crop_bars: bool,
    pub quality: Quality,
}

impl Default for Config {
    fn default() -> Self {
        Self { enabled: true, field: "Picture".into(), kept: 50, crop_bars: true, quality: Quality::High }
    }
}

impl Config {
    pub fn load(settings: &Settings) -> Self {
        let mut config: Config =
            settings.get(KEY).ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        config.kept = config.kept.min(500);
        config.field = config.field.trim().to_string();
        config
    }
}

/// Where OCR read text on a screenshot: `bbox` `[x0, y0, x1, y1]` in the picture's pixels.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mark {
    pub text: String,
    pub bbox: [f64; 4],
    #[serde(default)]
    pub vertical: bool,
}

/// One scan's screenshot, as the index keeps it and the Log reads it.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shot {
    /// The scan's history entry id: its Log lines' `ocr.scanId`.
    pub scan: String,
    pub file: String,
    /// Unix ms.
    pub at: f64,
    pub width: u32,
    pub height: u32,
    /// The scan's text, to find the scan a card was mined from.
    pub text: String,
    /// The OCR crop area in the picture's pixels `[x, y, width, height]`; none: the whole source.
    #[serde(default)]
    pub crop: Option<[f64; 4]>,
    #[serde(default)]
    pub marks: Vec<Mark>,
    /// The source's crop key, for its Anki crop area; none for a Quick Shot.
    #[serde(default)]
    pub key: Option<String>,
    /// Where the Log loads the picture (`capture:` differs by platform); not kept.
    #[serde(default, skip_deserializing, skip_serializing_if = "String::is_empty")]
    pub url: String,
}

impl Shot {
    fn served(mut self) -> Self {
        self.url = crate::platform::capture_url(&format!("shot/{}", self.scan));
        self
    }
}

/// What happened to the last card's picture, for Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastCard {
    pub at: f64,
    pub ok: bool,
    pub message: String,
}

pub struct Screenshots {
    dir: PathBuf,
    settings: Arc<Settings>,
    loaded: Once,
    shots: Mutex<Vec<Shot>>,
    last: Mutex<Option<LastCard>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// What `taken` needs from the scan.
pub struct Scan {
    pub id: String,
    pub text: String,
    /// The OCR groups as the history got them (boxes in the scan frame's pixels).
    pub groups: Vec<crate::ocr_result::OcrGroup>,
    /// The scan frame's `FrameInfo` (with `capturedAt`), when the image store still held it.
    pub info: Option<Value>,
    /// A Quick Shot: its source is a display, and it has no crop key.
    pub detached: bool,
    /// The picture itself, when there is no source to capture again: a picture the browser
    /// extension sent (browser_bridge.rs) is the whole of what was read.
    pub picture: Option<crate::state::Image>,
}

impl Screenshots {
    fn new_empty(dir: PathBuf, settings: Arc<Settings>) -> Arc<Self> {
        Arc::new(Self { dir, settings, loaded: Once::new(), shots: Mutex::new(Vec::new()), last: Mutex::new(None) })
    }

    /// Loads `shots.json` and prunes missing files once. Any caller that arrives before the
    /// startup background loader finishes blocks here on the single shared load.
    fn ensure_loaded(&self) {
        self.loaded.call_once(|| {
            let loaded: Vec<Shot> = std::fs::read(self.dir.join("shots.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Vec<Shot>>(&bytes).ok())
                .unwrap_or_default()
                .into_iter()
                .filter(|shot| self.dir.join(&shot.file).is_file())
                .collect();
            *lock(&self.shots) = loaded;
            self.prune();
        });
    }

    #[cfg(test)]
    pub fn open(dir: PathBuf, settings: Arc<Settings>) -> Arc<Self> {
        let store = Self::new_empty(dir, settings);
        store.ensure_loaded();
        store
    }

    /// Creates the store without touching the filesystem on the main thread and hydrates
    /// `shots.json` on a background thread so `.setup()` never stalls on 50+ `stat()` calls.
    pub fn open_deferred(dir: PathBuf, settings: Arc<Settings>) -> Arc<Self> {
        let store = Self::new_empty(dir, settings);
        let bg = store.clone();
        let _ = std::thread::Builder::new().name("kimochi-screenshots-init".into()).spawn(move || bg.ensure_loaded());
        store
    }

    pub fn config(&self) -> Config {
        Config::load(&self.settings)
    }

    pub fn list(&self) -> Vec<Shot> {
        self.ensure_loaded();
        lock(&self.shots).iter().cloned().map(Shot::served).collect()
    }

    pub fn get(&self, scan: &str) -> Option<Shot> {
        self.ensure_loaded();
        lock(&self.shots).iter().find(|s| s.scan == scan).cloned()
    }

    pub fn newest(&self) -> Option<Shot> {
        self.ensure_loaded();
        lock(&self.shots).last().cloned()
    }

    pub fn read(&self, shot: &Shot) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(&shot.file)).ok()
    }

    /// Keep `shot` with its JPEG, the newest last, and let the oldest beyond `kept` go.
    fn put(&self, shot: Shot, jpeg: &[u8]) -> Result<(), String> {
        if self.config().kept == 0 {
            return Ok(());
        }
        self.ensure_loaded();
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        std::fs::write(self.dir.join(&shot.file), jpeg).map_err(|e| e.to_string())?;
        let mut shots = lock(&self.shots);
        shots.retain(|s| s.scan != shot.scan);
        shots.push(shot);
        let keep = self.config().kept;
        let over = shots.len().saturating_sub(keep);
        let gone: Vec<Shot> = shots.drain(..over).collect();
        self.save(&shots)?;
        drop(shots);
        for shot in gone {
            let _ = std::fs::remove_file(self.dir.join(&shot.file));
        }
        Ok(())
    }

    /// The setting's `kept` went down: the oldest beyond it go now.
    pub fn settings_changed(&self) {
        self.ensure_loaded();
        self.prune();
    }

    fn prune(&self) {
        let keep = self.config().kept;
        let mut shots = lock(&self.shots);
        if shots.len() <= keep {
            return;
        }
        let over = shots.len() - keep;
        let gone: Vec<Shot> = shots.drain(..over).collect();
        let _ = self.save(&shots);
        drop(shots);
        for shot in gone {
            let _ = std::fs::remove_file(self.dir.join(&shot.file));
        }
    }

    fn save(&self, shots: &[Shot]) -> Result<(), String> {
        let tmp = self.dir.join("shots.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(shots).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.dir.join("shots.json")).map_err(|e| e.to_string())
    }

    fn note(&self, ok: bool, message: impl Into<String>) {
        let message = message.into();
        if !ok {
            eprintln!("[screenshot] {message}");
        }
        *lock(&self.last) = Some(LastCard { at: now_ms(), ok, message });
    }

    pub fn last(&self) -> Option<LastCard> {
        lock(&self.last).clone()
    }

    /// The kept scan a card with these fields was mined from: the one whose text matches the
    /// card's best, the newest on a tie.
    pub fn for_card(&self, fields: &[(String, String)]) -> Option<Shot> {
        self.ensure_loaded();
        let texts: Vec<&str> = fields.iter().map(|(_, v)| v.as_str()).collect();
        let mut best: Option<(&Shot, u8)> = None;
        let shots = lock(&self.shots);
        for shot in shots.iter() {
            let score = timeline::card_score(&shot.text, &texts);
            if score > 0 && score >= best.map_or(0, |(_, s)| s) {
                best = Some((shot, score));
            }
        }
        best.map(|(shot, _)| shot.clone())
    }

    /// The screenshot a new card gets: the scan it names, else the scan its text matches, else
    /// the newest one when it was taken in the last few minutes. A dictionary's sentence is often
    /// only part of the scan's text (cut at a line or a run of the overlay), too little to match.
    pub fn pick_for_card(&self, fields: &[(String, String)], scan: Option<&str>, now: f64) -> Option<Shot> {
        scan.and_then(|s| self.get(s))
            .or_else(|| self.for_card(fields))
            .or_else(|| self.newest().filter(|shot| now - shot.at <= NEWEST_FOR_CARD_MS))
    }
}

/// `scan`'s picture as a card gets it: the source's Anki crop area when it has one, without its
/// black bars (`cropBars`), at the card size and quality of the `quality` setting, as JPEG.
pub fn card_picture(app: &tauri::AppHandle, shot: &Shot) -> Result<Vec<u8>, String> {
    let service = app.try_state::<Arc<Screenshots>>().ok_or("Screenshots are not available.")?;
    let jpeg = service.read(shot).ok_or("The screenshot is no longer kept.")?;
    let mut picture = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg)
        .map_err(|e| format!("The screenshot could not be read: {e}"))?
        .to_rgb8();
    let kept_size = picture.dimensions();
    let anki_crop = shot.key.as_deref().and_then(|key| {
        let state = app.try_state::<crate::state::Shared>()?;
        crate::sources::anki_crop_for_key(&state, key)
    });
    if let Some(crop) = anki_crop {
        if let Some([x, y, w, h]) = scaled_crop(&crop, picture.width(), picture.height()) {
            picture = image::imageops::crop_imm(&picture, x, y, w, h).to_image();
        }
    }
    let config = service.config();
    if config.crop_bars {
        picture = crate::letterbox::crop(picture);
    }
    card_jpeg(jpeg, kept_size, picture, config.quality)
}

/// `picture`, cut from the kept `jpeg` of `kept_size`, as a card's JPEG. Where the two are
/// encoded alike (High and up), a picture nothing was cut from and that is small enough is the kept
/// file itself: compressing it a second time would only lose detail.
fn card_jpeg(
    jpeg: Vec<u8>,
    kept_size: (u32, u32),
    picture: image::RgbImage,
    quality: Quality,
) -> Result<Vec<u8>, String> {
    let card = quality.card();
    if card == quality.kept() && picture.dimensions() == kept_size && kept_size.0.max(kept_size.1) <= card.edge {
        return Ok(jpeg);
    }
    encode(picture, card)
}

/// A saved crop (pixels against its own reference size) in a `width`×`height` picture of the
/// same source; none when it falls outside it.
fn scaled_crop(crop: &kimochi_capture::Crop, width: u32, height: u32) -> Option<[u32; 4]> {
    if crop.reference_width == 0 || crop.reference_height == 0 {
        return None;
    }
    let (sx, sy) = (width as f64 / crop.reference_width as f64, height as f64 / crop.reference_height as f64);
    let x = ((crop.x as f64 * sx).round() as u32).min(width);
    let y = ((crop.y as f64 * sy).round() as u32).min(height);
    let w = ((crop.width as f64 * sx).round() as u32).min(width - x);
    let h = ((crop.height as f64 * sy).round() as u32).min(height - y);
    (w >= 8 && h >= 8).then_some([x, y, w, h])
}

/// Shrink `picture` to at most `edge` on its longest side, and encode it as JPEG. Both through the
/// `image` crate's non-generic entry points (`DynamicImage::resize_exact`, `JpegEncoder::encode`),
/// which are compiled in that crate and so optimized in development builds too (Cargo.toml); the
/// generic `imageops::resize` and `encode_image` would be compiled here, unoptimized, and took
/// about a second per screenshot.
fn encode(picture: image::RgbImage, Encoding { edge, quality }: Encoding) -> Result<Vec<u8>, String> {
    let (w, h) = picture.dimensions();
    let picture = if w.max(h) > edge {
        let scale = edge as f64 / w.max(h) as f64;
        let (nw, nh) = (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1));
        image::DynamicImage::ImageRgb8(picture).resize_exact(nw, nh, image::imageops::FilterType::Triangle).into_rgb8()
    } else {
        picture
    };
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode(picture.as_raw(), picture.width(), picture.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The scan's OCR boxes, from its frame's pixels (the OCR crop) into the picture's: offset by the
/// crop's place in the source, scaled from the source's size to the picture's.
fn marks(
    groups: &[crate::ocr_result::OcrGroup],
    info: Option<&Value>,
    width: u32,
    height: u32,
) -> (Option<[f64; 4]>, Vec<Mark>) {
    let Some(info) = info else { return (None, Vec::new()) };
    let num = |v: &Value| v.as_f64();
    let full_w = info.get("full_width").and_then(num).filter(|v| *v > 0.0).unwrap_or(width as f64);
    let full_h = info.get("full_height").and_then(num).filter(|v| *v > 0.0).unwrap_or(height as f64);
    let (sx, sy) = (width as f64 / full_w, height as f64 / full_h);
    let crop: Option<[f64; 4]> = info.get("crop_pixels").and_then(Value::as_array).and_then(|c| {
        let c: Vec<f64> = c.iter().filter_map(num).collect();
        (c.len() == 4).then(|| [c[0], c[1], c[2], c[3]])
    });
    let (ox, oy) = crop.map_or((0.0, 0.0), |c| (c[0], c[1]));
    // A crop that is the whole source is no crop.
    let shown = crop
        .filter(|c| c[2] < full_w - 1.0 || c[3] < full_h - 1.0)
        .map(|c| [c[0] * sx, c[1] * sy, c[2] * sx, c[3] * sy]);
    let marks = groups
        .iter()
        .filter_map(|g| {
            let b = g.bbox?;
            Some(Mark {
                text: g.text.clone(),
                bbox: [(b[0] + ox) * sx, (b[1] + oy) * sy, (b[2] + ox) * sx, (b[3] + oy) * sy],
                vertical: matches!(g.orientation, crate::ocr_result::Orientation::Vertical),
            })
        })
        .collect();
    (shown, marks)
}

/// A new scan reached the history: capture its source whole, in the background, and keep it.
pub fn taken(app: &tauri::AppHandle, scan: Scan) {
    if app.try_state::<Arc<Screenshots>>().is_none_or(|service| service.config().kept == 0) {
        return;
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("screenshot".into())
        .spawn(move || {
            if let Err(e) = take(&app, scan) {
                eprintln!("[screenshot] not kept: {e}");
            }
        })
        .ok();
}

/// The scan's source, captured again whole (the scan's own frame is cropped to the OCR area).
fn capture_source(state: &crate::state::Shared, scan: &Scan) -> Result<(image::RgbImage, (u32, u32)), String> {
    let source_id = scan
        .info
        .as_ref()
        .and_then(|i| i.get("source_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| state.selection.lock().ok()?.clone())
        .ok_or("no source")?;
    let frame = crate::sources::capture_whole(state, &source_id)?;
    let picture = crate::text_observer::rgb_image(&frame).map_err(|e| e.message)?;
    Ok((picture, (frame.info.width, frame.info.height)))
}

fn take(app: &tauri::AppHandle, scan: Scan) -> Result<(), String> {
    let service = app.try_state::<Arc<Screenshots>>().ok_or("no store")?.inner().clone();
    if service.config().kept == 0 {
        return Ok(());
    }
    let state = app.try_state::<crate::state::Shared>().ok_or("no state")?;
    let (picture, full) = match &scan.picture {
        Some(image) => {
            let picture = image.rgb()?;
            let full = picture.dimensions();
            (picture, full)
        }
        None => capture_source(&state, &scan)?,
    };
    let kept = service.config().quality.kept();
    let jpeg = encode(picture, kept)?;
    // The size it was kept at.
    let scale = (kept.edge as f64 / full.0.max(full.1) as f64).min(1.0);
    let (width, height) =
        (((full.0 as f64 * scale).round() as u32).max(1), ((full.1 as f64 * scale).round() as u32).max(1));
    let (crop, marks) = marks(&scan.groups, scan.info.as_ref(), width, height);
    let key = if scan.detached { None } else { crate::sources::current_crop_key(&state) };
    let shot = Shot {
        scan: scan.id.clone(),
        file: format!("shot-{}.jpg", now_ms() as u64),
        at: scan.info.as_ref().and_then(|i| i.get("capturedAt")).and_then(Value::as_f64).unwrap_or_else(now_ms),
        width,
        height,
        text: scan.text,
        crop,
        marks,
        key,
        url: String::new(),
    };
    service.put(shot.clone(), &jpeg)?;
    let _ = app.emit("screenshot-added", &shot.served());
    Ok(())
}

/// Put `shot`'s card picture in note `note_id`'s picture field (`field`, or the configured one)
/// when the note has that field and it is empty.
async fn attach(
    app: tauri::AppHandle,
    anki: crate::sentence_audio::Anki,
    note_id: u64,
    shot: Shot,
    field: String,
) -> Result<String, String> {
    if field.is_empty() {
        return Err("No picture field is set in Settings → Anki.".into());
    }
    let call = |action: &'static str, params: Value| {
        let (url, key) = (anki.url.clone(), anki.key.clone());
        async move { ankiconnect::action(&url, key.as_deref(), action, params).await }
    };
    let empty = |info: &Value| -> Option<bool> {
        let fields = info.get(0)?.get("fields")?;
        Some(fields.get(&field)?.get("value").and_then(Value::as_str).is_none_or(|v| v.trim().is_empty()))
    };
    let info = call("notesInfo", json!({ "notes": [note_id] })).await?;
    match empty(&info) {
        None if info.get(0).and_then(|n| n.get("fields")).is_none() => {
            return Err("Anki did not find the new card.".into())
        }
        None => return Err(format!("The card's note type has no “{field}” field, so no screenshot was added.")),
        Some(false) => return Ok(format!("The card's “{field}” field was already filled; left as it was.")),
        Some(true) => {}
    }
    let picture_app = app.clone();
    let picture_shot = shot.clone();
    let jpeg = tauri::async_runtime::spawn_blocking(move || card_picture(&picture_app, &picture_shot))
        .await
        .map_err(|e| e.to_string())??;
    let filename = format!("kimochi_{}.jpg", now_ms() as u64);
    let data = base64::engine::general_purpose::STANDARD.encode(&jpeg);
    let stored = anki.store_media(&filename, data).await?;
    // Filled meanwhile (by hand, or the extension's own picture): left as it is.
    let info = call("notesInfo", json!({ "notes": [note_id] })).await?;
    if empty(&info) != Some(true) {
        return Ok(format!("The card's “{field}” field was filled meanwhile; left as it was."));
    }
    let mut fields = serde_json::Map::new();
    fields.insert(field.clone(), json!(format!("<img src=\"{stored}\">")));
    call("updateNoteFields", json!({ "note": { "id": note_id, "fields": fields } })).await?;
    crate::anki_cards::enhanced(note_id, &[SCREENSHOT]);
    Ok(format!("Added the screenshot to “{field}”."))
}

/// Attach the picture of the scan a card was mined from (found by its fields, or named by
/// `scan`), reporting how it went in the status.
fn spawn_attach(
    app: &tauri::AppHandle,
    anki: crate::sentence_audio::Anki,
    note_id: u64,
    fields: Vec<(String, String)>,
    scan: Option<String>,
    field: Option<String>,
) {
    let Some(service) = app.try_state::<Arc<Screenshots>>() else { return };
    let service = service.inner().clone();
    let config = service.config();
    let field = field.filter(|f| !f.trim().is_empty()).unwrap_or(config.field);
    let Some(shot) = service.pick_for_card(&fields, scan.as_deref(), now_ms()) else {
        service.note(true, "No recent screenshot matches the card, so none was added.");
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match attach(app, anki, note_id, shot, field).await {
            Ok(message) => service.note(true, message),
            Err(message) => service.note(false, message),
        }
    });
}

/// After the relay carried a dictionary extension's request: a card AnkiConnect added gets its
/// scan's screenshot.
pub fn after_relay(app: &tauri::AppHandle, url: &str, request: &Value, reply_status: u16, reply_body: &str) {
    let Some(service) = app.try_state::<Arc<Screenshots>>() else { return };
    if !service.config().enabled {
        return;
    }
    let Some((anki, note_id, fields)) = crate::sentence_audio::added_card(url, request, reply_status, reply_body)
    else {
        return;
    };
    spawn_attach(app, anki, note_id, fields, None, None);
}

// ---------------------------------------------------------------- commands

/// Every kept screenshot, oldest first, for the Log.
#[tauri::command]
pub fn screenshots_list(service: tauri::State<'_, Arc<Screenshots>>) -> Vec<Shot> {
    service.list()
}

/// How the last card's screenshot went, for Settings.
#[tauri::command]
pub fn screenshot_status(service: tauri::State<'_, Arc<Screenshots>>) -> Value {
    json!({ "kept": service.list().len(), "last": service.last() })
}

/// Kimochi's pop-up added note `note_id` from `sentence` (read in scan `scan`, when known): its
/// screenshot follows, into `field` (a field mapped to the screenshot) or the configured field.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // a command's arguments are its parameters, by name
pub fn screenshot_attach(
    app: tauri::AppHandle,
    service: tauri::State<'_, Arc<Screenshots>>,
    settings: tauri::State<'_, crate::state::Shared>,
    url: String,
    note_id: u64,
    sentence: Option<String>,
    scan: Option<String>,
    field: Option<String>,
) {
    if !service.config().enabled {
        return;
    }
    let (_, key) = ankiconnect::configured(&settings.settings);
    let fields = sentence.into_iter().map(|s| ("Sentence".to_string(), s)).collect();
    spawn_attach(&app, crate::sentence_audio::Anki { url, key }, note_id, fields, scan, field);
}

/// The Anki tab's Add screenshot, for a card made without one: the note's fields are read back
/// from Anki and its scan's screenshot put in its empty picture field.
#[tauri::command]
pub async fn screenshot_add_to_note(
    app: tauri::AppHandle,
    service: tauri::State<'_, Arc<Screenshots>>,
    settings: tauri::State<'_, crate::state::Shared>,
    note_id: u64,
) -> Result<(), String> {
    let (url, key) = ankiconnect::configured(&settings.settings);
    let info = ankiconnect::action(&url, key.as_deref(), "notesInfo", json!({ "notes": [note_id] })).await?;
    let fields: Vec<(String, String)> = info
        .get(0)
        .and_then(|n| n.get("fields"))
        .and_then(Value::as_object)
        .ok_or("Anki did not find the card.")?
        .iter()
        .map(|(name, f)| (name.clone(), f.get("value").and_then(Value::as_str).unwrap_or_default().to_string()))
        .collect();
    let service = service.inner().clone();
    let shot = service.for_card(&fields).ok_or("No kept screenshot is from this card's sentence.")?;
    let field = service.config().field;
    match attach(app, crate::sentence_audio::Anki { url, key }, note_id, shot, field).await {
        Ok(message) if message.starts_with("Added") => {
            service.note(true, message);
            Ok(())
        }
        Ok(message) => Err(message),
        Err(message) => {
            service.note(false, message.clone());
            Err(message)
        }
    }
}

/// `capture:` protocol paths under `shot/`: `<scan>` the kept picture, `<scan>/card` a card's.
pub fn serve(app: &tauri::AppHandle, path: &str) -> Option<Vec<u8>> {
    let service = app.try_state::<Arc<Screenshots>>()?;
    let (scan, card) = match path.strip_suffix("/card") {
        Some(scan) => (scan, true),
        None => (path, false),
    };
    let shot = service.get(scan)?;
    if card {
        card_picture(app, &shot).ok()
    } else {
        service.read(&shot)
    }
}

pub fn install(app: &tauri::AppHandle, settings: Arc<Settings>) -> Arc<Screenshots> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map(|d| d.join("screenshots"))
        .unwrap_or_else(|_| std::env::temp_dir().join("kimochi-screenshots"));
    Screenshots::open_deferred(dir, settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr_result::{OcrGroup, Orientation};

    #[test]
    fn ocr_boxes_move_from_the_crop_into_the_picture() {
        let info = json!({ "full_width": 2000, "full_height": 1000, "crop_pixels": [400, 600, 1200, 300] });
        let group = OcrGroup {
            id: "g".into(),
            text: "猫".into(),
            bbox: Some([10.0, 20.0, 110.0, 70.0]),
            orientation: Orientation::Horizontal,
            confidence: None,
            line_polygons: None,
        };
        // Kept at half size.
        let (crop, found) = marks(&[group], Some(&info), 1000, 500);
        assert_eq!(crop, Some([200.0, 300.0, 600.0, 150.0]));
        assert_eq!(found[0].bbox, [205.0, 310.0, 255.0, 335.0]);
        let whole = json!({ "full_width": 2000, "full_height": 1000, "crop_pixels": [0, 0, 2000, 1000] });
        assert_eq!(marks(&[], Some(&whole), 1000, 500).0, None, "a crop of everything is no crop");
    }

    #[test]
    fn an_anki_crop_is_scaled_to_the_picture() {
        let crop = kimochi_capture::Crop {
            x: 100,
            y: 50,
            width: 400,
            height: 200,
            reference_width: 1000,
            reference_height: 500,
        };
        assert_eq!(scaled_crop(&crop, 2000, 1000), Some([200, 100, 800, 400]));
        let outside =
            kimochi_capture::Crop { x: 998, y: 0, width: 2, height: 2, reference_width: 1000, reference_height: 500 };
        assert_eq!(scaled_crop(&outside, 1000, 500), None);
    }

    /// A picture with detail everywhere, so its JPEG's size follows the quality.
    fn detailed(width: u32, height: u32) -> image::RgbImage {
        image::RgbImage::from_fn(width, height, |x, y| {
            let v = ((x * 31) ^ (y * 17)) as u8;
            image::Rgb([v, v.wrapping_mul(3), v.wrapping_add(90)])
        })
    }

    #[test]
    fn the_quality_setting_is_read_and_an_unknown_one_is_high() {
        let dir = std::env::temp_dir().join(format!("kimochi-shots-quality-{}", std::process::id()));
        let settings = Settings::load(dir.join("settings.json"));
        let read = |value: Value| {
            settings.set(KEY, value).unwrap();
            Config::load(&settings)
        };
        // Saved before the setting existed.
        assert_eq!(read(json!({ "kept": 10 })).quality, Quality::High);
        assert_eq!(read(json!({ "quality": "low" })).quality, Quality::Low);
        assert_eq!(read(json!({ "quality": "standard" })).quality, Quality::Standard);
        assert_eq!(read(json!({ "quality": "high" })).quality, Quality::High);
        assert_eq!(read(json!({ "quality": "higher" })).quality, Quality::Higher);
        assert_eq!(read(json!({ "quality": "highest" })).quality, Quality::Highest);
        let unknown = read(json!({ "quality": "lossless", "field": "Image", "kept": 10 }));
        assert_eq!((unknown.quality, unknown.field.as_str(), unknown.kept), (Quality::High, "Image", 10));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn standard_is_the_size_and_quality_cards_had_before_the_setting() {
        assert_eq!(Quality::Standard.kept(), Encoding { edge: 1920, quality: 85 });
        assert_eq!(Quality::Standard.card(), Encoding { edge: 1280, quality: 80 });
    }

    #[test]
    fn a_higher_quality_gives_cards_a_larger_finer_picture() {
        let source = detailed(2880, 1620);
        let card = |quality: Quality| {
            let jpeg = encode(source.clone(), quality.kept()).unwrap();
            let kept = image::load_from_memory(&jpeg).unwrap().to_rgb8();
            let card = card_jpeg(jpeg, kept.dimensions(), kept, quality).unwrap();
            (image::load_from_memory(&card).unwrap().to_rgb8().dimensions(), card.len())
        };
        let cards = [Quality::Low, Quality::Standard, Quality::High, Quality::Higher, Quality::Highest].map(card);
        assert_eq!(cards.map(|c| c.0), [(960, 540), (1280, 720), (1920, 1080), (2560, 1440), (2560, 1440)]);
        assert!(cards.windows(2).all(|pair| pair[0].1 < pair[1].1), "{cards:?}");
    }

    #[test]
    fn from_high_up_an_uncut_picture_is_not_compressed_again() {
        let picture = detailed(640, 360);
        let jpeg = encode(picture.clone(), Quality::High.kept()).unwrap();
        let card =
            |picture: &image::RgbImage, quality| card_jpeg(jpeg.clone(), (640, 360), picture.clone(), quality).unwrap();
        assert_eq!(card(&picture, Quality::High), jpeg);
        assert_ne!(card(&picture, Quality::Standard), jpeg);
        // Cropped: encoded anew, at the cut size.
        let cut = image::imageops::crop_imm(&picture, 0, 40, 640, 280).to_image();
        assert_eq!(image::load_from_memory(&card(&cut, Quality::High)).unwrap().to_rgb8().dimensions(), (640, 280));
        // Kept larger, before the setting was lowered: shrunk to the card's size.
        let large = encode(detailed(2560, 1440), Quality::Highest.kept()).unwrap();
        let shrunk = card_jpeg(large, (2560, 1440), detailed(2560, 1440), Quality::High).unwrap();
        assert_eq!(image::load_from_memory(&shrunk).unwrap().to_rgb8().dimensions(), (1920, 1080));
    }

    #[test]
    fn the_newest_kept_shots_stay_and_a_card_finds_its_scan() {
        let dir = std::env::temp_dir().join(format!("kimochi-screenshots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let settings = Arc::new(Settings::load(dir.join("settings.json")));
        settings.set(KEY, json!({ "kept": 10 })).unwrap();
        let store = Screenshots::open(dir.join("shots"), settings.clone());
        let shot = |i: usize, text: &str| Shot {
            scan: format!("s{i}"),
            file: format!("shot-{i}.jpg"),
            at: i as f64,
            width: 4,
            height: 4,
            text: text.into(),
            crop: None,
            marks: Vec::new(),
            key: None,
            url: String::new(),
        };
        for i in 0..12 {
            store.put(shot(i, if i == 5 { "猫が好きです。" } else { "今日はいい天気ですね。" }), b"jpeg").unwrap();
        }
        let kept: Vec<String> = store.list().into_iter().map(|s| s.scan).collect();
        assert_eq!(kept.len(), 10);
        assert_eq!(kept[0], "s2");
        assert!(!dir.join("shots/shot-0.jpg").exists());
        let card = vec![("Sentence".to_string(), "<b>猫</b>が好きです。".to_string())];
        assert_eq!(store.for_card(&card).unwrap().scan, "s5");
        // A sentence cut too short to match gets the newest shot, while it is recent.
        let cut = vec![("Sentence".to_string(), "原始の~".to_string()), ("Expression".to_string(), "原始".to_string())];
        assert!(store.for_card(&cut).is_none());
        assert_eq!(store.pick_for_card(&cut, None, 11.0).unwrap().scan, "s11");
        assert!(store.pick_for_card(&cut, None, 11.0 + NEWEST_FOR_CARD_MS + 1.0).is_none());
        assert_eq!(store.pick_for_card(&cut, Some("s4"), 11.0).unwrap().scan, "s4");
        // Reopened from disk.
        let again = Screenshots::open(dir.join("shots"), Arc::new(Settings::load(dir.join("settings.json"))));
        assert_eq!(again.list().len(), 10);
        settings.set(KEY, json!({ "kept": 1 })).unwrap();
        store.settings_changed();
        assert_eq!(store.list().len(), 1);
        settings.set(KEY, json!({ "kept": 0 })).unwrap();
        assert_eq!(store.config().kept, 0);
        store.settings_changed();
        assert!(store.list().is_empty());
        assert!(store.pick_for_card(&card, Some("s11"), 11.0).is_none());
        assert!(!dir.join("shots/shot-11.jpg").exists());
        store.put(shot(12, "猫"), b"jpeg").unwrap();
        assert!(!dir.join("shots/shot-12.jpg").exists());
        assert!(store.list().is_empty());
        // A fresh disabled store does not even create its directory.
        let disabled = Screenshots::open(dir.join("disabled"), settings.clone());
        disabled.put(shot(13, "猫"), b"jpeg").unwrap();
        assert!(!dir.join("disabled").exists());
        // Opening with zero also prunes screenshots saved by an earlier run.
        settings.set(KEY, json!({ "kept": 1 })).unwrap();
        store.put(shot(14, "猫"), b"jpeg").unwrap();
        settings.set(KEY, json!({ "kept": 0 })).unwrap();
        let reopened = Screenshots::open(dir.join("shots"), settings);
        assert!(reopened.list().is_empty());
        assert!(!dir.join("shots/shot-14.jpg").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deferred_open_hydrates_and_prunes_on_first_access() {
        let dir = std::env::temp_dir().join(format!("kimochi-shots-deferred-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = Arc::new(Settings::load(dir.join("settings.json")));
        settings.set(KEY, json!({ "kept": 5 })).unwrap();
        let store = Screenshots::open(dir.join("shots"), settings.clone());
        let make = |i: usize| Shot {
            scan: format!("s{i}"),
            file: format!("shot-{i}.jpg"),
            at: i as f64,
            width: 100,
            height: 50,
            text: format!("line {i}"),
            crop: None,
            marks: Vec::new(),
            key: None,
            url: String::new(),
        };
        for i in 0..4 {
            store.put(make(i), b"jpeg").unwrap();
        }
        settings.set(KEY, json!({ "kept": 2 })).unwrap();
        let deferred = Screenshots::open_deferred(dir.join("shots"), settings);
        let listed = deferred.list();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].scan, "s2");
        assert_eq!(listed[1].scan, "s3");
        assert!(!dir.join("shots/shot-0.jpg").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
