//! A private stdin/stdout worker, never a network server. A separate process keeps
//! Snipping Tool's ONNX Runtime out of MeikiOCR's process and permits an ARM64
//! worker when an x64 Kimochi runs on Windows ARM64.
//!
//! Binary stdin wire protocol (all integers little-endian):
//! ```text
//! request := magic("1OCR") version:u32(2) width:u32 height:u32 format:u32 byte_len:u32 pixels[byte_len]
//!   format: 0 = RGBA8, 1 = RGB8, 2 = BGRA8
//! ```
//! Stdout remains newline-delimited JSON (`{"ready":true,"protocol":2}`, `{"ocr":...}`, `{"error":...}`).
use libloading::Library;
use serde_json::{json, Value};
use std::{
    ffi::{c_char, CStr, CString},
    io::{self, BufReader, BufWriter, Read, Write},
    path::Path,
};

const MAGIC: &[u8; 4] = b"1OCR";
const WIRE_VERSION: u32 = 2;
const FORMAT_RGBA: u32 = 0;
const FORMAT_RGB: u32 = 1;
const FORMAT_BGRA: u32 = 2;
const MAX_DIM: u32 = 10_000;
const MAX_BYTES: usize = MAX_DIM as usize * MAX_DIM as usize * 4;
const HEADER_LEN: usize = 24;

#[repr(C)]
struct Image {
    kind: i32,
    width: i32,
    height: i32,
    reserved: i32,
    stride: i64,
    data: *const u8,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Quad {
    coordinates: [f32; 8],
}

// The native ABI is described by Snipping Tool's exports and the original
// reverse-engineering notes: https://b1tg.github.io/post/win11-oneocr/ .
// Handles/status codes are signed 64-bit integers, not HRESULTs or pointers.
type Create = unsafe extern "system" fn(*mut i64) -> i64;
type Release = unsafe extern "system" fn(i64);
type SetDelayLoad = unsafe extern "system" fn(i64, u8) -> i64;
type CreatePipeline = unsafe extern "system" fn(*const c_char, *const c_char, i64, *mut i64) -> i64;
type SetMaxLineCount = unsafe extern "system" fn(i64, i64) -> i64;
type RunPipeline = unsafe extern "system" fn(i64, *const Image, i64, *mut i64) -> i64;
type GetHandle = unsafe extern "system" fn(i64, i64, *mut i64) -> i64;
type GetCount = unsafe extern "system" fn(i64, *mut i64) -> i64;
type GetText = unsafe extern "system" fn(i64, *mut *const c_char) -> i64;
type GetQuad = unsafe extern "system" fn(i64, *mut *const Quad) -> i64;
type GetConfidence = unsafe extern "system" fn(i64, *mut f32) -> i64;

/// All `oneocr.dll` entry points resolved once at startup (zero per-line/word `GetProcAddress`).
struct Symbols {
    run_pipeline: RunPipeline,
    release_result: Release,
    release_process_options: Release,
    release_pipeline: Release,
    release_init_options: Release,
    get_line_count: GetCount,
    get_line: GetHandle,
    get_line_content: GetText,
    get_line_bounding_box: GetQuad,
    get_line_word_count: GetCount,
    get_word: GetHandle,
    get_word_content: GetText,
    get_word_confidence: GetConfidence,
    get_word_bounding_box: GetQuad,
}

struct Native {
    _library: Library,
    // Keep the matching runtime loaded until the OneOCR library is unloaded.
    _runtime: Library,
    symbols: Symbols,
    init: i64,
    pipeline: i64,
    options: i64,
}

fn check(code: i64, operation: &str) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("OneOCR {operation} failed (code {code}, 0x{:016X})", code as u64))
    }
}

