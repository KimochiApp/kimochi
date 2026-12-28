//! The main window could not be created: say so before quitting. On Windows this is nearly always
//! WebView2, the system component every Kimochi window is drawn with, failing to start (#527).
//! Kimochi has no window of its own to explain it in, so it is a system message box, and the
//! diagnostics log gets the reason with what is known about this PC's WebView2.
use crate::state::Shared;
use serde_json::{json, Value};
use tauri::Manager;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cause {
    /// No WebView2 runtime for this user.
    Missing,
    /// `ERROR_INVALID_STATE`: another process has WebView2 open on Kimochi's data folder with
    /// different settings, such as a copy of Kimochi that never finished quitting.
    InUse,
    /// `E_ACCESSDENIED`: its data folder, or the runtime itself, may not be opened.
    Denied,
    /// WebView2 failed some other way.
    WebView,
    /// Not WebView2: the window itself, or something Kimochi prepares for it.
    Other,
}

impl Cause {
    fn of(error: &str) -> Self {
        if error.contains("Could not find the webview runtime") {
            return Self::Missing;
        }
        match hresult(error) {
            Some(0x8007_139F) => Self::InUse,
            Some(0x8007_0005) => Self::Denied,
            _ if error.contains("failed to create webview") => Self::WebView,
            _ => Self::Other,
        }
    }

    fn advice(self) -> &'static str {
        match self {
            Self::Missing => {
                "Microsoft Edge WebView2 Runtime is not installed for this Windows account. Install it from \
                 https://developer.microsoft.com/microsoft-edge/webview2 and start Kimochi again."
            }
            Self::InUse => {
                "Another copy of Kimochi may still be closing. Restart your PC, then start Kimochi again. \
                 If it is set to run as administrator, turn that off."
            }
            Self::Denied => {
                "Windows refused access to it. Restart your PC, and check that security software is not \
                 blocking Kimochi or Microsoft Edge WebView2."
            }
            Self::Other => "Restart your PC and try again. If that does not help, install Kimochi again.",
            Self::WebView => {
                "Restart your PC and try again. If that does not help, open Windows Settings > Apps > \
                 Installed apps, find Microsoft Edge WebView2 Runtime, choose Modify, then Repair."
            }
        }
    }
}

/// The code in a Windows error's debug text, which is all the runtime passes on:
/// `WindowsError(Error { code: HRESULT(0x8007139F), message: "..." })`.
fn hresult(error: &str) -> Option<u32> {
    let (_, rest) = error.split_once("HRESULT(0x")?;
    u32::from_str_radix(rest.split_once(')')?.0, 16).ok()
}

fn message(error: &str, log: Option<&str>) -> String {
    let cause = Cause::of(error);
    let because = match cause {
        Cause::Other => "",
        _ => ", because Microsoft Edge WebView2, the part of Windows it is drawn with, did not start",
    };
    let mut text = format!("Kimochi could not open its window{because}.\n\n{}\n\n", cause.advice());
    match hresult(error) {
        Some(code) => text.push_str(&format!("Error code: 0x{code:08X}")),
        None => text.push_str(&format!("Error: {error}")),
    }
    if let Some(log) = log {
        text.push_str(&format!("\n\nIf you report this, please include the end of this file:\n{log}"));
    }
    text
}

/// What decides whether WebView2 starts, for the log. Only names of the `WEBVIEW2_*` variables that
/// are set: each overrides what the app asks for, for every app on the PC.
fn webview(app: &tauri::AppHandle) -> Value {
    let mut overrides: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| name.to_ascii_uppercase().starts_with("WEBVIEW2_"))
        .collect();
    overrides.sort();
    let (version, version_error) = match tauri::webview_version() {
        Ok(version) => (Some(version), None),
        Err(error) => (None, Some(error.to_string())),
    };
    json!({
        "version": version,
        "versionError": version_error,
        "overrides": overrides,
        "dataFolder": app.path().app_local_data_dir().map_or_else(|e| e.to_string(), |dir| writable(&dir.join("EBWebView"))),
        "elevated": crate::elevation::self_elevated(),
    })
}

/// Whether files can be made in `folder`: `writable`, `missing` (WebView2 creates it), or the error.
fn writable(folder: &std::path::Path) -> String {
    if !folder.exists() {
        return "missing".into();
    }
    let probe = folder.join(format!("kimochi-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            "writable".into()
        }
        Err(error) => error.to_string(),
    }
}

/// Records why the main window could not be created and tells the user. Returns once they have
/// closed the message; the caller quits.
pub fn report(app: &tauri::AppHandle, service: &Shared, error: &str) {
    eprintln!("kimochi: startup failed: {error}");
    let mut value = json!({ "check": "startup-failed", "stage": "main-window", "error": error });
    if cfg!(windows) {
        value["webview"] = webview(app);
    }
    crate::record(app, service, value);
    // A release build of the runtime has already shown its own message for a missing WebView2.
    if cfg!(debug_assertions) || Cause::of(error) != Cause::Missing {
        let log = crate::path(app, "evidence.jsonl").ok();
        show(&message(error, log.as_deref().and_then(|path| path.to_str())));
    }
}

#[cfg(windows)]
fn show(text: &str) {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND};
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Kimochi"), MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
}

/// WebKit is not a component the user can repair, and a terminal or the system's log has stderr.
#[cfg(not(windows))]
fn show(_text: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn webview2_error(code: &str) -> String {
        format!(
            "native: failed to create webview: WebView2 error: WindowsError(Error {{ code: HRESULT({code}), message: \"x\" }})"
        )
    }

    #[test]
    fn reads_the_cause_from_the_runtimes_error() {
        assert_eq!(Cause::of(&webview2_error("0x8007139F")), Cause::InUse);
        assert_eq!(Cause::of(&webview2_error("0x80070005")), Cause::Denied);
        assert_eq!(Cause::of(&webview2_error("0x80004005")), Cause::WebView);
        assert_eq!(Cause::of("native: the window was not created"), Cause::Other);
        let missing = tauri_runtime::Error::WebviewRuntimeNotInstalled;
        assert_eq!(Cause::of(&format!("native: {missing}")), Cause::Missing);
    }

    #[cfg(windows)]
    #[test]
    fn finds_the_code_in_a_real_windows_error() {
        use windows::{core::Error, Win32::Foundation::E_ACCESSDENIED};
        assert_eq!(hresult(&format!("{:?}", Error::from(E_ACCESSDENIED))), Some(0x8007_0005));
    }

    #[test]
    fn the_message_has_the_code_the_advice_and_the_log() {
        let text = message(&webview2_error("0x8007139F"), Some("C:\\log\\evidence.jsonl"));
        assert!(text.contains("0x8007139F") && text.contains(Cause::InUse.advice()));
        assert!(text.contains("C:\\log\\evidence.jsonl"));
        // Without a code the whole error is the only lead.
        let window = message("native: failed to create window", None);
        assert!(window.contains("failed to create window"));
        assert!(!window.contains("WebView2"), "only blamed for its own failures");
    }

    #[test]
    fn says_whether_the_data_folder_can_be_written_and_leaves_nothing_in_it() {
        let folder = std::env::temp_dir().join(format!("kimochi-startup-failure-{}", std::process::id()));
        assert_eq!(writable(&folder), "missing");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(writable(&folder), "writable");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        // `remove_dir` refuses a folder with anything left in it.
        std::fs::remove_dir(&folder).unwrap();
    }
}
