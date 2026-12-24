//! Fushi as a dictionary: words split and looked up by a Fushi server the reader runs (the
//! headless `fushi-server`, or a Fushi app sharing its library over Interconnect, which speaks the
//! same protocol), drawn in Kimochi's own pop-up.
//!
//! The pop-up, the scanner and the word cursor already work from the Yomitan API's answers
//! (`yomitan.rs`), addressed by a base URL. A Fushi server is a base URL of its own kind,
//! `fushi+https://host:38765` ([`address`]); `yomitan.rs` keeps its caches and turns for it, and
//! asks here instead of over the Yomitan API. `fushi_render.rs` puts the answers in its shapes.
//!
//! A server answers only a paired device. Pairing (`fushi_pair_start`, `fushi_pair_confirm`): the
//! server shows a six-digit PIN, and proving it was read gives this computer a token of its own.
//! The token and the server's certificate are kept in one private file; neither reaches a webview,
//! a log or a diagnostic, and the token is sent only to the address it was paired with.
//!
//! Its certificate is self-signed, so the one seen while pairing is pinned: any other is refused
//! until the reader pairs again. A server behind a proxy with a publicly trusted certificate is
//! checked the usual way instead, since such certificates are replaced every few weeks.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tauri::Manager;

use super::fushi_render::{self as render, Styles};
use super::yomitan::{DictionaryMediaItem, DictionaryMediaTarget};

const SCHEME: &str = "fushi+";
const FILE: &str = "fushi-server.json";
const TIMEOUT: Duration = Duration::from_secs(6);
/// The user name of the token's Basic authorization; Fushi reads only the password.
const USER: &str = "kimochi";

const NOT_PAIRED: &str = "Kimochi isn't connected to this Fushi server. Connect it in Settings → Dictionary.";
const CHANGED: &str =
    "This Fushi server's certificate has changed, so Kimochi didn't use it. Connect it again in Settings → Dictionary.";
const REFUSED: &str = "Fushi no longer accepts this computer. Connect it again in Settings → Dictionary.";

/// The server's address in a base URL that names one (`fushi+https://…`).
pub fn address(base_url: &str) -> Option<&str> {
    base_url.strip_prefix(SCHEME).map(|url| url.trim_end_matches('/'))
}

/// The server this computer is paired with, as kept in [`FILE`].
#[derive(Serialize, Deserialize, Clone)]
struct Server {
    address: String,
    token: String,
    /// The pinned certificate's SHA-256 (hex), or None when it is checked the usual way.
    fingerprint: Option<String>,
    /// What this computer calls itself to the server, so pairing again replaces its old entry.
    device: String,
}

/// A paired server and what is kept while Kimochi runs.
struct Connection {
    server: Server,
    client: Client,
    /// The dictionaries' stylesheets and the server's revision of them: sent only when changed.
    styles: Mutex<(String, Arc<Styles>)>,
}

/// A pairing between its two steps.
struct Pairing {
    client: Client,
    address: String,
    fingerprint: Option<String>,
    session: String,
    client_nonce: String,
    host_nonce: String,
}

#[derive(Default)]
struct State {
    app: Option<tauri::AppHandle>,
    file: Option<PathBuf>,
    connection: Option<Arc<Connection>>,
    pairing: Option<Pairing>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// Read the paired server, at startup. An unreadable file is a server not paired with.
pub fn install(app: &tauri::AppHandle) {
    let Ok(dir) = app.path().app_data_dir() else { return };
    let file = dir.join(FILE);
    let server = std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice::<Server>(&bytes).ok());
    let connection = server.and_then(|server| Connection::new(server).ok()).map(Arc::new);
    let mut state = state();
    state.app = Some(app.clone());
    state.file = Some(file);
    state.connection = connection;
}

/// The language being read, which Fushi picks its deinflection by.
fn language() -> String {
    let app = state().app.clone();
    app.and_then(|app| {
        app.try_state::<crate::Shared>().map(|shared| crate::language::current(&shared.settings).code.clone())
    })
    .unwrap_or_else(|| "ja".into())
}

// ---------------------------------------------------------------- certificates

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A fingerprint as Fushi prints it, `14:F8:…`, for the reader to compare.
fn spaced(fingerprint: &str) -> String {
    fingerprint.as_bytes().chunks(2).map(|b| String::from_utf8_lossy(b).to_uppercase()).collect::<Vec<_>>().join(":")
}