unsafe fn resolve<T: Copy>(library: &Library, name: &[u8]) -> Result<T, String> {
    library.get::<T>(name).map(|s| *s).map_err(|e| format!("OneOCR export {}: {e}", String::from_utf8_lossy(name)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FrameHeader {
    width: u32,
    height: u32,
    format: u32,
    byte_len: usize,
}

fn read_header(input: &mut impl Read) -> io::Result<Option<FrameHeader>> {
    let mut header = [0u8; HEADER_LEN];
    let mut read = 0;
    while read < HEADER_LEN {
        match input.read(&mut header[read..])? {
            0 if read == 0 => return Ok(None),
            0 => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated OneOCR request header")),
            n => read += n,
        }
    }
    if &header[0..4] != MAGIC {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid OneOCR request magic"));
    }
    let version = u32::from_le_bytes(header[4..8].try_into().unwrap());
    if version != WIRE_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported OneOCR request version {version}"),
        ));
    }
    let width = u32::from_le_bytes(header[8..12].try_into().unwrap());
    let height = u32::from_le_bytes(header[12..16].try_into().unwrap());
    let format = u32::from_le_bytes(header[16..20].try_into().unwrap());
    let byte_len = u32::from_le_bytes(header[20..24].try_into().unwrap()) as usize;
    if byte_len > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("OneOCR request payload {byte_len} bytes exceeds limit"),
        ));
    }
    Ok(Some(FrameHeader { width, height, format, byte_len }))
}

fn validate_frame(header: FrameHeader) -> Result<(), String> {
    if header.width == 0 || header.height == 0 || header.width > MAX_DIM || header.height > MAX_DIM {
        return Err("OneOCR capture must be between 1 and 10000 pixels on each side".into());
    }
    let channels: usize = match header.format {
        FORMAT_RGBA | FORMAT_BGRA => 4,
        FORMAT_RGB => 3,
        f => return Err(format!("OneOCR unsupported pixel format {f}")),
    };
    let expected = header.width as usize * header.height as usize * channels;
    if header.byte_len != expected {
        return Err(format!("OneOCR payload length {} does not match expected {expected}", header.byte_len));
    }
    Ok(())
}

/// Convert `raw` (in `format`) to tightly-packed BGRA padded to at least 50×50.
/// Reuses `raw` in-place for unpadded RGBA/BGRA frames (zero extra allocation or copy),
/// and reuses `bgra_buf` for RGB or padded frames.
fn prepare_bgra<'a>(
    raw: &'a mut [u8],
    width: u32,
    height: u32,
    format: u32,
    bgra_buf: &'a mut Vec<u8>,
) -> (u32, u32, &'a [u8]) {
    let (padded_w, padded_h) = (width.max(50), height.max(50));
    let w = width as usize;
    let h = height as usize;
    let pw = padded_w as usize;
    let ph = padded_h as usize;

    if pw == w && ph == h && format != FORMAT_RGB {
        if format == FORMAT_RGBA {
            for px in raw.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
        }
        return (padded_w, padded_h, raw);
    }

    // White padding keeps narrow crops in their original coordinates.
    let channels = if format == FORMAT_RGB { 3 } else { 4 };
    bgra_buf.resize(pw * ph * 4, 255);
    if pw != w || ph != h {
        bgra_buf.fill(255);
    }
    for (src, dst) in raw.chunks_exact(w * channels).zip(bgra_buf.chunks_exact_mut(pw * 4)) {
        match format {
            FORMAT_BGRA => dst[..src.len()].copy_from_slice(src),
            FORMAT_RGBA => {
                for (&[r, g, b, a], pixel) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0) {
                    *pixel = [b, g, r, a];
                }
            }
            FORMAT_RGB => {
                for (&[r, g, b], pixel) in src.as_chunks::<3>().0.iter().zip(dst.as_chunks_mut::<4>().0) {
                    *pixel = [b, g, r, 255];
                }
            }
            _ => unreachable!("validated pixel format"),
        }
    }
    (padded_w, padded_h, bgra_buf)
}

