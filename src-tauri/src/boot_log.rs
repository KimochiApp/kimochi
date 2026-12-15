//! Read the Log files together, on demand. Nothing survives a reload or an account
//! switch. Setup-time prefetch could precede onboarding, Sync or a same-account edit.
//! Like plugin-fs, transfer bytes directly to avoid escaping and parsing a second
//! copy of a potentially multi-megabyte transcript.
use serde_json::{json, Value};
use std::path::Path;
use tauri::Manager;

/// Resolves the active session id from `sessions.json` using the same fallback rules as
/// `frontend/texthooker/core/sessions.ts`: if `activeId` is missing from `sessions`, fall back to
/// `sessions[0].id`. Rejects unsafe path segments.
fn resolve_active_session(sessions_text: &str) -> Option<String> {
    let parsed: Value = serde_json::from_str(sessions_text).ok()?;
    if parsed.get("version").and_then(Value::as_u64) != Some(1) {
        return None;
    }
    let sessions = parsed.get("sessions")?.as_array()?;
    if sessions.is_empty() {
        return None;
    }
    let candidate = parsed.get("activeId").and_then(Value::as_str);
    let chosen = candidate
        .filter(|id| sessions.iter().any(|s| s.get("id").and_then(Value::as_str) == Some(*id)))
        .or_else(|| sessions.first().and_then(|s| s.get("id")).and_then(Value::as_str))?;
    crate::sync_core::safe_segment(chosen).then(|| chosen.to_string())
}

// Return an error for anything other than absence. The caller can then use the
// existing plugin-fs path, including its permission and migration handling.
fn read(dir: &Path, relative: &str) -> Result<Option<Vec<u8>>, String> {
    let path = dir.join(relative);
    let resolved = match path.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !resolved.starts_with(dir) || !resolved.is_file() {
        return Err("invalid Log file".into());
    }
    std::fs::read(resolved).map(Some).map_err(|e| e.to_string())
}

fn bundle(local: &Path, key: Option<&str>) -> Result<Vec<u8>, String> {
    let dir = crate::profile::profile_dir(local, key).canonicalize().map_err(|e| e.to_string())?;
    if !dir.starts_with(local.canonicalize().map_err(|e| e.to_string())?) {
        return Err("invalid profile directory".into());
    }
    let manifest = read(&dir, "sessions.json")?.ok_or("no manifest")?;
    let id = resolve_active_session(std::str::from_utf8(&manifest).map_err(|e| e.to_string())?)
        .ok_or("invalid session manifest")?;
    let files = [
        Some(manifest),
        read(&dir, &format!("sessions/{id}/lines.json"))?,
        read(&dir, &format!("sessions/{id}/notebook.json"))?,
        read(&dir, "presets.json")?,
        read(&dir, "stats.json")?,
    ];
    let lengths = files.each_ref().map(|file| file.as_ref().map(Vec::len));
    let header = json!({"profileRoot":crate::profile::profile_root(key), "activeSessionId":id, "lengths":lengths});
    let mut bytes = header.to_string().into_bytes();
    bytes.reserve(1 + lengths.into_iter().flatten().sum::<usize>());
    bytes.push(b'\n');
    for file in files.into_iter().flatten() {
        bytes.extend(file);
    }
    Ok(bytes)
}

#[tauri::command]
pub async fn boot_log_bundle(window: tauri::WebviewWindow) -> Result<tauri::ipc::Response, String> {
    if window.label() != crate::panels::MAIN {
        return Err("Log window required".into());
    }
    let local = window.app_handle().path().app_local_data_dir().map_err(|e| e.to_string())?;
    let key = crate::account::active_key();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = bundle(&local, key.as_deref())?;
        if crate::account::active_key() != key {
            return Err("active profile changed".into());
        }
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("kimochi-boot-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolves_active_or_first_session_and_rejects_traversal() {
        let valid = r#"{"version":1,"activeId":"s2","sessions":[{"id":"s1"},{"id":"s2"}]}"#;
        assert_eq!(resolve_active_session(valid).as_deref(), Some("s2"));

        let stale = r#"{"version":1,"activeId":"missing","sessions":[{"id":"s1"}]}"#;
        assert_eq!(resolve_active_session(stale).as_deref(), Some("s1"));

        let traversal = r#"{"version":1,"activeId":"../evil","sessions":[{"id":"../evil"}]}"#;
        assert_eq!(resolve_active_session(traversal), None);
    }

    #[test]
    fn named_profile_reads_current_files_and_counts_utf8_bytes() {
        let local = temp_dir("named");
        let dir = crate::profile::profile_dir(&local, Some("p1"));
        std::fs::create_dir_all(dir.join("sessions/s1")).unwrap();
        let manifest = r#"{"version":1,"activeId":"s1","sessions":[{"id":"s1"}]}"#;
        std::fs::write(dir.join("sessions.json"), manifest).unwrap();
        let lines = dir.join("sessions/s1/lines.json");
        for text in ["猫".repeat(50000), "更新".to_owned()] {
            std::fs::write(&lines, &text).unwrap();
            let data = bundle(&local, Some("p1")).unwrap();
            let (header, body) = std::str::from_utf8(&data).unwrap().split_once('\n').unwrap();
            let header: Value = serde_json::from_str(header).unwrap();
            assert_eq!(header["profileRoot"], "profiles/p1");
            assert_eq!(header["activeSessionId"], "s1");
            assert_eq!(header["lengths"], json!([manifest.len(), text.len(), null, null, null]));
            assert_eq!(body, format!("{manifest}{text}"));
        }
        assert!(bundle(&local, None).is_err());
        let _ = std::fs::remove_dir_all(local);
    }

    #[test]
    fn invalid_manifest_and_unreadable_files_fall_back() {
        let dir = temp_dir("invalid");
        std::fs::write(dir.join("sessions.json"), [0xff, 0xfe]).unwrap();
        assert!(bundle(&dir, None).is_err());
        std::fs::create_dir(dir.join("stats.json")).unwrap();
        assert!(read(&dir.canonicalize().unwrap(), "stats.json").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
