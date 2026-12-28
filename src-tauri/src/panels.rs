//! Native window lifecycle, pinning, placement and bounds recovery.
//! Mirrors the semantics of the Electron build's `src/main/native-windows.ts`.
use crate::extensions;
use crate::native_log;
use crate::platform;
use crate::settings::Settings;
use kimochi_capture::Rect;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, WebviewWindow};

/// One label-parameterised React page backs every ordinary panel, matching the
/// Electron build's single `panel.html` that switched on the snapshot kind.
pub const PANEL_PAGE: &str = "app/panel.html";

pub struct PanelSpec {
    pub label: &'static str,
    pub title: &'static str,
    /// Path inside `dist/`. Every window is same-origin at `tauri://localhost`.
    pub url: &'static str,
    pub width: f64,
    pub height: f64,
    pub min_width: f64,
    pub min_height: f64,
    pub resizable: bool,
    /// Default pin state; a saved explicit preference takes precedence.
    pub pinned: bool,
    /// Built during setup rather than on first show.
    pub eager: bool,
    /// Centred on the main window's display (or the one under the cursor) whenever it is shown
    /// from hidden, rather than restored to where it was last left.
    pub centred: bool,
    /// Kimochi's own panels draw their own title bars; a hosted third-party page
    /// (Yomitan settings) keeps the system frame.
    pub decorated: bool,
    /// Embedded assets injected at document start, for all frames, in this order and
    /// after the label prelude. Resolved through Tauri's asset resolver at creation
    /// time, so this crate does not have to compile against files another workstream
    /// owns. A window that hosts a dictionary gets both the Yomitan panel shim and the
    /// generic extension host; exactly one of them installs (DICTIONARY_ENGINES.md §2).
    pub init_assets: &'static [&'static str],
}

/// What every dictionary-hosting panel injects: the Yomitan relay shim, then the generic
/// extension host for Hachidori and 10ten.
const EXTENSION_HOST_ASSETS: &[&str] = &["/spike/panel-shim.js", extensions::EXT_HOST];

const fn panel(label: &'static str, title: &'static str, url: &'static str, width: f64, height: f64) -> PanelSpec {
    PanelSpec {
        label,
        title,
        url,
        width,
        height,
        min_width: 320.,
        min_height: 240.,
        resizable: true,
        pinned: false,
        eager: false,
        centred: false,
        decorated: false,
        init_assets: &[],
    }
}

/// Sizes come from Electron's `panels` table so a first launch looks the same.
pub static PANELS: &[PanelSpec] = &[
    #[cfg(target_os = "linux")]
    PanelSpec {
        pinned: true,
        min_width: 1.,
        min_height: 1.,
        resizable: false,
        ..panel("controller-host", "Kimochi · controller-host", "ui/gnome-controller-host.html", 520., 520.)
    },
    #[cfg(target_os = "linux")]
    PanelSpec {
        pinned: true,
        min_width: 1.,
        min_height: 1.,
        ..panel("crop-host", "Kimochi · crop-host", "ui/gnome-crop-host.html", 640., 480.)
    },
    // The main window: the Log, with the Controller's rows as a collapsible sidebar and the
    // Notebook as a second view. It keeps the `log` label because that label is also its
    // texthooker ownership, its Yomitan frame band and its popup host.
    PanelSpec {
        eager: true,
        min_width: 480.,
        min_height: 280.,
        // The Log runs the original Yomitan frontend over its scanned text. That
        // frontend builds a real `Popup`, whose iframe navigates to the extension's
        // own `popup.html`; the `Display` inside it needs `chrome.*` from its very
        // first script. Importing the shim from the page only reaches the top frame,
        // so without this the popup frame throws, the FrameClient handshake never
        // completes, and lookup fails silently while the window still reports the
        // backend as reachable.
        init_assets: EXTENSION_HOST_ASSETS,
        ..panel("log", "Kimochi", PANEL_PAGE, 1040., 680.)
    },
    PanelSpec { min_width: 820., min_height: 560., ..panel("settings", "Settings", PANEL_PAGE, 1000., 760.) },
    // Capture preview, debug info and the capture debugger, one tab each.
    PanelSpec { min_width: 480., min_height: 420., ..panel("diagnostics", "Diagnostics", PANEL_PAGE, 680., 720.) },
    // Sync's activity as a copyable, timestamped log (Settings → Account → Sync → View sync log).
    PanelSpec {
        centred: true,
        min_width: 480.,
        min_height: 320.,
        ..panel("sync-log", "Sync log", PANEL_PAGE, 760., 520.)
    },
    // The onboarding guide opens centred, without pinning it above dictionary setup windows.
    // The title bar's pin is still available. Sized so no step scrolls at the
    // default size; the minimum still fits every step, scrolling inside the step if it must.
    PanelSpec {
        centred: true,
        min_width: 600.,
        min_height: 520.,
        init_assets: EXTENSION_HOST_ASSETS,
        ..panel("welcome", "Welcome to Kimochi", "app/welcome.html", 720., 620.)
    },
    PanelSpec {
        // The active dictionary engine's own distributed options page (Yomitan's
        // `/settings.html`, Hachidori's `settings.html`, 10ten's `options.html` on their
        // own origins), in its own native window like Electron's `createYomitanWindow`,
        // framed by Kimochi's own panel chrome: the React panel draws the title bar
        // (which follows the engine) and loads the page in an iframe. Every frame gets
        // the panel shim and the extension host (as in the Log), never the overlay's
        // backend-hosting overlay shim (`dist/spike/shim.js`): a second backend on the same IndexedDB is the
        // one thing that must not happen.
        min_width: 720.,
        min_height: 480.,
        centred: true,
        init_assets: EXTENSION_HOST_ASSETS,
        ..panel("dictionary", "Dictionary settings", PANEL_PAGE, 960., 680.)
    },
    // The POC's `ui/sources.html` is deliberately NOT registered: sources are chosen in the
    // main window's sidebar, and offering the old screen as a second, stale path would be
    // worse than removing it.
    // A diagnostic window, built only when it is asked for: kept ready it cost every launch a
    // web process (about 50 MB on Linux), and a hidden WebView2 fixture can leave an opaque
    // composition surface on Windows.
    panel("fixture", "Kimochi Japanese Fixture", "ui/fixture.html", 640., 400.),
    // Japanese with a small gap between each stem and its ending, so cloud OCR returns
    // the halves of a word as separate chunks: the source for checking that a lookup
    // in ungrouped words mode still runs on into the next chunk. Opened from the menu.
    panel("fixture-chunks", "Kimochi Split-Word Fixture", "ui/fixture-chunks.html", 760., 560.),
];

