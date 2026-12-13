//! Self-updates from Kimochi's download mirror and the project's GitHub Releases, as the panels
//! see them.
//!
//! `tauri-plugin-updater` does the work: it fetches `latest.json` from an endpoint in
//! `plugins.updater` (tauri.conf.json), compares versions by semver, downloads the bundle and
//! verifies its minisign signature against the public key there, and swaps the installed app
//! (macOS: the `.app`; Linux: the AppImage, or `dpkg` through `pkexec` for a `.deb`; Windows: the
//! NSIS installer, which relaunches the app). The endpoint is the `latest` release's asset, which
//! GitHub resolves to the newest *published, non-prerelease* release: pre-releases and the
//! draft a tag creates are never offered. CI writes `latest.json`
//! (`scripts/updater-artifacts.mjs`).
//!
//! The endpoints are asked one at a time, in order: first the mirror
//! (`https://downloads.kimochiapp.com/app/latest.json`, whose bundle URLs are the mirror's copies
//! of the release's, signatures unchanged), then GitHub. The first offer wins; when the mirror
//! says "no update" or fails, GitHub is still asked, so a mirror that missed a release (CI's
//! mirror step never fails a release) holds no one back. A bundle download that fails on the
//! mirror is retried once from the same release on GitHub (`download_mirror::github_release_url`).
//!
//! This module keeps one `UpdateStatus` for every window, runs the periodic check, holds the
//! downloaded bytes until the user asks for the restart, and wraps each step as a command. The
//! user is always the one who starts a download and the one who restarts: nothing is installed
//! behind their back.
//!
//! # State machine
//!
//! ```text
//! idle --check--> checking --> none
//!                         \--> available --download--> downloading --> ready --install--> installing
//!                               ^   ^                     |  (cancel)                        |
//!                               |   +---------------------+                              (restart)
//!                               +--- failed (stage: download | install) --retry-->
//!                 failed (stage: check) --check-->
//! ```
//!
//! A `tauri dev` binary may check by hand but never downloads or installs ([`not_installable`]).
//! A Flatpak downloads the release's `.flatpak` instead and installs it with the host's `flatpak`
//! ([`flatpak_update`]).
//! Automatic checks run only in release builds (a `tauri dev` binary has no bundle to replace):
//! once shortly after launch and then every six hours, quietly. A failed automatic check goes to
//! the evidence log and leaves the status alone; only a manual check reports its failure.
//! `KIMOCHI_UPDATE_ENDPOINT` replaces the configured endpoint, for testing against a local
//! manifest (see MANUAL_TESTING.md → App updates).
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{async_runtime::JoinHandle, Emitter};
use tauri_plugin_updater::{Update, UpdaterExt};

/// The event every status change is published on, with an `UpdateStatus`.
const EVENT: &str = "update-status";
/// How often progress is reported while bytes arrive (about four times a second).
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// The first automatic check waits for the windows and the dictionary engine to settle.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(20);
/// Between automatic checks.
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// How long one endpoint may take to answer a check before the next is asked.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
/// The activity-ticker key, so a later post about updates replaces the earlier one.
const ACTIVITY_KEY: &str = "update";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Never checked (or the last automatic check failed quietly).
    Idle,
    Checking,
    /// Checked; this is the newest version.
    None,
    /// A newer version is offered; nothing downloaded yet.
    Available,
    Downloading,
    /// Downloaded and verified; waiting for the user to restart.
    Ready,
    /// The bundle is being swapped in; the app restarts when it is done.
    Installing,
    Failed,
}

/// Which step a `Failed` status failed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Check,
    Download,
    Install,
}

/// What every window shows. `COMMANDS.md` → App updates.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub state: State,
    /// The running build's version.
    pub current_version: String,
    /// The offered version (available and later).
    pub version: Option<String>,
    /// The release's notes, as published.
    pub notes: Option<String>,
    /// When the release was published (RFC 3339).
    pub date: Option<String>,
    /// The bundle's size in bytes, when the manifest names it.
    pub size: Option<u64>,
    pub received_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    /// Why it failed.
    pub message: Option<String>,
    pub stage: Option<Stage>,
    /// When the last successful check finished, in milliseconds since the epoch.
    pub checked_at: Option<u64>,
    /// The user put the offer away for this run.
    pub dismissed: bool,
    /// Whether this build checks on its own.
    pub automatic: bool,
}

impl UpdateStatus {
    fn new(current_version: String, automatic: bool) -> Self {
        Self {
            state: State::Idle,
            current_version,
            version: None,
            notes: None,
            date: None,
            size: None,
            received_bytes: None,
            total_bytes: None,
            message: None,
            stage: None,
            checked_at: None,
            dismissed: false,
            automatic,
        }
    }

