//! The Fushi server the reader runs (the headless `fushi-server`, or a Fushi app sharing its library
//! over Interconnect, which speaks the same protocol), for Fushi's own extension.
//!
//! The extension (`host/ext/`, engine `fushi`) looks words up and draws its own pop-up. It never
//! learns where the server is or how to sign in to it: the host answers its settings with a
//! made-up address (`GATEWAY` in `host/ext/fushi.js`) and sends every request to that address
//! here ([`fushi_fetch`]), which forwards the ones a dictionary needs ([`ROUTES`]) to the paired
//! server and hands back the reply.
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

const FILE: &str = "fushi-server.json";
const TIMEOUT: Duration = Duration::from_secs(6);
/// The user name of the token's Basic authorization; Fushi reads only the password.
const USER: &str = "kimochi";

const NOT_PAIRED: &str = "Kimochi isn't connected to this Fushi server. Connect it in Settings → Dictionary.";
const CHANGED: &str =
    "This Fushi server's certificate has changed, so Kimochi didn't use it. Connect it again in Settings → Dictionary.";
const REFUSED: &str = "Fushi no longer accepts this computer. Connect it again in Settings → Dictionary.";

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

/// A paired server and its HTTP client.
struct Connection {
    server: Server,
    client: Client,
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
        Ok(Self { server, client })
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let url = format!("{}{path}", self.server.address);
        answer(self.client.post(url).basic_auth(USER, Some(&self.server.token)).json(&body)).await
    }
}

/// The connection for `address`, if this computer is paired with it: the token is its alone.
fn connection(address: &str) -> Result<Arc<Connection>, String> {
    state().connection.clone().filter(|c| c.server.address == address).ok_or_else(|| NOT_PAIRED.into())
}

// ---------------------------------------------------------------- the extension's requests

/// The address the extension is given in place of the server's. `.invalid` never resolves, so a
/// request the host misses fails instead of leaving this computer. `GATEWAY` in host/ext/fushi.js.
const GATEWAY: &str = "http://fushi.invalid:19633";
/// Largest reply handed back. A dictionary font is tens of megabytes at most.
const LIMIT: usize = 48 * 1024 * 1024;
/// The `invalid:`-style prefix the host reads to tell why the server can't be used
/// (`fushiReadiness` in host/ext/readiness.js).
const SERVER: &str = "fushi: ";

/// What the extension may ask the server: looking words up, their pictures, sounds and fonts, and
/// making cards. Nothing that lists, changes or downloads the library, and nothing about pairing.
/// Each with its longest wait: a card may fetch its media first.
const ROUTES: &[(&str, &str, u64)] = &[
    ("POST", "/api/extension/status", 6),
    ("POST", "/api/lookup/dictionary", 15),
    ("POST", "/api/lookup/lemmas", 10),
    ("POST", "/api/lookup/audio", 20),
    ("POST", "/api/lookup/audio/list", 20),
    ("GET", "/api/lookup/audio/file", 30),
    ("GET", "/api/media/dictionary", 20),
    ("GET", "/api/extension/fonts/dictionary", 60),
    ("POST", "/api/extension/popup-size", 6),
    ("POST", "/api/extension/profiles", 8),
    ("POST", "/api/extension/favorite", 8),
    ("POST", "/api/mine", 90),
    ("POST", "/api/duplicate", 15),
    ("POST", "/api/anki/open", 10),
    ("POST", "/api/srs/term-status", 8),
    ("POST", "/api/srs/term-status-batch", 8),
    ("POST", "/api/srs/open", 8),
];
/// Reply headers worth handing back; the rest (cookies among them) stay here.
const REPLY_HEADERS: &[&str] = &[
    "content-type",
    "content-length",
    "server-timing",
    "x-fushi-lookup-cache",
    "x-fushi-lookup-id",
    "x-fushi-profile-active",
    "x-fushi-profile-missing",
];
/// The one request header of the extension's own that is passed on: its chosen Fushi profile.
const PROFILE: &str = "x-fushi-profile-id";

/// A request of the extension's, checked: the path and query to ask for, and how long to wait.
/// The query's `token` is the extension's stand-in, dropped here; the real one goes in a header.
fn route(method: &str, path: &str) -> Result<(String, Duration), String> {
    // Resolved as a URL first, so an encoded or dotted path is judged as the server would see it.
    let base = Url::parse(GATEWAY).map_err(|e| format!("native: {e}"))?;
    let mut url = base.join(path).map_err(|_| "invalid: not a path")?;
    if !path.starts_with('/') || url.origin() != base.origin() {
        return Err("invalid: not a path on the Fushi server".into());
    }
    let (_, _, seconds) = ROUTES
        .iter()
        .find(|(m, p, _)| *m == method && *p == url.path())
        .ok_or_else(|| format!("invalid: {method} {} is not part of looking words up", url.path()))?;
    let kept: Vec<(String, String)> = url.query_pairs().into_owned().filter(|(key, _)| key != "token").collect();
    url.set_query(None);
    if !kept.is_empty() {
        url.query_pairs_mut().extend_pairs(kept);
    }
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    Ok((format!("{}{query}", url.path()), Duration::from_secs(*seconds)))
}