/// Panels that are destroyed rather than hidden when they close or are hidden: windows used
/// once in a while, whose renderer would otherwise stay alive for the rest of the session
/// (#9: a hidden Welcome kept ~140–165 MB). The next `show` builds them again.
pub const DESTROYED_ON_CLOSE: &[&str] = &["welcome"];

pub fn destroyed_on_close(label: &str) -> bool {
    DESTROYED_ON_CLOSE.contains(&label)
}

pub fn spec(label: &str) -> Option<&'static PanelSpec> {
    PANELS.iter().find(|p| p.label == label)
}

fn saved_bounds(settings: &Settings, spec: &PanelSpec) -> Rect {
    let key = format!("nativeWindowBounds.{}", spec.label);
    let saved: Option<Rect> = settings.get(&key).ok().flatten().and_then(|v| serde_json::from_value(v).ok());
    let mut rect = match saved {
        Some(rect) => rect,
        None => {
            let displays = platform::desktop_display_infos();
            let area = platform::desktop_cursor()
                .and_then(|p| work_area_at(&displays, p.x, p.y))
                .or_else(|| displays.first().map(|d| d.work_area))
                .unwrap_or(Rect { x: 0., y: 0., width: spec.width, height: spec.height });
            // The main window's first frame, shown as the welcome guide ends: centred.
            if spec.label == MAIN {
                return platform::clamp_to_visible(centred(spec.width, spec.height, area));
            }
            Rect { x: area.x + 260., y: area.y + 40., width: spec.width, height: spec.height }
        }
    };
    // Tauri's minimum constrains later user resizes, but does not repair a smaller
    // frame restored from settings. Apply the current spec before display clamping.
    rect.width = rect.width.max(spec.min_width);
    rect.height = rect.height.max(spec.min_height);
    platform::clamp_to_visible(rect)
}

fn pinned_default(settings: &Settings, spec: &PanelSpec) -> bool {
    settings.get_or(&format!("nativeWindowPinned.{}", spec.label), spec.pinned)
}

/// Frame-id bands, one per window that runs the original extension.
///
/// Yomitan addresses a frame by a bare number — `crossFrame.invoke(frameId, ...)` —
/// with the tab implied. That is fine inside one browser tab and useless across
/// native windows, where every window would otherwise start numbering at zero and
/// "frame 0" would name three different documents. Giving each window a band makes a
/// frame id name exactly one frame on the whole desktop, so the bridge can route it.
///
/// The overlay is deliberately absent: it hosts the real backend with its own
/// numbering, and it is a popup *client* at most, never addressed by id from outside.
pub const FRAME_BANDS: &[(&str, u32)] = &[("log", 1000), ("dictionary", 2000), ("popup-host", 3000)];

pub const FRAME_BAND_SIZE: u32 = 1000;

/// Windows whose dictionary popup is rendered in the popup window instead of inside
/// themselves.
///
/// The Log is the case this exists for: its popup was clipped to a 720-point-wide
/// window, and a nested lookup was pinned flat against its top edge. The dictionary
/// settings page is deliberately absent — its popup preview is *meant* to be inside
/// the page it is previewing.
fn popup_host_for(label: &str) -> Option<&'static str> {
    matches!(label, "log").then_some("popup-host")
}

/// Publishes what the extension host has to know before it evaluates.
///
/// The host derives this window's tab identity from the label, and its frame numbering
/// from the band, and it does so while it is evaluating. A page that sets those itself
/// is already too late for an injected host, and every panel shares one URL — so
/// without this every window would fall back to the same pathname and collide.
/// Emitting it for subframes too keeps a popup frame on its opener's identity.
///
/// It also carries the active dictionary engine and the extension origins
/// ([`extensions::engine_prelude`]); `engine` is read from the store by the caller when
/// the window is built ([`extensions::dictionary_engine`]).
pub fn label_prelude(label: &str, engine: &str) -> String {
    let bands: Vec<_> = FRAME_BANDS.iter().map(|(l, b)| (*l, *b)).collect();
    let mut script = format!(
        ";(function(){{try{{\
window.__kimochiPanelLabel={};\
window.__kimochiFrameBase={};\
window.__kimochiFrameBands={};\
window.__kimochiFrameBandSize={};\
window.__kimochiPopupHost={};\
}}catch(e){{}}}})();\n",
        serde_json::to_string(label).unwrap_or_else(|_| "\"panel\"".into()),
        frame_base(label),
        serde_json::to_string(&bands.into_iter().collect::<std::collections::BTreeMap<_, _>>())
            .unwrap_or_else(|_| "{}".into()),
        FRAME_BAND_SIZE,
        serde_json::to_string(&popup_host_for(label)).unwrap_or_else(|_| "null".into()),
    );
    script.push_str(&extensions::engine_prelude(engine));
    script
}

/// The first frame id this window may use. Zero for windows outside the bridge.
pub fn frame_base(label: &str) -> u32 {
    FRAME_BANDS.iter().find(|(l, _)| *l == label).map_or(0, |(_, base)| *base)
}

/// Proof that the holder runs in a main-thread event-loop turn of its own (or in `setup`),
/// never inside a synchronous command or an event callback. Only this module makes one, and
/// creating a window takes one, so the compiler keeps window creation off the paths where
/// WebView2 deadlocks.
///
/// Tauri documents that building a webview window from a synchronous command or event
/// handler deadlocks on Windows: WebView2 finishes creating a controller by pumping messages,
/// which cannot happen while the IPC (or event) callback that asked for it is still on the
/// stack. A job enqueued with `run_on_main_thread` runs from a later loop turn, after that
/// callback returned, which is also exactly where Tauri itself builds a window requested from
/// another thread.
pub struct MainTurn(());

/// How a request that may need to create `label` has to run.
#[derive(Debug, PartialEq, Eq)]
enum Dispatch {
    /// Nothing will be created: run in the caller's own turn, as before.
    Inline,
    /// Creation is needed: run in a later main-thread turn.
    Deferred,
}

fn dispatch_for(is_panel: bool, exists: bool) -> Dispatch {
    if is_panel && !exists {
        Dispatch::Deferred
    } else {
        Dispatch::Inline
    }
}

/// Runs `job` with `label` ready, from an event callback (tray, menu, single instance).
///
/// When the panel already exists nothing is created, so the job runs inline exactly as it
/// always has. Otherwise it is enqueued on the main thread and runs once the callback returns.
pub fn with_panel(
    app: &tauri::AppHandle,
    label: &str,
    job: impl FnOnce(&tauri::AppHandle, &MainTurn) + Send + 'static,
) {
    let exists = app.get_webview_window(label).is_some();
    match dispatch_for(spec(label).is_some(), exists) {
        Dispatch::Inline => job(app, &MainTurn(())),
        Dispatch::Deferred => later(app, job),
    }
}