/// Checks a server's certificate by its fingerprint alone: `expected` when pinning, or any while
/// the reader has none yet, noting the one `seen`. The handshake's signature is still checked, so
/// a certificate copied from the server is no use without its key.
#[derive(Debug)]
struct Fingerprint {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl rustls::client::danger::ServerCertVerifier for Fingerprint {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let found = hex(&Sha256::digest(end_entity.as_ref()));
        let known = self.expected.as_ref().is_none_or(|expected| *expected == found);
        *self.seen.lock().unwrap_or_else(|p| p.into_inner()) = Some(found);
        if known {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// How a client decides a server is the right one.
enum Trust {
    /// A certificate this system trusts.
    System,
    /// This certificate (its SHA-256, hex).
    Pinned(String),
    /// Any, noting its fingerprint: only to ask an unpaired server who it is.
    Any(Arc<Mutex<Option<String>>>),
}

fn client(address: &str, trust: Trust) -> Result<Client, String> {
    let mut builder = Client::builder()
        .user_agent("Kimochi")
        .timeout(TIMEOUT)
        .pool_idle_timeout(Duration::from_secs(60))
        // The token goes where it was paired, never where an answer points.
        .redirect(reqwest::redirect::Policy::none());
    // A server on this network is not behind the system's proxy.
    let url = Url::parse(address).map_err(|_| "invalid: not a URL")?;
    if local(&url) {
        builder = builder.no_proxy();
    }
    let (expected, seen) = match trust {
        Trust::System => return builder.build().map_err(|e| format!("native: {e}")),
        Trust::Pinned(fingerprint) => (Some(fingerprint), Default::default()),
        Trust::Any(seen) => (None, seen),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("native: {e}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Fingerprint { expected, seen, provider }))
        .with_no_client_auth();
    builder.use_preconfigured_tls(config).build().map_err(|e| format!("native: {e}"))
}

fn host(url: &Url) -> &str {
    url.host_str().unwrap_or("").trim_matches(['[', ']'])
}

fn loopback(url: &Url) -> bool {
    host(url) == "localhost" || host(url).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn local(url: &Url) -> bool {
    let host = host(url);
    host == "localhost" || host.ends_with(".local") || host.parse::<std::net::IpAddr>().is_ok()
}

/// A server address the reader typed. Plain HTTP only on this computer: every request carries the
/// token.
fn validate(raw: &str) -> Result<String, String> {
    let url = crate::validate_configured_api_url(raw.trim())?;
    if url.scheme() == "http" && !loopback(&url) {
        return Err("invalid: use the server's https:// address".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}

// ---------------------------------------------------------------- requests

/// Whether a request stopped at a certificate other than the pinned one ([`Fingerprint`]).
fn wrong_certificate(error: &(dyn std::error::Error + 'static)) -> bool {
    let refused =
        rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure).to_string();
    std::iter::successors(Some(error), |e| e.source()).any(|e| e.to_string().contains(&refused))
}

/// Why a request got no answer, for the reader; the address is on screen already.
fn unreachable(error: reqwest::Error) -> String {
    if wrong_certificate(&error) {
        CHANGED.into()
    } else if error.is_timeout() {
        "The Fushi server took too long to answer.".into()
    } else if error.is_connect() {
        "Couldn't reach the Fushi server. Check that it's running and the address is right.".into()
    } else {
        format!("The Fushi server's answer couldn't be read ({}).", error.without_url())
    }
}

async fn answer(request: RequestBuilder) -> Result<Value, String> {
    let response = request.send().await.map_err(unreachable)?;
    match response.status() {
        status if status.is_success() => response.json().await.map_err(unreachable),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(REFUSED.into()),
        status => Err(format!("The Fushi server answered HTTP {}.", status.as_u16())),
    }
}

impl Connection {
    fn new(server: Server) -> Result<Self, String> {
        let trust = server.fingerprint.clone().map_or(Trust::System, Trust::Pinned);
        let client = client(&server.address, trust)?;
        Ok(Self { server, client, styles: Default::default() })
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let url = format!("{}{path}", self.server.address);
        answer(self.client.post(url).basic_auth(USER, Some(&self.server.token)).json(&body)).await
    }

    /// `popupJson` of a lookup (null when nothing matched), with the styles kept up to date.
    async fn lookup(&self, text: &str, language: &str, max_entries: u32) -> Result<(Value, Arc<Styles>), String> {
        let revision = self.styles.lock().unwrap_or_else(|p| p.into_inner()).0.clone();
        let answer = self
            .post(
                "/api/lookup/dictionary",
                json!({ "term": text, "language": language, "popupOnly": true, "maximumTerms": max_entries,
                    "stylesRevision": revision }),
            )
            .await?;
        let mut styles = self.styles.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(sent) = answer.get("dictionaryStyles").filter(|v| v.is_object()) {
            let revision = answer.get("dictionaryStylesRevision").and_then(Value::as_str).unwrap_or("");
            *styles = (revision.to_string(), Arc::new(serde_json::from_value(sent.clone()).unwrap_or_default()));
        }
        let popup = match answer.get("popupJson").and_then(Value::as_str) {
            Some(text) => serde_json::from_str(text).map_err(|_| "The Fushi server's answer couldn't be read.")?,
            None => Value::Null,
        };
        Ok((popup, styles.1.clone()))
    }

    async fn image(&self, target: &DictionaryMediaTarget) -> Result<DictionaryMediaItem, String> {
        let answer = self
            .post("/api/lookup/dictionary/media", json!({ "dictionary": target.dictionary, "path": target.path }))
            .await?;
        let text = |key: &str| answer.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        Ok(DictionaryMediaItem {
            dictionary: target.dictionary.clone(),
            path: target.path.clone(),
            media_type: text("contentType").unwrap_or_else(|| "application/octet-stream".into()),
            content: text("data").ok_or("no image")?,
        })
    }

    /// Each target's image, asked for once each and a few at a time; None for one it does not have.
    async fn images(self: &Arc<Self>, targets: &[DictionaryMediaTarget]) -> Vec<Option<DictionaryMediaItem>> {
        const AT_ONCE: usize = 6;
        let mut found = std::collections::HashMap::new();
        let mut distinct: Vec<&DictionaryMediaTarget> = Vec::new();
        for target in targets {
            if !distinct.contains(&target) {
                distinct.push(target);
            }
        }
        for some in distinct.chunks(AT_ONCE) {
            let asked: Vec<_> = some
                .iter()
                .map(|target| {
                    let (connection, target) = (self.clone(), (*target).clone());
                    tokio::spawn(async move { connection.image(&target).await.ok() })
                })
                .collect();
            for (target, answer) in some.iter().zip(asked) {
                found.insert(*target, answer.await.ok().flatten());
            }
        }
        targets.iter().map(|target| found.get(target).cloned().flatten()).collect()
    }
}

/// The connection for `address`, if this computer is paired with it: the token is its alone.
fn connection(address: &str) -> Result<Arc<Connection>, String> {
    state().connection.clone().filter(|c| c.server.address == address).ok_or_else(|| NOT_PAIRED.into())
}

// ---------------------------------------------------------------- lookups, for yomitan.rs

/// `text` split into words, as `/tokenize` answers. A server that cannot split it (no dictionary
/// yet) has no words in it.
pub async fn tokenize(address: &str, text: &str) -> Result<Value, String> {
    let answer = connection(address)?.post("/api/lookup/lemmas", json!({ "texts": [text] })).await?;
    Ok(render::tokenize(text, &answer).unwrap_or_else(|| json!([])))
}

/// A lookup's first `max_entries` entries, as `/ankiFields` answers. Fushi's servers have no word
/// audio to send.
pub async fn ankifields(address: &str, text: &str, media: bool, max_entries: u32) -> Result<Value, String> {
    let connection = connection(address)?;
    let language = language();
    let (popup, styles) = connection.lookup(text, &language, max_entries).await?;
    let rendered = render::entries(&popup, &styles, &language, media);
    let mut files = Vec::new();
    if media {
        let targets: Vec<_> = rendered.images.into_iter().flatten().collect();
        let mut named = std::collections::HashSet::new();
        for image in connection.images(&targets).await.into_iter().flatten() {
            let name = render::media_filename(&DictionaryMediaTarget {
                dictionary: image.dictionary.clone(),
                path: image.path.clone(),
            });
            if named.insert(name.clone()) {
                files.push(json!({ "dictionary": image.dictionary, "path": image.path,
                    "mediaType": image.media_type, "content": image.content, "ankiFilename": name }));
            }
        }
    }
    Ok(json!({ "fields": rendered.fields, "audioMedia": [], "dictionaryMedia": files }))
}

/// Each entry's images in document order, as `yomitan_dictionary_media` answers.
pub async fn images(address: &str, text: &str) -> Result<Vec<Vec<DictionaryMediaItem>>, String> {
    let connection = connection(address)?;
    let language = language();
    let (popup, styles) = connection.lookup(text, &language, super::yomitan::MAX_ENTRIES).await?;
    let targets = render::entries(&popup, &styles, &language, false).images;
    if targets.iter().all(Vec::is_empty) {
        return Ok(Vec::new());
    }
    let mut found = connection.images(&targets.concat()).await.into_iter();
    Ok(targets.iter().map(|entry| found.by_ref().take(entry.len()).flatten().collect()).collect())
}

// ---------------------------------------------------------------- connecting

/// A server as Settings shows it.
#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FushiStatus {
    address: String,
    /// It answered, and is a Fushi server.
    reachable: bool,
    /// The server's name for itself.
    name: Option<String>,
    /// This computer holds a token for this address.
    paired: bool,
    /// ...and the server accepts it: lookups work.
    connected: bool,
    /// The self-signed certificate it showed; None for one this system trusts.
    fingerprint: Option<String>,
    /// It showed a different certificate from the one it was paired with.
    certificate_changed: bool,
    latency_ms: Option<u64>,
    error: Option<String>,
}

struct Ping {
    client: Client,
    name: Option<String>,
    fingerprint: Option<String>,
}

/// Who answers at `address`, asked without a token: first trusting the certificates this system
/// does, then any, noting which.
async fn ping(address: &str) -> Result<Ping, String> {
    let url = format!("{address}/api/ping");
    let trusted = client(address, Trust::System)?;
    let (client, response, fingerprint) = match trusted.get(&url).send().await {
        Ok(response) => (trusted, response, None),
        Err(error) if address.starts_with("https://") && !error.is_timeout() => {
            let seen = Arc::new(Mutex::new(None));
            let response = client(address, Trust::Any(seen.clone()))?.get(&url).send().await.map_err(unreachable)?;
            let fingerprint = seen.lock().unwrap_or_else(|p| p.into_inner()).clone();
            let fingerprint = fingerprint.ok_or("native: the server showed no certificate")?;
            // From here on, only this certificate.
            (client(address, Trust::Pinned(fingerprint.clone()))?, response, Some(fingerprint))
        }
        Err(error) => return Err(unreachable(error)),
    };
    let name = server_name(response).await?;
    Ok(Ping { client, name, fingerprint })
}

/// The name in a ping's answer, if a Fushi server gave it.
async fn server_name(response: reqwest::Response) -> Result<Option<String>, String> {
    let body = response.json::<Value>().await.unwrap_or_default();
    if body.get("app").and_then(Value::as_str) != Some("fushi") {
        return Err("Something answered at this address, but it isn't a Fushi server.".into());
    }
    Ok(body.get("deviceName").and_then(Value::as_str).map(str::to_string))
}

async fn identity(ping: RequestBuilder) -> Result<Option<String>, String> {
    server_name(ping.send().await.map_err(unreachable)?).await
}

/// Whether the server at `address` answers and accepts this computer. A paired one is asked with
/// its own certificate and token first, so a connection that works costs two requests.
async fn check(address: String) -> FushiStatus {
    let paired = connection(&address).ok();
    let mut status = FushiStatus { address: address.clone(), paired: paired.is_some(), ..Default::default() };
    if let Some(connection) = &paired {
        let started = Instant::now();
        match connection.post("/api/lookup/lemmas", json!({ "texts": ["テスト"] })).await {
            Ok(_) => {
                status.latency_ms = Some(started.elapsed().as_millis() as u64);
                status.reachable = true;
                status.connected = true;
                status.fingerprint = connection.server.fingerprint.as_deref().map(spaced);
                let url = format!("{address}/api/ping");
                status.name = identity(connection.client.get(url)).await.unwrap_or_default();
                return status;
            }
            Err(error) => status.error = Some(error),
        }
    }
    let started = Instant::now();
    match ping(&address).await {
        Ok(ping) => {
            status.latency_ms = Some(started.elapsed().as_millis() as u64);
            status.reachable = true;
            status.name = ping.name;
            status.fingerprint = ping.fingerprint.as_deref().map(spaced);
            // Pinned and now something else, or trusted by the system and now not.
            status.certificate_changed = paired.is_some_and(|c| c.server.fingerprint != ping.fingerprint);
        }
        Err(error) => status.error = Some(error),
    }
    status
}

/// The overlay hosts extensions' own code, which has no business with a server's pairing.
fn ours(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == crate::OVERLAY {
        return Err("invalid: Fushi's connection is not available to the extension host".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn fushi_check(window: tauri::WebviewWindow, url: String) -> Result<FushiStatus, String> {
    ours(&window)?;
    Ok(check(validate(&url)?).await)
}

fn nonce() -> Result<String, String> {
    let mut bytes = [0u8; 24];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("native: {e}"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// What proves the PIN was read, without sending it.
fn pin_proof(pin: &str, client_nonce: &str, host_nonce: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, pin.as_bytes());
    hex(ring::hmac::sign(&key, format!("{client_nonce}|{host_nonce}").as_bytes()).as_ref())
}

/// A pairing step's refusal, in words.
fn pairing_refusal(status: StatusCode, body: &Value) -> String {
    let reason = body.get("reason").or_else(|| body.get("error")).and_then(Value::as_str).unwrap_or("");
    match (status.as_u16(), reason) {
        (401, _) => "That PIN isn't right. Ask for a new one and try again.".into(),
        (403, "declined") => "The Fushi server declined the connection.".into(),
        (403, "expired") => "That PIN has expired. Ask for a new one.".into(),
        (403, _) => "The Fushi server isn't accepting new devices right now.".into(),
        (429, _) => "Too many wrong PINs. Wait 15 minutes, then try again.".into(),
        (404, _) => "This Fushi server is too old to connect to. Update it first.".into(),
        (code, _) => format!("The Fushi server answered HTTP {code}."),
    }
}

async fn pairing_step(client: &Client, url: String, body: Value) -> Result<Value, String> {
    // The server may wait for someone to approve on its side.
    let response = client.post(url).timeout(Duration::from_secs(60)).json(&body).send().await.map_err(unreachable)?;
    let status = response.status();
    let body = response.json::<Value>().await.unwrap_or_default();
    if status.is_success() {
        Ok(body)
    } else {
        Err(pairing_refusal(status, &body))
    }
}

fn field(body: &Value, key: &str) -> Result<String, String> {
    body.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "The Fushi server's answer couldn't be read.".into())
}

async fn pair_start(address: String, device: &str) -> Result<Pairing, String> {
    let ping = ping(&address).await?;
    let client_nonce = nonce()?;
    let body = json!({ "name": "Kimochi", "clientNonce": client_nonce, "clientDeviceId": device });
    let answer = pairing_step(&ping.client, format!("{address}/api/pair/v2"), body).await?;
    Ok(Pairing {
        client: ping.client,
        fingerprint: ping.fingerprint,
        session: field(&answer, "sessionId")?,
        host_nonce: field(&answer, "hostNonce")?,
        client_nonce,
        address,
    })
}

async fn pair_confirm(pairing: Pairing, pin: &str, device: String) -> Result<Server, String> {
    let proof = pin_proof(pin, &pairing.client_nonce, &pairing.host_nonce);
    let body = json!({ "sessionId": pairing.session, "pinProof": proof });
    let answer = pairing_step(&pairing.client, format!("{}/api/pair/v2/confirm", pairing.address), body).await?;
    // The server names its own certificate; another one here means something sits in between.
    if let (Some(seen), Some(own)) =
        (&pairing.fingerprint, answer.get("hostFingerprint").and_then(Value::as_str).filter(|s| !s.is_empty()))
    {
        if own.replace(':', "").to_ascii_lowercase() != *seen {
            return Err("The certificate isn't the Fushi server's own, so Kimochi didn't connect.".into());
        }
    }
    Ok(Server { address: pairing.address, token: field(&answer, "token")?, fingerprint: pairing.fingerprint, device })
}

/// This computer's name for itself: the one the server knows it by already, or a new one.
fn device() -> Result<String, String> {
    let known = state().connection.as_ref().map(|c| c.server.device.clone());
    known.map_or_else(|| nonce().map(|id| format!("kimochi-{id}")), Ok)
}

/// Ask the server at `url` for a PIN, which it shows on its side.
#[tauri::command]
pub async fn fushi_pair_start(window: tauri::WebviewWindow, url: String) -> Result<(), String> {
    ours(&window)?;
    let pairing = pair_start(validate(&url)?, &device()?).await?;
    state().pairing = Some(pairing);
    Ok(())
}

/// Finish pairing with the PIN the server showed. One try each: a wrong PIN needs a new one.
#[tauri::command]
pub async fn fushi_pair_confirm(window: tauri::WebviewWindow, pin: String) -> Result<FushiStatus, String> {
    ours(&window)?;
    let pin: String = pin.chars().filter(|c| !c.is_whitespace()).collect();
    if pin.len() != 6 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err("invalid: the PIN is six digits".into());
    }
    let pairing = state().pairing.take().ok_or("Ask for a new PIN first.")?;
    let server = pair_confirm(pairing, &pin, device()?).await?;
    let address = server.address.clone();
    save(Some(server))?;
    Ok(check(address).await)
}

/// Forget the paired server and its token.
#[tauri::command]
pub fn fushi_forget(window: tauri::WebviewWindow) -> Result<(), String> {
    ours(&window)?;
    save(None)
}

fn save(server: Option<Server>) -> Result<(), String> {
    let bytes = server.as_ref().map(serde_json::to_vec).transpose().map_err(|e| format!("native: {e}"))?;
    let connection = server.map(Connection::new).transpose()?.map(Arc::new);
    let mut state = state();
    let file = state.file.clone().ok_or("native: no app data folder")?;
    crate::account::write_private(&file, bytes.as_deref()).map_err(|e| format!("native: {e}"))?;
    state.connection = connection;
    state.pairing = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A server on loopback that answers each request with `reply(head and body)`.
    async fn serve(reply: impl Fn(&str) -> (u16, Value) + Send + Sync + 'static) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let reply = Arc::new(reply);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let reply = reply.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buffer = [0; 4096];
                    loop {
                        let n = stream.read(&mut buffer).await.unwrap_or(0);
                        request.extend_from_slice(&buffer[..n]);
                        let text = String::from_utf8_lossy(&request).to_string();
                        let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                            let length = head.lines().find_map(|l| {
                                l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse::<usize>().ok()
                            });
                            body.len() >= length.unwrap_or(0)
                        });
                        if whole || n == 0 {
                            let (status, body) = reply(&text);
                            let body = body.to_string();
                            let head = format!(
                                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all((head + &body).as_bytes()).await;
                            return;
                        }
                    }
                });
            }
        });
        address
    }

    fn paired(address: &str) -> Arc<Connection> {
        let server = Server { address: address.into(), token: "secret".into(), fingerprint: None, device: "d".into() };
        Arc::new(Connection::new(server).unwrap())
    }

    #[test]
    fn only_a_marked_base_url_is_a_fushi_server() {
        assert_eq!(address("fushi+https://h:38765/"), Some("https://h:38765"));
        assert_eq!(address("http://127.0.0.1:19633"), None);
    }

    #[test]
    fn plain_http_is_for_this_computer_only() {
        assert_eq!(validate(" https://nas.local:38765/ ").unwrap(), "https://nas.local:38765");
        assert!(validate("http://127.0.0.1:38765").is_ok() && validate("http://[::1]:38765").is_ok());
        assert!(validate("http://192.168.1.5:38765").is_err());
        assert!(validate("https://user:pass@h").is_err());
    }

    #[test]
    fn the_pin_is_proved_as_fushi_checks_it() {
        // Python: hmac.new(b"123456", b"client|host", hashlib.sha256).hexdigest()
        assert_eq!(pin_proof("123456", "client", "host"), PROOF);
        assert_eq!(spaced("14f8a0"), "14:F8:A0");
    }
    const PROOF: &str = "5ad4cdc318164e0e48014b98907b6fdb640a0b2b112481727ed7593040097209";

    #[tokio::test]
    async fn an_unpaired_address_is_never_sent_the_token() {
        assert_eq!(tokenize("https://elsewhere:38765", "猫").await.unwrap_err(), NOT_PAIRED);
    }

    #[tokio::test]
    async fn pairing_proves_the_pin_and_keeps_the_token() {
        let address = serve(|request| {
            if request.starts_with("GET /api/ping") {
                (200, json!({ "app": "fushi", "deviceName": "nas" }))
            } else if request.starts_with("POST /api/pair/v2 ") {
                (200, json!({ "sessionId": "s", "hostNonce": "host", "pinRequired": true }))
            } else if request.contains("\"pinProof\"") && !request.contains("wrong") {
                (200, json!({ "token": "t0ken" }))
            } else {
                (500, Value::Null)
            }
        })
        .await;
        let mut pairing = pair_start(address.clone(), "device").await.unwrap();
        pairing.client_nonce = "client".into();
        let server = pair_confirm(pairing, "123456", "device".into()).await.unwrap();
        assert_eq!((server.address, server.token.as_str(), server.fingerprint), (address, "t0ken", None));
    }

    #[tokio::test]
    async fn another_kind_of_server_is_told_apart() {
        let address = serve(|_| (200, json!({ "version": 1 }))).await;
        let status = check(address).await;
        assert!(!status.reachable && status.error.unwrap().contains("isn't a Fushi server"));
    }

    #[tokio::test]
    async fn styles_are_kept_until_the_server_sends_new_ones() {
        let address = serve(|request| {
            assert!(request.to_ascii_lowercase().contains("authorization: basic a2ltb2noatpzzwnyzxq="));
            let mut answer = json!({ "popupJson": "[]", "dictionaryStylesRevision": "r1" });
            if request.contains("\"stylesRevision\":\"\"") {
                answer["dictionaryStyles"] = json!({ "D": "li{}" });
            }
            (200, answer)
        })
        .await;
        let connection = paired(&address);
        for _ in 0..2 {
            let (_, styles) = connection.lookup("猫", "ja", 2).await.unwrap();
            assert_eq!(styles.get("D").map(String::as_str), Some("li{}"));
        }
        assert_eq!(connection.styles.lock().unwrap().0, "r1");
    }

    #[tokio::test]
    async fn a_revoked_token_says_to_connect_again() {
        let address = serve(|_| (401, Value::Null)).await;
        assert_eq!(paired(&address).post("/api/lookup/lemmas", json!({})).await.unwrap_err(), REFUSED);
    }

    #[tokio::test]
    async fn images_keep_their_order_and_are_asked_for_once() {
        let asked = Arc::new(Mutex::new(0));
        let count = asked.clone();
        let address = serve(move |request| {
            *count.lock().unwrap() += 1;
            if request.contains("gone.png") {
                return (404, Value::Null);
            }
            let data = if request.contains("a.png") { "QQ==" } else { "Qg==" };
            (200, json!({ "contentType": "image/png", "data": data }))
        })
        .await;
        let target = |path: &str| DictionaryMediaTarget { dictionary: "D".into(), path: path.into() };
        let targets = [target("b.png"), target("gone.png"), target("a.png"), target("b.png")];
        let found: Vec<_> = paired(&address).images(&targets).await.into_iter().map(|i| i.map(|i| i.content)).collect();
        assert_eq!(found, [Some("Qg==".into()), None, Some("QQ==".into()), Some("Qg==".into())]);
        assert_eq!(*asked.lock().unwrap(), 3);
    }

    /// Against a real server, whose certificate is self-signed:
    /// `KIMOCHI_FUSHI_URL=https://127.0.0.1:38765 KIMOCHI_FUSHI_TOKEN_FILE=… cargo test fushi_live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "needs a running Fushi server"]
    async fn fushi_live() {
        let address = std::env::var("KIMOCHI_FUSHI_URL").unwrap();
        let token = std::fs::read_to_string(std::env::var("KIMOCHI_FUSHI_TOKEN_FILE").unwrap()).unwrap();
        let fingerprint = ping(&address).await.unwrap().fingerprint;
        assert!(fingerprint.is_some());
        let server = |fingerprint| Server {
            address: address.clone(),
            token: token.trim().into(),
            fingerprint,
            device: "live-test".into(),
        };
        let other = Connection::new(server(Some("00".repeat(32)))).unwrap();
        assert_eq!(other.post("/api/lookup/lemmas", json!({ "texts": ["猫"] })).await.unwrap_err(), CHANGED);
        state().connection = Some(Arc::new(Connection::new(server(fingerprint)).unwrap()));
        let words = tokenize(&address, "あの日は怖くて、何も食べられなかったんだ。").await.unwrap();
        println!("{words:#}");
        let entries = ankifields(&address, "食べられなかったんだ。", true, 2).await.unwrap();
        println!("{entries:#}");
        assert_eq!(entries["fields"].as_array().unwrap().len(), 2);
        assert_eq!(ankifields(&address, "zzzqqq", false, 2).await.unwrap()["fields"], json!([]));
        println!("{:?}", check(address).await);
    }
}
