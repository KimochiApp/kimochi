//! Kimochi's own windows on Hyprland: no compositor title bar over Kimochi's, and the tile / float
//! toggle that bar carried.
//!
//! Omarchy's floating workspaces give every floating window a title bar of the compositor's
//! (`omarchy-hyprland-titlebars`, a hyprbars plugin): icon, minimize, maximize, tile and close.
//! Kimochi draws its own, so a floating Kimochi window had two. The plugin decides by window rule
//! alone (it reads xdg-decoration only for a window whose rule says `"csd"`), so no client-side
//! hint opts out: Kimochi adds the plugin's own rule, `hyprbars:no_bar`, for its windows, at
//! runtime only. Nothing is written to the config, and a config reload (which drops runtime rules)
//! gets it again (`hyprland_binds::watch_reloads`). The plugin's bar also tiled the window, so the
//! title bar offers that itself on Hyprland (`floating`, `toggle_floating`).
use serde::Deserialize;

/// The rule's name: adding it again (each launch, each reload) replaces it instead of stacking.
const RULE: &str = "kimochi-no-titlebar";

/// Kimochi's Wayland app id: the binary's name in a build, the identifier in a Flatpak.
const CLASSES: &str = r"^(kimochi|Kimochi|dev\.kimochi\.app)$";

/// The rule, added only where the titlebar plugin is loaded: Hyprland refuses a rule whose field
/// no plugin registered ("unknown field 'hyprbars:no_bar'").
fn rule() -> String {
    format!(
        "eval if hl.plugin and hl.plugin.hyprbars then hl.window_rule({{ name = \"{RULE}\", match = {{ class = \"{}\" }}, [\"hyprbars:no_bar\"] = true }}) end",
        CLASSES.replace('\\', "\\\\")
    )
}

/// Keep the compositor's title bar off Kimochi's windows, now and after every config reload. On a
/// thread: Hyprland can take a while to answer while windows come and go.
pub fn hide_titlebars() {
    if !super::hyprland::ipc_available() {
        return;
    }
    std::thread::spawn(|| {
        apply();
        super::hyprland_binds::watch_reloads();
    });
}

/// Add the rule (again). A `hyprland.conf` config has no `eval` and no Lua plugin rules: nothing to do.
pub(super) fn apply() {
    let reply = super::hyprland::ipc_request_patient(rule().as_bytes())
        .map(|reply| String::from_utf8_lossy(&reply).trim().to_owned());
    if reply.as_deref() != Some("ok") {
        eprintln!("Hyprland title bar rule: {reply:?}");
    }
}

#[derive(Deserialize)]
struct Client {
    address: String,
    pid: u32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    floating: bool,
    mapped: bool,
    #[serde(default, rename = "focusHistoryID")]
    focus_history: Option<i64>,
}

/// The window of Kimochi's with this title (the focused one if there are two).
fn own(title: &str) -> Option<Client> {
    let data = super::hyprland::ipc_request_patient(b"j/clients")?;
    let clients: Vec<Client> = serde_json::from_slice(&data).ok()?;
    pick(clients, crate::flatpak::own_pid(), title)
}

fn pick(clients: Vec<Client>, pid: u32, title: &str) -> Option<Client> {
    let mut mine: Vec<Client> = clients.into_iter().filter(|c| c.pid == pid && c.mapped && c.title == title).collect();
    let focused = mine.iter().position(|c| c.focus_history == Some(0)).unwrap_or(0);
    (!mine.is_empty()).then(|| mine.swap_remove(focused))
}

/// Whether this window of Kimochi's floats. `None` off Hyprland, or while Hyprland does not list it.
pub fn floating(title: &str) -> Option<bool> {
    if !super::hyprland::ipc_available() {
        return None;
    }
    own(title).map(|c| c.floating)
}

/// Tile a floating window, or float a tiled one; returns whether it floats now.
pub fn toggle_floating(title: &str) -> Result<bool, String> {
    let window = own(title).ok_or("Hyprland does not list this window")?;
    // Spelled into a command: Hyprland's addresses are hex.
    let address = window.address.trim_start_matches("0x");
    if address.is_empty() || !address.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("unexpected window address {:?}", window.address));
    }
    let reply = super::hyprland_binds::command(
        format!("dispatch togglefloating address:0x{address}"),
        format!("dispatch hl.dsp.window.float({{ action = \"toggle\", window = \"address:0x{address}\" }})"),
    );
    match reply.as_deref() {
        Some("ok") => Ok(!window.floating),
        Some(other) => Err(format!("Hyprland refused to tile the window: {other}")),
        None => Err("Hyprland's socket did not answer".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_waits_for_the_plugin_and_names_itself() {
        let rule = rule();
        assert!(rule.starts_with("eval if hl.plugin and hl.plugin.hyprbars then "));
        assert!(rule.contains("name = \"kimochi-no-titlebar\""));
        // One backslash in the Lua pattern takes two in the Lua string.
        assert!(rule.contains(r#"class = "^(kimochi|Kimochi|dev\\.kimochi\\.app)$""#));
        assert!(rule.contains(r#"["hyprbars:no_bar"] = true"#));
    }

    #[test]
    fn the_window_is_found_by_process_and_title() {
        let client = |address: &str, pid: u32, title: &str, focus: i64| {
            serde_json::from_value::<Client>(serde_json::json!({
                "address": address, "pid": pid, "title": title, "floating": true, "mapped": true, "focusHistoryID": focus
            }))
            .unwrap()
        };
        let clients = || {
            vec![
                client("0x1", 7, "Kimochi", 3),
                client("0x2", 9, "Kimochi", 0),
                client("0x3", 7, "Kimochi", 0),
                client("0x4", 7, "Settings", 1),
            ]
        };
        assert_eq!(pick(clients(), 7, "Kimochi").unwrap().address, "0x3");
        assert_eq!(pick(clients(), 7, "Settings").unwrap().address, "0x4");
        assert!(pick(clients(), 7, "Dictionary").is_none());
        assert!(pick(clients(), 8, "Kimochi").is_none());
    }
}