    fn fail(&mut self, stage: Stage, message: String) {
        self.state = State::Failed;
        self.stage = Some(stage);
        self.message = Some(message);
    }
}

struct Inner {
    status: UpdateStatus,
    /// The offered update, from `available` on.
    update: Option<Update>,
    /// The downloaded, verified bundle, from `ready` on.
    bytes: Option<Vec<u8>>,
    download: Option<JoinHandle<()>>,
    /// The version last posted on the activity ticker.
    announced: Option<String>,
}

pub struct Updates {
    app: tauri::AppHandle,
    inner: Mutex<Inner>,
    /// Records a diagnostic (`crate::record`).
    report: Box<dyn Fn(Value) + Send + Sync>,
    /// Stops the platform's own threads before the process is replaced (`app_quit` does the same).
    before_exit: fn(),
}

static UPDATES: OnceLock<Arc<Updates>> = OnceLock::new();

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Release bundles check for updates on their own. Development builds enable this when a
/// test endpoint is set.
fn automatic(_app: &tauri::AppHandle) -> bool {
    if std::env::var_os("KIMOCHI_UPDATE_ENDPOINT").is_some() {
        return true;
    }
    #[cfg(target_os = "macos")]
    if _app.config().identifier == crate::cli::endpoint::MACOS_DEV_IDENTIFIER {
        return false;
    }
    !cfg!(debug_assertions)
}

/// Why this build may not download and install an update (`None`: it may). A `tauri dev` binary may check, but
/// installing would replace the *installed* Kimochi (Windows runs the release's installer into
/// the install folder), not this build; and the installer's parent is a dev server that exits
/// with the app, taking the half-done installer with it. `KIMOCHI_UPDATE_ENDPOINT` still allows
/// it, for testing against a local manifest.
///
/// A Flatpak installs the release's `.flatpak` instead of the plugin's bundle ([`flatpak_update`]).
fn not_installable(app: &tauri::AppHandle) -> Option<&'static str> {
    if !automatic(app) {
        Some(DEV_BUILD_NO_INSTALL)
    } else {
        None
    }
}

const DEV_BUILD_NO_INSTALL: &str =
    "development builds don't install updates; they would replace the installed Kimochi. Install the release from GitHub instead.";

/// The plugin's errors read well enough, but a few are worth saying in the app's words.
fn describe(error: tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error;
    match error {
        Error::ReleaseNotFound => "No release information was found.".into(),
        Error::Reqwest(e) => {
            if e.is_connect() || e.is_timeout() || e.is_request() {
                "Could not reach the update server. Check your connection and try again.".into()
            } else {
                format!("Network error: {e}")
            }
        }
        Error::Network(e) => format!("Network error: {e}"),
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) => {
            "The download did not pass its signature check.".into()
        }
        Error::TargetsNotFound(_) | Error::TargetNotFound(_) => "This release has no build for this computer.".into(),
        Error::AuthenticationFailed => "The installation was not authorised.".into(),
        other => other.to_string(),
    }
}