/// Runs `job` on the main thread in its own loop turn and returns its result. This is the
/// path for async commands: they run on a Tokio worker, the job then gets the main thread
/// that the platform helpers (direct AppKit calls) and window creation need.
pub async fn on_main_turn<T: Send + 'static>(
    app: &tauri::AppHandle,
    job: impl FnOnce(&tauri::AppHandle, &MainTurn) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let handle = app.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(job(&handle, &MainTurn(())));
    })
    .map_err(|e| format!("native: {e}"))?;
    rx.await.map_err(|e| format!("native: {e}"))?
}

/// `act` from an async command.
pub async fn act_async(
    app: &tauri::AppHandle,
    settings: &Arc<Settings>,
    label: String,
    action: String,
    rect: Option<Rect>,
) -> Result<Value, String> {
    let store = settings.clone();
    on_main_turn(app, move |app, turn| act(turn, app, &store, &label, &action, rect)).await
}

/// `set_content_height` from an async command.
pub async fn set_content_height_async(
    app: &tauri::AppHandle,
    settings: &Arc<Settings>,
    label: String,
    height: f64,
) -> Result<(), String> {
    let store = settings.clone();
    on_main_turn(app, move |app, turn| set_content_height(turn, app, &store, &label, height)).await
}

/// Runs `job` in a later main-thread turn, from a synchronous command or callback that may
/// need to create a window (see [`MainTurn`]). Fire and forget.
pub fn later(app: &tauri::AppHandle, job: impl FnOnce(&tauri::AppHandle, &MainTurn) + Send + 'static) {
    let handle = app.clone();
    #[cfg(target_os = "windows")]
    {
        // Tauri runs run_on_main_thread inline when called on the main thread.
        // Queue from a worker so window creation cannot re-enter the IPC/event
        // callback that requested it: WebView2 deadlocks in that callback.
        tauri::async_runtime::spawn(async move {
            let app = handle.clone();
            let _ = handle.run_on_main_thread(move || job(&app, &MainTurn(())));
        });
    }
    #[cfg(not(target_os = "windows"))]
    let _ = app.run_on_main_thread(move || job(&handle, &MainTurn(())));
}

/// For `setup`, which runs before the event loop and outside any command or callback.
pub fn in_setup<T>(app: &tauri::AppHandle, job: impl FnOnce(&tauri::AppHandle, &MainTurn) -> T) -> T {
    job(app, &MainTurn(()))
}

/// The hidden window an extension engine's background document runs in
/// (DICTIONARY_ENGINES.md §5.4, [`extensions::WINDOW_PREFIX`]).
#[derive(Debug, PartialEq)]
pub struct ExtensionWindowSpec {
    pub label: String,
    /// `<origin>/__kimochi/ext-background.html?engine=<id>`, on the engine's own scheme.
    pub url: String,
    /// The label prelude (label `ext-<id>`, no frame band, no popup host) with the engine
    /// prelude, which names the engine of every frame on the extension origin.
    pub prelude: String,
}

pub fn extension_window_spec(engine: &str) -> ExtensionWindowSpec {
    let label = extensions::window_label(engine);
    ExtensionWindowSpec { prelude: label_prelude(&label, engine), url: extensions::background_url(engine), label }
}

/// What [`extension_window`] did.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ExtensionWindowAction {
    Created,
    Kept,
    Reloaded,
}

impl ExtensionWindowAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Kept => "kept",
            Self::Reloaded => "reloaded",
        }
    }
}