/// A lookup's body, naming the language being read, which Fushi picks its deinflection by: the
/// extension itself names none.
fn with_language(body: &str, language: &str) -> String {
    match serde_json::from_str::<Value>(body) {
        Ok(Value::Object(mut fields)) => {
            fields.entry("language").or_insert_with(|| json!(language));
            Value::Object(fields).to_string()
        }
        _ => body.to_string(),
    }
}

/// An audio reply with its files' addresses at the [`GATEWAY`]: the server writes its own there,
/// which the extension could neither reach (the certificate is self-signed) nor should know.
fn at_gateway(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(at_gateway),
        Value::Object(fields) => {
            for (key, value) in fields {
                let Some(url) = value.as_str().filter(|_| key == "url").and_then(|text| Url::parse(text).ok()) else {
                    at_gateway(value);
                    continue;
                };
                if url.path() == "/api/lookup/audio/file" {
                    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
                    *value = json!(format!("{GATEWAY}{}{query}", url.path()));
                }
            }
        }
        _ => {}
    }
}

struct Reply {
    status: StatusCode,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Connection {
    /// Forward one request of the extension's to the server.
    async fn forward(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
        profile: Option<String>,
        language: &str,
    ) -> Result<Reply, String> {
        let (path, timeout) = route(method, path)?;
        let url = format!("{}{path}", self.server.address);
        let mut request = if method == "GET" { self.client.get(url) } else { self.client.post(url) };
        request = request.timeout(timeout).basic_auth(USER, Some(&self.server.token));
        if let Some(profile) = profile.filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())) {
            request = request.header(PROFILE, profile);
        }
        if method != "GET" {
            let body = body.unwrap_or_else(|| "{}".into());
            let body = if path == "/api/lookup/dictionary" { with_language(&body, language) } else { body };
            request = request.header("content-type", "application/json").body(body);
        }
        let mut response = request.send().await.map_err(|e| format!("{SERVER}{}", unreachable(e)))?;
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(format!("{SERVER}{REFUSED}"));
        }
        let mut headers: Vec<(String, String)> = REPLY_HEADERS
            .iter()
            .filter_map(|name| Some((name.to_string(), response.headers().get(*name)?.to_str().ok()?.to_string())))
            .collect();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| format!("{SERVER}{}", unreachable(e)))? {
            if body.len() + chunk.len() > LIMIT {
                return Err("native: the Fushi server's answer is too large".into());
            }
            body.extend_from_slice(&chunk);
        }
        if path.starts_with("/api/lookup/audio") && !path.starts_with("/api/lookup/audio/file") {
            if let Ok(mut value) = serde_json::from_slice::<Value>(&body) {
                at_gateway(&mut value);
                body = value.to_string().into_bytes();
                headers.retain(|(name, _)| name != "content-length");
            }
        }
        #[cfg(target_os = "linux")]
        if path.starts_with("/api/media/dictionary") {
            drawable(&mut headers, &mut body).await;
        }
        Ok(Reply { status, headers, body })
    }
}

/// A dictionary picture this computer's WebKitGTK can draw: AVIF, which many of its builds cannot,
/// as PNG. One that will not convert is left as it is.
#[cfg(target_os = "linux")]
async fn drawable(headers: &mut Vec<(String, String)>, body: &mut Vec<u8>) {
    if body.get(4..12) != Some(b"ftypavif") {
        return;
    }
    let avif = body.clone();
    let converted =
        tauri::async_runtime::spawn_blocking(move || crate::platform::dictionary_images::convert_cached(&avif)).await;
    if let Ok(Ok(png)) = converted {
        *body = png;
        headers.retain(|(name, _)| name != "content-length" && name != "content-type");
        headers.push(("content-type".into(), "image/png".into()));
    }
}

/// The server the extension's requests go to: the paired one, while Fushi is the dictionary and it
/// is the server Settings names.
fn active() -> Result<Arc<Connection>, String> {
    let app = state().app.clone();
    let chosen = app.and_then(|app| {
        let shared = app.try_state::<crate::Shared>()?;
        if crate::extensions::chosen_engine(&shared.settings) != "fushi" {
            return None;
        }
        let value = shared.settings.get_path(&["yomitanSettings", "fushiUrl"]).ok().flatten()?;
        value.as_str().map(|url| url.trim_end_matches('/').to_string())
    });
    connection(chosen.as_deref().unwrap_or("")).map_err(|e| format!("{SERVER}{e}"))
}