impl Updates {
    fn status(&self) -> UpdateStatus {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).status.clone()
    }

    fn emit(&self) {
        let _ = self.app.emit(EVENT, self.status());
    }

    /// The endpoints to ask, in order: `KIMOCHI_UPDATE_ENDPOINT` alone when set, else the
    /// configured ones (the mirror, then GitHub).
    fn endpoints(&self) -> Result<Vec<tauri::Url>, String> {
        if let Ok(endpoint) = std::env::var("KIMOCHI_UPDATE_ENDPOINT") {
            let url = endpoint.parse().map_err(|e| format!("KIMOCHI_UPDATE_ENDPOINT is not a URL: {e}"))?;
            return Ok(vec![url]);
        }
        let config = self.app.config().plugins.0.get("updater").and_then(|c| c.get("endpoints")).cloned();
        let endpoints: Vec<String> = config.and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        let endpoints: Vec<tauri::Url> = endpoints.iter().filter_map(|e| e.parse().ok()).collect();
        if endpoints.is_empty() {
            return Err("No update endpoint is configured.".into());
        }
        Ok(endpoints)
    }

    /// Ask each endpoint in turn ([module docs](self)): the first offer wins; "no update" from one
    /// still asks the next; the result is "no update" if any endpoint answered, else the last error.
    async fn check_endpoints(&self) -> Result<Option<Update>, String> {
        let mut answered = false;
        let mut error = None;
        for endpoint in self.endpoints()? {
            let host = endpoint.host_str().unwrap_or_default().to_string();
            match self.updater(endpoint)?.check().await {
                Ok(Some(update)) => return Ok(Some(update)),
                Ok(None) => answered = true,
                Err(e) => {
                    let message = describe(e);
                    (self.report)(json!({
                        "check": "update-endpoint",
                        "status": "failed",
                        "endpoint": host,
                        "detail": message,
                    }));
                    error = Some(message);
                }
            }
        }
        match (answered, error) {
            (true, _) | (false, None) => Ok(None),
            (false, Some(error)) => Err(error),
        }
    }

    /// The updater for one check against one endpoint.
    fn updater(&self, endpoint: tauri::Url) -> Result<tauri_plugin_updater::Updater, String> {
        let app = self.app.clone();
        let before_exit = self.before_exit;
        let mut builder = self.app.updater_builder().on_before_exit(move || {
            // Windows: the installer is about to be launched and this process to exit.
            before_exit();
            app.cleanup_before_exit();
        });
        // A check only; a mirror that does not answer must not hold up asking GitHub.
        builder = builder.endpoints(vec![endpoint]).map_err(describe)?.timeout(CHECK_TIMEOUT);
        builder.build().map_err(describe)
    }

    /// Check now. `manual` is the user's own click: its failure is shown, a quiet one is only
    /// logged. A check never disturbs a download, a downloaded bundle or an installation, and
    /// a quiet one leaves a standing offer alone (re-checking would blank the notice for a
    /// moment, to say the same thing).
    pub fn check(self: &Arc<Self>, manual: bool) -> UpdateStatus {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            match inner.status.state {
                State::Checking | State::Downloading | State::Ready | State::Installing => return inner.status.clone(),
                State::Available if !manual => return inner.status.clone(),
                _ => {}
            }
            inner.status.state = State::Checking;
            inner.status.message = None;
            inner.status.stage = None;
        }
        self.emit();
        let updates = self.clone();
        tauri::async_runtime::spawn(async move {
            let result = updates.check_endpoints().await;
            let announce = {
                let mut inner = updates.inner.lock().unwrap_or_else(|p| p.into_inner());
                // Something else moved the status on (a cancel, a dismiss) while the request
                // ran: that is fine, this result still stands on top of it.
                let status = &mut inner.status;
                match result {
                    Ok(Some(update)) => {
                        let same = status.version.as_deref() == Some(update.version.as_str());
                        status.state = State::Available;
                        status.version = Some(update.version.clone());
                        status.notes = update.body.clone();
                        status.date =
                            update.date.and_then(|d| d.format(&time::format_description::well_known::Rfc3339).ok());
                        status.size = manifest_size(&update);
                        status.received_bytes = None;
                        status.total_bytes = None;
                        status.checked_at = Some(now_ms());
                        // A dismissed offer stays dismissed until a different version arrives.
                        if !same {
                            status.dismissed = false;
                        }
                        let announce = inner.announced.as_deref() != Some(update.version.as_str());
                        if announce {
                            inner.announced = Some(update.version.clone());
                        }
                        inner.update = Some(update);
                        announce
                    }
                    Ok(None) => {
                        status.state = State::None;
                        status.version = None;
                        status.notes = None;
                        status.date = None;
                        status.size = None;
                        status.checked_at = Some(now_ms());
                        inner.update = None;
                        false
                    }
                    Err(message) => {
                        if manual {
                            status.fail(Stage::Check, message);
                        } else {
                            // Quietly: a laptop that is offline at launch should not nag.
                            status.state = if status.checked_at.is_some() { State::None } else { State::Idle };
                            (updates.report)(json!({
                                "check": "update-check",
                                "status": "failed",
                                "detail": message,
                            }));
                        }
                        false
                    }
                }
            };
            let status = updates.status();
            (updates.report)(json!({
                "check": "update-check",
                "status": format!("{:?}", status.state).to_lowercase(),
                "current": status.current_version,
                "version": status.version,
                "manual": manual,
            }));
            if announce {
                if let Some(version) = &status.version {
                    crate::activity::post(
                        &updates.app,
                        &format!("Kimochi {version} is available"),
                        crate::activity::Tone::Info,
                        Some(ACTIVITY_KEY),
                    );
                }
            }
            updates.emit();
        });
        self.status()
    }

    /// Download the offered bundle (or try again after a failure). A no-op while one runs or
    /// once the bundle is ready.
    pub fn download(self: &Arc<Self>) -> Result<UpdateStatus, String> {
        let update = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            match inner.status.state {
                State::Downloading | State::Ready | State::Installing => return Ok(inner.status.clone()),
                State::Available | State::Failed => {}
                _ => return Err("invalid: there is no update to download".into()),
            }
            if let Some(reason) = not_installable(&self.app) {
                inner.status.fail(Stage::Install, reason.into());
                drop(inner);
                self.emit();
                return Ok(self.status());
            }
            let Some(update) = inner.update.clone() else {
                return Err("invalid: there is no update to download".into());
            };
            let status = &mut inner.status;
            status.state = State::Downloading;
            status.stage = None;
            status.message = None;
            status.received_bytes = Some(0);
            status.total_bytes = status.size;
            status.dismissed = false;
            update
        };
        self.emit();
        let updates = self.clone();
        let handle = tauri::async_runtime::spawn(async move {
            // A Flatpak downloads the release's .flatpak, checked against its own signature.
            let update = if crate::flatpak::in_flatpak() {
                match flatpak_update::prepare(&update).await {
                    Ok(update) => update,
                    Err(message) => {
                        {
                            let mut inner = updates.inner.lock().unwrap_or_else(|p| p.into_inner());
                            inner.download = None;
                            inner.status.fail(Stage::Download, message);
                        }
                        (updates.report)(
                            json!({"check": "update-download", "status": "failed", "detail": updates.status().message}),
                        );
                        updates.emit();
                        return;
                    }
                }
            } else {
                update
            };
            let mut result = updates.fetch_bundle(&update).await;
            // The mirror's copy failed: the same file (same signature) from GitHub, once.
            if let (Err(e), Some(github)) =
                (&result, crate::download_mirror::github_release_url(update.download_url.as_str()))
            {
                (updates.report)(json!({
                    "check": "update-download",
                    "status": "fallback",
                    "from": update.download_url.host_str(),
                    "detail": e.to_string(),
                }));
                if let Ok(url) = github.parse() {
                    let mut retry = update.clone();
                    retry.download_url = url;
                    result = updates.fetch_bundle(&retry).await;
                }
            }
            {
                let mut inner = updates.inner.lock().unwrap_or_else(|p| p.into_inner());
                inner.download = None;
                let status = &mut inner.status;
                match result {
                    Ok(bytes) => {
                        let size = bytes.len() as u64;
                        status.state = State::Ready;
                        status.received_bytes = Some(size);
                        status.total_bytes = Some(size);
                        status.size = Some(size);
                        inner.bytes = Some(bytes);
                    }
                    Err(e) => {
                        status.fail(Stage::Download, describe(e));
                        inner.bytes = None;
                    }
                }
            }
            let status = updates.status();
            (updates.report)(json!({
                "check": "update-download",
                "status": format!("{:?}", status.state).to_lowercase(),
                "version": status.version,
                "bytes": status.received_bytes,
                "detail": status.message,
            }));
            if status.state == State::Ready {
                if let Some(version) = &status.version {
                    crate::activity::post(
                        &updates.app,
                        &format!("Kimochi {version} is ready to install"),
                        crate::activity::Tone::Ok,
                        Some(ACTIVITY_KEY),
                    );
                }
            }
            updates.emit();
        });
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).download = Some(handle);
        Ok(self.status())
    }

    /// Download one bundle, reporting progress (from zero) on the status.
    async fn fetch_bundle(&self, update: &Update) -> Result<Vec<u8>, tauri_plugin_updater::Error> {
        let mut received: u64 = 0;
        let mut last = Instant::now();
        update
            .download(
                |chunk, total| {
                    received += chunk as u64;
                    if last.elapsed() >= PROGRESS_INTERVAL {
                        last = Instant::now();
                        {
                            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                            let status = &mut inner.status;
                            status.received_bytes = Some(received);
                            status.total_bytes = total.or(status.size);
                        }
                        self.emit();
                    }
                },
                || {},
            )
            .await
    }

    /// Stop a download; the offer stays. A no-op in any other state.
    pub fn cancel(&self) -> UpdateStatus {
        let cancelled = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            match inner.download.take() {
                Some(handle) if inner.status.state == State::Downloading => {
                    handle.abort();
                    let status = &mut inner.status;
                    status.state = State::Available;
                    status.received_bytes = None;
                    status.total_bytes = None;
                    true
                }
                _ => false,
            }
        };
        if cancelled {
            self.emit();
        }
        self.status()
    }

    /// Swap the downloaded bundle in and restart. The reply is the `installing` status; the
    /// process is replaced once the swap is done (on Windows the installer does the restart).
    pub fn install(self: &Arc<Self>) -> Result<UpdateStatus, String> {
        let (update, bytes) = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if inner.status.state == State::Installing {
                return Ok(inner.status.clone());
            }
            if inner.status.state != State::Ready {
                return Err("invalid: no update has been downloaded".into());
            }
            if let Some(reason) = not_installable(&self.app) {
                return Err(format!("invalid: {reason}"));
            }
            let (Some(update), Some(bytes)) = (inner.update.clone(), inner.bytes.take()) else {
                return Err("invalid: no update has been downloaded".into());
            };
            inner.status.state = State::Installing;
            (update, bytes)
        };
        self.emit();
        let updates = self.clone();
        // Never on the main thread: the macOS installer may wait on an AppleScript it runs there.
        tauri::async_runtime::spawn_blocking(move || {
            (updates.report)(json!({
                "check": "update-install",
                "status": "started",
                "version": updates.status().version,
            }));
            // A Flatpak: `flatpak install` the new bundle on the host, then start it there.
            #[cfg(target_os = "linux")]
            if crate::flatpak::in_flatpak() {
                match flatpak_update::install(&bytes) {
                    Ok(()) => {
                        (updates.report)(json!({ "check": "update-install", "status": "restarting" }));
                        (updates.before_exit)();
                        match flatpak_update::relaunch() {
                            Ok(()) => updates.app.exit(0),
                            // Installed, but nothing will start it: a plain restart runs this
                            // (old) deployment; the next launch is the new one.
                            Err(_) => updates.app.restart(),
                        }
                    }
                    Err(e) => {
                        {
                            let mut inner = updates.inner.lock().unwrap_or_else(|p| p.into_inner());
                            inner.bytes = Some(bytes);
                            inner.status.fail(Stage::Install, e);
                        }
                        (updates.report)(
                            json!({"check": "update-install", "status": "failed", "detail": updates.status().message}),
                        );
                        updates.emit();
                    }
                }
                return;
            }
            // Windows: run the installer ourselves, out of reach of whatever started Kimochi.
            // Never returns when the installer starts; when it cannot, the plugin's own way runs.
            #[cfg(windows)]
            if let Err(e) = windows_installer::launch(&updates, &update, &bytes) {
                (updates.report)(json!({
                    "check": "update-install",
                    "status": "fallback",
                    "detail": e,
                }));
            }
            match update.install(&bytes) {
                Ok(()) => {
                    // macOS and Linux: the new bundle is in place; relaunch into it. (Windows
                    // never returns here: the installer is launched and this process exits.)
                    (updates.report)(json!({ "check": "update-install", "status": "restarting" }));
                    (updates.before_exit)();
                    updates.app.restart();
                }
                Err(e) => {
                    {
                        let mut inner = updates.inner.lock().unwrap_or_else(|p| p.into_inner());
                        // Keep the verified bytes: Retry installs again without a download.
                        inner.bytes = Some(bytes);
                        inner.status.fail(Stage::Install, describe(e));
                    }
                    let status = updates.status();
                    (updates.report)(json!({
                        "check": "update-install",
                        "status": "failed",
                        "detail": status.message,
                    }));
                    updates.emit();
                }
            }
        });
        Ok(self.status())
    }

    /// Try the failed step again: a download after a download failure, the install after an
    /// install failure, a check after a check failure.
    pub fn retry(self: &Arc<Self>) -> Result<UpdateStatus, String> {
        let stage = {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if inner.status.state != State::Failed {
                return Ok(inner.status.clone());
            }
            (inner.status.stage, inner.bytes.is_some())
        };
        match stage {
            (Some(Stage::Install), true) => {
                {
                    let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                    inner.status.state = State::Ready;
                    inner.status.stage = None;
                    inner.status.message = None;
                }
                self.install()
            }
            (Some(Stage::Download), _) | (Some(Stage::Install), false) => self.download(),
            _ => Ok(self.check(true)),
        }
    }

    /// Put the offer away for this run: the notice goes, Settings still shows it.
    pub fn dismiss(&self) -> UpdateStatus {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.status.dismissed = true;
        }
        self.emit();
        self.status()
    }
}