/// Makes sure the extension window of `engine` exists; `reload` reloads one that does.
///
/// Never shown and never focused: no title bar, 1×1, off the taskbar, not focusable,
/// not content-protected (#26), and nothing ever calls `show` on it. On macOS it is ordered in
/// at alpha 0 behind everything all the same, so its web process keeps foreground priority
/// (`platform::keep_engine_in_foreground`). It is not a panel, so `panel` refuses its label.
/// Background throttling is off like the overlay's, because it runs the
/// dictionary while the reader is in another app. It shares the one WKWebsiteDataStore with
/// every other window (no data store identifier), so the engine's storage is the same
/// partition the next launch opens. Init scripts for all frames: the platform prelude, the
/// label prelude and the generic host (never a Yomitan shim). Navigation is limited to the
/// engine's own origin (and `about:blank`).
pub fn extension_window(
    _turn: &MainTurn,
    app: &tauri::AppHandle,
    engine: &str,
    reload: bool,
) -> Result<ExtensionWindowAction, String> {
    if !extensions::IDS.contains(&engine) {
        return Err(format!("invalid: {engine:?} is not an extension engine"));
    }
    // Hachidori's storage is on its loopback origin but that port is held by another program:
    // no window at all, rather than an engine without its dictionaries (loopback.rs).
    if let Some(reason) = crate::loopback::unavailable(engine) {
        return Err(format!("unavailable: {reason}"));
    }
    let spec = extension_window_spec(engine);
    if let Some(window) = app.get_webview_window(&spec.label) {
        if !reload {
            return Ok(ExtensionWindowAction::Kept);
        }
        window.eval("location.reload()").map_err(|e| format!("native: {e}"))?;
        return Ok(ExtensionWindowAction::Reloaded);
    }
    let url: tauri::Url = spec.url.parse().map_err(|e| format!("native: {} is not a URL: {e}", spec.url))?;
    let allowed = engine.to_string();
    // On the loopback origin (Hachidori, macOS and Linux) the page is an ordinary HTTP page.
    let loopback = crate::loopback::origin(engine).is_some();
    let webview_url = if loopback { tauri::WebviewUrl::External(url) } else { tauri::WebviewUrl::CustomProtocol(url) };
    let mut builder = tauri::WebviewWindowBuilder::new(app, &spec.label, webview_url)
        .title(format!("Kimochi {engine} background"))
        .visible(false)
        .focused(false)
        .focusable(false)
        .skip_taskbar(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .inner_size(1., 1.)
        // Never shown, so never captured: protecting it only made recorders refuse (#26).
        .content_protected(false)
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        .initialization_script_for_all_frames(platform::platform_prelude())
        .initialization_script_for_all_frames(spec.prelude.clone())
        .on_navigation(move |u| u.as_str() == "about:blank" || platform::is_extension_url_of(u, &allowed));
    if loopback {
        // A remote origin to Tauri: its host's commands go through the `kimochi-ext` plugin.
        builder = builder.initialization_script(crate::loopback::ipc_prelude());
    }
    if let Some(script) = extensions::init_script(app, &spec.label, extensions::EXT_HOST)? {
        builder = builder.initialization_script_for_all_frames(script);
    }
    let window = builder.build().map_err(|e| format!("native: {e}"))?;
    // Hidden, its web process would idle at background priority (`keep_engine_in_foreground`).
    #[cfg(target_os = "macos")]
    if let Err(error) = platform::keep_engine_in_foreground(&window) {
        eprintln!("kimochi: {}", json!({ "check": "engine-window-foreground", "window": spec.label, "error": error }));
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window;
    Ok(ExtensionWindowAction::Created)
}

/// Closes every extension window but `keep`'s (the engine that is no longer active).
/// Returns the labels it closed.
pub fn close_extension_windows(app: &tauri::AppHandle, keep: Option<&str>) -> Vec<String> {
    let mut closed = Vec::new();
    for id in extensions::IDS {
        if Some(*id) == keep {
            continue;
        }
        let label = extensions::window_label(id);
        if let Some(window) = app.get_webview_window(&label) {
            if window.destroy().is_ok() {
                closed.push(label);
            }
        }
    }
    closed
}

/// The stored appearance and interface scale, for `panel.html`'s first frame: what it would
/// otherwise take from the last values a window cached, which a change made elsewhere (another
/// device through Sync, an edit to the store) leaves stale for one launch.
fn appearance_prelude(settings: &Settings) -> String {
    let read = |key: &str| settings.get(key).ok().flatten().filter(Value::is_string).unwrap_or(Value::Null);
    format!(
        ";(function(){{try{{window.__kimochiAppearance={{appearance:{},interfaceScale:{}}};}}catch(e){{}}}})();
",
        read("appearance"),
        read("interfaceScale")
    )
}

/// A panel's window colour for `theme`: `--color-background` of the slate scale.
fn theme_background(theme: Option<tauri::Theme>) -> tauri::window::Color {
    match theme {
        Some(tauri::Theme::Light) => tauri::window::Color(0xff, 0xff, 0xff, 0xff),
        _ => tauri::window::Color(0x11, 0x11, 0x13, 0xff),
    }
}

/// Builds the panels marked `eager`. For `setup` only, which runs before the event loop and
/// outside any command or callback.
pub fn create_eager(app: &tauri::AppHandle, settings: &Arc<Settings>) -> Result<(), String> {
    // Tray/menu exits need not send CloseRequested to any window.
    let store = settings.clone();
    app.plugin(
        tauri::plugin::Builder::<tauri::Wry>::new("panel-bounds")
            .on_event(move |_, event| {
                if matches!(event, tauri::RunEvent::Exit) {
                    let mut pending = PENDING_BOUNDS.lock().unwrap();
                    for entry in pending.drain(..) {
                        persist_bounds(&store, entry.label, entry.rect);
                    }
                }
            })
            .build(),
    )
    .map_err(|e| e.to_string())?;
    let turn = MainTurn(());
    for spec in PANELS.iter().filter(|spec| spec.eager) {
        ensure(&turn, app, settings, spec.label)?;
    }
    Ok(())
}

/// Returns the window, creating it on first use. Panels are hidden when created;
/// `show` is a separate action, matching Electron's create-then-sync flow. Creation needs a
/// `MainTurn`; see there for why.
fn ensure(
    _turn: &MainTurn,
    app: &tauri::AppHandle,
    settings: &Arc<Settings>,
    label: &str,
) -> Result<WebviewWindow, String> {
    if let Some(window) = app.get_webview_window(label) {
        return Ok(window);
    }
    let spec = spec(label).ok_or_else(|| format!("invalid: unknown panel {label:?}"))?;
    let bounds = saved_bounds(settings, spec);
    let pinned = pinned_default(settings, spec);
    // Deliberately never sets a data store identifier: every webview must share one
    // WKWebsiteDataStore so `tauri://localhost` resolves to the same IndexedDB in
    // every window. A per-window store would silently split the Yomitan dictionary
    // database between the overlay's backend and the settings window.
    let mut builder = tauri::WebviewWindowBuilder::new(app, spec.label, tauri::WebviewUrl::App(spec.url.into()))
        .title(spec.title)
        .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
        .inner_size(spec.width, spec.height)
        .min_inner_size(spec.min_width, spec.min_height)
        .decorations(spec.decorated)
        .background_color(theme_background(None))
        // Deliver the activating click to the WKWebView too, including the header
        // mousedown that starts a native window drag.
        .accept_first_mouse(true)
        .resizable(spec.resizable)
        .maximizable(spec.resizable)
        .always_on_top(pinned)
        .visible(false)
        .initialization_script_for_all_frames(platform::platform_prelude())
        .initialization_script(appearance_prelude(settings));
    #[cfg(target_os = "linux")]
    if matches!(spec.label, "crop-host" | "controller-host") {
        if !crate::platform::gnome::eligible_popup_session() {
            return Err("GNOME crop host requires supported GNOME Wayland".into());
        }
        builder = builder.transparent(true).background_color(tauri::window::Color(0, 0, 0, 0)).skip_taskbar(true);
    }
    if spec.label == "dictionary" {
        // The engines' settings pages take dropped dictionary files and reorder their lists by
        // dragging. Tauri's drag-and-drop handler swallows every drag in the webview (nothing
        // here listens to its events), so the pages never saw one.
        builder = builder.disable_drag_drop_handler();
    }
    if !spec.init_assets.is_empty() {
        // Read now, not at app start: a panel built after an engine switch must say so.
        let engine = extensions::dictionary_engine(settings);
        builder = builder.initialization_script_for_all_frames(label_prelude(spec.label, &engine));
        for asset in spec.init_assets {
            if let Some(script) = extensions::init_script(app, spec.label, asset)? {
                builder = builder.initialization_script_for_all_frames(script);
            }
        }
    }
    let _ = native_log::take_window_error();
    let window = builder.build().map_err(|e| format!("native: {e}"))?;
    // `build` answers Ok for a window the runtime could not create (native_log.rs), and what
    // follows would fail with "the underlying handle is not available", without the reason.
    if window.is_visible().is_err() {
        let reason = native_log::take_window_error().unwrap_or_else(|| "the window was not created".into());
        return Err(format!("native: {reason}"));
    }
    // The ground of the theme the page will draw, so the window is never a different colour before
    // its first frame (the slate background of kit/tokens.css; `NATIVE_BACKGROUND` in
    // kit/appearance-state.ts sets the same once the page runs). The appearance is already applied
    // to the app (`apply_appearance`), so the window's theme is the one the page resolves.
    #[cfg(target_os = "linux")]
    let opaque = !matches!(spec.label, "crop-host" | "controller-host");
    #[cfg(not(target_os = "linux"))]
    let opaque = true;
    #[cfg(target_os = "linux")]
    let theme = crate::platform::appearance::current();
    #[cfg(not(target_os = "linux"))]
    let theme = window.theme().ok();
    if opaque {
        let _ = window.set_background_color(Some(theme_background(theme)));
    }
    // Only what is drawn over the source is kept out of captures (the same mechanism as
    // Electron's setContentProtection): the Linux crop and controller hosts here, and the OCR
    // overlay, the pop-ups and the hidden engine windows where they are built. Kimochi's
    // ordinary windows can be screenshotted and recorded, so a reader can show what they see
    // when reporting a problem; text one of them covers is hidden by `cover` instead.
    let protected =
        matches!(spec.label, "controller-host" | "crop-host") && crate::settings::exclude_from_capture(settings);
    let _ = window.set_content_protected(protected);
    #[cfg(target_os = "windows")]
    let _ = platform::ignore_key_menu(&window);
    platform::desktop_place(&window, bounds)?;
    attach_events(app, settings, &window, spec);
    Ok(window)
}

fn attach_events(app: &tauri::AppHandle, settings: &Arc<Settings>, window: &WebviewWindow, spec: &'static PanelSpec) {
    let handle = app.clone();
    let store = settings.clone();
    let owned = window.clone();
    crate::gamepad::panel_focus(spec.label, window.is_focused().unwrap_or(false));
    // Where each of Kimochi's windows is, kept current from its own events, so whether one
    // covers the scanned text is a comparison of cached rectangles (`cover`).
    crate::cover::note(window);
    window.on_window_event(move |event| match event {
        tauri::WindowEvent::Focused(focused) => {
            crate::gamepad::panel_focus(spec.label, *focused);
            crate::cover::note(&owned);
            crate::debug_report::trace(
                &handle,
                json!({
                    "check": "window-focus",
                    "window": spec.label,
                    "focused": *focused,
                    "minimized": owned.is_minimized().ok(),
                }),
            );
            #[cfg(target_os = "linux")]
            platform::gamescope::control_focus(&owned, *focused);
        }
        tauri::WindowEvent::Destroyed => {
            crate::gamepad::panel_focus(spec.label, false);
            crate::cover::note_gone(spec.label);
            #[cfg(target_os = "linux")]
            platform::gamescope::control_focus(&owned, false);
        }
        tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
            if let Some(rect) = restorable_bounds(&owned) {
                defer_bounds(&store, spec.label, rect);
            }
            if owned.is_minimized().unwrap_or(false) {
                crate::gamepad::panel_focus(spec.label, false);
            }
            crate::cover::note(&owned);
        }
        tauri::WindowEvent::CloseRequested { api, .. } if spec.label == MAIN => {
            crate::gamepad::panel_focus(spec.label, false);
            // The main window is the app: closing it quits, like any single-window Mac app.
            api.prevent_close();
            save_bounds(&store, &owned, spec);
            handle.exit(0);
        }
        tauri::WindowEvent::CloseRequested { api, .. } => {
            crate::gamepad::panel_focus(spec.label, false);
            // Closing hides; only the main window quits. Reopening restores native bounds.
            api.prevent_close();
            save_bounds(&store, &owned, spec);
            // A hidden Settings window can no longer finish recording a shortcut.
            crate::hotkeys::resume(&handle, &store);
            crate::cover::note_gone(spec.label);
            if destroyed_on_close(spec.label) {
                let _ = owned.destroy();
            } else {
                #[cfg(target_os = "linux")]
                let _ = platform::gamescope::hide(&owned);
                #[cfg(not(target_os = "linux"))]
                let _ = owned.hide();
            }
            let _ = handle.emit("panel:closed", json!({ "label": spec.label }));
        }
        _ => {}
    });
}

fn restorable_bounds(window: &WebviewWindow) -> Option<Rect> {
    if window.label() == MAIN && crate::compact::active() {
        return None;
    }
    // A maximized window keeps the bounds it had before: they are what restoring brings back.
    if window.is_minimized().unwrap_or(false) || window.is_maximized().unwrap_or(false) {
        return None;
    }
    platform::desktop_bounds(window).ok()
}

struct PendingBounds {
    label: &'static str,
    rect: Rect,
    deadline: Instant,
}

// One sleeper per moving window. Serialize its write with close/exit so an older
// rectangle can never land after the final one. Never query a window under this lock.
static PENDING_BOUNDS: Mutex<Vec<PendingBounds>> = Mutex::new(Vec::new());

fn defer_bounds(settings: &Arc<Settings>, label: &'static str, rect: Rect) {
    let mut pending = PENDING_BOUNDS.lock().unwrap();
    let deadline = Instant::now() + Duration::from_millis(300);
    if let Some(entry) = pending.iter_mut().find(|entry| entry.label == label) {
        entry.rect = rect;
        entry.deadline = deadline;
        return;
    }
    pending.push(PendingBounds { label, rect, deadline });
    let store = settings.clone();
    tauri::async_runtime::spawn(async move {
        let mut wake = deadline;
        loop {
            tokio::time::sleep_until(wake.into()).await;
            let mut pending = PENDING_BOUNDS.lock().unwrap();
            let Some(index) = pending.iter().position(|entry| entry.label == label) else { return };
            wake = pending[index].deadline;
            if Instant::now() >= wake {
                persist_bounds(&store, label, pending.swap_remove(index).rect);
                return;
            }
        }
    });
}

fn save_bounds(settings: &Arc<Settings>, window: &WebviewWindow, spec: &PanelSpec) {
    let current = restorable_bounds(window);
    let mut pending = PENDING_BOUNDS.lock().unwrap();
    let last = pending.iter().position(|entry| entry.label == spec.label).map(|i| pending.swap_remove(i).rect);
    if let Some(rect) = current.or(last) {
        persist_bounds(settings, spec.label, rect);
    }
}

fn persist_bounds(settings: &Settings, label: &str, rect: Rect) {
    let path = ["nativeWindowBounds", label];
    let value = json!({"x": rect.x, "y": rect.y, "width": rect.width, "height": rect.height});
    if settings.get_path(&path).ok().flatten().as_ref() != Some(&value) {
        let _ = settings.set_path(&path, value);
    }
}

pub fn info(window: &WebviewWindow) -> Result<Value, String> {
    let pinned = crate::platform::always_on_top(window)?;
    #[cfg(target_os = "linux")]
    let pinned = platform::gnome::pinned(window).unwrap_or(pinned);
    Ok(json!({
        "label": window.label(),
        "native": platform::inspect(window)?,
        "bounds": platform::desktop_bounds(window)?,
        "scale": window.scale_factor().map_err(|e| e.to_string())?,
        "pinned": pinned,
        "focused": window.is_focused().map_err(|e| e.to_string())?,
        "resizable": window.is_resizable().map_err(|e| e.to_string())?,
        "maximized": window.is_maximized().unwrap_or(false),
        "visible": window.is_visible().map_err(|e| e.to_string())?,
    }))
}

/// Applies a window action, creating the panel first if it is not built yet.
pub fn act(
    turn: &MainTurn,
    app: &tauri::AppHandle,
    settings: &Arc<Settings>,
    label: &str,
    action: &str,
    rect: Option<Rect>,
) -> Result<Value, String> {
    let existed = app.get_webview_window(label).is_some();
    let window = ensure(turn, app, settings, label)?;
    apply(app, settings, &window, existed, label, action, rect)
}

/// Applies a window action to a panel that must already exist, and never creates one. For
/// synchronous commands and event callbacks that address an eager window (the main window
/// is built in `setup` and is never destroyed: closing it quits).
pub fn act_existing(
    app: &tauri::AppHandle,
    settings: &Arc<Settings>,
    label: &str,
    action: &str,
    rect: Option<Rect>,
) -> Result<Value, String> {
    let window = app.get_webview_window(label).ok_or_else(|| format!("native: {label} window is not open yet"))?;
    apply(app, settings, &window, true, label, action, rect)
}

fn apply(
    app: &tauri::AppHandle,
    settings: &Arc<Settings>,
    window: &WebviewWindow,
    existed: bool,
    label: &str,
    action: &str,
    rect: Option<Rect>,
) -> Result<Value, String> {
    let native_err = |e: tauri::Error| format!("native: {e}");
    if action == "hide" && destroyed_on_close(label) {
        if let Some(spec) = spec(label) {
            save_bounds(settings, window, spec);
        }
        crate::gamepad::panel_focus(label, false);
        crate::cover::note_gone(label);
        window.destroy().map_err(native_err)?;
        let _ = app.emit("panel:state", json!({ "label": label, "visible": false }));
        return Ok(json!({ "label": label, "visible": false, "destroyed": true }));
    }
    match action {
        "mini" | "expand" if label == MAIN => {
            crate::compact::set(window, action == "mini")?;
            crate::tray::sync_mini(app);
        }
        "pin" | "unpin" if label == MAIN && crate::compact::active() => {}
        #[cfg(target_os = "linux")]
        "hide" if platform::gamescope::handles(window) => platform::gamescope::hide(window)?,
        #[cfg(target_os = "linux")]
        "show" | "show_inactive" if platform::gamescope::handles(window) => platform::gamescope::show(window)?,
        "show" => {
            if spec(label).is_some_and(|s| s.centred) && !window.is_visible().unwrap_or(false) {
                place_on_main_display(app, window, existed, label)?;
            }
            window.show().map_err(native_err)?;
            window.set_focus().map_err(native_err)?;
            // KDE Wayland: `set_focus` asks without an activation token, and KWin refuses it.
            #[cfg(target_os = "linux")]
            platform::kwin::activate_own(window.title().unwrap_or_default());
        }
        // Passive updates must never steal focus from the source application.
        "show_inactive" => window.show().map_err(native_err)?,
        "hide" => window.hide().map_err(native_err)?,
        #[cfg(target_os = "linux")]
        "drag" if platform::gamescope::handles(window) => {}
        "drag" => window.start_dragging().map_err(native_err)?,
        "place" => {
            let rect = rect.ok_or("invalid: place requires bounds")?;
            platform::desktop_place(window, platform::clamp_to_visible(rect))?;
            // Reassert the flag: programmatic placement has been observed to turn
            // resizing back on for windows that must stay fixed.
            let resizable = spec(label).is_some_and(|s| s.resizable);
            window.set_resizable(resizable).map_err(native_err)?;
            save_bounds(settings, window, spec(label).unwrap());
        }
        #[cfg(target_os = "linux")]
        "minimize" if platform::gamescope::handles(window) => platform::gamescope::hide(window)?,
        "minimize" => window.minimize().map_err(native_err)?,
        // The title bar's maximize button: maximized, or back to the size it had. Not in Gaming
        // Mode (its windows fill the screen) nor for Mini mode or the fixed-size panels.
        #[cfg(target_os = "linux")]
        "maximize" if platform::gamescope::handles(window) => {}
        "maximize" if label == MAIN && crate::compact::active() => {}
        "maximize" if !window.is_resizable().unwrap_or(false) => {}
        "maximize" => {
            let was = window.is_maximized().map_err(native_err)?;
            if was {
                window.unmaximize().map_err(native_err)?;
            } else {
                window.maximize().map_err(native_err)?;
            }
            MAXIMIZE_ASKED.lock().unwrap_or_else(|p| p.into_inner()).replace((label.to_owned(), !was));
        }
        "restore" => {
            window.unminimize().map_err(native_err)?;
            window.show().map_err(native_err)?;
        }
        "pin" | "unpin" => {
            let pinned = action == "pin";
            if label == MAIN {
                crate::compact::pinned_by_hand(window);
            }
            #[cfg(target_os = "linux")]
            let gnome = platform::gnome::desktop_popup() && platform::gnome::pin_supported(label);
            #[cfg(not(target_os = "linux"))]
            let gnome = false;
            #[cfg(target_os = "linux")]
            if gnome {
                platform::gnome::pin(window, pinned)?;
            }
            if !gnome {
                window.set_always_on_top(pinned).map_err(native_err)?;
            }
            settings.set(&format!("nativeWindowPinned.{label}"), json!(pinned))?;
        }
        "inspect" => {}
        _ => return Err(format!("invalid: unknown window action {action:?}")),
    }
    #[cfg(target_os = "linux")]
    if platform::gnome::panel_pins()
        && matches!(action, "show" | "show_inactive" | "restore")
        && platform::gnome::pin_supported(label)
    {
        platform::gnome::pin(
            window,
            label == MAIN && crate::compact::active() || pinned_default(settings, spec(label).unwrap()),
        )?;
    }
    if matches!(action, "hide" | "minimize") {
        crate::gamepad::panel_focus(label, false);
        crate::cover::note_gone(label);
    } else if action != "inspect" {
        crate::cover::note(window);
    }
    let mut state = info(window)?;
    if label == MAIN {
        state["mini"] = json!(crate::compact::active());
    }
    #[cfg(target_os = "linux")]
    if platform::gamescope::handles(window) {
        state["visible"] = json!(platform::gamescope::is_visible(window));
    }
    // A compositor maximizes a moment later (Wayland): report what was asked for, as for the pin.
    if action == "maximize" {
        if let Some((asked_label, maximized)) = MAXIMIZE_ASKED.lock().unwrap_or_else(|p| p.into_inner()).take() {
            if asked_label == label {
                state["maximized"] = json!(maximized);
            }
        }
    }
    // `is_always_on_top` reads back the old level until AppKit has applied the new one, so
    // report what was asked for; otherwise the pin button shows the previous state.
    if action == "pin" || action == "unpin" {
        state["pinned"] = json!(action == "pin" || label == MAIN && crate::compact::active());
    }
    if action != "inspect" {
        let _ = app.emit(
            "panel:state",
            json!({
                "label": label,
                "visible": state["visible"],
                "pinned": state["pinned"],
                "bounds": state["bounds"],
                "maximized": state["maximized"],
                "mini": state["mini"],
            }),
        );
    }
    Ok(state)
}

/// The main window (the Log with its Controller sidebar).
pub const MAIN: &str = "log";

/// The state the last `maximize` asked for, reported back before the compositor has applied it.
static MAXIMIZE_ASKED: std::sync::Mutex<Option<(String, bool)>> = std::sync::Mutex::new(None);
#[cfg(test)]
const DICTIONARY: &str = "dictionary";

/// Centres a `centred` panel (the dictionary settings, onboarding) on the display the main
/// window is on, or the display under the cursor when it is hidden, clamped to its work
/// area. A window resized this session keeps its size and a new
/// one starts at the spec size, not a frame restored from an older build.
fn place_on_main_display(
    app: &tauri::AppHandle,
    window: &WebviewWindow,
    existed: bool,
    label: &str,
) -> Result<(), String> {
    let spec = spec(label).ok_or("invalid: unknown panel spec")?;
    let (width, height) = match platform::desktop_bounds(window) {
        Ok(current) if existed => (current.width, current.height),
        _ => (spec.width, spec.height),
    };
    let displays = platform::desktop_display_infos();
    let (x, y) = app
        .get_webview_window(MAIN)
        .filter(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false))
        .and_then(|w| platform::desktop_bounds(&w).ok())
        .map(|r| (r.x + r.width / 2., r.y + r.height / 2.))
        .or_else(|| platform::desktop_cursor().map(|p| (p.x, p.y)))
        .unwrap_or((0., 0.));
    let Some(area) = work_area_at(&displays, x, y) else {
        return Ok(());
    };
    platform::desktop_place(window, centred(width, height, area))
}

