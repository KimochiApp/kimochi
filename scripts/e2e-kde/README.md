# KDE Plasma desktop tests

These drive the **real debug app** in a **real Plasma 6 session**: KWin (virtual backend, with GL
and XWayland), PipeWire, kglobalacceld and `xdg-desktop-portal-kde`, all headless in a rootless
Podman container. The window is chosen in KDE's own screen-share picker; the pointer and keys are
real compositor input (KWin's fake-input protocol). No browser previews and no mocked OCR.
Nothing on the host's own desktop is touched, so it runs unattended, also over SSH.

## Requirements

Linux with rootless Podman and a GPU render node (`/dev/dri/renderD*`: KWin's screencast, which the
portal needs, and its screenshots require GL; a VM's virtio-gpu is enough, and so is WSL2's `vgem`
node, where Mesa renders with llvmpipe). Your user must be able to open both `/dev/dri/renderD*` and
`/dev/dri/card*` (KWin opens the primary node to identify the device; without it KWin falls back to
QPainter and every screencast fails with "Unsupported compositing type"); the `render` and `video`
groups are the usual way. About 3 GB of disk for
the image. The repo's usual Node/Rust setup builds the app on the host; the container only runs it
(it mounts the repo and the binary's directory at the same paths).

```sh
scripts/e2e-kde/rig.sh image                  # once (~2 GB, Fedora 43 + Plasma 6)
node scripts/prepare.mjs && npm run build:frontend
npx tauri build --debug --no-bundle           # the binary the rig runs (KIMOCHI_BIN overrides)
```

The binary runs against the image's libraries, so the image must be at least as new as the
Fedora (or other distribution) it was built on: a binary built on Fedora 45 needs OpenSSL 4
(`libssl.so.4: cannot open shared object file` in the app's log on the default Fedora 43 image).
Build a matching image under its own name and point the rig at it:

```sh
KIMOCHI_KDE_FEDORA=45 KIMOCHI_KDE_IMAGE=kimochi-kde-f45 scripts/e2e-kde/rig.sh image
export KIMOCHI_KDE_IMAGE=kimochi-kde-f45      # for run.mjs, popups.mjs and rig.sh
```

In a fresh checkout or worktree, `tauri build` fails until the bundled resource directories exist
(`resource path … doesn't exist`). `npm run dev` once stages them with the OCR runtimes that
`run.mjs` needs; `npm run check:rust` (`node scripts/run.mjs check`) creates empty placeholders,
which are enough for `popups.mjs` (no OCR).

## Run

```sh
node scripts/e2e-kde/run.mjs                  # native Wayland game window, 100%, one monitor
node scripts/e2e-kde/run.mjs --scale 1.5      # fractional scaling (set like System Settings does)
node scripts/e2e-kde/run.mjs --x11            # the game through XWayland
node scripts/e2e-kde/run.mjs --outputs 2      # two monitors; the game moves to the second
node scripts/e2e-kde/run.mjs --twin           # two equal-size windows: Kimochi must ask which
node scripts/e2e-kde/run.mjs --dictionary     # downloads 10ten (network) and checks Shift lookups
node scripts/e2e-kde/run.mjs --no-eavesdrop   # Legacy X11 App Support: Never (no Shift; hover lookups)
```

```sh
node scripts/e2e-kde/crop.mjs                 # crop areas with two monitors (native capture)
node scripts/e2e-kde/crop.mjs --portal        # the same through KDE's dialog: a screen, Full
                                              # Workspace, a virtual screen, a linked window
node scripts/e2e-kde/crop.mjs --scale2 1.5    # the second monitor at its own scale
```

`crop.mjs` puts the game on the second monitor and checks that the crop editor opens there (and, for
the full workspace, follows the pointer across), that the saved crop is the box drawn in the
source's own pixels, that the scan reads it and the overlay's text sits on the game there, and that a
window's second crop replaces its first and **Clear OCR crop area** clears it.

Each run starts a fresh session and profile, opens a fake game (`target.py`, which reports where it
drew its text), starts Kimochi, approves its global shortcuts, shares the game's window through the
picker and checks: OCR, the stream linked to the right KWin window, overlay boxes on the game's text
(also after a move, on another output), the Shift gate (without Shift a click on the text reaches
the game and nothing lights; with it the line's card shows and the overlay takes the click), the
compositor pointer, the overlay clearing for a minimized game, Bring to front and the Shift+F8
portal shortcut. Results and screenshots go to
`$KIMOCHI_KDE_RIG/out` (default `${TMPDIR:-/tmp}/kimochi-kde-rig/out`); logs (KWin, portal, Kimochi)
to `$KIMOCHI_KDE_RIG/log`. Exit code 1 when any check fails.

## Pop-up probe (fast)

`popups.mjs` checks the layer-shell pop-ups in seconds: no fake game, no picker, no OCR, no 10ten.
Use it while changing how Linux places or sizes the Yomitan API card (`reader-popup`, and the cards
opened from inside it) or popup-host (`platform/linux/layer.rs`, `reader/popover.rs`), then run
`run.mjs` once before merging.

```sh
node scripts/e2e-kde/popups.mjs                               # this repo's debug build, 100%
node scripts/e2e-kde/popups.mjs --scales 1,1.25 --outputs 2   # a session per scale, two monitors
node scripts/e2e-kde/popups.mjs --scales 1.25 --keep          # reuse the running session: ~20 s
node scripts/e2e-kde/popups.mjs --bin main=src-tauri/target/main/kimochi --bin fix=src-tauri/target/debug/kimochi
```

It starts Kimochi in the session and drives the pop-ups through their real commands
(`show_popover`, `hide_popover`, `popup_window`) from its webview: a card in the centre, moved to the
next word, at each edge, hidden and shown again, a second card opened on top of it; popup-host plain,
moved, past an edge, at negative coordinates, hidden and shown again. After each step it reads KWin's
window list. A case is `ok` (KWin shows the window where Kimochi placed it, ±1), `MISSING`, `CLOSED`
(KWin logged "invalid geometry" and closed the surface) or `WEDGED` (GTK's main thread stopped
answering: gtk-layer-shell 0.10 waits forever for a configure after a closed surface). A wedged app
is stopped by its PID and restarted. Results go to `$KIMOCHI_KDE_OUT`
(default `${TMPDIR:-/tmp}/kimochi-kde-popups`), with a screenshot for every case that isn't ok (or
every case, with `--shots`); exit code 1 when any case isn't ok.

The card's entry comes from `mock-yomitan.mjs`, a stand-in for the Yomitan API on 127.0.0.1:19633
(started for you when nothing listens there; it also works on its own for hand testing on any
desktop). To compare builds, keep each binary where the container can see it: inside the repo
(e.g. a copy under `src-tauri/target/`) or in the first binary's directory.

## Appearance

`appearance.mjs` checks Kimochi's Appearance (Light, Dark, System) against a light and a dark Plasma:
every webview's `prefers-color-scheme` at startup, after the Yomitan API card opens, after the
desktop's scheme changes, and after Appearance changes while the app runs.

```sh
node scripts/e2e-kde/appearance.mjs                 # both desktops, about a minute
node scripts/e2e-kde/appearance.mjs --desktop dark  # one of them
```

## Poking at it by hand

`rig.sh` keeps a session up between commands:

```sh
scripts/e2e-kde/rig.sh up                     # WIDTH HEIGHT SCALE OUTPUTS
scripts/e2e-kde/rig.sh target                 # the fake game; GDK_BACKEND=x11 for XWayland
scripts/e2e-kde/rig.sh app                    # Kimochi (log: $KIMOCHI_KDE_RIG/log/kimochi.log)
scripts/e2e-kde/rig.sh k status --json        # the kimochi CLI against it
scripts/e2e-kde/rig.sh shot /tmp/desk.png     # screenshot (KWin's ScreenShot2)
scripts/e2e-kde/rig.sh js 'for (const w of workspace.windowList()) out([w.caption, w.frameGeometry])'
scripts/e2e-kde/rig.sh input move 600 400 click
node scripts/e2e-kde/wk.mjs eval overlay.html 'document.title'   # JS in any Kimochi window
```

Each `input` call is its own fake device, and KWin releases its keys when it ends: hold a key and
check things in one call (or `rig.hold` in run.mjs), never `keydown` alone.

`wk.mjs` talks to WebKitGTK's remote inspector (`WEBKIT_INSPECTOR_HTTP_SERVER`, port 9333, set by
`rig.sh app`); `ui.mjs` taps Kimochi's UI by visible text with real pointer clicks.

## Native capture driver

`native-kwin.sh` checks capture-core's `kwin` driver (`linux_native/kwin.rs`: KWin's window list and
screencast by window uuid, no picker) with `examples/native_probe`: a Wayland and an XWayland game
window, overlapping, then list, capture, thumbnails, bench and activate; PNGs in `$RIG/out`.
`--auth` runs KWin with its real permission checks (`RIG_PERMISSION_CHECKS=1`) and proves the probe
is refused until a desktop file with `X-KDE-Wayland-Interfaces` names its executable.
`KWIN_LOGGING_RULES` (e.g. `kwin_core.debug=true;KWIN_UTILS.debug=true`) replaces KWin's logging
rules for a session.

## Two rigs at once

Give the second its own container, directory and inspector port (the container uses the host
network); keep the directory short, since D-Bus socket paths have a length limit:

```sh
KIMOCHI_KDE_CONTAINER=kimochi-kde-2 KIMOCHI_KDE_RIG=/tmp/kde-rig-2 \
WK_HOST=127.0.0.1:9343 WEBKIT_INSPECTOR_HTTP_SERVER=127.0.0.1:9343 node scripts/e2e-kde/crop.mjs
```

## Rig notes

- KWin starts through `kwin_wayland_wrapper`, as Plasma does: it owns the XWayland sockets. KWin
  itself must start without `XDG_CURRENT_DESKTOP=KDE` and friends (it crashes in this minimal
  session); only its clients get them.
- `KWIN_WAYLAND_NO_PERMISSION_CHECKS=1` opens fake input to the injector; the screenshot helper gets
  KWin's screenshot API from a desktop file, as real apps do.
- The virtual backend's `--scale` only makes the output bigger; `SCALE` is applied with
  `kscreen-doctor`, a real output scale.
- Screen locking is off (nobody is at this desktop).