/// The bundle's size, which CI writes into `latest.json` beside each platform's URL and
/// signature (the plugin ignores it, but keeps the raw document).
fn manifest_size(update: &Update) -> Option<u64> {
    let url = update.download_url.as_str();
    update
        .raw_json
        .get("platforms")?
        .as_object()?
        .values()
        .find(|platform| platform.get("url").and_then(Value::as_str) == Some(url))?
        .get("size")?
        .as_u64()
}

/// Running the Windows installer so that it outlives everything that started Kimochi.
///
/// The plugin starts the NSIS installer with `ShellExecuteW` and exits. The installer then
/// belongs to the same job object as Kimochi, and a launcher, terminal or dev server that kills
/// its job when it ends (Herdr's terminals do; so do some game launchers) kills the installer
/// with it, partway through replacing `kimochi.exe`: the empty file it leaves cannot be started
/// ("This app can't run on your PC") until Kimochi is reinstalled. Started with
/// `CREATE_BREAKAWAY_FROM_JOB`, the installer leaves that job. With the same arguments the plugin
/// passes (`plugins.updater.windows.installMode`, `/UPDATE`, and `/R /ARGS …` to relaunch).
#[cfg(windows)]
mod windows_installer {
    use super::Updates;
    use std::{os::windows::process::CommandExt, process::Command};
    use tauri_plugin_updater::Update;

    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

