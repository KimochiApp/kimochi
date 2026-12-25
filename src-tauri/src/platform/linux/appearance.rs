//! Kimochi's Appearance setting on Linux. A WebKitGTK page's `prefers-color-scheme` is not the
//! window's own: every webview answers dark when GTK's process-wide settings ask for a dark theme
//! (`gtk-application-prefer-dark-theme`) or name one (`gtk-theme-name` ending in `-dark`).
//!
//! Tauri's `set_theme` writes the first of these once, and tao then writes the desktop's colour
//! scheme over it each time it creates a window and each time the desktop's scheme changes. So
//! Light and Dark are held here instead: whenever either setting moves away from the choice, it is
//! put back, before WebKit's own listeners (connected later, with each webview) see it. With
//! System, tao's writes are what is wanted and nothing is held.
//!
//! GTK's settings belong to the main thread, and so does everything here except `apply`.
use std::cell::{Cell, RefCell};
use std::time::Duration;

use gtk::prelude::*;
use tauri::Theme;

thread_local! {
    /// The appearance held against the desktop's; `None` follows the desktop.
    static HELD: Cell<Option<Theme>> = const { Cell::new(None) };
    /// The dark GTK theme's name that `hold` replaced with its light one.
    static REPLACED: RefCell<Option<String>> = const { RefCell::new(None) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

/// Hold `theme` in every window from now on, or follow the desktop again (`None`).
pub fn apply(app: &tauri::AppHandle, theme: Option<Theme>) {
    // Runs at once when called on the main thread: at startup, before any window is built.
    if let Err(error) = app.run_on_main_thread(move || choose(theme)) {
        eprintln!("[kimochi] appearance: {error}");
    }
}

/// The appearance pages see now. tao's `Window::theme` is the desktop's on Linux, whatever was
/// chosen. For the main thread.
pub fn current() -> Option<Theme> {
    let settings = gtk::Settings::default()?;
    let dark = settings.is_gtk_application_prefer_dark_theme()
        || settings.gtk_theme_name().is_some_and(|name| light_name(&name).is_some());
    Some(if dark { Theme::Dark } else { Theme::Light })
}

fn choose(theme: Option<Theme>) {
    let Some(settings) = gtk::Settings::default() else { return };
    let before = HELD.replace(theme);
    if theme.is_some() {
        if !WATCHING.replace(true) {
            settings.connect_gtk_application_prefer_dark_theme_notify(hold);
            settings.connect_gtk_theme_name_notify(hold);
        }
        if theme == Some(Theme::Dark) {
            restore_name(&settings);
        }
        hold(&settings);
    } else if before.is_some() {
        // Back to the desktop's scheme, which tao only reads for its next window.
        std::thread::spawn(|| {
            let desktop = desktop_prefers_dark();
            glib::MainContext::default().invoke(move || follow(desktop));
        });
    }
}

/// Put GTK's settings back to the held appearance. Each write notifies, so this runs again and
/// finds nothing left to change.
fn hold(settings: &gtk::Settings) {
    let Some(theme) = HELD.get() else { return };
    let dark = theme == Theme::Dark;
    if settings.is_gtk_application_prefer_dark_theme() != dark {
        settings.set_gtk_application_prefer_dark_theme(dark);
    }
    if !dark {
        let name = settings.gtk_theme_name();
        if let Some((name, light)) = name.as_deref().and_then(|name| Some((name, light_name(name)?))) {
            REPLACED.set(Some(name.to_string()));
            settings.set_gtk_theme_name(Some(light));
        }
    }
}

/// Let go of the theme name `hold` replaced: the desktop's own applies again.
fn restore_name(settings: &gtk::Settings) {
    if REPLACED.take().is_some() {
        settings.reset_property("gtk-theme-name");
    }
}

fn follow(desktop: Option<bool>) {
    // Light or Dark was chosen again while the desktop was being asked.
    if HELD.get().is_some() {
        return;
    }
    let Some(settings) = gtk::Settings::default() else { return };
    restore_name(&settings);
    match desktop {
        Some(dark) => settings.set_gtk_application_prefer_dark_theme(dark),
        // No portal: whatever GTK's own configuration says.
        None => settings.reset_property("gtk-application-prefer-dark-theme"),
    }
}

/// The desktop's colour scheme from the settings portal, read as tao reads it ("no preference" is
/// light). `None` when no portal answers.
fn desktop_prefers_dark() -> Option<bool> {
    let connection =
        zbus::blocking::connection::Builder::session().ok()?.method_timeout(Duration::from_secs(5)).build().ok()?;
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "Read",
            &("org.freedesktop.appearance", "color-scheme"),
        )
        .ok()?;
    let body = reply.body();
    // `Read` wraps its value in a second variant.
    let outer: zbus::zvariant::Value = body.deserialize().ok()?;
    let scheme = match outer {
        zbus::zvariant::Value::Value(inner) => u32::try_from(*inner).ok()?,
        value => u32::try_from(value).ok()?,
    };
    Some(scheme == 1)
}

/// The light sibling of a GTK theme WebKit takes for dark by its name (`Adwaita-dark`,
/// `Breeze-Dark`, `Yaru-blue-dark`); `None` for any other name.
fn light_name(name: &str) -> Option<&str> {
    name.strip_suffix("-dark").or_else(|| name.strip_suffix("-Dark")).filter(|light| !light.is_empty())
}

#[cfg(test)]
mod tests {
    use super::light_name;

    #[test]
    fn a_dark_themes_light_sibling() {
        assert_eq!(light_name("Adwaita-dark"), Some("Adwaita"));
        assert_eq!(light_name("Breeze-Dark"), Some("Breeze"));
        assert_eq!(light_name("Yaru-blue-dark"), Some("Yaru-blue"));
        assert_eq!(light_name("Breeze"), None);
        assert_eq!(light_name("Darkly"), None);
        assert_eq!(light_name("-dark"), None);
    }
}