/// The work area of the display containing a desktop point (top-left points), or the
/// nearest display when the point is in a gap between them.
fn work_area_at(displays: &[platform::DisplayInfo], x: f64, y: f64) -> Option<Rect> {
    let distance = |r: &Rect| {
        let dx = (r.x - x).max(0.).max(x - (r.x + r.width));
        let dy = (r.y - y).max(0.).max(y - (r.y + r.height));
        dx * dx + dy * dy
    };
    displays
        .iter()
        .min_by(|a, b| distance(&a.bounds).partial_cmp(&distance(&b.bounds)).unwrap_or(std::cmp::Ordering::Equal))
        .map(|d| d.work_area)
}

fn centred(width: f64, height: f64, area: Rect) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: (area.x + (area.width - width) / 2.).round(),
        y: (area.y + (area.height - height) / 2.).round(),
        width,
        height,
    }
}

/// A fixed-size panel grows to fit its rows.
fn set_content_height(
    turn: &MainTurn,
    app: &tauri::AppHandle,
    settings: &Arc<Settings>,
    label: &str,
    height: f64,
) -> Result<(), String> {
    let spec = spec(label).ok_or_else(|| format!("invalid: unknown panel {label:?}"))?;
    if spec.resizable || !height.is_finite() {
        return Ok(());
    }
    let window = ensure(turn, app, settings, label)?;
    let current = platform::desktop_bounds(&window)?;
    let next =
        platform::clamp_to_visible(Rect { width: spec.width, height: height.max(spec.min_height).ceil(), ..current });
    if (next.width - current.width).abs() > 0.5
        || (next.height - current.height).abs() > 0.5
        || (next.y - current.y).abs() > 0.5
    {
        platform::desktop_place(&window, next)?;
    }
    Ok(())
}