    /// The installer's arguments for an install mode (`passive` unless configured).
    pub(super) fn arguments(install_mode: &str, relaunch_args: &[String]) -> Vec<String> {
        let mut args: Vec<String> = match install_mode {
            "quiet" => vec!["/S".into()],
            "basicUi" => vec![],
            _ => vec!["/P".into()],
        };
        args.push("/UPDATE".into());
        if install_mode != "basicUi" {
            args.push("/R".into());
        }
        args.push("/ARGS".into());
        args.extend(relaunch_args.iter().cloned());
        args
    }

    /// Write the verified installer, start it out of Kimochi's job and exit. Returns only when
    /// it could not be started, so the caller can fall back to the plugin.
    pub(super) fn launch(updates: &Updates, update: &Update, bytes: &[u8]) -> Result<(), String> {
        let mode = updates
            .app
            .config()
            .plugins
            .0
            .get("updater")
            .and_then(|u| u.pointer("/windows/installMode"))
            .and_then(|m| m.as_str())
            .unwrap_or("passive")
            .to_string();
        let name = &updates.app.package_info().name;
        let dir = std::env::temp_dir().join(format!("{name}-{}-updater", update.version));
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(format!("{name}-{}-installer.exe", update.version));
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        let relaunch: Vec<String> = std::env::args().skip(1).collect();
        let mut command = Command::new(&path);
        command.args(arguments(&mode, &relaunch));
        // The job may not allow leaving it: then start it as the plugin would have.
        command.creation_flags(CREATE_BREAKAWAY_FROM_JOB);
        let started = command.spawn().or_else(|_| {
            command.creation_flags(0);
            command.spawn()
        });
        started.map_err(|e| format!("{}: {e}", path.display()))?;
        (updates.report)(serde_json::json!({ "check": "update-install", "status": "installer-started" }));
        (updates.before_exit)();
        updates.app.cleanup_before_exit();
        std::process::exit(0);
    }
}