/// Keep the engine's line text authoritative. Glyph boxes are useful evidence,
/// but Japanese glyph gaps must not become spaces or independent font sizes.
fn line_group(index: i64, text: &str, polygon: &Value) -> Result<Value, String> {
    let vertices = polygon["vertices"].as_array().ok_or("OneOCR line has no vertices")?;
    if vertices.len() != 4 {
        return Err("OneOCR line needs four vertices".into());
    }
    let mut bbox = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut points = Vec::with_capacity(4);
    for vertex in vertices {
        let x = vertex["x"].as_f64().filter(|x| x.is_finite()).ok_or("OneOCR line has invalid x")?;
        let y = vertex["y"].as_f64().filter(|y| y.is_finite()).ok_or("OneOCR line has invalid y")?;
        bbox[0] = bbox[0].min(x);
        bbox[1] = bbox[1].min(y);
        bbox[2] = bbox[2].max(x);
        bbox[3] = bbox[3].max(y);
        points.push([x, y]);
    }
    let width = bbox[2] - bbox[0];
    let height = bbox[3] - bbox[1];
    let orientation = if text.chars().count() > 1 && height > width * 1.5 { "vertical" } else { "horizontal" };
    Ok(json!({
        "id": format!("oneocr-line-{index}"), "text": text,
        "bbox": if width > 0. && height > 0. { Some(bbox) } else { None },
        "orientation": orientation, "linePolygons": [points]
    }))
}

impl Native {
    fn load(root: &Path) -> Result<Self, String> {
        // Absolute paths, without SetDllDirectory or a process-wide PATH change.
        let runtime = unsafe { Library::new(root.join("onnxruntime.dll")) }
            .map_err(|e| format!("OneOCR load onnxruntime.dll: {e:?}"))?;
        let library =
            unsafe { Library::new(root.join("oneocr.dll")) }.map_err(|e| format!("OneOCR load oneocr.dll: {e:?}"))?;
        let symbols = unsafe {
            Symbols {
                run_pipeline: resolve(&library, b"RunOcrPipeline\0")?,
                release_result: resolve(&library, b"ReleaseOcrResult\0")?,
                release_process_options: resolve(&library, b"ReleaseOcrProcessOptions\0")?,
                release_pipeline: resolve(&library, b"ReleaseOcrPipeline\0")?,
                release_init_options: resolve(&library, b"ReleaseOcrInitOptions\0")?,
                get_line_count: resolve(&library, b"GetOcrLineCount\0")?,
                get_line: resolve(&library, b"GetOcrLine\0")?,
                get_line_content: resolve(&library, b"GetOcrLineContent\0")?,
                get_line_bounding_box: resolve(&library, b"GetOcrLineBoundingBox\0")?,
                get_line_word_count: resolve(&library, b"GetOcrLineWordCount\0")?,
                get_word: resolve(&library, b"GetOcrWord\0")?,
                get_word_content: resolve(&library, b"GetOcrWordContent\0")?,
                get_word_confidence: resolve(&library, b"GetOcrWordConfidence\0")?,
                get_word_bounding_box: resolve(&library, b"GetOcrWordBoundingBox\0")?,
            }
        };
        let mut native = Self { _library: library, _runtime: runtime, symbols, init: 0, pipeline: 0, options: 0 };
        unsafe {
            let create_init: Create = resolve(&native._library, b"CreateOcrInitOptions\0")?;
            check(create_init(&mut native.init), "CreateOcrInitOptions")?;
            let delay: SetDelayLoad = resolve(&native._library, b"OcrInitOptionsSetUseModelDelayLoad\0")?;
            check(delay(native.init, 0), "OcrInitOptionsSetUseModelDelayLoad")?;
            let create: CreatePipeline = resolve(&native._library, b"CreateOcrPipeline\0")?;
            let model = CString::new(root.join("oneocr.onemodel").to_str().ok_or("OneOCR model path is not Unicode")?)
                .map_err(|e| e.to_string())?;
            // Snipping Tool's model-format key; this is part of the native ABI.
            let key = b"kj)TGtrK>f]b[Piow.gU+nC@s\"\"\"\"\"\"4\0";
            check(create(model.as_ptr(), key.as_ptr().cast(), native.init, &mut native.pipeline), "CreateOcrPipeline")?;
            let create_opts: Create = resolve(&native._library, b"CreateOcrProcessOptions\0")?;
            check(create_opts(&mut native.options), "CreateOcrProcessOptions")?;
            let max: SetMaxLineCount = resolve(&native._library, b"OcrProcessOptionsSetMaxRecognitionLineCount\0")?;
            check(max(native.options, 1000), "OcrProcessOptionsSetMaxRecognitionLineCount")?;
        }
        Ok(native)
    }