/// Pull every open panel back onto a live display. Called when the display layout
/// changes, so unplugging a monitor cannot leave a window unreachable.
pub fn recover_bounds(app: &tauri::AppHandle, settings: &Arc<Settings>) {
    for spec in PANELS {
        let Some(window) = app.get_webview_window(spec.label) else {
            continue;
        };
        if window.is_minimized().unwrap_or(false) {
            continue;
        }
        if let Ok(rect) = platform::desktop_bounds(&window) {
            let clamped = platform::clamp_to_visible(rect);
            if (clamped.x - rect.x).abs() > 0.5 || (clamped.y - rect.y).abs() > 0.5 {
                let _ = platform::desktop_place(&window, clamped);
                save_bounds(settings, &window, spec);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extension_window_is_labelled_per_engine_and_opens_its_background_page() {
        let spec = extension_window_spec("hachidori");
        assert_eq!(spec.label, "ext-hachidori");
        assert_eq!(
            spec.url,
            format!("{}/__kimochi/ext-background.html?engine=hachidori", platform::extension_origin("hachidori"))
        );
        // Named for the host, outside the frame bands and with no popup host of its own.
        assert!(spec.prelude.contains(r#"window.__kimochiPanelLabel="ext-hachidori";"#), "{}", spec.prelude);
        assert!(spec.prelude.contains("window.__kimochiFrameBase=0;"));
        assert!(spec.prelude.contains("window.__kimochiPopupHost=null;"));
        assert!(spec.prelude.contains(r#"var e="hachidori";"#));
        assert!(spec.prelude.contains("window.__kimochiExtensionOrigins=o;"));
        assert_eq!(extension_window_spec("tenten").label, "ext-tenten");
        // Not a panel: `panel` (show, focus, place) refuses these labels.
        assert!(spec_is_absent("ext-hachidori") && spec_is_absent("ext-tenten"));
        assert_eq!(ExtensionWindowAction::Created.as_str(), "created");
        assert_eq!(ExtensionWindowAction::Kept.as_str(), "kept");
        assert_eq!(ExtensionWindowAction::Reloaded.as_str(), "reloaded");
    }

    fn spec_is_absent(label: &str) -> bool {
        spec(label).is_none() && !FRAME_BANDS.iter().any(|(l, _)| *l == label)
    }

    const AREA: Rect = Rect { x: 0., y: 25., width: 1440., height: 875. };
    #[test]
    fn a_large_panel_centres_on_its_display_and_fits_small_displays() {
        let r = centred(520., 560., AREA);
        assert_eq!((r.x, r.y), (460., 183.));
        let tiny = Rect { width: 400., height: 300., ..AREA };
        let r = centred(520., 560., tiny);
        assert_eq!((r.x, r.y, r.width, r.height), (0., 25., 400., 300.));
    }

    #[test]
    fn only_a_missing_panel_defers_to_a_later_main_thread_turn() {
        // An existing window is acted on in the caller's turn, exactly as before; only a
        // panel that has to be built waits for the callback to return.
        assert_eq!(dispatch_for(true, true), Dispatch::Inline);
        assert_eq!(dispatch_for(true, false), Dispatch::Deferred);
        // Not a panel (the overlay, or an unknown label): nothing to create, so `act`
        // answers (or errors) immediately.
        assert_eq!(dispatch_for(false, true), Dispatch::Inline);
        assert_eq!(dispatch_for(false, false), Dispatch::Inline);
    }

    #[test]
    fn ordinary_panels_start_unpinned() {
        assert!(!spec("log").unwrap().pinned);
        assert!(!spec("settings").unwrap().pinned);
        assert!(!spec("diagnostics").unwrap().pinned);
    }

    #[test]
    fn onboarding_is_destroyed_when_it_closes() {
        assert!(destroyed_on_close("welcome"));
        // The main window quits on close; the others keep their state hidden.
        for label in [MAIN, "settings", "dictionary", "diagnostics"] {
            assert!(!destroyed_on_close(label), "{label}");
        }
    }

    #[test]
    fn onboarding_opens_centred_unpinned_in_kimochi_chrome() {
        let welcome = spec("welcome").unwrap();
        assert!(!welcome.pinned, "onboarding must not cover dictionary setup windows");
        assert!(welcome.centred, "onboarding is centred when shown");
        assert!(!welcome.decorated, "onboarding draws the panel chrome");
        assert!(welcome.resizable);
        assert_eq!((welcome.width, welcome.height), (720., 620.));
        assert_eq!((welcome.min_width, welcome.min_height), (600., 520.));
        assert!(spec(DICTIONARY).unwrap().centred);
        for label in ["log", "settings", "diagnostics"] {
            assert!(!spec(label).unwrap().centred, "{label} keeps its saved place");
        }
    }

    #[test]
    fn settings_and_main_have_content_sized_defaults_and_minimums() {
        let settings = spec("settings").unwrap();
        assert_eq!((settings.width, settings.height), (1000., 760.));
        assert_eq!((settings.min_width, settings.min_height), (820., 560.));

        let main = spec(MAIN).unwrap();
        assert!(main.eager, "the main window opens at launch");
        assert!(!spec("diagnostics").unwrap().eager, "Diagnostics opens only on demand");
    }

    #[test]
    fn retired_windows_are_gone() {
        for label in ["controller", "notebook", "capture", "debug", "stream", "tray-popover"] {
            assert!(spec(label).is_none(), "{label} should be part of another window");
        }
    }

    #[test]
    fn only_the_linux_controller_host_is_fixed_size() {
        for spec in PANELS {
            let expected = !(cfg!(target_os = "linux") && spec.label == "controller-host");
            assert_eq!(spec.resizable, expected, "{} resizable", spec.label);
        }
    }

    #[test]
    fn react_panels_do_not_collide_with_yomitan_paths() {
        // Yomitan owns the dist root, so our own pages must stay under a prefix. The
        // `dictionary` window is a panel too; it loads the engine's settings page (at its
        // real path) in an iframe.
        for spec in PANELS {
            assert!(
                spec.url.starts_with("ui/") || spec.url.starts_with("app/"),
                "{} escapes its prefix: {}",
                spec.label,
                spec.url
            );
        }
    }

    #[test]
    fn panels_draw_their_own_frame_and_only_extension_hosts_get_a_shim() {
        for spec in PANELS {
            assert!(!spec.decorated, "{} should use Kimochi's own chrome", spec.label);
            // Extension settings and app-owned dictionary clients share the one backend,
            // through the Yomitan relay shim or the generic host, whichever engine is on.
            let hosts = matches!(spec.label, "dictionary" | "log" | "welcome");
            let expected: &[&str] = if hosts { &["/spike/panel-shim.js", "/spike/ext-host.js"] } else { &[] };
            assert_eq!(spec.init_assets, expected, "{}", spec.label);
        }
        assert!(spec("yomitan").is_none(), "the yomitan panel is now `dictionary`");
        assert_eq!(spec(DICTIONARY).unwrap().title, "Dictionary settings");
    }

    #[test]
    fn frame_bands_name_the_dictionary_window_and_leave_the_overlay_at_zero() {
        assert_eq!(frame_base("log"), 1000);
        assert_eq!(frame_base("dictionary"), 2000);
        assert_eq!(frame_base("popup-host"), 3000);
        assert_eq!(frame_base("yomitan"), 0);
        // The overlay hosts the backend with its own zero-based numbering.
        assert_eq!(frame_base("overlay"), 0);
        assert!(FRAME_BANDS.iter().all(|(l, _)| *l != "overlay"));
    }

    #[test]
    fn the_label_prelude_carries_identity_engine_and_origins() {
        let log = label_prelude("log", "hachidori");
        assert!(log.contains("window.__kimochiPanelLabel=\"log\";"));
        assert!(log.contains("window.__kimochiFrameBase=1000;"));
        assert!(log.contains("window.__kimochiPopupHost=\"popup-host\";"));
        assert!(log.contains("window.__kimochiFrameBands={\"dictionary\":2000,\"log\":1000,\"popup-host\":3000};"));
        assert!(log.contains("var e=\"hachidori\";"));
        assert!(log.contains("window.__kimochiExtensionOrigins=o;"));
        let overlay = label_prelude("overlay", "yomitan");
        assert!(overlay.contains("window.__kimochiPanelLabel=\"overlay\";"));
        assert!(overlay.contains("window.__kimochiFrameBase=0;"));
        assert!(overlay.contains("window.__kimochiPopupHost=null;"));
        assert!(overlay.contains("var e=\"yomitan\";"));
    }
}