/// Install the updates service: the shared status, and the periodic check in builds that
/// update themselves. Before any window asks.
/// The Flatpak's updates: the release's `Kimochi_<version>_<arch>.flatpak`, beside the bundles
/// `latest.json` names (mirror first, then GitHub), signed with the updater's key like them
/// (`<bundle>.sig`, made by the release's Flatpak job), so the plugin's download checks it. It is
/// installed with the host's `flatpak` (the sandbox may run host programs), into the installation
/// Kimochi runs from, and Kimochi restarts into it on the host.
mod flatpak_update {
    use tauri_plugin_updater::Update;

    /// The release's bundle for this computer.
    pub(super) fn bundle_name(version: &str) -> String {
        format!("Kimochi_{version}_{}.flatpak", std::env::consts::ARCH)
    }

    /// `url` with its file name replaced: the release's other assets sit beside the one
    /// `latest.json` names, on the mirror and on GitHub alike.
    pub(super) fn sibling(url: &tauri::Url, name: &str) -> Option<tauri::Url> {
        let mut url = url.clone();
        url.path_segments_mut().ok()?.pop().push(name);
        Some(url)
    }

    async fn signature(url: &tauri::Url) -> Result<String, String> {
        let reply = reqwest::get(url.clone()).await.map_err(|e| e.to_string())?;
        if !reply.status().is_success() {
            return Err(format!("HTTP {}", reply.status().as_u16()));
        }
        reply.text().await.map(|text| text.trim().to_owned()).map_err(|e| e.to_string())
    }

    /// The update, pointed at the release's `.flatpak` and its signature.
    pub(super) async fn prepare(update: &Update) -> Result<Update, String> {
        let name = bundle_name(&update.version);
        let bundle = sibling(&update.download_url, &name).ok_or("This release's download address is unusual.")?;
        let at = sibling(&update.download_url, &format!("{name}.sig"))
            .ok_or("This release's download address is unusual.")?;
        let mut sig = signature(&at).await;
        let mut bundle = bundle;
        // Not on the mirror (yet): GitHub's copy of the same release.
        if sig.is_err() {
            if let (Some(github_sig), Some(github_bundle)) = (
                crate::download_mirror::github_release_url(at.as_str()).and_then(|u| u.parse().ok()),
                crate::download_mirror::github_release_url(bundle.as_str()).and_then(|u| u.parse::<tauri::Url>().ok()),
            ) {
                sig = signature(&github_sig).await;
                bundle = github_bundle;
            }
        }
        let signature = sig.map_err(|_| {
            format!(
                "Kimochi {}'s Flatpak isn't ready to download yet (it's built just after the release). Try again in a few minutes.",
                update.version
            )
        })?;
        let mut update = update.clone();
        update.download_url = bundle;
        update.signature = signature;
        Ok(update)
    }