    fn recognize(
        &self,
        raw: &mut [u8],
        width: u32,
        height: u32,
        format: u32,
        bgra_buf: &mut Vec<u8>,
    ) -> Result<Value, String> {
        let (padded_w, padded_h, pixels) = prepare_bgra(raw, width, height, format, bgra_buf);
        let input = Image {
            kind: 3,
            width: padded_w as i32,
            height: padded_h as i32,
            reserved: 0,
            stride: i64::from(padded_w) * 4,
            data: pixels.as_ptr(),
        };
        let mut result = 0;
        unsafe {
            let code = (self.symbols.run_pipeline)(self.pipeline, &input, self.options, &mut result);
            if let Err(error) = check(code, "RunOcrPipeline") {
                if result != 0 {
                    (self.symbols.release_result)(result);
                }
                return Err(error);
            }
            if result == 0 {
                return Err("OneOCR returned a null result".into());
            }
            let parsed = self.parse(result, width, height);
            (self.symbols.release_result)(result);
            parsed
        }
    }

    unsafe fn text(handle: i64, get: GetText) -> Result<String, String> {
        let mut p = std::ptr::null();
        check(get(handle, &mut p), "read text")?;
        if p.is_null() {
            return Err("OneOCR returned null text".into());
        }
        CStr::from_ptr(p).to_str().map(str::to_owned).map_err(|e| format!("OneOCR text is not UTF-8: {e}"))
    }

    unsafe fn polygon(handle: i64, get: GetQuad, width: u32, height: u32) -> Result<Value, String> {
        let mut p = std::ptr::null();
        check(get(handle, &mut p), "read bounding box")?;
        if p.is_null() {
            return Err("OneOCR returned null bounding box".into());
        }
        let coordinates = (*p).coordinates;
        if !coordinates.iter().all(|v| v.is_finite()) {
            return Err("OneOCR returned a non-finite bounding box".into());
        }
        let (w, h) = (width as f32, height as f32);
        Ok(json!({"vertices": [
            {"x": coordinates[0].clamp(0., w), "y": coordinates[1].clamp(0., h)},
            {"x": coordinates[2].clamp(0., w), "y": coordinates[3].clamp(0., h)},
            {"x": coordinates[4].clamp(0., w), "y": coordinates[5].clamp(0., h)},
            {"x": coordinates[6].clamp(0., w), "y": coordinates[7].clamp(0., h)},
        ]}))
    }

    unsafe fn count(handle: i64, get: GetCount) -> Result<i64, String> {
        let mut n = 0;
        check(get(handle, &mut n), "read count")?;
        if !(0..=10000).contains(&n) {
            return Err(format!("OneOCR invalid result count {n}"));
        }
        Ok(n)
    }

    unsafe fn child(handle: i64, index: i64, get: GetHandle) -> Result<i64, String> {
        let mut child = 0;
        check(get(handle, index, &mut child), "read result handle")?;
        if child == 0 {
            return Err("OneOCR returned a null child handle".into());
        }
        Ok(child)
    }

    unsafe fn parse(&self, result: i64, width: u32, height: u32) -> Result<Value, String> {
        let s = &self.symbols;
        let line_count = Self::count(result, s.get_line_count)?;
        let mut annotations = Vec::with_capacity(line_count as usize * 8 + 1);
        let mut lines = Vec::with_capacity(line_count as usize);
        let mut groups = Vec::with_capacity(line_count as usize);
        for index in 0..line_count {
            let line = Self::child(result, index, s.get_line)?;
            let text = Self::text(line, s.get_line_content)?;
            if text.trim().is_empty() {
                continue;
            }
            lines.push(text.clone());
            let polygon = Self::polygon(line, s.get_line_bounding_box, width, height)?;
            let group = line_group(index, &text, &polygon)?;
            let orientation = group["orientation"].as_str().ok_or("OneOCR line has no orientation")?.to_owned();
            let group_id = format!("oneocr-line-{index}");
            groups.push(group);
            let count = Self::count(line, s.get_line_word_count)?;
            if count == 0 {
                annotations.push(json!({"description":text,"boundingPoly":polygon,"orientation":orientation,"granularity":"line","groupId":group_id}));
            }
            for w in 0..count {
                let word = Self::child(line, w, s.get_word)?;
                let text = Self::text(word, s.get_word_content)?;
                if text.trim().is_empty() {
                    continue;
                }
                let mut confidence = 0f32;
                check((s.get_word_confidence)(word, &mut confidence), "GetOcrWordConfidence")?;
                if !confidence.is_finite() {
                    return Err("OneOCR returned non-finite confidence".into());
                }
                annotations.push(json!({"description":text,"boundingPoly":Self::polygon(word, s.get_word_bounding_box, width, height)?,"confidence":confidence,"orientation":orientation,"granularity":"fragment","groupId":group_id}));
            }
        }
        let text = lines.join("\n");
        if !annotations.is_empty() {
            annotations.insert(0, json!({"description":text,"granularity":"aggregate","boundingPoly":{"vertices":[{"x":0,"y":0},{"x":width,"y":0},{"x":width,"y":height},{"x":0,"y":height}]}}));
        }
        Ok(json!({"fullText":text,"textAnnotations":annotations,"groups":groups,"engine":"oneocr"}))
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        for (handle, release) in [
            (self.options, self.symbols.release_process_options),
            (self.pipeline, self.symbols.release_pipeline),
            (self.init, self.symbols.release_init_options),
        ] {
            if handle != 0 {
                unsafe {
                    release(handle);
                }
            }
        }
    }
}

