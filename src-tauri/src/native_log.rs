//! Kimochi's one `log` logger: what the libraries it is built on report only through `log`, kept
//! in the diagnostics log. A process has a single logger, so every library shares this one.
//!
//! - **The window runtime** (`tauri_runtime_wry`). `WebviewWindowBuilder::build` answers `Ok` even
//!   when the window or its WebView could not be created: the reason goes to `log` and nowhere
//!   else, and the first call that needs the window then fails with "the underlying handle is not
//!   available" (#527). [`take_window_error`] hands the reason to whoever built the window.
//! - **gilrs** reports a controller it cannot read (Windows.Gaming.Input's id or reading failing)
//!   only here, then skips it: without this a pad that is listed but never presses leaves nothing
//!   behind.
use serde_json::{json, Value};
use std::sync::Mutex;

static WINDOW_ERROR: Mutex<Option<String>> = Mutex::new(None);

struct NativeLog;

impl log::Log for NativeLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn && source(metadata.target()).is_some()
    }
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let Some(value) = entry(record.level(), record.target(), &message) else { return };
        if source(record.target()) == Some(Source::Windows) {
            *WINDOW_ERROR.lock().unwrap_or_else(|p| p.into_inner()) = Some(message);
        }
        crate::debug_report::record_now(value);
    }
    fn flush(&self) {}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Source {
    Gamepad,
    Windows,
}

fn source(target: &str) -> Option<Source> {
    match target.split("::").next().unwrap_or_default() {
        "tauri_runtime_wry" => Some(Source::Windows),
        name if name.starts_with("gilrs") => Some(Source::Gamepad),
        _ => None,
    }
}

/// The diagnostics record for a library's message; `None` for one Kimochi has no use for. Of the
/// window runtime's, only a window or WebView that could not be created: the others are routine,
/// and may name the address a page was sent to.
fn entry(level: log::Level, target: &str, message: &str) -> Option<Value> {
    let check = match source(target)? {
        Source::Gamepad => "gamepad-backend",
        Source::Windows if creation_failed(message) => "window-backend",
        Source::Windows => return None,
    };
    Some(json!({ "check": check, "level": level.as_str(), "target": target, "message": message }))
}

/// `tauri_runtime::Error`'s `CreateWebview`, `CreateWindow` and `WebviewRuntimeNotInstalled`. The
/// runtime also logs tao's own error ("Error creating window: ...") just before `CreateWindow`.
fn creation_failed(message: &str) -> bool {
    [
        "failed to create webview",
        "failed to create window",
        "Error creating window",
        "Could not find the webview runtime",
    ]
    .iter()
    .any(|start| message.starts_with(start))
}

/// Call once, before any window is built.
pub fn install() {
    static LOGGER: NativeLog = NativeLog;
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

/// Why the runtime last failed to create a window, once.
pub fn take_window_error() -> Option<String> {
    WINDOW_ERROR.lock().unwrap_or_else(|p| p.into_inner()).take()
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Level;

    #[test]
    fn keeps_the_reason_a_window_could_not_be_created() {
        // The runtime's own error text, so a Tauri update that rewords it fails here.
        use tauri_runtime::Error::{CreateWebview, CreateWindow, WebviewRuntimeNotInstalled};
        let own = [CreateWebview("denied".into()), CreateWindow, WebviewRuntimeNotInstalled].map(|e| e.to_string());
        for message in own.into_iter().chain(["Error creating window: Os(5)".to_string()]) {
            let value = entry(Level::Error, "tauri_runtime_wry", &message).expect(&message);
            assert_eq!(value["check"], "window-backend");
            assert_eq!(value["message"], message);
        }
    }

    #[test]
    fn leaves_out_the_runtimes_other_messages_and_other_libraries() {
        let navigation = "failed to navigate to url https://example.com/?token=1: gone";
        assert_eq!(entry(Level::Error, "tauri_runtime_wry", navigation), None);
        assert_eq!(entry(Level::Error, "reqwest::connect", "failed to create window"), None);
    }

    #[test]
    fn still_forwards_the_gamepad_library() {
        let value = entry(Level::Warn, "gilrs_core::platform", "no id").unwrap();
        assert_eq!(value["check"], "gamepad-backend");
        assert_eq!(value["level"], "WARN");
    }
}