    /// `--user` or `--system`: the installation this Kimochi runs from (`/.flatpak-info`'s
    /// `app-path`; a system install lives under `/var/lib/flatpak`).
    #[cfg(any(target_os = "linux", test))]
    pub(super) fn installation(info: &str) -> &'static str {
        let path = info.lines().find_map(|line| line.strip_prefix("app-path=")).unwrap_or("");
        if path.starts_with("/var/lib/flatpak/") {
            "--system"
        } else {
            "--user"
        }
    }

    /// Install the verified bundle over this one, on the host.
    #[cfg(target_os = "linux")]
    pub(super) fn install(bytes: &[u8]) -> Result<(), String> {
        let dir = crate::flatpak::shared_runtime_dir().ok_or("The Flatpak's shared folder is unavailable.")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("update.flatpak");
        std::fs::write(&path, bytes).map_err(|e| format!("Couldn't save the update: {e}"))?;
        let info = std::fs::read_to_string("/.flatpak-info").unwrap_or_default();
        let scope = installation(&info);
        let mut command = std::process::Command::new("flatpak");
        command.arg("install").arg(scope).args(["-y", "--noninteractive"]).arg(&path);
        let out = crate::flatpak::host::command(&command).output();
        let _ = std::fs::remove_file(&path);
        let out = out.map_err(|e| format!("Couldn't run flatpak: {e}"))?;
        // Whether the new build is what Kimochi now starts as: flatpak can deploy it and still fail
        // ("Directory not empty") tidying up a deployment that a running Kimochi holds.
        let mut ask = std::process::Command::new("flatpak");
        ask.args(["info", scope, "--show-commit", "dev.kimochi.app"]);
        let installed = crate::flatpak::host::command(&ask)
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
        if replaced(&info, installed.as_deref()) {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            Err(format!("flatpak install failed: {}", stderr.trim()))
        }
    }

    /// Whether the installed commit (`flatpak info --show-commit`) is no longer the one running.
    #[cfg(any(target_os = "linux", test))]
    pub(super) fn replaced(info: &str, installed: Option<&str>) -> bool {
        let running = info.lines().find_map(|line| line.strip_prefix("app-commit=")).unwrap_or("");
        installed.is_some_and(|commit| !commit.is_empty() && !running.is_empty() && commit != running)
    }

    /// What the host runs to start the new Kimochi: in the background, detached from
    /// `flatpak-spawn`, so the spawn returns at once. Run in the foreground, `flatpak-spawn` would
    /// wait for the new Kimochi to quit, keeping this sandbox (and the old deployment) alive, and
    /// the wait below would always run its full 20 seconds, as this sandbox is a running instance.
    #[cfg(any(target_os = "linux", test))]
    pub(super) const RELAUNCH: &str = "(for i in $(seq 1 100); do flatpak ps --columns=application | grep -qx dev.kimochi.app || break; sleep 0.2; done; exec flatpak run dev.kimochi.app) </dev/null >/dev/null 2>&1 &";

    /// Start the new Kimochi on the host once this one has quit (it would hand itself to a
    /// running Kimochi otherwise), without `--watch-bus`, which would stop it with this one.
    /// Waits for the spawn, which returns as soon as the host has the job in the background.
    #[cfg(target_os = "linux")]
    pub(super) fn relaunch() -> Result<(), String> {
        let status = std::process::Command::new("flatpak-spawn")
            .args(["--host", "sh", "-c", RELAUNCH])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("flatpak-spawn failed: {status}"))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_flatpak_sits_beside_the_bundle_latest_json_names() {
            let appimage: tauri::Url =
                "https://downloads.kimochiapp.com/app/v1.4.0/Kimochi_1.4.0_amd64.AppImage".parse().unwrap();
            let name = format!("Kimochi_1.4.0_{}.flatpak", std::env::consts::ARCH);
            assert_eq!(bundle_name("1.4.0"), name);
            assert_eq!(
                sibling(&appimage, &name).unwrap().as_str(),
                format!("https://downloads.kimochiapp.com/app/v1.4.0/{name}")
            );
            let github: tauri::Url =
                "https://github.com/hamstu/kimochi/releases/download/v1.4.0/Kimochi_1.4.0_amd64.deb".parse().unwrap();
            assert_eq!(
                sibling(&github, "x.sig").unwrap().as_str(),
                "https://github.com/hamstu/kimochi/releases/download/v1.4.0/x.sig"
            );
        }

        #[test]
        fn installs_into_the_installation_it_runs_from() {
            let user = "[Instance]\napp-path=/home/a/.local/share/flatpak/app/dev.kimochi.app/x86_64/master/c/files\n";
            let system = "[Instance]\napp-path=/var/lib/flatpak/app/dev.kimochi.app/x86_64/master/c/files\n";
            assert_eq!(installation(user), "--user");
            assert_eq!(installation(system), "--system");
        }

        #[test]
        fn the_relaunch_runs_in_the_background_on_the_host() {
            // Backgrounded with its streams closed, so `flatpak-spawn` returns at once and this
            // sandbox can end (#397); and valid shell.
            assert!(RELAUNCH.trim_end().ends_with('&'));
            assert!(RELAUNCH.contains("</dev/null >/dev/null 2>&1"));
            assert!(RELAUNCH.contains("exec flatpak run dev.kimochi.app"));
            #[cfg(unix)]
            assert!(std::process::Command::new("sh").args(["-n", "-c", RELAUNCH]).status().unwrap().success());
        }

        #[test]
        fn installed_means_a_new_commit_is_deployed() {
            let info = "[Instance]\napp-commit=aaa\n";
            assert!(replaced(info, Some("bbb")));
            assert!(!replaced(info, Some("aaa")));
            assert!(!replaced(info, None));
            assert!(!replaced("", Some("bbb")));
        }
    }
}