fn write_json(out: &mut impl Write, value: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *out, value).map_err(io::Error::other)?;
    out.write_all(b"\n")?;
    out.flush()
}

fn serve() -> Result<(), String> {
    let root = std::env::args_os().nth(1).ok_or("OneOCR worker needs a runtime directory")?;
    let engine = Native::load(Path::new(&root))?;
    let mut stdout = BufWriter::with_capacity(1 << 16, io::stdout().lock());
    write_json(&mut stdout, &json!({"ready": true, "protocol": WIRE_VERSION})).map_err(|e| e.to_string())?;
    let mut stdin = BufReader::with_capacity(1 << 20, io::stdin().lock());
    let mut raw_buf = Vec::new();
    let mut bgra_buf = Vec::new();
    while let Some(header) = read_header(&mut stdin).map_err(|e| e.to_string())? {
        validate_frame(header)?;
        raw_buf.resize(header.byte_len, 0);
        stdin.read_exact(&mut raw_buf[..header.byte_len]).map_err(|e| e.to_string())?;
        let result = engine.recognize(&mut raw_buf, header.width, header.height, header.format, &mut bgra_buf);
        let reply = match result {
            Ok(ocr) => json!({"ocr": ocr}),
            Err(error) => json!({"error": error}),
        };
        write_json(&mut stdout, &reply).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn main() {
    if let Err(error) = serve() {
        let mut out = io::stdout().lock();
        let _ = write_json(&mut out, &json!({"error": error}));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_image_abi() {
        assert_eq!(std::mem::size_of::<Image>(), 32);
        assert_eq!(std::mem::offset_of!(Image, stride), 16);
        assert_eq!(std::mem::offset_of!(Image, data), 24);
        assert_eq!(std::mem::size_of::<Quad>(), 32);
    }
    #[test]
    fn native_errors_keep_exact_status() {
        assert_eq!(check(0, "scan"), Ok(()));
        assert_eq!(check(-1, "scan").unwrap_err(), "OneOCR scan failed (code -1, 0xFFFFFFFFFFFFFFFF)");
    }
    #[test]
    fn semantic_line_preserves_japanese_and_real_spaces_with_one_box() {
        let polygon = json!({"vertices":[{"x":12.,"y":7.},{"x":332.,"y":8.},{"x":330.,"y":51.},{"x":10.,"y":50.}]});
        let group = line_group(3, "日本語のテスト API", &polygon).unwrap();
        assert_eq!(group["text"], "日本語のテスト API");
        assert_eq!(group["bbox"], json!([10., 7., 332., 51.]));
        assert_eq!(group["id"], "oneocr-line-3");
        assert_eq!(group["orientation"], "horizontal");
        assert_eq!(group["linePolygons"][0][2], json!([330., 51.]));
    }
    #[test]
    fn semantic_line_keeps_vertical_capture_coordinates() {
        let polygon = json!({"vertices":[{"x":20.,"y":10.},{"x":50.,"y":10.},{"x":50.,"y":210.},{"x":20.,"y":210.}]});
        let group = line_group(0, "日本語", &polygon).unwrap();
        assert_eq!(group["orientation"], "vertical");
        assert_eq!(group["bbox"], json!([20., 10., 50., 210.]));
    }
    #[test]
    fn binary_header_round_trip_and_validation() {
        let mut buf = Vec::new();
        buf.extend_from_slice(MAGIC);
        buf.extend_from_slice(&WIRE_VERSION.to_le_bytes());
        buf.extend_from_slice(&64u32.to_le_bytes());
        buf.extend_from_slice(&50u32.to_le_bytes());
        buf.extend_from_slice(&FORMAT_RGBA.to_le_bytes());
        buf.extend_from_slice(&(64u32 * 50 * 4).to_le_bytes());
        let mut slice = buf.as_slice();
        let hdr = read_header(&mut slice).unwrap().unwrap();
        assert_eq!(hdr, FrameHeader { width: 64, height: 50, format: FORMAT_RGBA, byte_len: 64 * 50 * 4 });
        assert_eq!(validate_frame(hdr), Ok(()));
        assert!(validate_frame(FrameHeader { byte_len: 1, ..hdr }).is_err());
        assert!(validate_frame(FrameHeader { format: 9, ..hdr }).is_err());
        assert!(read_header(&mut &buf[..20]).is_err());
        assert_eq!(read_header(&mut slice).unwrap(), None);

        let mut bad = buf.clone();
        bad[0] = b'X';
        assert!(read_header(&mut bad.as_slice()).is_err());
    }
    #[test]
    fn rgb_matches_the_old_png_transport() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let mut rgb = (0..51 * 53 * 3).map(|i| i as u8).collect::<Vec<_>>();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_raw(51, 53, rgb.clone()).unwrap().write_to(&mut png, image::ImageFormat::Png).unwrap();
        let legacy = json!({"png":STANDARD.encode(png.into_inner())});
        let bytes = STANDARD.decode(legacy["png"].as_str().unwrap()).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().into_rgba8();
        let expected: Vec<_> = decoded.pixels().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
        let mut scratch = Vec::new();
        assert_eq!(prepare_bgra(&mut rgb, 51, 53, FORMAT_RGB, &mut scratch).2, expected);
    }

    #[test]
    fn prepare_bgra_converts_and_pads_all_formats() {
        // Unpadded 50x50 RGBA -> BGRA in-place
        let mut rgba = vec![0u8; 50 * 50 * 4];
        rgba[0..4].copy_from_slice(&[10, 20, 30, 40]);
        let mut scratch = Vec::new();
        let (pw, ph, out) = prepare_bgra(&mut rgba, 50, 50, FORMAT_RGBA, &mut scratch);
        assert_eq!((pw, ph), (50, 50));
        assert_eq!(&out[0..4], &[30, 20, 10, 40]);

        assert_eq!(prepare_bgra(&mut rgba, 50, 50, FORMAT_BGRA, &mut scratch).2[..4], [30, 20, 10, 40]);

        // Unpadded 50x50 RGB -> BGRA into scratch
        let mut rgb = vec![0u8; 50 * 50 * 3];
        rgb[0..3].copy_from_slice(&[11, 22, 33]);
        let (pw, ph, out) = prepare_bgra(&mut rgb, 50, 50, FORMAT_RGB, &mut scratch);
        assert_eq!((pw, ph), (50, 50));
        assert_eq!(&out[0..4], &[33, 22, 11, 255]);

        // Padded 2x2 RGBA -> 50x50 BGRA with white padding
        let mut small = vec![1, 2, 3, 250, 4, 5, 6, 251, 7, 8, 9, 252, 10, 11, 12, 253];
        let (pw, ph, out) = prepare_bgra(&mut small, 2, 2, FORMAT_RGBA, &mut scratch);
        assert_eq!((pw, ph), (50, 50));
        assert_eq!(&out[0..4], &[3, 2, 1, 250]);
        assert_eq!(&out[4..8], &[6, 5, 4, 251]);
        assert_eq!(&out[8..12], &[255, 255, 255, 255]);
        assert_eq!(&out[50 * 4..50 * 4 + 4], &[9, 8, 7, 252]);
    }
}
