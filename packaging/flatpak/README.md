# Kimochi Flatpak

App id `dev.kimochi.app`, on the GNOME 51 runtime (`org.gnome.Platform//51` from Flathub).

## Install and run

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user ./Kimochi_<version>_x86_64.flatpak   # or _aarch64
flatpak run dev.kimochi.app
```

The bundle names Flathub as its runtime's source, so `flatpak install` fetches the GNOME runtime
the first time. Kimochi then shows in the app launcher like any other app.

**Updates.** The bundle isn't tied to a Flatpak repository: `flatpak install` gives it a
disabled origin remote with no URL, so `flatpak update`, GNOME Software and Discover never see a
new version ("Nothing to update"). Kimochi's own updater does the job: it downloads the new
release's `.flatpak` (from the mirror, then GitHub), checks it against the updater's signature
(`<bundle>.sig`, made by the release's Flatpak job with the same key as the other bundles),
installs it over this one with the host's `flatpak install` (`--user` or `--system`, as it is
installed) and restarts into it: a background job on the host waits for this Kimochi to quit,
then runs `flatpak run dev.kimochi.app` (in 1.4.0 that job held the old sandbox open, so the
restart always took 20 seconds; fixed in the release after). Installing the new `.flatpak` by
hand still works. The Flatpak is built just after the release is published,
so for a few minutes the updater may say the new version isn't ready to download yet.

**Your data** lives in `~/.var/app/dev.kimochi.app/`, apart from an AppImage or `.deb`
install's `~/.local/share/dev.kimochi.app/`. To move it across, quit Kimochi and copy that
folder to `~/.var/app/dev.kimochi.app/data/dev.kimochi.app/`.

## How it is built

`dev.kimochi.app.yml` repackages the release's `.deb` for the architecture (the same binary and
resources as the `.deb` and AppImage), so nothing is compiled from source and no cargo or npm
source lists are vendored. It adds what the runtime lacks:

- **libayatana-appindicator** for the tray (tray-icon panics without it), from
  [flathub/shared-modules](https://github.com/flathub/shared-modules) (`shared-modules/`, copied
  at 34add58 with its patches);
- **gtk-layer-shell** for native Wayland overlays and pop-ups.

Locally (needs `flatpak` and `flatpak-builder`):

```sh
packaging/flatpak/build.sh Kimochi_1.3.0_amd64.deb Kimochi_1.3.0_x86_64.flatpak
```

CI (`.github/workflows/flatpak.yml`, in Flathub's `gnome-51` container) builds x86_64 and
aarch64 from a release's `.deb`s: on pull requests that touch this folder and on main (from the
latest release), on a manual run (any release tag), and for every `v*` tag, uploading both
bundles to the release (the release does not wait for them; the download mirror does).

It builds with the runtime the container image ships, without updating it: an update has to
retire the image's deployment by renaming its directory, which sits in a lower overlayfs layer,
and with the runner's `redirect_dir=N` that rename fails with "Invalid cross-device link". The
`.flatpak-builder` state is cached (`actions/cache`, keyed on this folder): a warm build takes
about 7 s, a cold one about 40 s; most of a run is pulling the container (70-90 s) and
`flatpak build-bundle` (25-40 s).

Flathub would need a from-source build (no network at build time, vendored cargo/npm sources)
and the OCR models fetched as sources; that is a follow-up.

## Sandbox permissions

The Flatpak is meant to do everything the AppImage does, so it asks for more than a typical
sandboxed app: it starts programs outside the sandbox (text hooking, Steam), reads the X11
clipboard, and uses Steam's folders.

| Permission | Why |
| --- | --- |
| `--socket=wayland`, `--share=ipc` | Windows |
| `--socket=x11` | Clipboard input while another window is in front (below), and Gaming Mode, where Kimochi's windows are X11 |
| `--device=all` | The GPU, gamepads, and the Steam Deck's controller interface (`/dev/hidraw*`) |
| `--socket=pulseaudio`, `--filesystem=xdg-run/pipewire-0` | Audio out; recording what the computer plays |
| `--share=network` | Dictionaries, OCR services, sync, AnkiConnect and the Yomitan API on localhost |
| `--talk-name=org.kde.StatusNotifierWatcher`, `org.freedesktop.Notifications` | Tray, notifications |
| `--talk-name=org.kde.KWin` | KDE: the KWin bridge that finds the shared window (overlay placement) |
| `--system-talk-name=org.freedesktop.login1` | Sleep/wake |
| `--talk-name=org.freedesktop.Flatpak` | Running programs outside the sandbox (`flatpak-spawn --host`): text hooking, Add to Steam, pausing Steam and games. This leaves the sandbox. |
| `--filesystem=~/.steam`, `~/.local/share/Steam`, `~/.var/app/com.valvesoftware.Steam` | Add to Steam (Kimochi's entry and artwork), naming the running game in Gaming Mode |
| `--filesystem=xdg-run/gamescope-0` | Gaming Mode: Gamescope's Wayland socket, which capture uses there |
| `--talk-name=dev.kimochi.GnomeOverlay`, `org.gnome.Shell`, `org.gnome.Shell.Extensions`, `--filesystem=xdg-data/gnome-shell/extensions/kimochi-overlay@hamstu.github.io:create` | GNOME: Kimochi's Shell extension (overlay, pop-ups over the game, hover lookup, Quick Shot, global shortcuts before GNOME 48), and setting it up in the host's extension folder. Flatpak creates that (empty) folder on other desktops too |
| `--talk-name=org.gnome.Mutter.ScreenCast`, `org.gnome.Mutter.DisplayConfig` | GNOME: capturing the window or screen the extension names, without the share dialog, as the AppImage does |
| `--filesystem=xdg-run/hypr:ro` | Hyprland uses this socket for window geometry and shortcut bindings |

**The compositor's own Wayland socket** (`flatpak.rs`, `use_host_wayland`). Flatpak connects the
sandbox to Wayland through a security context, and Hyprland (like Sway and other wlroots-likes)
hides layer-shell and screen capture from such clients: no overlay, and the system picker for every
source. Outside GNOME and KDE, Kimochi has the host hard-link the compositor's socket into
`$XDG_RUNTIME_DIR/app/dev.kimochi.app/wayland-host` at startup and connects there, before GTK does.
This takes nothing the Flatpak couldn't reach already (`org.freedesktop.Flatpak` runs host programs).
KWin decides by the process instead (6.8 refuses a Flatpak whichever socket it uses), and GNOME has
nothing to gain, so both keep the sandbox's socket for their windows.

**KWin's window list and screencast** (`native.rs`, `authorize_kwin`). KWin 6.8 and later keep
`org_kde_plasma_window_management` and `zkde_screencast_unstable_v1` from every sandboxed client,
which it recognises by the systemd unit of the process that connected (`app-flatpak-*`, `snap.*`)
or by a security context, never by the socket. So Kimochi's host relay (which runs under
`flatpak-session-helper.service`) connects to KWin's socket and hands the connection back, and
Kimochi's native KWin capture uses it: the window list without the share dialog, and capture and
tracking of the chosen window, as in the AppImage. Before 6.8, KWin authorizes a Flatpak's security
context by its desktop file, whose `X-KDE-Wayland-Interfaces` asks for both; the sandbox's own
connection is used if the host's is refused. `KIMOCHI_FLATPAK_SANDBOXED_WAYLAND=1` keeps it
everywhere; where the overlay is then unavailable, Kimochi says so at launch and points to the AppImage.

**Niri window capture.** The IPC socket name includes the display and the compositor's process
ID, so a fixed filesystem permission cannot name it. At startup Kimochi shares that one socket as
`niri-host` alongside `wayland-host`, using the same host permission and opt-out. This lets the
Flatpak use Niri's native window picker and follow the selected window by ID. If the socket is
unavailable, Kimochi can still use the system picker. Older Niri releases only report positions
for floating windows. For a tiled window without a position, OCR continues in the Log and the
overlay stays hidden. Float the window and scan again to place the text.

The fallback ScreenCast portal, portal shortcuts and file dialogs need no extra permission.

## Reaching the rest of the computer

The sandbox has its own process namespace and user namespace, so other programs' processes are
not in its `/proc`, and even through the host's `/proc` the kernel keeps it out of their
environments, executables and root folders, and its signals cannot reach them.
`src-tauri/src/flatpak.rs` works around that with `flatpak-spawn --host`:

- **Programs** (Wine and the hook helper, `steam`, `steamos-add-to-steam`) run on the host through
  `flatpak-spawn --host`, with their standard streams passed straight through.
- **What only the host may read or do** goes through a relay: Kimochi's own binary, started on
  the host the same way with `--flatpak-host-relay`. The host runs it from the Flatpak's files
  (`/.flatpak-info` names where they are, `app-path` and `runtime-path`) with the runtime's
  dynamic loader and libraries, so it needs nothing of its own: no Python, no matching
  libraries. The relay opens files and folders there and passes the open descriptor back over a
  socket (a process's `environ`, its root folder, the host's `/`), reads links
  (`/proc/<pid>/exe`), lists `/proc/<pid>/fd`, and sends signals. It ends when its socket
  closes, however Kimochi ends, and first continues any process it stopped, so a crash never
  leaves Steam or a game stopped.

So **text hooking** reads the game's process and prefix through the relay, copies the hook helper
into the prefix (the host cannot see the Flatpak's `/app`), and runs it with the game's Wine on the
host. **Add to Steam** writes a Gaming Mode launcher (`install-gaming-mode.sh --flatpak`) whose
`Kimochi.AppImage` is a script that runs `flatpak run dev.kimochi.app`, and asks the running
Steam client to add it. Flatpak gives the sandbox the X display under a number of its own, so the
launcher passes the real one (`:0`) in `KIMOCHI_HOST_DISPLAY`, and `flatpak run` drops
`GDK_BACKEND`, so the launcher hands it over with `--env` (Gaming Mode is told apart by it). **Gaming Mode** pauses Steam's
controller reader, and **game pause** pauses the game, through the relay.

Kimochi is process 2 in the sandbox, while the X server, KWin, Hyprland and Gamescope name its
windows by its id on the host. `flatpak::own_pid()` gives that id (the X server's record of
Kimochi's connection, else the host's `/proc/self` through the relay) wherever Kimochi asks
whether a window is its own, such as whether Gamescope routes the controller to it.

## What works and what doesn't

| Feature | In the Flatpak |
| --- | --- |
| Window, tray, launcher entry and icon | Works |
| Screen capture (ScreenCast portal), OCR, Auto OCR | Works: the system picker, then a live preview; scans read the window |
| Global shortcuts (GlobalShortcuts portal) | Works: KDE asks once to allow them |
| KWin window tracking (overlay placement over the shared window) | Works |
| Layer-shell overlays and pop-ups | KDE Plasma: works. Hyprland (and other wlroots-likes): works, through the compositor's own Wayland socket (see below) |
| Hyprland: Kimochi's own window and screen list, Quick Shot | Works, as in the AppImage (native `ext` capture through the compositor's own socket; tested on Hyprland 0.57) |
| GNOME: overlay, pop-ups over the game, hover lookup, Quick Shot, shortcuts | Works through Kimochi's Shell extension, which the Flatpak sets up and updates on the host (tested on GNOME 46) |
| Global shortcuts on Hyprland | Through the portal, with the keys Kimochi binds over Hyprland's socket |
| AnkiConnect, Yomitan API, other localhost services | Work (the network is shared) |
| CLI (`flatpak run dev.kimochi.app status`, `scan`, …) | Works |
| Clipboard input from a text hooker (Wine/Proton) | Works, through XWayland |
| Clipboard input from native Wayland apps | Only while Kimochi is in front: KDE and GNOME don't offer sandboxed apps Wayland's data-control protocol |
| Window list without the share dialog (KDE) | Works, as in the AppImage: KWin's own list and window capture, through a connection made on the host (tested on Plasma 6.8) |
| Text hooking (Wine/Proton games) | Works, through the host: a 32-bit Wine game on Ubuntu, ATRI (64-bit, KiriKiri Z) under Proton 11 on a Steam Deck |
| Game pause | Works, through the host. On Plasma, a window chosen in the share dialog is paused once Kimochi has linked it to KWin's window (after its first scan) |
| Sentence audio (recording what the computer plays) | Works (PipeWire) |
| Add to Steam, Steam Deck Gaming Mode | Works (Steam Deck): Add to Steam writes a launcher that runs the Flatpak; from that shortcut, game capture, OCR, the overlay, the radial menu, Read along, game pause, text hooking and Steam's controller pause work in Gaming Mode. The whole-screen **Screen** source captured blank frames there in testing; choose the game |
| In-app updates | Works: downloads, verifies and installs the new `.flatpak` (see Updates above) |