pub fn install(app: &tauri::AppHandle, report: impl Fn(Value) + Send + Sync + 'static, before_exit: fn()) {
    let automatic = automatic(app);
    let updates = Arc::new(Updates {
        app: app.clone(),
        inner: Mutex::new(Inner {
            status: UpdateStatus::new(app.package_info().version.to_string(), automatic),
            update: None,
            bytes: None,
            download: None,
            announced: None,
        }),
        report: Box::new(report),
        before_exit,
    });
    if UPDATES.set(updates.clone()).is_err() {
        return;
    }
    if !automatic {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        loop {
            updates.check(false);
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    });
}

fn service() -> Result<Arc<Updates>, String> {
    UPDATES.get().cloned().ok_or_else(|| "native: updates are not available yet".to_string())
}

// ---------------------------------------------------------------------------- commands

#[tauri::command]
pub fn update_status() -> Result<UpdateStatus, String> {
    Ok(service()?.status())
}

/// The user's own check: its result (or failure) is shown.
#[tauri::command]
pub fn update_check() -> Result<UpdateStatus, String> {
    Ok(service()?.check(true))
}

#[tauri::command]
pub fn update_download() -> Result<UpdateStatus, String> {
    service()?.download()
}

#[tauri::command]
pub fn update_cancel() -> Result<UpdateStatus, String> {
    Ok(service()?.cancel())
}

#[tauri::command]
pub fn update_install() -> Result<UpdateStatus, String> {
    service()?.install()
}

#[tauri::command]
pub fn update_retry() -> Result<UpdateStatus, String> {
    service()?.retry()
}

#[tauri::command]
pub fn update_dismiss() -> Result<UpdateStatus, String> {
    Ok(service()?.dismiss())
}

/// The release history as written: `CHANGELOG.md` at the repository root, embedded at build time
/// (cargo rebuilds when it changes). The panels parse it for What's new (`ui/changelog.ts`).
#[tauri::command]
pub fn changelog() -> &'static str {
    CHANGELOG
}

const CHANGELOG: &str = include_str!("../../CHANGELOG.md");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_serialises_in_the_panels_vocabulary() {
        let mut status = UpdateStatus::new("0.1.0".into(), true);
        status.fail(Stage::Download, "boom".into());
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["state"], "failed");
        assert_eq!(value["stage"], "download");
        assert_eq!(value["currentVersion"], "0.1.0");
        assert_eq!(value["message"], "boom");
        assert_eq!(value["automatic"], true);
        assert_eq!(value["dismissed"], false);
        assert!(value["version"].is_null());
    }

    #[test]
    fn changelog_is_embedded() {
        assert!(changelog().contains("\n## ["), "CHANGELOG.md has a version section");
    }

    #[cfg(windows)]
    #[test]
    fn the_installer_gets_the_plugins_arguments() {
        use windows_installer::arguments;
        assert_eq!(arguments("passive", &[]), ["/P", "/UPDATE", "/R", "/ARGS"]);
        assert_eq!(arguments("quiet", &["--minimized".into()]), ["/S", "/UPDATE", "/R", "/ARGS", "--minimized"]);
        assert_eq!(arguments("basicUi", &[]), ["/UPDATE", "/ARGS"]);
    }

    #[test]
    fn new_status_is_idle() {
        let status = UpdateStatus::new("0.1.0".into(), false);
        assert_eq!(status.state, State::Idle);
        assert_eq!(serde_json::to_value(status.state).unwrap(), "idle");
    }
}