/// The paths of the extension's own origin that are the server's: what a dictionary's `<img>` and
/// `url()` load (`mediaReplies` in host/ext/fushi.js).
const MEDIA: &[&str] = &["/api/media/dictionary", "/api/extension/fonts/dictionary"];

pub fn is_media(path: &str) -> bool {
    MEDIA.contains(&path)
}

/// Whether a server's file may be served from the extension's origin: nothing that could run there.
fn inert(content_type: &str) -> bool {
    let kind = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    ["image/", "font/", "audio/"].iter().any(|prefix| kind.starts_with(prefix))
        || ["text/css", "application/octet-stream", "application/font-woff", "application/vnd.ms-fontobject"]
            .contains(&kind.as_str())
}

/// A dictionary's picture, font or stylesheet for `fushi://localhost` (`extensions::respond`):
/// `(status, content type, body)`. Blocks, so never call it on the main thread.
pub fn media(uri: &tauri::http::Uri) -> (u16, String, Vec<u8>) {
    let path = uri.path_and_query().map(|path| path.as_str()).unwrap_or("");
    let reply = tauri::async_runtime::block_on(async { active()?.forward("GET", path, None, None, "").await });
    let Ok(reply) = reply else { return (502, "text/plain".into(), Vec::new()) };
    let kind = reply.headers.iter().find(|(name, _)| name == "content-type").map(|(_, value)| value.as_str());
    let kind = kind.unwrap_or("application/octet-stream").to_string();
    match reply.status.as_u16() {
        200 if inert(&kind) => (200, kind, reply.body),
        200 => (415, "text/plain".into(), Vec::new()),
        status => (status, "text/plain".into(), Vec::new()),
    }
}

/// A request of the Fushi extension's (`host/ext/fushi.js`), answered by the paired server: one
/// binary frame, JSON `{status, statusText, headers}` ended by LF and then the body, as
/// `extension_fetch` answers. Rejects with `fushi: …` when the server itself can't be used.
#[tauri::command]
pub async fn fushi_fetch(
    method: String,
    path: String,
    body: Option<String>,
    profile: Option<String>,
) -> Result<tauri::ipc::Response, String> {
    let reply = active()?.forward(&method, &path, body, profile, &language()).await?;
    let mut frame = serde_json::to_vec(&json!({
        "status": reply.status.as_u16(),
        "statusText": reply.status.canonical_reason().unwrap_or(""),
        "headers": reply.headers,
    }))
    .map_err(|e| format!("native: {e}"))?;
    frame.push(b'\n');
    frame.extend_from_slice(&reply.body);
    Ok(tauri::ipc::Response::new(frame))
}

