//! Browser speech for extension pages on WebKitGTK, through speech-dispatcher.
//!
//! WebKitGTK builds without speech synthesis (Ubuntu's, the AppImage's: it needs libspiel, which
//! distributions do not enable) give pages no `window.speechSynthesis`, so Hachidori's default
//! pronunciation source ("Speech: reading") failed with a TypeError. `host/ext/speech-synthesis.js`
//! gives extension pages a `speechSynthesis` again and speaks through these commands: the same
//! speech-dispatcher service Firefox and Chrome use on Linux, spoken to over its own text protocol
//! (SSIP) on its Unix socket, so no client library is linked or bundled. Without speech-dispatcher
//! (the Steam Deck has none) the voice list is empty, Hachidori says no voice is available and
//! moves on to the next pronunciation source.
//!
//! Each utterance has its own connection: `linux_speech_speak` returns when speech-dispatcher
//! reports the message ended or was cancelled, and `linux_speech_cancel` cancels that connection's
//! message (`CANCEL SELF`, never another client's speech, such as a screen reader's). Utterances
//! carry the page's id for them, so a cancel that arrives late never stops a newer utterance, and
//! one that arrives before its utterance is under way still stops it.
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CLIENT_NAME: &str = "SET SELF CLIENT_NAME user:kimochi:dictionary";
/// Bounds a reply, and an utterance: a pronunciation is a word or a sentence.
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const SPAWN_WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechVoice {
    /// `<module>/<voice>`: what `linux_speech_speak` takes back.
    #[serde(rename = "voiceURI")]
    pub voice_uri: String,
    pub name: String,
    pub lang: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct SpeakRequest {
    /// The page's name for this utterance, for `linux_speech_cancel`.
    id: String,
    text: String,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    voice: Option<String>,
    #[serde(default)]
    rate: Option<f64>,
    #[serde(default)]
    pitch: Option<f64>,
    #[serde(default)]
    volume: Option<f64>,
}

/// The utterance speaking now, to cancel: its id and a second handle on its socket.
static ACTIVE: Mutex<Option<(String, UnixStream)>> = Mutex::new(None);
/// Utterances cancelled before they were under way (the newest few).
static CANCELLED: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
const CANCELLED_KEPT: usize = 16;
/// Whether starting speech-dispatcher worked, once per run.
static SPAWNED: OnceLock<bool> = OnceLock::new();

/// speech-dispatcher's socket: `SPEECHD_ADDRESS` (`unix_socket:<path>`), else its default.
fn socket_path() -> Option<PathBuf> {
    if let Ok(address) = std::env::var("SPEECHD_ADDRESS") {
        if let Some(path) = address.strip_prefix("unix_socket:") {
            return Some(PathBuf::from(path));
        }
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join("speech-dispatcher/speechd.sock"))
}

fn spawn(path: &std::path::Path) -> bool {
    Command::new("speech-dispatcher")
        .args(["--spawn", "--communication-method", "unix_socket", "--socket-path"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

struct Connection {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Connection {
    fn open() -> Result<Self, String> {
        let path = socket_path().ok_or("speech-dispatcher's socket is unknown (no XDG_RUNTIME_DIR)")?;
        let stream = match UnixStream::connect(&path) {
            Ok(stream) => stream,
            Err(error) => {
                // As libspeechd does: start the user's speech-dispatcher (once), then try again.
                // Where there is none (the Steam Deck), fail at once: no wait on every lookup.
                if !*SPAWNED.get_or_init(|| spawn(&path)) {
                    return Err(format!("speech-dispatcher is not running ({error})"));
                }
                let deadline = Instant::now() + SPAWN_WAIT;
                loop {
                    match UnixStream::connect(&path) {
                        Ok(stream) => break stream,
                        Err(error) if Instant::now() >= deadline => {
                            return Err(format!("speech-dispatcher is not running ({error})"))
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(100)),
                    }
                }
            }
        };
        stream.set_read_timeout(Some(READ_TIMEOUT)).map_err(|e| e.to_string())?;
        let writer = stream.try_clone().map_err(|e| e.to_string())?;
        let mut connection = Connection { reader: BufReader::new(stream), writer };
        connection.command(CLIENT_NAME)?;
        Ok(connection)
    }

    fn line(&mut self) -> Result<String, String> {
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) => Err("speech-dispatcher closed the connection".into()),
            Ok(_) => Ok(line.trim_end_matches(['\r', '\n']).to_owned()),
            Err(error) => Err(format!("speech-dispatcher did not answer ({error})")),
        }
    }

    /// The next reply: its data lines (`NNN-…`) up to its final `NNN …` line. Event
    /// notifications (7xx) in between are skipped.
    fn reply(&mut self) -> Result<Vec<String>, String> {
        let mut data = Vec::new();
        loop {
            let line = self.line()?;
            let (code, rest) = split_reply(&line);
            if code.starts_with('7') {
                continue;
            }
            match rest {
                Some(('-', value)) => data.push(value.to_owned()),
                _ if code.starts_with('2') => return Ok(data),
                _ => return Err(format!("speech-dispatcher: {line}")),
            }
        }
    }

    fn command(&mut self, command: &str) -> Result<Vec<String>, String> {
        self.writer.write_all(format!("{command}\r\n").as_bytes()).map_err(|e| e.to_string())?;
        self.reply()
    }
}

/// `"249-name"` → `("249", Some(('-', "name")))`; `"249 OK"` → `("249", Some((' ', "OK")))`.
fn split_reply(line: &str) -> (&str, Option<(char, &str)>) {
    match (line.get(..3), line.get(3..4).and_then(|s| s.chars().next())) {
        (Some(code), Some(sep)) => (code, Some((sep, &line[4..]))),
        _ => (line, None),
    }
}

/// One `LIST SYNTHESIS_VOICES` line (`name\tlanguage\tvariant`): a voice, or `None` for one of
/// a voice's variants (espeak-ng lists thousands: every language times every variant).
fn parse_voice(module: &str, line: &str) -> Option<SpeechVoice> {
    let mut fields = line.split('\t');
    let name = fields.next()?.trim();
    let lang = fields.next()?.trim();
    let variant = fields.next().unwrap_or("none").trim();
    if name.is_empty() || lang.is_empty() || !(variant.is_empty() || variant == "none") {
        return None;
    }
    Some(SpeechVoice {
        voice_uri: format!("{module}/{name}"),
        name: format!("{name} ({module})"),
        lang: lang.to_owned(),
    })
}

/// speech-dispatcher's own default module first (the one it speaks with when a page names no
/// voice), then the rest in its order. A listed module is not always a working one: Ubuntu's
/// speech-dispatcher lists Open JTalk whether or not `open_jtalk` is installed, and without it
/// that module says nothing, so it is never promoted over the default.
fn order_modules(modules: Vec<String>, default: Option<&str>) -> Vec<String> {
    let (mut first, rest): (Vec<_>, Vec<_>) =
        modules.into_iter().filter(|m| m != "dummy").partition(|m| Some(m.as_str()) == default);
    first.extend(rest);
    first
}

fn voices() -> Result<Vec<SpeechVoice>, String> {
    let mut connection = Connection::open()?;
    let default = connection.command("GET OUTPUT_MODULE").ok().and_then(|lines| lines.into_iter().next());
    let modules = order_modules(connection.command("LIST OUTPUT_MODULES")?, default.as_deref());
    let mut voices = Vec::new();
    for module in modules {
        if connection.command(&format!("SET SELF OUTPUT_MODULE {module}")).is_err() {
            continue;
        }
        let Ok(lines) = connection.command("LIST SYNTHESIS_VOICES") else { continue };
        voices.extend(lines.iter().filter_map(|line| parse_voice(&module, line)));
    }
    let _ = connection.command("QUIT");
    Ok(voices)
}

/// SSIP message text: CRLF lines, a line that is only `.` doubled, ended by a lone `.`.
fn message_body(text: &str) -> String {
    let mut body = String::new();
    for line in text.lines() {
        let line: String = line.chars().filter(|c| !c.is_control()).collect();
        if line == "." {
            body.push_str("..");
        } else {
            body.push_str(&line);
        }
        body.push_str("\r\n");
    }
    body.push_str(".\r\n");
    body
}

/// Web Speech's rate (0.1–10, 1 normal), pitch (0–2, 1 normal) and volume (0–1, 1 full) on
/// speech-dispatcher's -100…100.
fn scaled(value: f64, normal: f64, low: f64, high: f64) -> i32 {
    let level = if value >= normal {
        (value - normal) / (high - normal) * 100.0
    } else {
        (value - normal) / (normal - low) * 100.0
    };
    level.round().clamp(-100.0, 100.0) as i32
}

/// A value that is safe on one SSIP command line: no line breaks or other control characters,
/// which would end the command and start another (another client's settings, say).
fn one_line(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(char::is_control)
}

fn speak(request: SpeakRequest) -> Result<&'static str, String> {
    let voice = request.voice.as_deref().filter(|v| !v.is_empty());
    let voice = voice
        .map(|v| v.split_once('/').filter(|(module, name)| one_line(module) && one_line(name)))
        .map(|parts| parts.ok_or("Unknown speech voice"))
        .transpose()?;
    let mut connection = Connection::open()?;
    if let Some(lang) = request.lang.as_deref().filter(|l| one_line(l) && !l.contains(char::is_whitespace)) {
        connection.command(&format!("SET SELF LANGUAGE {lang}"))?;
    }
    if let Some((module, name)) = voice {
        connection.command(&format!("SET SELF OUTPUT_MODULE {module}"))?;
        connection.command(&format!("SET SELF SYNTHESIS_VOICE {name}"))?;
    }
    if let Some(rate) = request.rate {
        connection.command(&format!("SET SELF RATE {}", scaled(rate, 1.0, 1.0 / 3.0, 3.0)))?;
    }
    if let Some(pitch) = request.pitch {
        connection.command(&format!("SET SELF PITCH {}", scaled(pitch, 1.0, 0.0, 2.0)))?;
    }
    if let Some(volume) = request.volume {
        connection.command(&format!("SET SELF VOLUME {}", scaled(volume, 1.0, 0.0, 1.0)))?;
    }
    connection.command("SET SELF NOTIFICATION ALL on")?;

    let id = request.id.clone();
    let handle = connection.writer.try_clone().map_err(|e| e.to_string())?;
    {
        let mut active = ACTIVE.lock().map_err(|e| e.to_string())?;
        if take_cancelled(&id) {
            return Ok("cancelled");
        }
        // A newer utterance replaces this one, as `speechSynthesis.cancel()` before `speak()` does.
        if let Some((_, mut previous)) = active.replace((id.clone(), handle)) {
            let _ = previous.write_all(b"CANCEL SELF\r\n");
        }
    }
    let outcome = (|| {
        connection.command("SPEAK")?;
        connection.writer.write_all(message_body(&request.text).as_bytes()).map_err(|e| e.to_string())?;
        connection.reply()?;
        // Notifications: 701 BEGIN, 702 END, 703 CANCELED (704/705 pause and resume).
        loop {
            let line = connection.line()?;
            match split_reply(&line) {
                ("702", Some((' ', _))) => return Ok("end"),
                ("703", Some((' ', _))) => return Ok("cancelled"),
                _ => {}
            }
        }
    })();
    if let Ok(mut active) = ACTIVE.lock() {
        if active.as_ref().is_some_and(|(current, _)| *current == id) {
            *active = None;
        }
    }
    let _ = connection.writer.write_all(b"QUIT\r\n");
    outcome
}

/// `() -> SpeechVoice[]`: speech-dispatcher's voices, empty when it is not there.
#[tauri::command]
pub async fn linux_speech_voices() -> Vec<SpeechVoice> {
    match tauri::async_runtime::spawn_blocking(voices).await {
        Ok(Ok(voices)) => voices,
        Ok(Err(error)) => {
            log::info!("speech: no system voices: {error}");
            Vec::new()
        }
        Err(_) => Vec::new(),
    }
}

/// `({id, text, lang?, voice?, rate?, pitch?, volume?}) -> "end" | "cancelled"`, once it is spoken.
#[tauri::command]
pub async fn linux_speech_speak(request: SpeakRequest) -> Result<String, String> {
    if request.text.len() > 32 * 1024 {
        return Err("Text is too long to speak".into());
    }
    let outcome = tauri::async_runtime::spawn_blocking(move || speak(request)).await.map_err(|e| e.to_string())?;
    outcome.map(str::to_owned)
}

/// Whether `id` was cancelled before it was under way (and forget it).
fn take_cancelled(id: &str) -> bool {
    let Ok(mut cancelled) = CANCELLED.lock() else { return false };
    let Some(at) = cancelled.iter().position(|c| c == id) else { return false };
    cancelled.remove(at);
    true
}

fn cancel(id: &str) {
    let Ok(mut active) = ACTIVE.lock() else { return };
    if active.as_ref().is_some_and(|(current, _)| current == id) {
        if let Some((_, mut handle)) = active.take() {
            let _ = handle.write_all(b"CANCEL SELF\r\n");
        }
    } else if let Ok(mut cancelled) = CANCELLED.lock() {
        // Not under way yet (or already finished): `speak` checks this before it starts.
        cancelled.push_back(id.to_owned());
        while cancelled.len() > CANCELLED_KEPT {
            cancelled.pop_front();
        }
    }
}

/// `({id}) -> ()`: stop that utterance, now or before it starts; never a newer one.
#[tauri::command]
pub fn linux_speech_cancel(id: String) {
    cancel(&id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_keep_one_entry_per_voice() {
        assert_eq!(
            parse_voice("espeak-ng", "Japanese\tja\tnone"),
            Some(SpeechVoice {
                voice_uri: "espeak-ng/Japanese".into(),
                name: "Japanese (espeak-ng)".into(),
                lang: "ja".into()
            })
        );
        assert_eq!(parse_voice("espeak-ng", "Japanese+Adam\tja\tAdam"), None);
        assert_eq!(parse_voice("openjtalk", "Default\tja"), parse_voice("openjtalk", "Default\tja\tnone"));
        assert_eq!(parse_voice("x", "\tja\tnone"), None);
    }

    #[test]
    fn voices_serialize_as_web_speech_names_them() {
        let voice = parse_voice("openjtalk", "Default\tja\tnone").unwrap();
        assert_eq!(
            serde_json::to_value(voice).unwrap(),
            serde_json::json!({"voiceURI": "openjtalk/Default", "name": "Default (openjtalk)", "lang": "ja"})
        );
    }

    #[test]
    fn the_default_module_comes_first() {
        let listed = || ["espeak-ng", "openjtalk", "dummy", "rhvoice"].map(String::from).to_vec();
        assert_eq!(order_modules(listed(), Some("rhvoice")), ["rhvoice", "espeak-ng", "openjtalk"]);
        assert_eq!(order_modules(listed(), Some("espeak-ng")), ["espeak-ng", "openjtalk", "rhvoice"]);
        assert_eq!(order_modules(listed(), None), ["espeak-ng", "openjtalk", "rhvoice"]);
    }

    #[test]
    fn replies_split_into_code_and_text() {
        assert_eq!(split_reply("249-Japanese\tja\tnone"), ("249", Some(('-', "Japanese\tja\tnone"))));
        assert_eq!(split_reply("702 END"), ("702", Some((' ', "END"))));
        assert_eq!(split_reply("OK"), ("OK", None));
    }

    #[test]
    fn message_text_is_escaped() {
        assert_eq!(message_body("きく"), "きく\r\n.\r\n");
        assert_eq!(message_body("a\n.\nb"), "a\r\n..\r\nb\r\n.\r\n");
        assert_eq!(message_body("a\u{7}b"), "ab\r\n.\r\n");
    }

    #[test]
    fn command_values_stay_on_one_line() {
        assert!(one_line("Japanese+Adam"));
        assert!(!one_line("x\r\nSET ALL VOLUME -100"));
        assert!(!one_line(""));
        let injected = SpeakRequest {
            id: "a".into(),
            text: "x".into(),
            voice: Some("espeak-ng/x\nQUIT".into()),
            ..Default::default()
        };
        assert_eq!(speak(injected), Err("Unknown speech voice".into()));
    }

    #[test]
    fn a_cancel_before_its_utterance_starts_still_stops_it() {
        cancel("early");
        assert!(take_cancelled("early"));
        assert!(!take_cancelled("early"));
        assert!(!take_cancelled("other"));
    }

    #[test]
    fn web_speech_levels_map_to_speech_dispatcher() {
        assert_eq!(scaled(1.0, 1.0, 1.0 / 3.0, 3.0), 0);
        assert_eq!(scaled(3.0, 1.0, 1.0 / 3.0, 3.0), 100);
        assert_eq!(scaled(10.0, 1.0, 1.0 / 3.0, 3.0), 100);
        assert_eq!(scaled(0.1, 1.0, 1.0 / 3.0, 3.0), -100);
        assert_eq!(scaled(0.5, 1.0, 0.0, 1.0), -50);
        assert_eq!(scaled(2.0, 1.0, 0.0, 2.0), 100);
    }
}