/// Whether look-ups can work, for the engine's readiness: how many dictionaries the paired server
/// has, or null for a server that does not say. Rejects as [`fushi_fetch`] does.
#[tauri::command]
pub async fn fushi_dictionaries() -> Result<Option<usize>, String> {
    let connection = active()?;
    let url = format!("{}/api/library/dictionaries", connection.server.address);
    let request = connection.client.get(url).basic_auth(USER, Some(&connection.server.token));
    let response = request.send().await.map_err(|e| format!("{SERVER}{}", unreachable(e)))?;
    if response.status() == StatusCode::UNAUTHORIZED {
        return Err(format!("{SERVER}{REFUSED}"));
    }
    let answer = response.json::<Value>().await.unwrap_or_default();
    let list = answer.as_array().or_else(|| answer.get("dictionaries").and_then(Value::as_array));
    Ok(list.map(Vec::len))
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
        assert_eq!(connection("https://elsewhere:38765").err().unwrap(), NOT_PAIRED);
        assert_eq!(connection("").err().unwrap(), NOT_PAIRED);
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

    #[test]
    fn only_what_a_dictionary_needs_reaches_the_server() {
        let (path, _) = route("GET", "/api/media/dictionary?dictionary=%E8%BE%9E&path=a%2Fb.png&token=fmk1.x").unwrap();
        assert_eq!(path, "/api/media/dictionary?dictionary=%E8%BE%9E&path=a%2Fb.png");
        assert_eq!(route("POST", "/api/mine").unwrap().0, "/api/mine");
        for (method, path) in [
            ("GET", "/api/library/dictionaries"),
            ("DELETE", "/api/mine"),
            ("GET", "/api/mine"),
            ("POST", "/api/pair/v2"),
            ("POST", "/api/extension/site-cookies"),
            ("POST", "/api/lookup/dictionary/../../library/dictionaries"),
            ("POST", "/api/lookup/dictionary/%2e%2e/%2e%2e/pair/v2"),
            ("POST", "//elsewhere/api/mine"),
            ("POST", "https://elsewhere/api/mine"),
            ("POST", "@elsewhere/api/mine"),
        ] {
            assert!(route(method, path).is_err(), "{method} {path}");
        }
    }

    #[test]
    fn a_lookup_names_the_language_unless_it_already_does() {
        let language =
            |body: &str| serde_json::from_str::<Value>(&with_language(body, "ko")).unwrap()["language"].clone();
        assert_eq!(language(r#"{"term":"먹다"}"#), "ko");
        assert_eq!(language(r#"{"term":"猫","language":"ja"}"#), "ja");
        assert_eq!(with_language("not json", "ko"), "not json");
    }

    #[test]
    fn audio_addresses_point_back_at_the_gateway() {
        let mut one = json!({ "url": "https://nas:38765/api/lookup/audio/file?id=a1", "contentType": "audio/mpeg" });
        at_gateway(&mut one);
        assert_eq!(one["url"], "http://fushi.invalid:19633/api/lookup/audio/file?id=a1");
        let mut list = json!({ "audioSources": [{ "name": "n", "url": "https://nas/api/lookup/audio/file?id=b" }] });
        at_gateway(&mut list);
        assert_eq!(list["audioSources"][0]["url"], "http://fushi.invalid:19633/api/lookup/audio/file?id=b");
        let mut other = json!({ "url": "https://example.com/word.mp3" });
        at_gateway(&mut other);
        assert_eq!(other["url"], "https://example.com/word.mp3");
    }

    #[tokio::test]
    async fn a_forwarded_request_carries_the_real_token_and_no_other() {
        let address = serve(|request| {
            let head = request.to_ascii_lowercase();
            assert!(head.contains("authorization: basic a2ltb2noatpzzwnyzxq="));
            assert!(!head.contains("stand-in"));
            assert!(request.contains(r#""language":"ja""#) && head.contains("x-fushi-profile-id: 7"));
            (200, json!({ "popupJson": null }))
        })
        .await;
        let body = Some(r#"{"term":"猫"}"#.into());
        let reply = paired(&address)
            .forward("POST", "/api/lookup/dictionary?token=stand-in", body, Some("7".into()), "ja")
            .await
            .unwrap();
        assert_eq!((reply.status, reply.body.as_slice()), (StatusCode::OK, br#"{"popupJson":null}"#.as_slice()));
    }

    #[tokio::test]
    async fn a_missing_picture_is_an_answer_and_a_refused_token_is_not() {
        let missing = serve(|_| (404, Value::Null)).await;
        let path = "/api/media/dictionary?dictionary=D&path=gone.png";
        let reply = paired(&missing).forward("GET", path, None, None, "ja").await.unwrap();
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
        let revoked = serve(|_| (401, Value::Null)).await;
        let error = paired(&revoked).forward("GET", path, None, None, "ja").await.err().unwrap();
        assert_eq!(error, format!("fushi: {REFUSED}"));
    }

    #[tokio::test]
    async fn a_revoked_token_says_to_connect_again() {
        let address = serve(|_| (401, Value::Null)).await;
        assert_eq!(paired(&address).post("/api/lookup/lemmas", json!({})).await.unwrap_err(), REFUSED);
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
        let connection = Connection::new(server(fingerprint)).unwrap();
        let ask = |term: &str| Some(json!({ "term": term, "maximumTerms": 2, "stylesRevision": "" }).to_string());
        let found = connection
            .forward("POST", "/api/lookup/dictionary", ask("食べられなかったんだ。"), None, "ja")
            .await
            .unwrap();
        let found: Value = serde_json::from_slice(&found.body).unwrap();
        assert!(found["popupJson"].as_str().is_some_and(|json| json.contains("食べる")));
        assert_eq!(found["result"]["bestLength"], 9);
        let missed = connection.forward("POST", "/api/lookup/dictionary", ask("zzzqqq"), None, "ja").await.unwrap();
        assert!(serde_json::from_slice::<Value>(&missed.body).unwrap()["popupJson"].is_null());
        state().connection = Some(Arc::new(connection));
        println!("{:?}", check(address).await);
    }

    #[test]
    fn only_inert_media_is_served_from_the_extensions_origin() {
        assert!(is_media("/api/media/dictionary"));
        for path in ["/api/lookup/dictionary", "/api/media/dictionary/x", "/background.js"] {
            assert!(!is_media(path), "{path}");
        }
        for kind in ["image/png", "Image/SVG+xml; charset=utf-8", "font/woff2", "text/css", "application/octet-stream"]
        {
            assert!(inert(kind), "{kind}");
        }
        for kind in ["text/html", "application/javascript", "text/javascript", "application/xhtml+xml", "text/xml", ""]
        {
            assert!(!inert(kind), "{kind}");
        }
    }
}
