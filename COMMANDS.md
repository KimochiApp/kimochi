# Kimochi — native command & event reference

The interface between the Rust backend in `src-tauri/` and the web frontends (the React panels
in `frontend/` and the overlay / OCR code in `ui/`). Every `invoke('…')` in the frontends must be
a command registered here (`scripts/command-contract.test.mjs`); update this file alongside any
change to the interface.

Tests run with the Command Line Tools Swift runtime on the link path:

```sh
cd src-tauri
DEVELOPER_DIR=/Library/Developer/CommandLineTools \
RUSTFLAGS="-C link-arg=-Wl,-rpath,/usr/lib/swift" cargo test
```

## Conventions

Commands are `snake_case`. Tauri converts JavaScript camelCase argument keys to Rust
snake_case, so call them as `invoke('source_thumbnail', { sourceId })`.

Errors are strings carrying a machine-readable prefix, so callers can branch without
parsing prose. The text after the prefix is human-facing and actionable.

| Prefix | Meaning | Caller should |
| --- | --- | --- |
| `busy:` | The single capture backend is in use. | Retry; always safe. |
| `permission:` | Screen Recording is not granted. | Prompt via `permission()`. |
| `gone:` | The source or frame no longer exists. | Re-run `source_catalog()` or recapture. Never falls back to a different source. |
| `invalid:` | Bad arguments, or a crop outside its reference. | Fix the request. |
| `native:` | An AppKit / ScreenCaptureKit / HTTP call failed. | Surface the message. |

A tag can follow the prefix. `gone: pick-again: …` is a system-picker source that only comes
back through the picker (`pickAgain: true` from `nativeError()`). `gone: hidden: …` is a window
source that still exists but is out of view for now: minimised (an exclusive-fullscreen game
minimises whenever it loses focus), on another virtual desktop or workspace, or showing no
image (`hidden: true`). A hidden source does not turn Auto OCR off; the automatic loop waits for
it at its base error backoff without counting the failure towards suspension.

`Rect` is `{x, y, width, height}` in **macOS desktop points, top-left origin**, and may
be negative on secondary displays. Never derive it from a WebView's `devicePixelRatio`.

`Crop` is `{x, y, width, height, reference_width, reference_height}` in integer pixels
against the saved reference frame. capture-core rescales each axis independently against
the current capture, so a crop stays correct when a source moves between a 1× and a
Retina display.

`CaptureRequest` is `{source_id, crop: Crop | null}`.

**Source vocabulary.** capture-core calls a screen a `display`. The renderer's
`CaptureSource` and its `isScreenSource` check call it a `screen`. `source_catalog()`
reports the native word; everything **persisted or handed to the frontend** —
`lastSelectedSource.type`, `snapshot().source.type` — uses `screen`. Records written
before this normalisation are converted on read.

## Settings

A generic dotted-key JSON store, replacing Electron's `settings:get` / `settings:set`.

| Command | Signature |
| --- | --- |
| `settings_get` | `({key}) -> Value \| null` |
| `settings_set` | `({key, value}) -> ()` |
| `settings_all` | `() -> Value` — whole document, defaults merged |

Emits `settings:changed` with `{key, value}` to every window after a successful write. A dotted
key (`overlayStyle.appearance`, from Settings → Browser or `kimochi settings set`) is announced
as written and then once more as its whole top-level setting (`overlayStyle` with its new
value), since most windows follow top-level keys; native's side effects see that top-level
write.
Writes are atomic: the document is staged, persisted through a temp file and rename,
and rolled back in memory if the write fails, so memory and disk cannot disagree.
Grouped writes (see `commit_source`) persist once, so a multi-key change cannot be
left half-applied.

Keys and defaults mirror `src/main/settings.ts`:

`hasCompletedOnboarding`, `language` (`'ja'`: the language being learned and read, a code from
`ui/languages.ts`; a code this build does not list reads as `'ja'`; a profile preference, so per
account and synced), `windowPositions.<id>`, `nativeWindowBounds.<label>`,
`nativeWindowPinned.<label>`, `cropRegions.<appName>`, `cropScanEnabled.<appName>`,
`ankiCropRegions.<appName>`, `textHookerGames.<exe path>`,
`hotkeys.<name>.{accelerator,enabled,gamepadButton}`, `controllerMenuItems` (absent: the default menu; the controller menu's item ids in order, clockwise from the top, from `RADIAL_ITEMS` in `ui/radial-items.js`; unknown ids are dropped and an empty list is the default menu; Settings adds no item past `RADIAL_MENU_MAX` (8) shown for either kind of source, and keeps a fuller saved menu as it is), `overlayLookupKey` (`shift`; or `ctrl`, `alt`,
`meta`: the modifier that opens the overlay's click-through gate, main.rs cursor poll; or a mouse
button, `MouseMiddle`, `MouseBack` or `MouseForward`, where `keys.lookupButtons` allows one: the
cursor poll sends it held as `shift` in every sample, and real Shift is then not the lookup key;
where buttons cannot be read it is Shift),
`overlayHoverLookup` (false: resting the pointer on an overlay word looks it up with no key
held; offered on macOS, Windows, Linux X11, and Linux Wayland where a Shift/pointer feed exists
— KDE Plasma, GNOME Shell with the extension, Hyprland; locked on where `overlay.lookupOnHover`
is true, and hidden in Gaming Mode or on Wayland desktops without a pointer feed; a machine key,
never synced; see `pointer` below),
`popupTakesFocus` (false; Windows; a machine key, never synced: a dictionary pop-up's window takes the
foreground while the pointer is on it and hands it back after, so a game reading raw input or
DirectInput doesn't hear the pop-up's wheel and clicks; without it the wheel still scrolls the
pop-up and never reaches a game as a window message),
`scannedTextFontSize` (14),
`scannedTextHistory[]`, `audioSettings.voiceId`,
`autoScanSettings.{enabled,scanDelay,gamepadButton}` (a `triggerKeys` left by an older version is ignored),
`autoOCRSettings.{pollInterval,imageHashThreshold,localOCRSimilarityThreshold,localOCRGateEnabled,adaptivePollingEnabled,adaptivePollMin,adaptivePollMax}`,
`texthookerSettings.{copyToClipboard,sendToWebSocket,webSocketUrl}`,
`gamepadSettings.{enabled,preferredGamepadIndex,lookupButton}` (enabled defaults true; `lookupButton`, a
button index held as the lookup key (`gamepad::lookup_held`), defaults on a Steam Deck to the first
back grip no shortcut's chord uses, L4 (17) first, and to `null` elsewhere; an `xinput` left by
1.0.0 is ignored: Windows picks its backend itself, see below),
`lastSelectedSource.{sourceId,type,name,appName}`,
`yomitanSettings.{popupType,customApiUrl,fushiUrl,fushiAppUrl,fushiVia}` (`popupType`: `'builtin'` (Built-in Yomitan) \| `'custom-api'` (Yomitan API) \| `'fushi'` (see [Fushi](#fushi)) \| `'hachidori'` \| `'tenten'`; an empty `customApiUrl` means `http://127.0.0.1:19633`), `serverSettings.{mode}` (`'cloud'`),
`textOverlayGrouping.{enabled,proximityThreshold,filterSmallText,filterSmallTextThreshold}`
(`false, 100, true, 0.75`), `overlayOpacity` (80), `liveOverlayEnabled` (false),
`dictionaryPopupOpacity` (100: how opaque every engine's dictionary pop-up is drawn, 10–100),
`ocrMode` (`'googlelens' | 'cloud' | 'meikiocr' | 'mangaocr' | 'ppocr' | 'screenai' | 'vocr' | 'livetext' | 'oneocr'`;
`'local'` is the retired name for `'meikiocr'`, and a stored `'websocket'` — the removed OwOCR
mode — reads as the default), default `'googlelens'` for a new install only: a settings file that
exists but never recorded `ocrMode` loads as `'cloud'`, the engine it was using.
`ocrModeByLanguage` (`{<language code>: <ocrMode>}`, unset until written; a machine key like
`ocrMode`): the scan engine last used for each language, recorded natively whenever `ocrMode` is
written (for the current `language`, if the engine reads it) and, for the language being left,
when `language` changes. `endpoint` (unset by default — see below).

**The scan engine follows the language.** When `language` changes (`settings_set`, Sync, an
account switch), native code puts back the engine last used for the new language
(`ocrModeByLanguage`) if it is still available and reads it; otherwise, if `ocrMode` cannot read
the new language (`ocrEngines.<id>.languages`, under Capture and OCR), it writes the first
available engine that can, of Live Text (macOS) or OneOCR (Windows), Screen AI, PaddleOCR,
Google Lens and Kimochi cloud. At launch only the second check runs. The second check also runs
when `ocrMode` itself is set to an engine that cannot read the language (`kimochi settings set`,
Sync, a hand-edited file; the pickers never offer one). Either is an ordinary
`ocrMode` write, so `settings:changed` reaches every window. Every engine reads Japanese, so with
`language: 'ja'` nothing ever changes here.

**The OCR endpoint follows `serverSettings.mode` unless genuinely overridden.** A custom
`endpoint` wins; otherwise the URL is derived as `<base>/api/v1/ocr` from the mode
(`https://kimochiapp.com` or `http://localhost:3000`, from
`src/shared/constants.ts`). An `endpoint` that merely *equals* one of those two built-in
defaults (or their retired `<base>/detect-text` form) does **not** count as custom — otherwise an inherited cloud default, or one the
POC's preferences round-tripped, would permanently pin the app to cloud and make the
Local toggle silently do nothing. `preferences()` reports the resolved endpoint, so the
value shown is the value a scan will use.

**The cloud OCR body** is `{imageBase64}`, plus `language` (the `language` setting's code) when
it is not `ja`: absent means Japanese to Kimochi's server, and a custom endpoint may ignore it.
A Japanese request is unchanged.

**Kimochi's own server needs a signed-in Kimochi account.** Nobody is authenticated any other
way: Rust sends the account's token (see Kimochi account below) as `Authorization: Bearer` to
the metered `/api/v1/*` endpoints on either built-in base (cloud and `localhost:3000`). A
custom `endpoint` never receives it. Without an account the request is refused before anything
is sent ("Kimochi cloud OCR needs a Kimochi account. Sign in from Settings → Account…"), and a
`401` from the server signs the account out locally. The token never reaches a webview, a log or
a diagnostic: the frontend learns only `cloudAccess` (a boolean: someone is signed in) from
`platform_capabilities`, which also reports `ocrEngines.cloud` unavailable when signed out, and
is re-sent as `platform-capabilities` on sign-in and sign-out. The UI
then lists Cloud OCR only while it is still the selected engine (shown as unavailable; the
setting is not migrated) and hides read-aloud and its voice setting.

`serverSettings` is an object, not a flat `serverMode` scalar, because `background.ts`
and `AudioPlayer.tsx` read it through `useSetting<ServerSettings>('serverSettings', …)`.
`textOverlayGrouping` and `overlayOpacity` never appear in `src/main/settings.ts`
because `electron-store` is permissive and they are written only through `useSetting`;
their defaults come from the call sites (`OverlayApp.tsx:46-51`), the only authority
for them.

**Map keys are literal.** `cropRegions`, `cropScanEnabled` and `ankiCropRegions` are keyed by application
name, and an application name may contain a dot (`Node.js`). Those writes go through a
path-segment API rather than a dotted string, so a dotted name stays one map entry
instead of silently nesting a new object and diverging from Electron's shape.

`preferences()` / `save_preferences({prefs})` are retained as a typed view over the same
store, so the existing POC UI keeps working.

**Migration, not reset.** On first run against the new schema, the POC's flat
`preferences.json` is read and carried over: endpoint, controller/log pins, the selected
source, and its single global crop, which becomes a per-descriptor `cropRegions` entry.
The old file is left in place and never rewritten.

## Panels

Mirrors `src/main/native-windows.ts`.

| Command | Signature |
| --- | --- |
| `panel` | `({label, action, rect?}) -> PanelInfo` |
| `panel_content_height` | `({label, height}) -> ()` |
| `panel_pointer` | `() -> [x, y] \| null` |
| `panel_cursor` | `({kind}) -> ()` |

`action`: `show`, `show_inactive`, `hide`, `drag`, `place`, `minimize`, `restore`,
`maximize` (toggles: maximized, or back to the size before; ignored for fixed-size windows,
Mini mode and Gaming Mode; `PanelInfo.maximized` reports it), `pin`, `unpin`, `inspect`,
`float` (Hyprland only: tiles a floating window or floats a tiled one; `PanelInfo.floating`, which
`inspect` and `float` report, is whether it floats, `null` off Hyprland). On Hyprland Kimochi also
adds a runtime window rule, `hyprbars:no_bar`, so Omarchy's floating-window title bar
(`omarchy-hyprland-titlebars`) is not drawn over Kimochi's own (`platform/linux/hyprland_windows.rs`). The main window also accepts `mini` and `expand`:
temporary compact bounds and forced pin, restored on expand; `PanelInfo.mini` reports
the current mode. Compact bounds and the forced pin are not saved to settings.
Selecting a full-screen source or entering full screen switches to Mini mode once
the source is visible and settled. Expanding manually lasts until a new full-screen
transition or a different source; leaving full screen does not force expansion.
In Gaming Mode, `controller_nav(true)` and `region_keys(true)` also answer `page: {window, viewport}` (CSS
pixels) when taking the input resizes the overlay (a 4K output); `ui/native.js` waits for the page to
measure that before anything is laid out on it (`ui/viewport-settled.ts`).
On Windows, `region_keys(true)` hides the main window; `false` restores it only
if it was visible when editing began. Windows modal navigation intercepts its
keyboard input and takes focus on the overlay, returning focus on close. Hovering
interactive overlay regions also leases focus from the selected source, returning
it on leave unless the reader switched to another app. Gamepad interception is
limited to focus handoff; background controller polling is not intercepted.
`show_inactive` presents without stealing focus, which is
what passive updates must use so the source application keeps keyboard focus.

`PanelInfo` is `{label, native, bounds, scale, pinned, focused, resizable, visible}`,
where `native` reports `{level, opaque, ignores_mouse}`.

| Label | Page | Notes |
| --- | --- | --- |
| `controller` | `app/panel.html` | Fixed width, sizes to content, pinned by default |
| `log` | `app/panel.html` | Pinned by default |
| `settings`, `capture`, `debug`, `stream` | `app/panel.html` | Label-parameterised React shell |
| `sync-log` | `app/panel.html` | The sync log (see Sync); centred |
| `source-picker` | `app/source-picker.html` | The only source UX |
| `welcome` | `app/welcome.html` | Onboarding |
| `dictionary` | `app/panel.html` | The active engine's own options page in an iframe (Yomitan `/settings.html`, `hachidori://localhost/settings.html`, `tenten://localhost/options.html`); renamed from `yomitan`, so its saved bounds start fresh |
| `fixture` | `ui/fixture.html` | Diagnostic Japanese test source |
| `fixture-chunks` | `ui/fixture-chunks.html` | Split-word source for cloud OCR lookahead checks (macOS menu, debug builds: Panels → Split-Word Fixture) |
| `overlay` | `ui/overlay.html` | Transparent, click-through, hosts the dictionary backend (Yomitan, or an extension engine's background and offscreen iframes) |

There is deliberately **no** `sources` or `crop` panel. The POC's `ui/sources.html` is
kept on disk for history but is not registered, because there is exactly one source UX
now and offering the old screen as a second, stale path would be worse than removing
it. Crop editing lives inside the picker via `open_source_picker({editCurrent: true})`.

Bounds persist to `nativeWindowBounds.<label>`, pins to `nativeWindowPinned.<label>`.
`controller` and `log` start pinned, every other panel unpinned — Electron's defaults.
Closing hides and marks the panel dismissed rather than destroying it, so reopening
restores native bounds. Saved bounds are clamped into a live display's work area at
creation, and every open panel is pulled back when the display layout changes, so
unplugging a monitor cannot strand a window offscreen.

`panel_pointer` and `panel_cursor` are the inactive-window hover and cursor fixes: an
AppKit frontmost-window hit test in desktop points, respecting occlusion by other
windows. They do not focus or raise windows and do not dispatch synthetic mouse events.
Do not replace them with a DOM-only hover path — WebKit suppresses mouse events in
inactive windows ([WebKit 187545](https://bugs.webkit.org/show_bug.cgi?id=187545)).

Verification status differs between the two. First-gesture dragging and inactive button
hover are **user-confirmed**. `panel_cursor`'s cursor shapes and first-gesture corner
resizing are **physically unverified** — `NSCursor.set` returning successfully is not
proof that a background window's cursor visibly changed.

On Windows the panels do not run the bridge (`useNativeHover` is off there): WebView2 keeps
`:hover` and the cursor current in an inactive window by itself, and a second highlight from
`GetCursorPos` disagreed with Chromium's whenever another pointer (a pen tablet in range) moved
last, or whenever the webview's scale differed from the window's DPI scale (see **Webview
scale** under System). `panel_pointer` still answers there, measured from the client area: `GetWindowRect`
includes the invisible resize borders (about 7 px a side at 100 %).

`panel_cursor` is only called while the webview itself receives no real mouse events
(`CursorOwnership` in `frontend/shell/nativeCursor.ts`). Whenever it does (the key window,
and Windows/Linux always) the webview sets the cursor on every move, and a second writer
made it flicker between arrow, hand and I-beam. Never call it unconditionally on a timer.
On macOS it also does nothing in the key window or while Kimochi is not the active app:
the window server ignores a background app's `NSCursor.set` (measured: the visible cursor
never changes), so an inactive Kimochi window shows the arrow. Making it work would need
the private `SetsCursorInBackground` connection property, which would also leave hands and
I-beams over the game; not used. What remains is a non-key window of the active app.
Over an iframe the panel asks the framed page: it posts `kimochi:cursor-probe` `{id, x, y}`
(frame-relative) to the frame's `src` origin, and the extension host injected into the frame
(`installFrameCursorResponder`, from `host/ext/entry.js`) answers `kimochi:cursor`
`{id, cursor}` to its parent only. No answer within 40 ms means the arrow.

**Events:** `state` (the full snapshot, emitted whenever anything a panel renders
changes — panels should subscribe rather than poll); `panel:state` `{label, visible, pinned, bounds}` on every show/hide/place/
pin path; `panel:closed` `{label}`;
`source-picker-open` `{editCurrent}` on every picker open, so a mounted picker resets
rather than showing the previous session's selection.

## Source picker

| Command | Signature |
| --- | --- |
| `source_catalog` | `({quiet?: boolean}?) -> [{id, kind, name?, app?, bounds?, on_screen?, icon?}]` |
| `source_icon` | `({appName}) -> {icon: string|null}` |
| `source_thumbnail` | `({sourceId}) -> {url}` |
| `source_live_thumbnail` | `({sourceId, lastToken?: string}) -> {url, width, height, token} or {unchanged: true, token} or {url: null}` |
| `source_preview` | `({sourceId}) -> {url, width, height}` |
| `commit_source` | `({sourceId, crop}) -> {sourceId, crop, key}` |
| `commit_anki_crop` | `({sourceId, crop: Crop\|null}) -> {sourceId, crop, key}` |
| `clear_source` | `() -> {sourceId: null, previous}` |
| `source_elevation` | `() -> {sourceId, kind, name, app, rights, selfElevated, skipped, offer}` — Windows (#216): whether the chosen source runs with more rights than Kimochi |
| `relaunch_elevated` | `() -> ()` — Windows: restart as administrator; `cancelled:` when the consent prompt was declined |
| `open_source_picker` | `({editCurrent}) -> PanelInfo` |
| `source_picker_state` | `() -> {sourceId, crop, editCurrent}` |

`kind` is `"display"` or `"window"`. Displays sort first, then windows by application
and title; the UI is free to re-sort.

**Elevated sources (Windows, #216; elevation.rs).** User Interface Privilege Isolation hides an
elevated window's keyboard from a process with fewer rights: `GetAsyncKeyState` reads Shift as up and
the low-level keyboard hook sees nothing while it is in front, so the overlay's Shift gate never
opens. `source_elevation` reports the selection's `rights`: `elevated` (its token says so), `locked`
(its token is closed to Kimochi though it runs in the reader's session: higher rights all the same),
`same` or `unknown`; a display source is judged by the window in front. `offer` is true when those
rights are above Kimochi's, Kimochi is not elevated itself (`selfElevated`), and the application is
not in `elevationPromptSkipped` (the "Don't ask again" list, application names, matched without
case). Native emits the same object as `source-elevation` to the main window, and shows it, when a
source is chosen (`commit_source`, `kimochi source`, the startup restore) and, for a display source,
after the first published scan with such a window in front (once per application each run); the
main window also asks on load (`ElevationDialog`). `relaunch_elevated` starts the executable again
through the `runas` verb with `--elevated-relaunch=<pid>`, records `app-relaunch-elevated` and quits;
the new copy waits (at most 15 s) for that pid to exit before the single-instance check, then
restores `lastSelectedSource` as any launch does. Under `npm run dev` the restarted copy loses the
dev server when this one quits; use a bundle (`npm start`) to try it. Elsewhere `offer` is always
false and `relaunch_elevated` answers `not applicable:`.

**Kimochi's own windows are excluded**, matched on owning process id parsed from
capture-core's `macos:window:{id}:{pid}` rather than on an application name. Selecting
the picker or the overlay would capture our own interface and feed OCR its own output.

`source_catalog` reads display/window-server metadata only; its `icon` field is null.
With `quiet: true`, auto-hook receives only `id` and `kind` in picker order. The poll writes
no evidence or view log.
The catalog excludes Kimochi, minimized windows, nonzero window layers, empty titles,
and surfaces smaller than 80 × 60 desktop points. Capture still resolves a fresh
ScreenCaptureKit source by ID. Icons and thumbnails never block the catalog.

`source_live_thumbnail` returns the sidebar’s PNG data URL and an opaque token. Pass the
last token only while the caller retains that image. Matching pixels and dimensions let
the reply omit the image. Omit the token on mount or after losing the image. Gaming Mode
can return `{url: null}` while the sidebar is hidden.

`source_icon` is best-effort, requested lazily for visible cards and resolved in-process by matching the owning application against
`NSRunningApplication` localized names and encoding its closest icon representation to
PNG, cached per application. Windows with no owning running application have no icon,
so keep a fallback glyph. This is cheaper than Electron's current path, which shells
out to `PlistBuddy` and `sips` per app.

`source_thumbnail` returns a small downscaled **data URI**, TTL-cached for 10 seconds.
It box-averages the captured RGBA directly and encodes once at thumbnail size — a full
frame is never PNG-encoded just to be scaled down. `source_preview` returns an opaque
`capture://` **URL**, not a data URI, because full previews are multi-megabyte and
base64 through the IPC bridge would copy them repeatedly. Treat both `url` values as
opaque.

Every thumbnail is one real ScreenCaptureKit capture — there is no batch thumbnail API,
unlike Electron's `desktopCapturer`. They serialize behind the same mutex as `scan`, so
request them lazily for visible rows only and retry on `busy:`.

Thumbnails and previews are local only: never sent to OCR, never written to the
evidence log, which records counts, dimensions and timings but no pixels.

**Source ids are session-scoped and are never trusted across launches.** capture-core
says so explicitly, and a recycled id would silently address a different window. The
persisted `lastSelectedSource` record is descriptive; at startup it is resolved against
a fresh enumeration, off the UI thread: an exact id match counts only if the description
still matches too, otherwise a unique kind/app/name match wins and the live id replaces
the stored hint. If several live sources match, or none do, the app stays **unselected**
and says so in `status` rather than claiming a restore that did not happen. Enumeration
needs Screen Recording but does not prompt for it — capture-core preflights and returns
an error instead of opening a dialog.

`commit_source` is the only picker command that mutates state. Reads never touch
selection, crop, scan or revision, so opening the picker cannot disturb a running scan.
It persists `cropRegions`, `cropScanEnabled` and `lastSelectedSource` in **one settings
transaction**, keyed per source descriptor — application name, then window title, then
normalised kind. It invalidates the previous scan when the source changes **or when the
crop changes on the same source**, since the old text no longer matches the new region.
With `keepCrop: true` (and `kimochi source`, and the startup restore in Gaming Mode) a window
whose descriptor has **neither a `cropRegions` nor a `cropScanEnabled` entry** starts at its
content area, without its title bar and frame (`window_content.rs`, #235; Windows, and macOS
with Accessibility), and that crop is saved like any other. Clearing a crop (`crop: null`,
`keepCrop: false`) removes the `cropRegions` entry and leaves `cropScanEnabled: false`, so the
window stays whole; `keepCrop: true` with nothing to keep writes neither. The same applies when
the selected window goes full screen or comes back and its new shape has neither entry yet.

`commit_anki_crop` saves (or, with `null`, clears) a source's **Anki crop**: the part of it
that goes on Anki cards as the screenshot, the whole source when there is none. It is
validated like a commit's crop and stored in `ankiCropRegions` under the same key as the
source's `cropRegions` entry. It changes nothing else: not the selection, not the OCR crop,
not the scan on screen. The snapshot carries the selected source's as `ankiCrop`.

`clear_source` deselects the source: `lastSelectedSource` becomes null, so nothing is restored at
the next launch either, and the scan on screen is dropped (a new revision). Saved crops stay, so
choosing that source again brings its region back. Auto OCR keeps its setting (`autoOcrEnabled`):
its loop stops while nothing is selected and starts again with the next source. A source that
closes is deselected the same way.

## Capture and OCR

| Command | Signature |
| --- | --- |
| `enumerate` | `() -> [Source]` |
| `permission` | `() -> bool` — **requests** Screen Recording access |
| `permission_status` | `() -> "granted" \| "not_granted"` — read-only, never prompts |
| `capture_border_status` | `() -> "hidden" \| "denied" \| "unsupported"` — whether captures hide Windows' yellow capture border; `denied` when Settings → Privacy & security → Screenshot borders turns it off for Kimochi; read-only, never prompts |
| `open_capture_border_settings` | `() -> ()` — opens that Settings page (Windows) |
| `accessibility_status` | `() -> bool \| null` — macOS Accessibility, read-only, never prompts; `null` where the platform has no such permission |
| `request_accessibility` | `() -> bool` — shows the system's Accessibility prompt and opens its Privacy & Security pane; whether it is granted now |
| `source_window_state` | `() -> {sourceId, bounds, onScreen, fullscreen, settling, display} \| null` — the tracked window's last `source-bounds`, for a page opened after it |
| `capture_frame` | `({request, observe?, observerMode?, observerEngine?, readIfStill?, pin?, releasePrev?}) -> {id, info, url, observation, observerSkipped, pinned, releasedPrev, …}` — with `observe`, the watcher reads the frame (with `readIfStill`, only if the frame's `contentFingerprint` equals it; otherwise the read is skipped and `observerSkipped` is true, which Auto OCR uses to wait for text to stop moving before a slow watcher reads it): `observerMode: 'image'` hashes it instead, and `observerEngine` (`'ppocr'`, `'meikiocr'`, `'livetext'` / `'oneocr'` on their OS, and `'vocr'` / `'screenai'` when they are the reader; default Live Text on macOS, MeikiOCR elsewhere) names the engine, chosen by `ui/watcher.ts`; one that cannot read the `language` (or the default, when it cannot) is replaced by the first of the OS's engine, PaddleOCR and Screen AI that can (`text_observer::engine_for`). With `pin: true`, atomically pins the captured frame for the calling webview under the same lock (`pinned` reports success); with `releasePrev`, atomically releases a prior candidate pin first (`releasedPrev` is true), collapsing capture + pin + release into one IPC. The watcher's read is waited for 1.5 s, or as long as its last read took and a quarter more, up to 6 s: a slow engine on a large frame (a full-screen game on a slow CPU) is still heard on a screen that never repeats a frame. A capture already running rejects with `busy:`; a scan the reader asked for (`performScan`) waits for it, up to 10 s, rather than being skipped |
| `capture_restore_source` | `() -> {restored, picked?, source?, …}` — Linux portal: gives the reader back the session Quick Shot borrowed to share a screen (`capture_pick_source` with `{fresh: true, borrow: true}`), from its restore token, without the dialog; the screen is kept for the next Quick Shot (`capture.quickShotRestoreToken`). `{restored: false}` when nothing was borrowed |
| `retain_frame` | `({id, retain, releaseId?}) -> bool` — pins a captured frame (`retain: true`) so Auto OCR can still recognise it after newer captures replace the latest, or gives one pin back (optionally releasing `releaseId` atomically first); false when the frame is gone (or, giving back, when this page held no pin on it). At most 8 frames are pinned; a full store refuses a new pin rather than revoke one. Pins belong to the page that took them: when it loads afresh (a reload) or its window closes, every pin it held is given back (`frame-pins-released` on stderr), since nothing on it will release them |
| `ocr_frame` | `({id, engine?}) -> {id, info, ocr}` — pure; `engine` is a native `ocrMode` (`'googlelens'`, `'cloud'` when omitted, `'meikiocr'`, `'mangaocr'`, `'ppocr'`, `'screenai'`, `'vocr'`, and `'livetext'` / `'oneocr'` on their OS); an engine that cannot read the `language` setting is refused with `invalid: the <engine> OCR engine cannot read this language (<code>)…` |
| `scan_state` | `({scanning?, status?, scan?, publish?}) -> {revision, published}` |
| `scan` | `({request, ocr}) -> {id, info, ocr}` |
| `clear` | `() -> ()` |
| `snapshot` | `() -> ViewState` |
| `regions` | `({rects}) -> ()` |
| `overlay_text_boxes` | `({rects}) -> ()` — the overlay's text boxes in desktop points, drawn or not, the Text Hooker's card included (where it was, while it is hidden behind another window); ignored from any other window |
| `view_flags` | `({flags}) -> ()` |
| `place_overlay` | `({rect}) -> ()` |
| `desktop` | `() -> [Rect]` |
| `displays` | `() -> [{id, bounds, work_area, scale_factor}]` |
| `layer_outputs` | `({operation: 'list'}) -> {outputs: [Rect], current: Rect \| null, pointer: {x, y} \| null}`, `({operation: 'move', rect}) -> bool` — Linux layer-shell overlay only (KDE Plasma, Hyprland, wlroots): every output and the pointer in the compositor's global logical layout, and moving the overlay to the output with that geometry. The Wayland region editor uses it to edit a shared screen on whichever of its outputs the pointer is over. No outputs elsewhere |
| `watch_source` | `({sourceId \| null}) -> ()` |

**Engines and languages.** Each `platform_capabilities` `ocrEngines.<id>` entry that reads only
some languages carries `languages: string[]` (codes from `ui/languages.ts`); an entry without it
reads every language. `meikiocr`, `mangaocr`, `vocr`: `['ja']`. `ppocr`: the languages written
only in Han, kana, Latin or Greek, without Vietnamese (its dictionary lacks the tone marks).
`livetext`: `ja ko zh-Hans zh-Hant yue en fr it de es pt ru uk th vi` (a conservative list; macOS
26 reads more). `googlelens`, `cloud`, `screenai`, `oneocr`: untagged. The table is
`src-tauri/src/language.rs` (`engine_languages`, `engine_supports`). The engines that take a
language are asked in it: Google Lens's locale is the language (`zh-CN`/`zh-TW`/`zh-HK` for
Chinese and Cantonese; the request for `ja` is unchanged, `ja` with `Asia/Tokyo`), Live Text's
locales are the language's and English (`['ja', 'en']` for Japanese), and PaddleOCR's Japanese
glyph fixes (`值→値` and four more) apply only to Japanese.

**Ownership split.** `capture_frame` performs a native capture and nothing else: no
network, no OCR, no endpoint call, and **no mutation of `revision`, `scan` or
`regions`** — it runs as often as twice a second and bumping the revision would force
the overlay to re-render every word box each tick. Its `url` is
`capture://localhost/{id}`, drawable straight into a canvas. It is the primitive for
any frontend-side processing; that orchestration lives in the overlay webview, not in
Rust.

**`ocr_frame` is what a change-detection loop must use after its gate passes.**
Recapturing at that point would OCR a *different* image than the one that was compared,
and would pair the returned text with geometry it does not belong to. `capture_frame`
and `scan` share one monotonic frame-id space, and each frame is stored with its own
`FrameInfo`, so `ocr_frame` returns text alongside the geometry it was actually
produced from. Ids never repeat, so a stale URL cannot resolve to a newer frame.

**`capture_frame` and `ocr_frame` are both pure — neither publishes anything.**
Publication is the caller's job, through `scan_state`, because only the caller knows
whether an OCR followed and whether the result is still current. A result that arrives
after the source changed has to be dropped by the caller's freshness guard, and it
cannot be dropped if Rust has already published it through the snapshot.

`scan_state({scanning?, status?, scan?, publish?})` is how the overlay drives what the
controller and the capture/debug panels show. Every field is optional and an omitted
field leaves its state untouched:

- `scanning` — sets the busy flag, so `isScanning` lights up for the
  `capture_frame` → `ocr_frame` pipeline, which nothing else sets.
- `status` — sets the status line. Separate from `publish` on purpose, so a mid-scan
  status update does not bump the revision and force every window to re-render. This is
  also the only way a caller's errors (a capture permission failure, a `gone:` source,
  an unreachable endpoint) become visible to the user rather than ending in diagnostics.
- `publish` — when true, replaces `view.scan` with `scan` and bumps the revision.
  `scan: null` with `publish: true` clears the result, like `clear`.

`scan` is validated loosely: text-only engines legitimately send
`{id, info, ocr: {fullText, textAnnotations: []}}` with no geometry. A repeated publish
of the same frame id is ignored rather than re-rendering, and a result with no `id`
always publishes.

**Publishing a numeric `id` pins that frame, and this is load-bearing.** The image store
keeps the newest captured frame plus the published one. Without the pin, the auto-OCR
loop breaks the Capture Preview in a way nobody would trace back to its cause: the loop
captures a probe frame every 500 ms–5 s, the dHash gate discards most of them as
unchanged, but each probe still replaced the newest frame — evicting the image that the
published `snapshot().scan.id` was still pointing at. The preview would go blank
mid-session while the snapshot still named a frame that no longer existed. The pinned
slot is bounded (one published, one latest), shares bytes through an `Arc` rather than
copying pixels, and is released by `clear`. Source previews are stored separately and
bounded on their own.

`scan` (the command) retains its POC signature, remains the Rust-side OCR
path, and is the one place that still publishes its own result — it is a self-contained
diagnostic path with no caller-side guard to respect. Note the consequence: a result
arriving by that route reaches the view **without** passing a caller's freshness check,
so a caller that also runs its own guard should keep rejecting unexpected frame ids
rather than assuming everything published came through it.

**There is no capture blink.** The forked `capture-core` in `../capture-core` excludes
current-process windows from the display `SCContentFilter`, so the overlay no longer has
to be hidden around each capture and the 80 ms settle delay is gone. Window capture is
unchanged and never included our windows to begin with. That native exclusion is
**deliberately untested at runtime** — it is a user test, not a verified claim.

`regions` publishes the DOM's interactive rectangles. A 16 ms native cursor poll toggles
`ignoresMouseEvents`, keeping capture alive through a mouse drag; it does not test pixel
alpha and does not wait for a foreground-app event. Regions are ignored while the
overlay is hidden, so a hidden overlay never swallows clicks. A window that publishes an
*empty* set gives the mouse back too — the dictionary's window does exactly that between
two lookups, and a window left on screen with nothing in it that still swallows clicks
is worse than one that is merely there.

A rectangle's `focus` flag asks for the keyboard when the pointer arrives on it, on the
rising edge and only then. Scanned words do **not** set it: a word is something to point
at, the keyboard it would be taking belongs to the game being read, and a lookup needs no
focus (see `pointer`). The dictionary's window does set it, so clicks, selection and
scrolling work the moment a reader reaches for it.

The overlay and the dictionary window are **non-activating panels** (`NSPanel` with
`NSWindowStyleMaskNonactivatingPanel`, as the Electron overlay's `type: 'panel'` was).
AppKit cannot be asked for that at creation through Tauri, so each window is re-classed
once it exists, guarded by an instance-size check and with `hidesOnDeactivate` turned off
— it defaults to *on* for panels, which would hide the overlay the moment the reader
clicked back into their game. The outcome is recorded as `window-panel`. `KIMOCHI_NO_PANEL=1`
skips the conversion, which restores the old behaviour: clicking either window activates
Kimochi, and activating an application raises *every* window it owns above the one being
read.

`view_flags({flags})` lets the owning renderer publish `autoOcrEnabled`,
`textOverlayVisible`, `debugOverlayVisible` and `overlayVisible` into the snapshot, so
panels can render those toggles without each keeping its own copy. `autoOcrEnabled` is also
remembered in settings (`autoOcrEnabled`, a machine key: not synced, kept across profile
switches) when it changes, and the next launch starts the snapshot from it.

`watch_source` emits `source-bounds` `{sourceId, bounds, onScreen, fullscreen, settling,
display, scaled}` when the tracked window moves, resizes, changes on-screen state or goes in or out
of full screen, and once whenever it is called (a reloaded page asking again gets the window's
bounds without waiting for it to change). On Windows, while Magpie scales the tracked window, `bounds` (and a
frame's `source_bounds`) are where Magpie draws it, `fullscreen` is true when Magpie scales it full
screen and `scaled` says so; the window's own shape, and so its crop, is unchanged (`platform::scaler`). While the Text Hooker is the input, the overlay watches
the hooked game's window, whatever source was last picked for OCR. It polls `CGWindowListCopyWindowInfo` for one window id ten times a second
rather than re-running a full `SCShareableContent` enumeration per tick, which would be far
too expensive at this cadence, and needs no Screen Recording permission because it reads
geometry, not pixels. `fullscreen` is a full-screen app (on macOS, a window on a full-screen
Space) or a window that fills its display; `display` is that display. `settling` is a
full-screen app away from its display while macOS slides its Space in or out: `bounds` then
stay where it last rested, and the overlay hides its text until it settles. Going in or out of
full screen clears the scan and switches the window's crop to the one saved for that shape.

`activate_source` brings the window itself forward (`platform::activate_window`), switching
to its Space or virtual desktop; on macOS through SkyLight, plus `AXRaise` when Accessibility
is allowed, and the application otherwise.

A second watch emits `source-focus` `{focused, present, held, covered, source_front}` when the answer to
"should the scanned text be on screen at all" changes, and mirrors it into the snapshot
as `sourceFocus`. It is a question about a **window**, not an application: two windows
of one app are two sources and only one of them is being read. The comparison is
against the frontmost ordinary window **of the frontmost application** — the active
app is asked first, then the window server for which of *its* windows is in front.
Not the topmost window on the desktop: Kimochi's own windows float above everything, so
by z-order alone the captured window would never be in front once the overlay was up,
and its text would never come back.

On macOS "ordinary" includes one kind of window above layer 0: a window of the frontmost
application that covers a display, when that application has a Dock icon. CrossOver and Wine put
a game there (layer 26, or just above the shielding window) when it goes full screen from its own
settings, without a Space of its own. While such a game is in front, Kimochi's always-on-top
windows (the overlay, the pop-ups, pinned windows) float one level above it, and they go back to
their own level when it steps down (`platform/macos/raised.rs`; the evidence log's
`over-raised-game`).

Three rules make it usable rather than merely correct. A **display** capture is always
in front, because there is no window whose focus could be lost. On macOS it carries
`display_app` instead, the pid whose window is on top on that display (ours aside): the overlay
notes it when it scans and shows the text while it is the same. While one of Kimochi's
**own** windows is the frontmost ordinary window the previous answer is *held*, because
hovering the scanned text focuses the overlay and clicking the dictionary focuses the
popup — recomputing then would hide the text being read and close the popup that took
the focus. While one of Kimochi's **ordinary** windows has the keyboard (the main window,
mini mode, Settings, Diagnostics, Dictionary settings, onboarding), the text stays only
while none of those windows covers it: the answer is then `source_front` — whether the
captured window was in front the last time another application was — unless a visible,
unminimised Kimochi window intersects one of the overlay's text boxes, in which case it
is false with `covered: true`. Both sides are cached in desktop points and kept current
by events (`cover.rs`): each window's move, resize, focus, minimise, show and hide, and
the overlay's `overlay_text_boxes`, which it sends whenever its text or the source moves,
*whether or not the text is drawn* — hidden text that reported nothing would count as
uncovered and come straight back. A change that flips the answer wakes the watch at once.
Where window frames are not trustworthy (Wayland, and gamescope / Steam Deck Gaming Mode)
every visible Kimochi window counts as covering, which is the old rule: the text goes
whenever Kimochi itself is in front. The Text Hooker's card counts as text on every desktop; the
layer-shell overlay reports only the card, since it draws its OCR text whoever is in front (#481). Any other application takes precedence immediately. With no frontmost
application at all the last answer stands rather than a guess being made, and an
application with no ordinary window on screen answers with window `0`, which matches no
real window while still identifying who has focus.

The overlay clears its text *and* republishes its hit regions at once when this closes:
an invisible rectangle that still takes the mouse is worse than a visible one.

`pointer` `{x, y, over, blocked, gate, hover, down, shift, ctrl, alt, meta}` carries the desktop
cursor and the held modifiers to the overlay. It goes out on a move, a modifier or button
edge, and when Shift's gate (`gate`, `state::ShiftGate`) opens or shuts, which it can with the
pointer still (and on Wayland, positions stop being read once it has shut unless
`overlayHoverLookup` is on and the overlay has visible regions, in which case `hover_pointer_demand`
polls the compositor cursor at ~31 Hz). `hover` is true
only with `overlayHoverLookup` on, once the pointer has stayed slow for 120 ms
(`state::HoverIntent`; faster than 900 units a second is travelling); it goes out when it
flips. It is false while a button is down and after a release until the pointer moves 3
units, so a click on resting text (advancing a game) closes the pop-up and the release does
not reopen it. The overlay then hands the sample to the dictionary with the lookup key held
(`ui/scan-input.ts` `withHoverKey`), except over a pop-up or with a button down; where the
overlay has the mouse itself, its real moves get the key too while `hover` holds
(`rekeyForHover`). It never opens the gate, so the words keep letting clicks through, and a
shown pop-up no longer takes the next click (`catching`): the click reaches the game and
native's dismiss closes the pop-up. The overlay is click-through except over
the words themselves and the reader's own application owns both the pointer and the
keyboard, so it sees no `mousemove` of its own until the pointer is already on a word,
and no `keydown` at all. That costs two things: the proximity effect, whose job is to
say a word is *there* before it is pointed at, and the lookup itself, because Yomitan's
scan trigger is a modifier.

Both are answered by this one event. The overlay turns each sample into an ordinary
`pointermove` for the original `TextScanner` (`ui/scan-input.ts`), so a lookup needs no
focus at all — which is what lets somebody hold Shift over a word while their game keeps
the keyboard. The modifiers are read off the same `CGEvent` the cursor position comes
from, so this needs no macOS grant that capture did not already need.

It is bounded rather than streamed: only while the overlay has regions published and is
visible, only while the cursor is over the display it covers, and at half the cursor
poll's rate *while moving* — a modifier or button change is sent at once, because
holding Shift without moving is how a reader asks for the word already under the
pointer. One last sample with `over: false` is sent on the way out so the effect fades
instead of freezing lit. `blocked` marks a point another window claims: over the
dictionary, the text under the pointer is the popup's own.

Popups never have the keyboard either, so the same samples reach them. The Log's Yomitan
popup window gets `popup-host:pointer` `{x, y, down, shift, ctrl, alt, meta}` while the
pointer is over it, and the overlay's own samples over a Yomitan popup go into that popup:
each hands the sample to the innermost popup under it (`replayIntoPopup` in
host/popup-bridge.js), whose scanner opens Yomitan's nested popup.

### The Yomitan API pop-up stack

`show_popover({term, cursorX, cursorY, anchor?, width, height, baseUrl, …, level?})` opens
the API pop-up (`cursorX/Y` and `anchor` in desktop points: from a pointer event, through
`desktopPointOf`, see Webview scale below); `level` (0–4, default 0) is its place in a stack of windows,
`reader-popup`, then `reader-popup-2` … `reader-popup-5`, each built the first time the
one below it shows. A word Shift-scanned inside the pop-up at one level opens the next;
showing a level closes those above it. `hide_popover({level?})` closes a level and every
one above it (default: all), and a click inside a pop-up closes only the ones on top of it.
`sentence` is the text the word was found in (the card's sentence), and `sentenceWord` where `term`
starts in it (UTF-16), the occurrence the reader looked up, found by the text before it
(`wordInSentence` in ui/scan-text.ts); `popover:show` carries both, and a card bolds that
occurrence when `cardBoldWord` is on (default on).

- `popover:show` is addressed to one level's window.
- `popover:hide` `{level}` goes to every window: the lowest level that closed. The Log and
  the overlay clear their scanned word only when level 0 closes.
- `popover:pointer` `{x, y, screenX, screenY, shift}` goes to the pop-up under the pointer
  (`x`, `y` in its own viewport), so Shift-scanning inside it needs no focus.
- `popover:cards` `[{x, y, width, height}]` (desktop points) lists the visible pop-ups. The
  Log has the keyboard and keeps getting the pointer's moves over a pop-up; it does not scan
  the line under one.

**Gaming Mode.** Gamescope draws the app in front and one overlay, never a pop-up window of
Kimochi's, so there `show_popover` opens no window: the page that called it (the overlay or the Log)
draws the pop-up in a frame of its own (ui/popup-frames.ts). Native sends that window `popover:frame`
`{host, level, event, payload}`: `place` `{x, y, width, height}`, `show` `{focus}`, `hide`, and every
event above that is addressed to one level's window, which the page hands to its frame. `cursorX/Y`,
`anchor` and `popover:cards` are then the calling page's CSS pixels, which differ from desktop points
in the Log, zoomed by `KIMOCHI_GAMESCOPE_UI_SCALE` (`pagePointOf`,
frontend/texthooker/lib/popupFrame.ts).

### Notebook terms on the overlay

The overlay underlines the current session's Notebook names and terms and opens an entry's card in
place of the dictionary's pop-up (ui/notebook-terms.js). The Log window owns the Notebook, so these
events go between the two (frontend/texthooker/host.ts):

- `notebook:terms-request` asks for `notebook:terms` `{patterns: [{entryId, text, priority}]}`,
  longest first, which the Log also sends on every change to the Notebook and every session switch.
- `notebook:card-request` `{id, entryId}` is answered with `notebook:card` `{id, card}`: the
  entry as the card shows it and the card's measured size, `{entry, width, height}`, or null for an
  entry that is gone.

The overlay opens the card itself: `show_popover` with `kind: 'notebook'`, `notebookEntry`, and
`notebookLookup`, what a word Shift-scanned inside the card is looked up in (null: nothing).
`{engine: 'api', baseUrl, …}` is the Yomitan API, which opens the next pop-up of the stack;
`{engine: 'overlay'}` is the dictionary the overlay hosts, which the card has none of and asks for
by event:

- `notebook:dictionary` `{op: 'word', id, text}` is answered with `notebook:dictionary-answer`
  `{id, word}`, the word `text` starts with, or null.
- `notebook:dictionary` `{op: 'lookup', text, sentence, offset, anchor, card}` (rectangles in
  desktop points) opens that dictionary's pop-up beside the card.

`popover:control` `{scroll?, step?, focus?}` drives the first pop-up from the controller. `focus`
is for a Notebook card: `enter`, `exit`, `press` (its Notebook button), `up` and `down` (scroll).

On GNOME, Read along runs in the controller host, a window of its own, which finds the terms in the
Shell's words itself (ui/gnome-notebook.js) and asks the overlay for the card:

- `gnome-controller-command` `{action: 'notebook', op: 'lookup', entryId, text, sentence, rect, at}`
  (`rect` the term and `at` a point on it, desktop points) resolves whether the card opened;
  `op: 'leave'` closes it.
- `gnome-controller-popup-close` closes the pop-up host's dictionary as the card opens.
- `gnome-popup-beside` `{card}` (desktop points) comes before Yomitan looks up a word inside the
  card: its pop-up is another window there, and opens clear of `card`.
- The Shell's `Controller` operation `{operation: 'unmark', index}` takes its highlight off the last
  word, and drops an answer still on its way, when a term is marked by the overlay instead.

### `snapshot()` and the `state` event

Carries the POC fields (`revision`, `scan`, `status`, `logs`, `interactive`, `regions`,
`origin`, `dictionary`, `dismiss`) plus, so panels can stop polling expensive sources:
`source` (the frontend-shaped descriptor), `crop`, `cropEnabled`, `ankiCrop` (the selected
source's Anki crop, or null), `isScanning`,
`autoOcrEnabled`, `overlayVisible`, `textOverlayVisible`, `debugOverlayVisible`,
`frontmostApp`, `sourceFocus`, and `action` `{name, seq}`.

`regions` is keyed by the window label that published each set: the overlay owns the
words it drew and the dictionary popup owns the popup, and a press has to be
attributable to one of them or clicking the dictionary would count as clicking away
from it.

## Actions, hotkeys and input

All input paths converge on one dispatcher, so a keyboard shortcut, a gamepad button, the
gamepad auto-scan trigger, the tray and a panel can never fire two different code paths
for the same action.

| Command | Signature |
| --- | --- |
| `hotkeys_load` | `() -> HotkeysSettings` — defaults merged with overrides |
| `hotkeys_save` | `({hotkeys}) -> {registered, failed}` |
| `hotkeys_reapply` | `() -> {registered, failed}` |
| `trigger_action` | `({name}) -> ()` |

All names live in one list, `actions::ACTIONS`, which the command-contract test reads
and compares against the names the frontend actually calls, so a button cannot ship
against an action that does not exist.

**Commands** — `triggerScan`, `toggleOverlay`, `setCropArea`, `setAnkiCropArea`, `playAudio`,
`selectAndScan`. Bindable to a shortcut or a gamepad button. Rust performs the native
part Electron performed: restoring the overlay for `triggerScan`, `setCropArea`,
`setAnkiCropArea`, `playAudio` and `selectAndScan`, toggling it for `toggleOverlay`, and focusing it for
`selectAndScan`.

**Controller menu items** — `menuScan`, `menuReadAlong`, `menuAutoOcr`, `menuTextHooker`,
`menuRecentText`, `menuKimochi`, `menuSettings`, `menuPause`, `menuPauseScan`,
`menuPauseReadAlong` (`actions::MENU_ITEM_ACTIONS`; names and descriptions mirror `COMMANDS` in
`ui/commands.js`, which Settings shows). The menu's `quick-shot` item runs `quickShot` itself. Bindable, and
unbound by default (an empty `accelerator` registers nothing). Rust restores the overlay; the
overlay runs that item of the radial menu without opening it (`controller.runItem`; on GNOME it
sends `gnome-controller-open` `{item, request}` to the controller host, which answers
`gnome-controller-item-taken` `{request}`).

**View toggles** — `toggleAutoOcr`, `toggleTextOverlay`, `toggleDebugOverlay`. Pure
pass-throughs: Rust does **not** flip these flags. The overlay owns the state and writes
it back through `view_flags`; flipping here as well would toggle twice and leave the
switch looking dead.

**Hover affordances** — `hoverSelectRegionOn/Off`, `hoverSourceOn/Off`. Emit-only, with
no overlay side effect: forcing the overlay open because the pointer crossed the
controller's Source button would be a worse bug than the one the restore behaviour
fixes.

All of them emit `hotkey` `{name, seq}`; everything beyond the native part above is the
renderer's decision.
With Quick Shot on, a `triggerScan` that arrives while its region editor is up does not
start another: with no box drawn it cancels (as Escape), with one it scans it (as Return), and
mid-drag, or within 300 ms of the editor opening, it does nothing (`shortcutPressOutcome` in
`ui/region-select.js`). It is keyed on the action, so every trigger behaves the same.

Accelerators use Electron's exact syntax and defaults from `src/shared/defaults.ts`.
Verified against the parser rather than assumed: `global-hotkey` accepts
`COMMANDORCONTROL` (mapping to Super on macOS) and digit names such as `8` → `Digit8`,
so `CommandOrControl+Shift+8` registers unchanged. Per-key registration failures are
reported in `failed` instead of disabling the whole set silently.

**Mouse buttons.** An accelerator of `MouseMiddle`, `MouseBack` or `MouseForward` (always on its
own, never with modifiers; left and right cannot be bound) is not a global shortcut: the
platform's input hook catches the button and swallows its press and release, only while a button
is bound and the shortcuts are not suspended (`mouse_buttons.rs`). Injected input is never
swallowed. On Windows the hook is the overlay's existing `WH_MOUSE_LL` mouse guard; on macOS an
active `CGEventTap` for other-mouse down/up, created only while a button is bound and only when
Accessibility is already allowed (Kimochi never asks for it for this). Linux has no hook. Where a
button cannot fire, it is reported in `failed` with the reason, and `platform_capabilities`
`keys.mouseButtons` (`available`, `needsAccessibility`, `unsupported`) tells Settings whether to
record one. `keys.anyKey` (Linux Wayland, `xx-hotkey-v1`) lets it record any key the compositor
may take, which then decides; see the Linux shortcut backends below.

**A mouse button as the lookup key** (`overlayLookupKey` = `MouseMiddle`, `MouseBack`,
`MouseForward`; #204). The cursor poll reads whether it is held (`platform::lookup_button_down`:
`GetAsyncKeyState` on Windows, `CGEventSourceButtonState` on the HID state on macOS, XInput 2's
`XIQueryPointer` on X11, with the core mask's middle button as the fallback) and carries it as
Shift, so the gate, the scan, hover, the hook card and the pop-ups follow it unchanged. The same
hooks as the bound buttons decide its clicks (`mouse_buttons::lookup_step`): a press over
Kimochi's own text (the overlay's words, the hook card, a pop-up; `set_over_own`, written by the
poll) is swallowed with its release, any other press passes, and injected input always passes.
The lookup key is read before the shortcut bindings, so a button that is both is the lookup key.
`platform_capabilities` `keys.lookupButtons` says what happens: `consumed` (Windows; macOS with
Accessibility, the tap installed for it), `needsAccessibility` (macOS without: read, never
swallowed), `passthrough` (X11 and the Steam Deck: read without a grab, the click also reaches the
game), `unsupported` (Wayland, and older backends: a button chosen elsewhere is Shift).

**Auto-scan trigger.** The gamepad button in `autoScanSettings.gamepadButton` fires
`triggerScan` after `autoScanSettings.scanDelay` (see `gamepad.rs`), set in Settings → Shortcuts &
Controls. Not while one of Kimochi's windows has focus (the controller works the window there) or
while `autoScanSettings.enabled` is off. With verbose logging on, every press is recorded as
`{check: "gamepad-press", pressed, panelFocused, outcome}`, so a debug report says what it did and
why no scan followed, and the first raw button and axis events gilrs delivers are recorded as
`{check: "gamepad-raw", event, pad, name, active, button|axis, code, value?, standardPressed}`
(presses that arrive as `Unknown` or leave `standardPressed` empty never reach a binding; `active`
false means the press was on another controller than the one read; `vitals` counts the rest).
Always, once per controller per run, its first press is recorded as `{check: "gamepad-first-press",
pad, name, active, button, code, standardIndex, mapping}` and its first press the standard layout
cannot name as the same with `check: "gamepad-unmapped-press"`, so a report without verbose
logging still tells "no input arrives" from "it arrives on another controller" from "it arrives
unmapped".
A change in the connected controllers is always recorded as `{check: "gamepad", connected:
[names], backend, pads: [{name, osName, vendor, product, uuid, mapping, power}]}`, and gilrs's own
warnings and errors (a controller it lists but cannot read) as `{check: "gamepad-backend", level,
message}`. While XInput reads the controllers (Windows, below), `backend` is `xinput`, `pads` is `[{index, name, slot,
connected}]`, `pad` in the press records is the XInput slot (0-3), `code` is XInput's name for the
button, and verbose logging records each change of a controller's buttons as `{check:
"gamepad-raw", event: "ButtonsChanged", pad, name, active, standardPressed}`. Kimochi does not watch
individual keyboard keys in other applications on any platform: a keyboard scan is a
global shortcut (`hotkeys`), which needs no Accessibility or other input permission (a bound
mouse button on macOS is the exception, above).

**Gamepad is owned by Rust, not the webview.** Emits `gamepad`
`{gamepads, activeGamepadIndex, buttonStates, axisStates, overlayNavigation, backend}` in the shape of
`src/renderer/src/hooks/useGamepad.ts`; `backend` names what reads the controllers
(`windows-gaming-input`, `dualsense-hid`, `xinput`, `iokit`, `switch-hid` or `evdev`). The active controller is
`gamepadSettings.preferredGamepadIndex` while that one is connected, else the one a button was last
pressed on, else the first (`pick_active`), so a silent virtual pad listed first (Steam Input,
DS4Windows, ViGEm) does not hide the real one. Each of `gamepads` also carries what it sends right
now, before the standard layout (`raw_activity`): `{name, mappingSource, vendor, product,
rawButtons: [{code, standard}], rawAxes: [{code, name, value}]}`, `standard` null for a button the
layout cannot name and axes only past half way; Settings' button test shows it. Buttons use the W3C standard mapping order, so
`gamepadButton` indices stored by the Electron build keep pointing at the same physical
buttons (a Nintendo-style pad's go by letter, below), and dispatch is rising-edge so holding a button does not repeat. This lives
natively because the whole point of the feature is to fire while a *game* holds focus,
and the overlay that would host a browser gamepad module is deliberately unfocused and
click-through — exactly where WebKit is least likely to report devices.
**Windows backends.** gilrs reads controllers through Windows.Gaming.Input, which lists every kind
of controller but can list one and then deliver none of its input, and delivers nothing while
another app (the game) is in front. So whenever an XInput controller is connected,
`gamepad_xinput.rs` polls `XInputGetState` for the four XInput slots instead: Xbox-style
controllers only, no Home button, no USB ids, read whether or not Kimochi has focus. While gilrs
reads, the poll asks XInput once a second whether a controller has connected; when the last XInput
controller leaves it goes back to gilrs and the DualSense reader.

Without XInput, `gamepad_dualsense.rs` opens DualSense and DualSense Edge HID interfaces for
shared reading alongside Steam. It reads USB report `0x01` and both Bluetooth reports, short
`0x01` and full `0x31`. The HID reader replaces each matching Sony vendor/product entry in
gilrs's list once, in place, and appends any remaining HID pads. Other pads still use gilrs.
The primary index and last press apply across the combined list. The event's `backend` describes
the active pad. The connection log includes `bus` (`usb` or `bluetooth`) for HID pads.
Their `buttonStates` has 25 slots. Positions 17–22 stay false (reserved for Steam Deck controls),
23 is the touchpad click and 24 is the mic button. Short Bluetooth reports have no mic bit.

**macOS: Switch Pro Controller.** `gamepad_switch.rs` reads the Nintendo Switch Pro Controller
(`057e:2009`) from its HID input reports, on its own IOKit thread; every other pad stays with
gilrs. macOS puts the pad in its full report (`0x30`), whose contents its HID descriptor does not
describe: gilrs got nothing over Bluetooth and the report's counter as buttons 1 to 8 over USB.
The simple Bluetooth report (`0x3f`) is read too, and nothing is written to the pad. It takes
gilrs's place in the list as the DualSense does on Windows (`gamepad_slots.rs`), and gilrs's events
for it are dropped. Capture is not reported. Where the sticks rest is learned from the reports.

**Nintendo-style pads** have A and B, and X and Y, the other way round from an Xbox pad. For the
models `nintendo_layout` lists (by USB ids: Nintendo's own and licensed Switch pads), `gamepad.rs`
swaps those two pairs, whichever reader the pad comes through, so an index means the same letter as
on an Xbox pad: 0 is the button marked A. `buttonStates`, `rawButtons[].standard`, `controller-nav`
and every stored binding use that index, and nothing after `gamepad.rs` deals with positions. The
device carries `layout: "nintendo"`, from which `ui/pad-layout.js` names the other buttons (L, R,
ZL, ZR, Minus, Plus). Pads presenting themselves as an Xbox controller (XInput, Steam's virtual
pad) cannot be told apart and stay as reported.

**Unverified:**
gilrs reads HID through IOKit, and whether events arrive on a plain polling thread
without a CFRunLoop has not been tested in-app.

## Output, history and relay

| Command | Signature |
| --- | --- |
| `texthooker_send` | `({text}) -> ()` |
| `clipboard_write` | `({text}) -> ()` — copies to the clipboard (Recent text's Copy, from the overlay, which has no clipboard permission); emits `clipboard:self-write` `{text}` first, so the Log's clipboard input skips it |
| `history_add` | `({text, detached?, groups?, engine?, merge?, frame?, session?}) -> entry` — `session`: the Log session the lines go to (the Log opens it first) |
| `history_add_many` | `({entries: [{text, detached?, groups?, engine?, merge?, frame?, session?}]}) -> [entry]` — as `history_add` for each, in order (merging against the ones before), in one history write and one `settings:changed`: Auto OCR's passages from one refresh reach the Log together. An invalid item is answered `{text, invalid}` and the rest still go in; at most 50 (as many as the history keeps), longer refreshes are sent in batches |
| `history_delete` | `({id}) -> ()` |
| `history_clear` | `() -> ()` |
| `log_recent` | `({limit?}) -> [{id, text, timestamp, source, translation, showTranslation, line: {session, id, uid, text, ts}}]` — the Log's newest lines (open session's `lines.json`, newest first, default 50), whatever their source; the controller's Recent text. `line` is what its menu sends back to the Log (`reader:request` `store` `deleteLine` / `setLineTranslation` / `setLineTranslationVisible`, with `sessionId`) to delete or translate that line |
| `reading_history_append` | `({events: [{op, uid, at, ts?, text?, originalText?, via?, engine?, session?, sessionName?, source?: {window?, app?, exe?}, language?, tz?}]}) -> number` — the Log's lines read, for the reading history; returns how many were kept |
| `reading_history_summary` | `() -> {lines, chars, first, last}` |
| `reading_history_stats` | `({idleSec?, skipFastLines?, dayStartHour?, tz?}) -> {sessions: [{id, name}], buckets: [{day, session, hour, chars, ms, lines, last}]}` — the Stats tab's reading, summed by reading day, session and local hour by the reading-time rule, with stats entries added ("Stats entries and the local stats API"); `tz`: this computer's zone, for backfilled lines from before the history kept zones |
| `reading_history_kanji` | `({sessions?, since?, until?, limit?, idleSec?, skipFastLines?, dayStartHour?, tz?}) -> {…, top: [{kanji, count, fresh}]}` — the kanji read in `sessions` (all when absent) from reading day `since` through reading day `until` (to the end when absent): how many, how many new, and the `limit` (default 60, at most 500) most read |
| `reading_history_export` | `({path, format, idleSec?, skipFastLines?, dayStartHour?}) -> number` — `format`: `json`, `csv`, `exstatic-lines`, `exstatic-stats`; the reading-time settings (defaults 300, true, 4); returns the lines written |
| `ext_relay` | `({target \| null, payload}) -> ()` |
| `yomitan_request` | `({url, body}) -> Value` |
| `tts_speak` | `({text, voiceId}) -> ArrayBuffer` (audio) |

`texthooker_send` copies to the clipboard and broadcasts to the texthooker **WebSocket
server**, which Kimochi hosts because `texthooker-ui` connects *to* us — a webview
cannot listen on a port. Mirrors `src/main/texthooker.ts`: restarts only when the
toggle or URL changes, and warns rather than throwing when the port is taken. The
handshake and every send are bounded by a 2 second timeout, the accept loop re-checks
for shutdown after each handshake, and broadcast happens outside the server lock, so one
stalled client cannot freeze publishing or a settings change.

History add/delete go through Rust with the 50-entry cap applied there, so the overlay
and the Log panel cannot race each other with read-modify-write cycles on one key. Each
change re-emits `settings:changed` for `scannedTextHistory`.

**Reading history** (`reading_history.rs`) is every line read, kept for stats and export apart
from the Log's transcript, which the person trims (Max lines), clears and moves between sessions.
The Log (`frontend/texthooker/core/history.ts`) reports each line it logs (`add`), each change to
its text (`edit`: a fuller reading, or Edit line) and each line deleted from it (`delete`: a
misreading, or fragments a fuller reading replaced), in batches a second apart and on every Log
flush. Notes are not reading and are never sent. Native appends them to
`<profile>/reading-history/YYYY-MM.jsonl` (UTC month of `at`, one JSON object per line, only ever
appended to) and folds them by `uid` when read: the latest text wins, the first `ts` stays, and a
`delete` drops the line. Clearing the Log, its line limit, deleting a session and screenshot or
audio retention never remove history. The first call in a profile copies every session's
`lines.json` into `backfill.jsonl` (lines marked `backfilled`; a live record of the same `uid`
wins); that file's presence means the backfill ran. A profile copied into an account takes its
history with it (`profile::copy_profile_data`). Sync carries it as the `history` collection:
each computer pushes only its own events, as chunks of one file's events from one UTC hour (at
most 50 events and 192 KB: `<device>/<YYYYMMDDHH>.<n>`, `b…` from the backfill), so a new line
changes only the last chunk of its hour; other computers' chunks are kept as they arrive in
`reading-history/devices/<device>/<chunk>.json`, never pushed back, and fold in with this
computer's events in the order they were made. A line deleted on one computer is gone from the
history on all of them.

Characters are counted by one rule everywhere, the Log's footer included (`countChars`,
`frontend/texthooker/core/charCount.ts`, and `reading_history::count_chars`): every code point but
Unicode punctuation, symbols, separators and control characters, as GameSentenceMiner and
exSTATic count (GSM also counts line breaks inside a line; exSTATic also counts `!`, `・`, `〜`
and emoji).

Export (the Log's ⋯ → Export reading history) writes: `exstatic-lines`, exSTATic's lines CSV
`uuid,given_identifier,name,line,time` (BOM, `time` in epoch seconds; `uuid` is the session id,
`given_identifier` the hooked game's executable or else the session name), which exSTATic imports
and GameSentenceMiner's exSTATic import reads; `exstatic-stats`, exSTATic's stats CSV per session
and local day (`chars_read` by the rule above, `time_read` seconds), which names the media in
exSTATic; `csv` and `json`, every field, with `read_ms` and `skipped`.

**Reading time, skipping and days** follow one rule everywhere: the footer (live), the session
list, the exports and the Stats tab (`frontend/texthooker/lib/readingTime.ts`, natively
`reading_history::credit`; `scripts/fixtures/reading-time.json` holds the cases both are tested
with). A line counts the time until the next line, at most 2.5 × what a line its length takes at
the session's slower pace (the 25th percentile of characters a second of its last 200 lines of 5+
characters followed by a 1–300 s gap; 3 s a character before 5 are measured), between 2 s and
`idleSec` (`afkThresholdSec`, "Max time per line", default 300). The live footer's clock
stops when the last line's allowance runs out, so it never runs backwards. With "Ignore skipped
lines" on (`skipFastLines`, default), three or more lines of 12+ characters each under a second
apart were skipped: no characters, lines or time (the footer takes back the run's first lines when
the third arrives). A reading day starts at "Day starts at" (`dayStartHour`, 0–6, default 4) local
time (`readingDay`, `reading_day`). The footer shows a speed once 5 lines are counted.

`ext_relay_listen` registers a Tauri `Channel` for the calling window. Native forgets it when
that window's page starts loading again (reload or navigation) and when the window closes, so a
page that does not register one (Yomitan's overlay host) gets events, never a dead channel left by
the previous page. `ext_relay` sends `{from: <sender label>, to: target, seq, payload}` directly
over that channel for addressed messages, using Tauri's fast body transport for large results.
Without a channel it emits `ext-relay:<target>`
for an addressed message, or `ext-relay` when `target` is null. Receivers subscribe to
both their addressed event and the broadcast event. Separate event names keep large replies
out of unrelated WebViews; receivers still check addresses and deduplicate per-sender sequences.
Deliberately generic: no Yomitan knowledge lives in Rust.
`ext_relay_bytes` is the same addressed transport with a UTF-8 JSON binary request body and an
`x-kimochi-target` header. Native validates JSON without constructing its object tree, stamps the
envelope, and forwards it through the channel. A receiver without a channel uses the event fallback.
`ext_relay_ws_info` returns `{port, token}` for the process's token-authenticated loopback
WebSocket relay (`relay_ws.rs`), used by the extension host's fast lane (`host/ext/lane.js`) when
`BroadcastChannel` is storage-partitioned between origins (WebKitGTK and WKWebView) so large
dictionary lookups bypass `evaluateJavaScript` channel delivery.
It exists so the Log panel and the dictionary settings window can reach the single
dictionary backend in the overlay without standing up a second one.

`tts_speak` POSTs `{text, voiceId}` (plus `language`, the `language` setting, when it is not
`ja`) to `<server base>/api/v1/tts` with the signed-in account's
token (ElevenLabs behind it) and returns the audio bytes; the webviews play them through an
object URL. It refuses when signed out, before sending anything (see the account note under
Settings), and a `401` signs the account out locally. It replaced the webview-side POST through
the HTTP plugin so the token never reaches JS.

`yomitan_request` POSTs JSON to a user-configured Yomitan-compatible API and returns its
JSON — the transport for the Dictionary tab's Test button, tokenize and termEntries.
Electron fetched these from the main process so any address worked; routing them through
the HTTP plugin instead would force the capability file to enumerate ports, while the
URL field is free text. Validation lives here instead: an `http`/`https` scheme, a host,
and never URL credentials or a query string. **Plain HTTP to any host is accepted,
including a LAN address**, which is what the Electron build did — this is the user
pointing the app at their own server. It is **not callable from `overlay`**, which hosts
the extension's own code; that panel-only boundary is what makes the permissive URL rule
safe, since the caller is always our own UI acting on a configured address, no captured
pixels are involved, and only the term being looked up is sent.

The **OCR endpoint** is validated separately and more strictly: HTTPS anywhere, plain
HTTP only on loopback. Auto-OCR calls it on a timer and it carries captured pixels, so
sending those across a network in the clear stays refused.

**Single backend, single database.** `dist/spike/shim.js` (built from `host/yomitan/overlay.js`) is injected into `overlay` only.
The `dictionary` window gets `/spike/panel-shim.js` instead, resolved through Tauri's asset
resolver at window creation so this crate does not compile against a file another
workstream owns. No window sets a data store identifier, so every webview shares one
`WKWebsiteDataStore` and `tauri://localhost` resolves to the same IndexedDB everywhere.
**That is a static reading of the code, not a runtime observation** — the launch smoke
test is to open the dictionary window (Yomitan engine) and confirm its installed dictionary count matches
what the overlay reports.

## Dictionary engines

Hachidori and 10ten run unmodified beside Yomitan through the generic extension host
(`host/ext/`, bundled to `dist/spike/ext-host.js`). This is the native
surface.

| Command | Signature |
| --- | --- |
| `storage_load` | `({extension?}) -> Value` |
| `storage_save` | `({extension?, value}) -> ()` |
| `storage_backup` | `({extension}) -> string \| null` |
| `dictionary_engine_apply` | `({repair?}) -> ()` |
| `dictionary_engine_effective` | `() -> {selected, chosen, effective, ready: {yomitan, hachidori, tenten}}` |
| `hachidori_origin` | `() -> {session: 'scheme' \| 'loopback' \| 'unavailable', port, reason}` (see Hachidori's loopback origin) |
| `hachidori_origin_move` | `() -> ()`: only while `session` is `unavailable`; moves Hachidori to a new port and restarts Kimochi |
| `dictionary_runtime_status` | `({engine}) -> {engine, phase, settingsReady, message, progress?}` |
| `yomitan_profiles` | `() -> {check: 'yomitan-profiles', account, profiles: [{name, language}], current, link} \| null` |
| `extension_window_ensure` | `({engine, reload?}) -> {label, action}` |
| `ext_save_file` | raw bytes, header `x-kimochi-filename` (percent-encoded) `-> {saved, path?, bytes?}` |
| `linux_speech_voices` | `() -> [{voiceURI, name, lang}]`: speech-dispatcher's voices (one per voice, not its variants; its default module first), empty without speech-dispatcher. Linux only |
| `linux_speech_speak` | `({request: {id, text, lang?, voice?, rate?, pitch?, volume?}}) -> 'end' \| 'cancelled'`, once spoken; `voice` is a `voiceURI` (`<module>/<voice>`). Linux only |
| `linux_speech_cancel` | `({id}) -> ()`: stops that utterance, now or before it starts, never a newer one. Linux only |

The `linux_speech_*` commands give extension pages browser speech on WebKitGTK builds without
`speechSynthesis` (Ubuntu's, the AppImage's): `host/ext/speech-synthesis.js` installs
`speechSynthesis` and `SpeechSynthesisUtterance` in every extension document on Linux that lacks
them, and sends `speech` calls (`voices`, `speak`, `cancel`) to the hub, which runs these commands
(`platform/linux/speech.rs`, SSIP on speech-dispatcher's socket). Hachidori's default pronunciation
source ("Speech: reading") speaks through it.

`ext_save_file` keeps a file an engine's settings page downloads (`<a download>` on a `blob:` or
`data:` URL: Hachidori's backup, debug info and Anki add-on), which a webview frame has no download
UI for. The page's host (`host/ext/page.js`) reads the bytes and hands them to its window's
document, which sends them as the raw body; native shows a save dialog with the suggested name
(directories and reserved characters stripped) and writes the file (see "Save dialogs" for
where the dialog opens and where the file goes when that place is read-only). `saved: false` when the
dialog is cancelled. Only the `dictionary` and `welcome` windows may call it. Web links in those
pages, and `window.open`, go to the system browser through the hub's `tabs.create` path.

`dictionary_runtime_status` and the `dictionary-readiness` event describe **lookup** readiness,
separately from extension-download readiness. `settingsReady` becomes true once the host's
background/offscreen contexts have initialized, so its settings can open while data downloads.
Settings buttons stay hidden until then. `phase` is `starting`, `downloading`, `installing`,
`setup-needed`, `ready` or `failed`; `progress` is a percentage when the engine supplies one.
The overlay publishes changes through `report` (`check: "dictionary-readiness"`); native keeps
the latest value per engine so newly opened Settings and onboarding see the current state.
Native stamps each stored value with a rising `seq` (`0` for the "nothing reported yet"
default); a window keeps the higher one, because its first `dictionary_runtime_status` answer
can arrive after a newer event.
Hachidori uses `hd_status` and observes `hd_setup_progress` without starting any installation.
10ten uses the same `options` runtime port as its options page (`dbstateupdated`); every data
series must be `ok` and database updates idle. Yomitan requires an installed, enabled dictionary.
These adapters leave upstream extension files unchanged. Engine hosts can be reachable before
their data is ready: settings work during setup, while overlay/transcript lookups stay gated.

`storage_load` / `storage_save` persist `chrome.storage`. Without `extension` they read and
write Yomitan's `chrome-local.json`, exactly as before; with an engine id they use
`chrome-local-<id>.json` beside it (OwOtan, which the Yomitan host runs at the app origin in
Yomitan's place, passes `owotan`: its settings never mix with Yomitan's). The id must match `[a-z0-9-]{1,32}` or the call fails
with `invalid:`, so it can never name a path (`src-tauri/src/chrome_storage.rs`). The macOS dev
build (`tauri dev`, unbundled) has a WebKit store of its own, so its engines use
`chrome-local-<id>.dev.json` instead, seeded once from the shared file
(`extensions::SEPARATE_EXTENSION_STORAGE`): a shared list always described the other build's
dictionaries, and each launch's reconcile emptied it for the other.

- `storage_save` writes a temp file unique to the write, flushes it to disk and renames it over
  the file, after keeping the replaced version as `<file>.prev` (a hard link). A crash or a
  second Kimochi process writing at the same time leaves a whole file, old or new.
- `storage_load` answers `{}` only when the file and its `.prev` are both missing. A file that
  is not a JSON object is moved aside to `<file>.corrupt-<epoch ms>` and `.prev` is loaded (and
  put back in place); a missing file with a `.prev` loads the `.prev`. Either records
  `{check: 'storage-recovered', file, from, reason: 'corrupt' | 'missing', error, quarantined}`.
  With no usable `.prev`, or on any other read error, it fails (`storage-load-failed` is
  recorded) and never answers `{}`: callers must then not write. The extension hub retries three
  times and then runs the session on its seed without saving (`ext-host-storage-load-failed`,
  `action: 'read-only'`); Yomitan's start fails rather than writing default options.

`storage_backup` copies an extension engine's `chrome-local-<id>.json` to
`chrome-local-<id>.json.bak-<epoch ms>` beside it and answers that name (`null` when there
is no file). Only the newest 10 `.bak-` copies of a file are kept (likewise `.corrupt-`). `extension` is required and must be an engine id, so Yomitan's file is never
backed up or rewritten through it. The overlay's hub calls it before resetting metadata that
describes extension data missing from this launch's WebKit store: the file is shared by every
launch (it is named by the app identifier), the WebKit store is not (a bundle and the bare dev
executable get different ones). Records
`{check: 'storage-backup', extension, file}`; the host then reports `ext-host-storage-desync`.

**The effective engine.** No engine is bundled (see "Dictionary engine downloads" below), so
the engine the windows run is the *effective* one: the setting's host engine when its files
can be served, else `none`. `none` installs neither the Yomitan shims nor the generic host;
lookups answer "No dictionary is set up yet. Choose and download one in Settings →
Dictionary.", and the Log and the dictionary window say the same. Native's preludes carry the
effective engine, and the overlay mirrors it (`dictionary_engine_effective`), so a selected
engine whose files are missing (a removed download, a pin bump still downloading) never leaves
a window running a dead host. `dictionary_engine_effective` answers `selected` (the setting's
host engine for the language being learned), `chosen` (the setting's host engine as stored),
`effective`, and `ready` per engine.

**The engine follows the language.** 10ten reads Japanese only; Hachidori reads the languages its
pinned release has language packs for (`extensions/hachidori.languages.json`, read from the
release's `vendor/languages/registry.js` by `scripts/sync-extension.mjs`; Chinese, simplified or
traditional, is its one `zh`), `DICTIONARY_ENGINES[…].languages` in `ui/settings.ts` and
`extensions::reads_language`. `yomitanSettings` is this computer's while `language` is the
account's, so the stored choice is never rewritten: while `language` is one an engine cannot read,
a stored `hachidori` or `tenten` stands for Yomitan (`extensions::selected_engine`,
`effectiveDictionaryEngine`), and Settings → Dictionary shows it disabled with the reason. A `language` write (Settings, Sync, an account switch) moves
the reader windows when that changes the effective engine, as a finished download does
(`dictionary-engine-follow`). A launch only ever downloads the stored choice (`chosen`).

**Hachidori follows the language** (`ui/hachidori-languages.ts`). Hachidori keeps a profile per
language (its own dictionaries, settings and Anki templates). When Hachidori starts in the overlay,
when `language` changes and after an account switch, the overlay brings its lookups to the
language's profile with Hachidori's own requests: `hd_profile_add` (a copy of the settings in
use) when it has none, `hd_options_write` to turn on its experimental "Multiple languages" switch,
and `hd_language_selection_write`. Dictionaries are never installed or removed; Hachidori's
settings open on the profile lookups use, and import into it. Japanese on a Hachidori that never
had another language writes nothing. Reports: `hachidori-language` `{language, profile}`,
`hachidori-language-step`, `hachidori-language-failed` (retried a few times while the engine
starts).

**Yomitan profiles follow the account** (Built-in Yomitan only; `ui/yomitan-profiles.ts`).
`yomitanProfiles` (machine key, unset until written) is
`{<account key, or "local">: {profile, language, chosen?}}`: the name of the Yomitan profile the
account uses (Yomitan gives profiles no id; a renamed or deleted one is found again by language,
or falls back to the default profile, and the link is repaired), and the language it was made
for. The overlay, which hosts Yomitan's backend, resolves it when Yomitan starts, when
`language` or `yomitanProfiles` changes, and on `account-changed` after a switch: the linked
profile; else the current profile if its `general.language` is the language's Yomitan code
(`zh-Hans`/`zh-Hant` → `zh`); else another profile in it; else the default profile if no other
account uses it and it has no dictionary enabled (it takes the language); else a new profile named
after the language, a copy of the default profile's options with `general.language` and Yomitan's
`data/recommended-settings.json` for it (dictionaries untouched). It switches `profileCurrent`
through `modifySettings` and records the link. Never linked and Japanese at Yomitan's start, it
does nothing. It reports `{check: 'yomitan-profile', account, language, plan, profile, index}`
for each change and publishes the profiles through `report`
(`check: 'yomitan-profiles'`), which native keeps for `yomitan_profiles` and re-emits as the
`yomitan-profiles` event. Settings → Account writes a link with `chosen: true`.

`dictionary_engine_apply` refuses with `invalid: <engine> is not downloaded` when the setting
names an engine whose files are missing, so a switch never reloads the windows into a host
with no files; Settings and onboarding switch only once the download is ready. With
`repair: true` (the overlay's startup repair of a stale mirror) it reloads into the effective
engine, `none` included, whatever the setting says. Otherwise it reloads
(`location.reload()`) every extension-hosting window that exists, in this order: `overlay`, `log`, `dictionary`, `popup-host`, `welcome`. Call
it after saving `yomitanSettings.popupType` and writing the `localStorage` mirror
`kimochi.dictionaryEngine`: the reload re-runs the document-start scripts, which read the
new engine. The mirror and the prelude name the *host* engine: `'builtin'` resolves to
`yomitan`, and `'custom-api'` to `none`, because the Yomitan API engine splits and looks words up
through the browser's Yomitan and needs no host (the overlay installs its lookups itself), so
switching to or from it reloads the windows like any other switch, and a switch to it is never
refused for a missing download. A window not built yet needs nothing, because its prelude reads the store when
it is built. Call it once per switch: Settings is the only caller on a switch (the overlay
calls it only from its startup repair of a stale mirror). An engine written by `kimochi settings set` has no page to call it, so native applies it itself (`settings.set`). The Log comes back on Settings →
Dictionary because Settings records its route in `sessionStorage` first
(`kimochi.engineSwitch`); other in-page state that is not
persisted is dropped, and the transcript is history and comes back. Records
`{check: 'dictionary-engine-apply', engine, reloaded, failed}`. It also settles the
extension windows (below): any other engine's `ext-<id>` window is closed, the active
engine's is reloaded with the rest, or created in a later main-thread turn when there is
none yet; each step records `{check: 'extension-window', engine, label, action}` with
`action` `closed`, `reloaded` or `created`.

**Extension windows.** Each extension engine's background document (and Hachidori's
offscreen document, an iframe inside it) runs in a hidden window of its own, labelled
`ext-hachidori` / `ext-tenten`, whose top document is
`<origin>/__kimochi/ext-background.html?engine=<id>`. As a top document on the extension's
own origin its IndexedDB and OPFS are first-party and survive a quit; as an iframe of the
overlay (the earlier design) WebKit kept them only for the session, so Hachidori's imported
dictionaries and 10ten's `jpdict` database were gone after every relaunch. Native creates
the window at startup when the active engine is an extension engine, and on a switch as
above. The window is never shown and never focused: `visible(false)`, `focused(false)`,
`focusable(false)`, `skip_taskbar`, no decorations, 1×1 (never shown, so not content-protected), background
throttling off like the overlay's, and it is not a panel, so `panel` refuses its label. On macOS
it is then ordered in behind everything, fully transparent and click-through, with WebKit's
occlusion detection off (`platform::keep_engine_in_foreground`): hidden, its web process idled at
background priority and the first lookup after a pause was slow. `KIMOCHI_NO_ENGINE_GHOST` keeps it
hidden. Its
document-start scripts, for all frames, are the platform prelude, the label prelude
(label `ext-<id>`, no frame band, no popup host) and `ext-host.js`; never a Yomitan shim.
Its navigation allowlist is the engine's own origin (and `about:blank`). It shares the one
website data store with every other window.

`extension_window_ensure` is the overlay hub's way to ask for it when it starts:
idempotent (`action: 'kept'` when it exists), `created` otherwise; `reload: true` (a retry
after a failed start) reloads an existing one (`reloaded`). It refuses an `engine` that is
not the active extension engine (`invalid:`), so an overlay still running the previous
engine cannot bring that window back. Records `{check: 'extension-window', engine, label,
action, cause: 'ensure'}` (`cause` is `startup` or `apply` for native's own calls; a failure
records `action: 'failed'` with the error).

**Origins.** Each extension is served from its own custom scheme, named by its id:
`hachidori://localhost/` and `tenten://localhost/` on macOS and Linux,
`http://hachidori.localhost/` and `http://tenten.localhost/` on Windows (Tauri's WebView2
bridge, as for `tauri://` and `capture://`). `/<path>` is `dist/ext/<id>/<path>`,
`/__kimochi/<path>` is `dist/spike/<path>`, and anything else, a directory path (`/`, a
trailing slash) or a `..` segment (also percent-encoded) is a 404. A bundle checks the
embedded file list first, because Tauri's asset resolver would otherwise answer a missing
file with `index.html`; `tauri dev` reads `dist/` from disk. Every response carries
`Access-Control-Allow-Origin: *` and `Cache-Control: no-store`, with a `Content-Type` from
the file extension (`.js`/`.mjs` `text/javascript`, `.wasm` `application/wasm`, fonts,
images, audio; `.ljson`, `.idx` and anything unknown `application/octet-stream`). The
`overlay`'s navigation allowlist accepts these origins (WebKit asks it about subframes);
each `ext-<id>` window accepts its own engine's origin only; the panels and `popup-host`
set no allowlist.

**Document-start scripts.** `overlay`, `log`, `dictionary`, `welcome` and `popup-host` get,
for all frames: the platform prelude; the label prelude (`__kimochiPanelLabel`, frame
band, popup host, plus `__kimochiDictionaryEngine` and `__kimochiExtensionOrigins`); their
Yomitan shim (`shim.js` in the overlay, `panel-shim.js` elsewhere, both built from `host/yomitan/`); then
`ext-host.js`. Exactly one shim installs, depending on the engine. The overlay is named
`overlay` but stays outside the frame bands, numbering from 0. `__kimochiDictionaryEngine`
comes from `yomitanSettings.popupType` when the window is built (`builtin` is `yomitan`),
except in a frame on an extension origin, which is always that extension's engine: it
cannot read the app origin's `localStorage` mirror, and the prelude keeps its build-time
value across a reload. A debug build without `ext-host.js` records `ext-host-missing` and
builds the window without it; a release build refuses, because a bundle without it is broken.

**IPC and extension code.** Tauri injects `__TAURI_INTERNALS__`, the invoke key and
`withGlobalTauri`'s `__TAURI__` into each window's main frame only, and counts the
registered extension schemes as *local* origins for the ACL. An extension-origin iframe
(an options page in `dictionary`, the offscreen document) has no IPC and reaches native
through its top document by `postMessage`. The `ext-<id>` windows are the one place an
extension-origin document is a main frame, so the extension's own background script runs
next to `__TAURI__` there. Two things contain it:

- **Capability.** `capabilities/extension-windows.json` covers `ext-hachidori` and
  `ext-tenten` only, and grants `core:event:allow-listen` (the host hears `ext-relay`) and
  `http:default` with exactly `network.json`'s URL scope (the background and its offscreen
  frame download dictionaries through plugin-http themselves). No emit, window, webview,
  shell, fs, dialog or clipboard permission, and no other capability lists these windows
  (`scripts/http-scope.test.mjs` checks both). Plugin commands are subject to this ACL.
- **Invoke guard.** App commands are not (the app defines no ACL manifest), so `main.rs`
  wraps `generate_handler!`: a call from a webview whose label starts with `ext-` is
  rejected with `invalid: <command> is not available to an extension window` unless the
  command is in `extensions::EXTENSION_WINDOW_COMMANDS`: `ext_relay`, `ext_relay_listen`,
  `ext_relay_bytes`, `ext_relay_ws_info`, `report` and `anki_connect_relay`.
  Storage, capture and window commands are the hub's, in the overlay, and are refused
  there. Each refused command is recorded once per launch as
  `{check: 'extension-window-command-refused', window, command}`.

`ext_relay` accepts any window label as sender and target, so the extension windows relay
like the Log; nothing native checks a sender's origin.

### Hachidori's loopback origin

Hachidori imports on several threads only when its pages are cross-origin isolated. WebKit never
isolates a page served by a URL scheme handler, and WebView2, which does, cannot load a worker's
own workers from `http://hachidori.localhost` (Hachidori's pthreads), so its engine would never
start (`platform::CROSS_ORIGIN_ISOLATION` is false: the scheme sends no COOP/COEP). So
`loopback.rs` also serves Hachidori's tree (exactly what its scheme serves, `extensions::lookup`)
over HTTP at **`http://127.0.0.1:<port>`**, with the manifest's COOP/COEP, and that becomes
Hachidori's origin (`platform::extension_origin`) once its storage lives there, on macOS, Windows
and Linux. 10ten keeps its scheme.

- **Port.** Part of the origin, so chosen once and kept in `extension-origins.json` (app data
  directory, entry `release`, preferring 27631, the next free one up to 24 above on a first run).
  A dev build uses the installed app's entry and port, since it shares the app's webview store
  and `chrome-local-hachidori.json` (when there is no `release` entry yet, it adopts its old `dev`
  one). The exception is the bare macOS dev executable, which has a WebKit store and storage file
  of its own: it keeps entry `dev`, preferring 27632. Bound before any window is built. If the saved port is taken after the
  switch, Hachidori does not start (`extension_window_ensure` fails with `unavailable: …`) rather
  than show no dictionaries or load another program's pages; `{check: 'hachidori-origin'}` in the
  log says which session it is (`scheme`, `loopback`, `unavailable`) and why (`hachidori_origin`
  answers the same): a port Windows reserved (Hyper-V, WSL and Docker reserve ranges at boot,
  refused as access denied) is told apart from one in use.
- **Moving off a port that cannot be bound.** While Hachidori is `unavailable`, Settings →
  Dictionary offers to move it (`hachidori_origin_move`, after the user confirms). The entry
  records the port under `abandoned` (never bound again for it), and Kimochi restarts. The next
  launch binds the preferred or next free port, skipping abandoned ones, and switches to it at
  once (`reason: 'moved'`): the dictionaries stay in the old origin's storage, untouched, and
  Hachidori starts empty, so its setup downloads them again, while its settings (`chrome.storage`,
  a native file) carry over. Nothing is copied from the scheme origin, whose data predates the
  abandoned port's. With no free port at all it stays `unavailable`. Records
  `{check: 'hachidori-origin-moved', from, abandoned}`.
- **Who may load it.** `Host` must be `127.0.0.1:<port>`; a request carrying `Origin` or
  `Referer` must come from the loopback origin, the app origin or (dev) the dev server, else 403
  (`{check: 'hachidori-loopback-refused'}`). It serves only the public extension release and host
  scripts, never user data; the dictionaries stay in WebKit's storage.
- **Sharing → Link** (`relay_link.rs`, `host/ext/relay-link.js`). A Hachidori relay admits
  `/link` only from `chrome-extension://`, `moz-extension://` or `hoshi://hoshidicts` (403
  otherwise), and a page cannot choose its WebSocket's `Origin`. So in the background page a
  `ws://<host>:<port>/link` socket opens `ws://127.0.0.1:<port>/__kimochi/relay-link?to=<host>:<port>`
  instead: only from the loopback origin itself, it repeats the upgrade to the relay's `/link`
  (and nothing else) with `Origin: hoshi://hoshidicts`, answers with the relay's status (101, or
  its 403/503; 502 when unreachable), then copies bytes both ways without parsing frames
  (TCP_NODELAY on both legs). `{check: 'hachidori-relay-link', ok, to, ms | why | status}` per
  attempt, a repeated failure only once. On the scheme origin linking is unchanged.
- **IPC.** Tauri treats the page as remote, and remote pages never reach app commands, so the
  extension window's commands are also the inline plugin **`kimochi-ext`** (`main.rs`
  `ext_ipc_plugin`, permissions from `build.rs`): `plugin:kimochi-ext|ext_relay`,
  `ext_relay_listen`, `ext_relay_bytes`, `ext_relay_ws_info`, `report`, `anki_connect_relay`, same arguments and
  replies as the app commands. Native's prelude sets `window.__kimochiExtCommandPrefix` there and
  the host prefixes those names (`host/ext/primitives.js` `extCommand`). Granted at runtime to
  `ext-hachidori` for exactly that origin, with `extension-windows.json`'s permissions
  (`loopback::add_capabilities`); the plugin itself refuses any window/command pair not in
  `loopback::plugin_command_allowed`.
- **The one-time copy.** Until Hachidori's storage has been copied the session keeps its scheme
  origin (`hachidori://localhost`, `http://hachidori.localhost` on Windows). A hidden window `ext-migrate-hachidori` (15 s after launch) loads
  `/__kimochi/ext-migrate.html?step=export` on the old origin, then `?step=import` on the loopback
  origin (`host/ext/migrate.js`), through these `kimochi-ext` commands, which only that window
  may call (static capability `extension-migration.json` for the scheme page, the same at runtime
  for the loopback page):

| Command | Args → returns | Notes |
| --- | --- | --- |
| `ext_migration_begin` | `() -> {to, page}` | fresh staging directory (`<app local data>/extension-migration/hachidori-<flavor>/`) |
| `ext_migration_put` | raw bytes → `index` | one part (localStorage, a database schema, a record) |
| `ext_migration_exported` | `({records, bytes}) -> {parts}` | the totals the import must reproduce |
| `ext_migration_manifest` | `() -> {parts, records, bytes}` | |
| `ext_migration_get` | `({index}) -> ArrayBuffer` | |
| `ext_migration_done` | `({records, bytes, isolated}) -> ()` | totals must match, and the storage file's `dictionaryState` must not have changed since `begin` |
| `ext_migration_failed` | `({error}) -> ()` | |

  Every record is read back and compared (shape and SHA-256 of each binary part) before
  `done`. A verified copy of the `dictionaryState` the storage file still describes switches
  the **next** launch; a changed one copies again; three failures stop retrying; a loopback page
  that is not isolated records `unsupported` and never switches. The old origin's data is only
  read, never removed. Progress is `{check: 'hachidori-migration', phase}` in the log
  (`started`, `copied`, `stale`, `failed`, `unsupported`). Settings need no copy: `chrome.storage`
  is `chrome-local-hachidori.json`, whatever the origin.
- **Linux.** WebKitGTK also needs JavaScriptCore's `useSharedArrayBuffer` (`main` sets
  `JSC_useSharedArrayBuffer=1` before any web process starts, `loopback::prepare_environment`),
  or `SharedArrayBuffer` stays hidden even on the isolated page.
- **Opting out.** `KIMOCHI_HACHIDORI_THREADS=0` keeps Hachidori on one thread on its scheme:
  nothing is copied or moved. Once Hachidori has moved to the loopback origin it has no effect,
  since going back would leave `chrome.storage` describing dictionaries the scheme origin does
  not have.

## Kimochi account

Optional accounts on the Kimochi server (`https://kimochiapp.com`), in
`src-tauri/src/account.rs` (accounts, switching) and `src-tauri/src/profile.rs` (profiles).

**Accounts.** This computer can be signed in to several accounts at once (on Kimochi cloud and,
in a debug build, the local server); one is active. `accounts.json` in the app data folder lists
them (key `<cloud|local>-<user id>`, server mode, user id, cached user and usage, never a token)
and which is active (`null`: none). Each token (`kmc_…`) lives alone in `accounts/<key>.json`
(mode 600 on Unix) and is sent only as `Authorization: Bearer` to its own account's server. No
command or event carries it. The server in use (`serverSettings.mode`) follows the active
account; `account::token()` answers only for the active account on that server. The single
`account.json` / `account-local.json` of earlier versions are imported once: the account that was
in use becomes active, with a copy of the Local profile as its data.

**Profiles.** Every account has its own profile folder, `<AppLocalData>/profiles/<key>/`, holding
`sessions.json`, `sessions/`, `presets.json`, `stats.json`, `profile-settings.json` and its
`sync/` state; the Local profile (no account) is `<AppLocalData>` itself, as before. Settings are
one live `settings.json`: machine keys (`profile::MACHINE_KEYS`: window places, capture source,
scan history, server choice, OCR engine, dictionary engine, …) and every secret (`is_private`)
belong to the computer and are shared by all profiles; everything else is the profile's and is
swapped on a switch (the profile not in use keeps it in its `profile-settings.json`).
`texthookerSourceSessions` follows the profile but is not synced. A switch (`account_switch`):
holds the Log so its pending writes reach the old profile, saves the current preferences to the
old profile, prepares the new one, writes its preferences into the live settings (emitting
`settings:changed` per key), sets `serverSettings.mode`, and reloads the windows that show
profile data (`log`, `settings`, `diagnostics`, `sync-log`). An account's profile is
made the first time it is used here: a **copy** of the Local profile when the account has nothing
synced (`GET /api/v1/sync/status` `records: 0`), otherwise filled from the server before the
windows reload (or empty when the server cannot be reached; it fills in once online). Each case
is written to the sync log. Nothing is merged across accounts.

The webviews address profile files as `<root>/<path>` under `BaseDirectory.AppLocalData`, with
`root` from `profile_current` (`frontend/texthooker/core/profile.ts`); paths stored inside the
files (a notebook image's `path`) stay profile-relative.

**Local accounts.** An account can also be kept only on this computer: an entry with
`kind: "local"`, key `device-<16 hex digits>`, an empty `mode`, and a `user` holding just its name
(`displayName`) and picture (`avatarUrl`, a PNG, JPEG or WebP `data:` URL of at most 400 KB, shrunk
by the webview). It has a profile like any account, which starts empty with the default
preferences, but no token, server, Kimochi Cloud or Sync: `signedIn` is always false and it never
`needsSignIn`. The Local profile can be given a name and picture too (`localProfile` in
`accounts.json`).

In a debug build, `KIMOCHI_SERVER=local|cloud` in the environment overrides
`serverSettings.mode` (`npm run dev:local` sets `local`); release builds ignore it. It only picks
where the run starts: choosing the other server in Settings → Account (`account_set_server`) or
switching to an account on it releases the pin for the rest of the run (written to the sync log),
and `server.forced` turns false.

| Command | Signature |
| --- | --- |
| `account_status` | `() -> AccountStatus` |
| `account_link_start` | `() -> {code, verifyUrl, expiresIn}` — adds an account: `POST /api/v1/link/start` on the sign-in server (`linkServer`) with the computer's name and OS, opens `verifyUrl` in the browser, and polls `/api/v1/link/poll` every `interval` s on a thread until approved (then the account is saved and switched to), denied, expired or cancelled |
| `account_link_open` | `() -> ()` — opens the pending `verifyUrl` again |
| `account_link_cancel` | `() -> AccountStatus` |
| `account_switch` | `({key: string \| null}) -> AccountStatus` — makes that account's profile (`null`: the Local profile) the one in use; see Profiles. Switching to an account on the other server than `KIMOCHI_SERVER`'s releases its pin |
| `account_sign_out` | `({key?}) -> AccountStatus` — default the active account: switches to the Local profile if it was active, deletes its token file, then `POST /api/v1/sign-out` (best effort, so it works offline). The account stays listed (`signedIn: false`) with its profile |
| `account_remove` | `({key}) -> AccountStatus` — signs out (a local account: switches to the Local profile if it was active), deletes `profiles/<key>/` and forgets the account (what has synced stays on the server; a local account's data is gone) |
| `account_create_local` | `({name, avatar: string \| null}) -> AccountStatus` — adds a local account (name trimmed, 1–40 characters) and switches to it |
| `account_update_local` | `({key: string \| null, name, avatar: string \| null}) -> AccountStatus` — renames a local account and sets or clears its picture; `key` null is the Local profile. Refused (`invalid:`) for a Kimochi account, whose name and picture come from the website |
| `account_refresh` | `() -> AccountStatus` — `GET /api/v1/me` and `/api/v1/usage` for the active account |
| `account_open_web` | `({key?}) -> ()` — opens `<server>/account` for that Kimochi account (default: the active one, else the server in use); refused for a local account |
| `account_set_server` | `({mode: 'cloud' \| 'local'}) -> AccountStatus` — **debug builds only** (an `invalid:` error in release; choosing the other server than `KIMOCHI_SERVER`'s releases its pin): the server new sign-ins go to (`accountLinkServer`, a machine setting); with no account active it is also `serverSettings.mode` (emitting `settings:changed`). Cancels a sign-in in progress, then emits `account-changed` and `platform-capabilities` |
| `profile_current` | `() -> {key: string \| null, root: string}` — the profile in use; `root` is `""` for Local or `profiles/<key>` |
| `boot_log_bundle` | `() -> ArrayBuffer` — Log window only. Reads the current profile on demand. A UTF-8 JSON header `{profileRoot, activeSessionId, lengths}` and LF precede the concatenated bytes of sessions.json, active lines.json, active notebook.json, presets.json and stats.json. Each length is in bytes or null for an absent file. On error or first run the Log uses its individual file reads and migration path. |
| `cloud_translate` | `({text}) -> string` — `POST /api/v1/translate` from the `language` setting to EN-US (`sourceLang` is `JA` for Japanese, else the app's own code, which the server maps), account only |

```ts
AccountStatus = {
  signedIn,                               // the active account has a token here
  cloud,                                  // ...and has Kimochi Cloud (trial, plan, lifetime, grant): its features show and Sync runs
  user?, usage?,                          // the active account's cached /me user and /usage answer
  linking?: {code, verifyUrl, expiresAt}, // a sign-in waiting for the browser (expiresAt: ms)
  server?: {mode, url, forced},           // the server in use; forced: KIMOCHI_SERVER (debug)
  linkServer?: {mode, url, forced},       // where "Add account" signs in
  accounts: [{key, kind, language, user, server, signedIn, active, available}], // most recently used first; kind 'cloud' | 'local' (server null); language: the profile's `language` setting
  localProfile?: {displayName, avatarUrl}, // the Local profile's name and picture, once given
  localLanguage: string,                  // the Local profile's `language` setting
  profile: {key, root, needsSignIn},      // needsSignIn: the active account's token was revoked
  switching: boolean
}
```

`cloudAccess` in `platform_capabilities` is the same `cloud`. A free account sees no Kimochi cloud
feature and does not sync; the server answers `403 plan_required` if asked anyway, which makes
native re-read the user (as it also does every 30 minutes), so a plan bought or ended on the website
shows without a restart.

Events: `account-changed` (an `AccountStatus`, on every change) and `account-link` `{status,
code, message?}` (`pending` | `approved` | `denied` | `expired` | `cancelled` | `error`). On
approval the main window comes forward on Settings → Account (`settingsActiveTab: 'account'`
plus `main:show-settings`). A `401` to the active account's token forgets the token (the account
stays active with `needsSignIn`). After a metered call the usage is refreshed in the background.

**Errors** from the metered endpoints are worded in `cloud::describe_failure`: `402
quota_exceeded` ("You've used this month's 500 Kimochi cloud scans. They reset on Nov 1.";
`storage` names the sync storage limit), `403` (suspended: the server's message), `503
not_configured`, `429`, and anything else with its status.

**Explain via Kimochi cloud.** `explain_run` with `provider: 'kimochi'` POSTs `{prompt}` (plus `language` when it is not `ja`) to
`/api/v1/explain` and emits the streamed text as `explain:chunk`, then `explain:done` (or
`explain:error`, including for the server's trailing `[error: …]` line), with the same
requestId and the same cancel and supersede rules as the CLI providers.

**Translation.** The Log's `translationProvider` (`superTexthooker`; `'auto'` (default) |
`'deepl'` | `'kimochi'`) picks `cloud_translate` or `deepl_translate`; `auto` is Kimochi cloud
while signed in, otherwise the DeepL key. `deepl_translate` (`({text, apiKey}) -> string`) translates
from the `language` setting (DeepL's code: `ZH` for Chinese and Cantonese, `NB` for Norwegian) to
`EN-US`, and refuses a language DeepL does not take ("DeepL cannot translate from this language
(<code>)…") without sending anything.

**Deep link.** `tauri-plugin-deep-link` registers `kimochi://` (`plugins.deep-link` in
`tauri.conf.json`; installed by the bundles, registered at runtime by an AppImage or a debug
build on Windows and Linux). On Windows and Linux the single-instance plugin (feature
`deep-link`) forwards a second launch's URL to the running copy. `kimochi://account` brings the
main window forward on Settings → Account; any other `kimochi://` URL just brings it forward.

## Sync

The active account's profile kept the same on every computer signed in to it
(`src-tauri/src/sync.rs` runs it, `sync_core.rs` is the logic, `sync_log.rs` the log; it talks to
the Kimochi server's `/api/v1/sync/*` endpoints). Signed in means syncing; there is no switch. The Local
profile never syncs.

**When.** A cycle runs about 4 s after the last local change (at most 30 s after the first): the
Log calls `sync_local_changed` after it writes its files, and every settings write pokes it.
Also at start, when the main window gains focus (`reason: 'focus'`, at most every 15 s), on
`sync_now`, and every 60 s. Each cycle starts with `GET /api/v1/sync/status`; offline, it still
notes what changed (with the time) and logs going offline once, and `Back online` when it is.

**Records** (`collection`, `id` → JSON): `prefs` (one per settings leaf of the profile's synced
keys, path segments joined by `/`, JSON Pointer escaping), `sessions` (`<sid>`), `lines`
(`<sid>/<uid>`), `notebook` (`<sid>/<entryId>`, each image as `sha256` of a blob), `presets`
(name, secrets stripped), `anki` (`<sid>/<noteId>`: `{sid, card}`, the session's Anki card records, see "AnkiConnect"),
`stats` (`<deviceId>`: this computer's totals, pushed, never merged) and `conflicts`. A line's `uid` is random for new lines; lines written before uids get one derived
from session id, numeric id, time and text (FNV-1a 64, `l` + 16 hex digits, the same in Rust
and `store.ts`), written to the file the next time it is saved. A line deleted on purpose
(Delete, Clear, a fuller OCR reading replacing fragments) is remembered in `lines.json`'s
`deleted: [{uid, at}]` (the last 5000); a line the line limit trims is not a delete.

**State** (`<profile>/sync/state.json`): the server cursor and, per record, the `rev` and content
hash last agreed with the server, plus the clock stamp of each local change not yet accepted.
`<profile>/sync/conflicts.json` holds the conflict copies; `<profile>/sync/trash/` holds session
folders deleted by another computer for 30 days. The device id is `<AppData>/device-id`.

**Merging.** Only one side changed → that side. Both changed → the newer hybrid-logical-clock
stamp wins (ties by device id) and the other version is kept as a `conflicts` record, synced to
every computer, restorable or dismissible (`sync_conflict_resolve`). Lines merge field by field
(only a different `text` is a conflict). Anki card records merge without a conflict: the newer
record's fields, every enhancement either side noted and the earlier `addedAt`; a card missing from
`anki.json` is never a delete (only deleting its session is). An edit beats a concurrent delete. The first sync of a
record (no shadow): preferences and presets take the account's version; sessions and notebook
entries the one with the later `updatedAt`. Deleted sessions' lines and entries are deleted too.
Settings that are machine keys or secrets are never sent and are ignored if received.

**The Log's files.** The `log` window owns the profile's files while it runs. To merge into them
Sync emits `sync:hold` `{id}` to it; the Log (`host.ts`) finishes its queued work, writes what is
pending, pauses its writes and answers `sync_hold_ready({id})` (20 s timeout: the cycle is
retried later). Sync writes the files (each atomically), then emits `sync:release` `{id, changed:
{sessions, lines: [sid], notebook: [sid], anki: [sid], presets}}`, and the Log reloads what changed (the open
Log updates in place) and resumes. Preferences are applied to the live settings directly
(`settings:changed` per top-level key, with the same side effects as `settings_set`).

| Command | Signature |
| --- | --- |
| `sync_status` | `() -> SyncStatus` |
| `sync_now` | `() -> SyncStatus` — a cycle now |
| `sync_local_changed` | `({reason?: 'write' \| 'focus'}) -> ()` |
| `sync_hold_ready` | `({id}) -> ()` — the Log holds its writes for `sync:hold` `id` |
| `sync_conflict_resolve` | `({id, action: 'restore' \| 'dismiss'}) -> SyncStatus` — restore puts the kept version back as a new change (it then syncs and wins), dismiss drops it; both remove the conflict everywhere |
| `sync_export` | `({path}) -> number` — saves `GET /api/v1/sync/export` (a ZIP of every synced record as JSON plus the image blobs) to `path`; the byte count |
| `sync_log` | `() -> [{t, kind, text}]` — the sync log, oldest first |
| `sync_log_clear` | `() -> ()` — emits `sync-log-cleared` |

```ts
SyncStatus = {
  state: 'off' | 'idle' | 'syncing' | 'offline' | 'error' | 'signed-out',
  account: string | null,                 // the active profile key
  lastSyncAt: number | null, pending: number, origin: 'copied-local' | 'server' | 'empty' | null,
  lastError: string | null, used: number | null, limit: number | null,  // sync storage, bytes
  conflicts: [{id, collection, recordId, data, hlc, deviceId, winnerHlc, detectedAt}],
  deviceId: string
}
```

Events: `sync-status` (a `SyncStatus`), `sync-log` (one `{t, kind, text}` entry as it is added;
`kind`: `info`, `pull`, `push`, `merge`, `conflict`, `error`, `net`, `profile`), `sync-log-cleared`,
and to the `log` window `sync:hold` / `sync:release`.

**The sync log** keeps the last 2000 entries in memory and in `<AppLocalData>/sync-log.jsonl`
(compacted once it passes 2500 lines), each entry's text cut to 600 characters. It never contains a
token. The `sync-log` panel (`app/panel.html`, 760 × 520, centred; opened with `panel('sync-log',
'show')` from Settings → Account → Sync) shows it as monospaced lines with Copy all, Clear and
Sync now.

## Browser bridge

The Kimochi browser extension (`browser-extension/extension/`, an MV3 extension for Chrome, Edge
and Brave) picks a picture on a web page, Kimochi reads it, and the extension lays the lines over
the picture for the browser's own dictionary pop-up. Native side: `src-tauri/src/browser_bridge.rs`.

| Command | Signature |
| --- | --- |
| `browser_bridge_status` | `() -> {enabled, listening, port, error, connected, browsers, page: {title, url}?, lastScan: {lines, ms, at}?, reading}` |
| `browser_scan_result` | `({request, result?, error?}) -> bool` — the overlay's answer to `browser-scan`; false when the request is unknown (expired, or its tab went away) |
| `browser_rescan` | `() -> bool` — asks the tab read last to read its picture again; false with no browser connected |
| `browser_extension_folder` | `({reveal?}) -> path` — the folder to Load unpacked, opened in the file manager unless `reveal: false`; a bundle copies its own into the app data directory first |
| `browser_sessions` | `({sessions: [{id, name}], active}) -> ()` — the Log's sessions, sent by the Log host whenever they change; every tab's session menu follows them |
| `browser_session_reply` | `({request, id?, error?}) -> ()` — the Log's answer to `browser-session` |
| `browser_engines` | `({engines: [{id, name, tagline, runs, icon}], selected}) -> ()` — the OCR engines as the sidebar lists them, sent by the main window whenever they or the selection change (`frontend/main/BrowserEngines.tsx`); `icon` is `{image, tile}` (a data URL), `{svg}` or `{monogram, lang?}` |

| Event | Payload |
| --- | --- |
| `browser-scan` | `{request, frame: {id, info}, reason, page: {title, url}}` — a picture is in the frame store; the overlay reads it (`onBrowserScan` in `ui/overlay.js`) |
| `browser-bridge` | the status above, on every change |
| `browser-session` | `{request, op: "create"\|"rename", id?, name?}` — the Log host makes (and opens) or renames a session and answers with `browser_session_reply` |
| `browser-engine-choose` | `{mode}` — a tab picked an OCR model; the main window chooses it as the sidebar does (with the same download question) |

**Auto** is the extension's own switch (on by default, kept in the browser): the picture is read
again when it changes, and after a full page load on the same site the page script comes back and
reads the picture in the same place on the new page (`findLike` in `content.js`). Kimochi's Auto OCR
flag isn't used in this mode.

**Sessions.** Each tab sends its lines to a Log session, and the Log opens that session when they
arrive (`history_add`/`history_add_many` `session`, `ingestHistory` in `frontend/texthooker/host.ts`). A tab's session
is the one chosen in its menu, else the one remembered for the page or a page like it
(`browserExtension.pages`, newest first, at most 300: the same address or title with only numbers
changed, or a title that is mostly the same, on the same site; `matched_session`), else a new one
named for the day, made at the page's first reading. Any number of tabs and browsers may share a
session.

**Mode.** The input source `superTexthooker.inputSource = "browser"`. A scan that isn't automatic
switches to it; an automatic one is refused under any other source. In this mode the overlay draws
nothing, its screen watcher stays off, and the scan button and shortcut call `browser_rescan`. The
picture's text goes through `publishOcrResult` (the same filters, `history_add_many` with `detached`),
so the Log takes it as it takes a scan. Leaving the mode sends `ended` to the extension.

**Transport.** A WebSocket at `ws://127.0.0.1:27640/kimochi-browser` (a development build:
27641), on while `browserExtension.enabled` (default on). The handshake is refused unless its
`Origin` is the extension's (`browser_bridge::ORIGINS`; a web page can't set its own `Origin`).
Messages are JSON text:

| Direction | Message |
| --- | --- |
| extension → | `{type: "hello", protocol: 1, version, browser}` |
| ← Kimochi | `{type: "welcome", protocol, app: {name, version, dev}, settings, css}` — `css` is `ui/overlay-text.css`, which the page draws its boxes with |
| ← Kimochi | `{type: "settings", settings}` — `{autoOcr, clickThrough, overlayStyle, appearance, grouping, active}`, sent again whenever any of them changes |
| extension → | `{type: "scan", id, reason: "select"\|"rescan"\|"auto", page: {title, url}, session, width, height, png}` (`png` base64, 4096 px at most on its long side; `session` null for the page's own) |
| ← Kimochi | `{type: "result", id, ms, session, lines: [{text, points: [[x, y] ×4], vertical, group, surface?}], width, height, engine, geometry, text}` — `points` in fractions of the picture |
| ← Kimochi | `{type: "sessions", sessions: {sessions: [{id, name}], active}}` (also in `welcome`) |
| extension → | `{type: "page", id, url, title}` / ← `{type: "page", id, session}` — the session remembered for this page, if any |
| extension → | `{type: "assign", url, title, session}` — the reader chose a session for this page |
| extension → | `{type: "createSession", id, name, url, title}` / ← `{type: "sessionCreated", id, session?, error?}` |
| extension → | `{type: "renameSession", session, name}`; `{type: "show"}` (bring Kimochi forward) |
| ← Kimochi | `{type: "engines", engines: {engines, selected}}` (also in `welcome`) |
| extension → | `{type: "setEngine", id}` |
| ← Kimochi | `{type: "error", id, message}` |
| ← Kimochi | `{type: "rescan"}`, `{type: "ended"}` |
| extension → | `{type: "ping"}` (every 20 s, keeps the service worker alive) / ← `{type: "pong"}`; `{type: "stop"}` |

## Activity feed

| Command | Signature |
| --- | --- |
| `activity_post` | `({text, tone?, key?}) -> ()` — `tone`: `info` (default) \| `busy` \| `ok` \| `warn` \| `error` |

Broadcasts `activity` `{text, tone, key, at}` to every window, the poster included; `at` is
stamped natively (epoch ms) so all windows share one clock, and `text` is flattened to one line
of at most 300 characters. Native code posts through `activity::post` (model downloads, from
`model_store::install`). Nothing is stored: each window's feed (`ui/activity.ts`) lives in
memory for that window's lifetime, coalescing repeats and letting the next post with a `busy`
entry's key settle it. The Log shows it as the activity ticker; the overlay's scan pipeline
posts through `postActivity` in `ui/native.js`, with its wording in `ui/scan-activity.ts`. While
`inputSource` is `"hook"` the ticker shows only `hooked-scan`: a scan asked for while a game is
hooked only places the card (Auto align), and says to turn Text hooking off to read with OCR.

## System, tray and lifecycle

| Command | Signature |
| --- | --- |
| `system_state` | `() -> {frontmostApp, displays}` |
| `app_quit` | `() -> ()` |
| `open_screen_capture_preferences` | `() -> ()` |
| `webview_scale_sync` | `(ratio) -> {zoom, screenScale} \| null` |

**Webview scale (Windows).** Everything native on Windows takes one CSS pixel to be the window's
DPI scale (`GetDpiForWindow / 96`) in physical pixels: Tauri's logical sizes, the overlay's
desktop points, the mouse hook's press positions and `panel_pointer`. WebView2 can render at a
larger device scale factor than that (a reader on a 100 % display had every webview at
`devicePixelRatio` 1.5, its outer size shrunk too, so not page zoom), and every point native
handed a page then landed 1.5 times as far from the corner. The Windows `platform_prelude`
reports each top-level page's `devicePixelRatio` to `webview_scale_sync` on load and on every
change; native reads the page zoom WebView2 applies and sets the one that brings a CSS pixel
back to the DPI scale (`webview_scale.rs`), recording `webview-scale` `{window, ratio, dpiScale,
zoom, applied, screenScale}` whenever it changes one. It returns the zoom in force (1 when
nothing needed changing) and `screenScale`, and `null` on other systems, where it does nothing.
Pages on Hachidori's loopback origin cannot reach it and keep WebView2's scale.

Page zoom corrects CSS pixels but not Chromium's screen coordinates: with WebView2 at 1.5 on a
100 % display, `event.screenX/Y` and `window.screenX/Y` stay at two thirds of the desktop
point, zoom or no zoom. `screenScale` is the factor that takes them to desktop points
(`ratio / zoom / dpiScale`, 1.5 in that case, 1 when nothing is off); the prelude keeps the
latest in `__KIMOCHI_PLATFORM__.screenScale`, and every page that hands native a desktop point
read off a pointer event (`show_popover`'s `cursorX/Y` and `anchor`) goes through
`ui/desktop-point.ts`'s `desktopPointOf(event)`, which applies it to trusted events and leaves
the events native replays into a page (already desktop points) alone.

Emits `system-suspend` and `system-resume` from
`NSWorkspaceWillSleepNotification` / `NSWorkspaceDidWakeNotification` — the macOS
equivalent of Electron's `powerMonitor`, which Tauri does not wrap. Consumers should
tear down and re-establish capture state across a sleep exactly as Electron does.

Emits `frontmost-app` `{appName, pid}` once per change of frontmost *application*, from
`platform::observe_workspace`: `NSWorkspaceDidActivateApplicationNotification` on macOS,
an `EVENT_SYSTEM_FOREGROUND` WinEvent hook on Windows, and `_NET_ACTIVE_WINDOW` changes on
X11 (Wayland does not say which application is active, so nothing is emitted there). The
starting value is `snapshot().frontmostApp`. **The name is raw and
unfiltered on purpose.** Kimochi's own windows are not filtered out, because a consumer
needs to distinguish "Kimochi is frontmost" (where the previous foreign app should stay
the effective focus) from "no signal yet" (where text must be shown, never hidden).

The tray icon opens a native menu on either click: Open Kimochi, Mini Mode (checked while the
main window is mini; `tray::sync_mini` keeps it current), Settings… and Quit Kimochi. macOS draws
`resources/tray-template@2x.png` as a template (the icon's brackets and キ without the tile,
from `branding/tray-template.svg`); Windows and Linux show the full-colour `icons/32x32.png`.
There is no tray window and no tray command or event.

## Debug info

Settings → About → Debug info (`src-tauri/src/debug_report.rs`, `ui/debug-report.ts`).

| Command | Signature |
| --- | --- |
| `debug_report` | `() -> DebugReport` |
| `debug_bundle_save` | `(markdown: string) -> {saved, path?}`: `path` is where the zip was written |
| `debug_verbose_set` | `(enabled?: bool) -> bool` (without `enabled`, whether it is on) |

`DebugReport` is `{generatedAt, app: {version, commit, build, tauri, webview}, os: {name,
version, arch, session}, hardware: {cpu, cores, memoryBytes, gpus}, displays, capture, ocr:
{selected, engines, models, cloudAccess}, observer, dictionary: {selected, downloads}, session:
{sourceKind, sourceFocus, autoOcr, scanning, status, overlayVisible, textOverlayVisible,
overlayThrottled, frontmostApp}, settings, windows: [{label, visible, minimized, focused, scale,
bounds}], input, verboseLogging, recentEvents}`, redacted: settings come from a fixed list of fields,
never the whole file; a key that names a secret (token, key, password, cookie, …) has its value
replaced, and every string loses bearer tokens, JWTs, URL query strings, `key=` values, e-mail
addresses, long opaque strings and the user's name in paths. `debug_bundle_save` asks where to
save, then writes a zip of `report.md` (the page's Markdown, redacted again), `report.json` and
the redacted last 2 MB of `evidence.jsonl`, `evidence.1.jsonl`, `auto-ocr-trace.jsonl`,
`auto-ocr-trace.1.jsonl` and `sync-log.jsonl` (see "Save dialogs" for where), and on macOS
`crash-reports/kimochi-<time>.json`: the newest three of Kimochi's own crash reports
(`~/Library/Logs/DiagnosticReports/kimochi-*.ips`) from the last 30 days, cut down to the
exception, threads and images (UUIDs kept, for symbolication; machine identifiers dropped) with
the user's name taken out of paths. Choosing a source always records `source-select-step`
(`chosen`, `content-crop`, `content-crop-done`, `committed`) as each step starts, the window
described by its title's length rather than its title, so a bundle taken after a crash ends at the
step that crashed. `input` is Windows only (`null` elsewhere):
`{pointerDevices: [{type, product, maxContacts}], digitizer, maxTouches}`, the pens,
touchscreens and Windows Ink tablets that reach the webviews as pointers of their own.
`debug_verbose_set(true)` lasts a day, across restarts (the deadline is kept in `verbose-until` in
the app data folder, removed when it is switched off), and each change emits `verbose-logging` (the new
`bool`) so open windows start or stop their own diagnostics. While on, window focus changes
(`window-focus`) and every scan (`scan`) are recorded too, and pointer diagnostics:
`pointer-trace` from each panel and from the overlay while its region editor is open
(`ui/pointer-diagnostics.js`: the window's geometry beside native's, pointer down/up/cancel,
moves at 5 a second per pointer, hover changes, and each region-editor gesture with the pointer
that drove it and the ones it ignored), and on Windows `pointer-press` for every press the mouse
hook delivers to the overlay (screen and local point, and whether it came from a mouse, a pen or
touch, or was injected). Elements are described by tag, classes, role and label, never their
text. On Hyprland, `pointer-rescue` (`{error, apiCards}`) is recorded each time the overlay took
the keyboard for a moment to win the pointer back for a dictionary pop-up from a game holding it
in a pointer constraint (`state::PointerRescue`, #541: the pointer had been over the pop-up for
150 ms with none of Kimochi's surfaces hearing it); `apiCards` says a Yomitan API pop-up was up.
Every 5 s a `vitals` record (`src-tauri/src/vitals.rs`) gives `gapMs` (time since the last one;
well over 5000 means Kimochi or the machine stalled) and `counts` (how often, since the last
one, the overlay switched click-through on or off, had its input region set, was placed or
shown, and Kimochi raised, focused or activated a window, a dictionary pop-up was shown or hidden
(`popover-show`, `popover-hide`), and Linux's native pop-up audio took a clip, opened, freed or
failed a PulseAudio stream (`audio-clip`, `audio-stream-open`, `audio-stream-free`,
`audio-stream-failed`, `audio-write-failed`)). On Linux it adds Kimochi's own and
its child processes' CPU (% of one core), memory and threads, the system's free memory and
swap, memory/CPU/IO pressure (`avg10`) and load. Kimochi's own entry also has `memory` (resident
memory by kind, MB: `anonMb` heap and anonymous, `fileMb` mapped files, `shmemMb` shared memory such
as Wayland and PipeWire buffers, `swapMb`) and `busiest` (its threads by name with their CPU since
the last record, a pool summed with its count `n`). `capture` is what the capture threads did since
the last record (`kimochi_capture::counters`): `pwBuffers` taken from PipeWire, `pwShmFrames` and
`pwDmabufFrames` kept, `frameBytes` copied, `pwFormats` negotiated, `conversions` to RGBA for a
capture, and `pwThreads` running now. Between records Kimochi's resident memory is checked every
second; growth of 256 MB or more since the last `memory-surge` (or the lowest reading since)
records another at once (#420) (at most 60 per run): `rssMb`, `grewMb`, the `counts` so far, `memory`, `busiest`, `capture`,
`malloc` (glibc's heap: `inUseMb` allocated and not freed, `freeMb` kept for reuse, `arenaMb`,
`mmapMb`) and `mappings` (the dozen largest resident groups from `/proc/self/smaps`, swap included:
`[heap]`, `[anon]`, `memfd:…` shared buffers, `/dev/dri/…` GPU memory, files by name). Growth in
`inUseMb` is memory allocated and never freed; growth outside it is GPU or shared buffers. The
file is flushed to disk after each `vitals`.
The bundle carries the last 2 MB of each log.
The shared `ocr_frame` path records `scan` phases `started`, `complete` and `failed`, with
engine, frame id, dimensions, elapsed milliseconds, annotation/line counts and backend where
available. It never includes pixels or recognized text. Debug capture status uses `capture.permission`;
the capabilities command retains `capture.authorization`.
`scan-failed` and `ocr-failed` are always recorded, with the engine and its error.
`ocr-empty` is always recorded when frame OCR returns zero annotations, with id, engine,
backend (when provided), width, height and elapsed ms; it contains no recognized text.

Every `evidence.jsonl` record carries `at` (Unix ms), and the file is rotated to
`evidence.1.jsonl` past 8 MB.


## Bug reports

Help (the ? in the main window's title bar, `frontend/main/HelpDialog.tsx`) → Report a bug or
Request a feature (`src-tauri/src/bug_report.rs`).

| Command | Signature |
| --- | --- |
| `bug_report_send` | `(report: {kind?, name, email, description, debugMarkdown?}) -> {id}` |

Posts `multipart/form-data` to `<server>/api/v1/bug-reports` (kimochi-server `API.md` → Bug
reports): `kind` (`bug`, the default, or `feature`), `name`, `email`, `description`, `appVersion`, `platform` (`<os> <arch>`, plus
`(Steam Deck Gaming Mode)` there) and, when `debugMarkdown` is given, `debug`: the same zip as
`debug_bundle_save` (`debug_report::bundle`), built in memory (bugs only; a feature request
never sends one). The active account's token goes
along when there is one, so the report names the account; none is needed. The server emails the
report to the maintainer with Reply-To the reporter, and answers `{id}` (a reference like
`KB-7F3K2Q`, `KF-` for a feature request). A refusal (a field, the rate limit, a debug zip it can't verify) or no connection
rejects with a sentence for the reporter, the server's own `message` when it sent one.

## Yomitan API setup

The Yomitan API engine (`popupType: 'custom-api'`) looks words up through the Yomitan in the
user's browser. Yomitan talks to Kimochi through a native-messaging **helper** (host name
`yomitan_api`) that the *browser* starts while Yomitan's "Enable Yomitan API" setting is on; the
helper serves HTTP on `127.0.0.1:19633` (an empty `customApiUrl` means that address). Installed
and reachable are separate facts and are reported separately: installed but not reachable
normally means the browser is closed, the setting is off, or the browser suspended the helper.

| Command | Signature |
| --- | --- |
| `yomitan_host_status` | `() -> HostStatus` |
| `yomitan_api_check` | `({url}) -> ApiStatus` |
| `install_yomitan_native_host` | `() -> string` (the installer's output) |
| `yomitan_probe` | `({baseUrl}) -> latencyMs` (the Log's reader: a `/tokenize` round trip) |
| `yomitan_prefetch` | the API pop-up's Shift-scan, as soon as it knows the word under the pointer: `yomitan_prefetch({baseUrl, term})` starts fetching the word's first entries (`reader/yomitan.rs` `FIRST_ENTRIES`, without media), and `show_popover` opens on that answer rather than asking again. Entries are kept for a minute (`ENTRIES_KEPT`); a request still on its way is shared. Lookups take turns, one at a time per API address (`Lane`): a prefetch whose turn comes after a newer one was asked, for a word the newest pop-up isn't showing, is dropped without being sent, and so is a pop-up's lookup once a newer pop-up has opened at its level. `show_popover` then asks for every entry once the pop-up has stayed 200 ms (`ALL_SETTLE`), and every entry's media 600 ms after that (`MEDIA_SETTLE`) |
| `yomitan_warm` | the overlay, when Settings → Dictionary's **Pre-fetch lookups** is on (`yomitanSettings.prefetchScreen`, off by default; Yomitan API engine only): `yomitan_warm({baseUrl, texts})` with the overlay's boxes, and the line on the Text Hooker's card, once they have stayed unchanged 300 ms. In the background it parses each box with one `/tokenize` and fetches each word's first entries into the same cache, at most 80 words and 1200 characters. Every request waits until the lane is free and the reader's own requests (tokenize, prefetch, pop-up) have been quiet for 250 ms (`WARM_IDLE`), and a newer call stops an older one at its next step |
| `yomitan_tokenize`, `yomitan_ankifields` | the API pop-up's Shift-scan, in the Log and the overlay (`ui/scan-text.ts`), and its entries. `yomitan_tokenize`'s answer keeps each headword's `term`, `reading` and `sources` only (`trim_tokenize`): Yomitan also sends every frequency and pitch dictionary's data on every candidate headword, hundreds of KB for a 16-character window with many dictionaries. `yomitan_ankifields({baseUrl, text, includeMedia?, maxEntries?})`: `maxEntries` (1–32, default 32) returns only the first entries. With media, Yomitan fetches every returned entry's audio, trying its audio sources in turn (online ones too), which takes seconds for a common word; the pop-up asks for the first entry's media alone (`maxEntries: 1`, tens of milliseconds) so its audio plays at once, and every entry's in the background |
| `yomitan_dictionary_media` | `({baseUrl, term}) -> DictionaryMediaItem[][]`: fetches dictionary images for each matched entry through Yomitan 26.11.25.0+'s `/dictionaryMedia` (reading image targets from `/termEntries` and caching fetched media by `(baseUrl, dictionary, path)`). Returns an empty list on HTTP 400 (Yomitan < 26.11.25.0) and remembers the unsupported endpoint for 5 minutes |
| `yomitan_dictionary_info` | `({baseUrl}) -> DictionaryInfoEntry[] \| null`: fetches installed dictionaries and active-profile options (`alias`, `enabled`, `definitionsCollapsible`) from Yomitan 26.11.25.0+'s `/dictionaryInfo` (trimming raw `styles`, cached for 60 s). Returns `null` on HTTP 400 (Yomitan < 26.11.25.0) |
| `yomitan_display_options` | `({baseUrl}) -> YomitanDisplayOptions \| null`: fetches the active profile's popup display options (custom font, glossary layout mode, compact tags, pitch accent toggles) from Yomitan 26.11.25.0+'s `/displayOptions` (cached for 60 s). Returns `null` on HTTP 400 (Yomitan < 26.11.25.0) |

`yomitan_host_status` only reads. It looks for `yomitan_api.json` in every browser's
`NativeMessagingHosts` folder (macOS `~/Library/Application Support/<Google/Chrome, Chromium,
BraveSoftware/Brave-Browser, Microsoft Edge, Vivaldi, Arc/User Data, Mozilla>`; Linux
`~/.config/<google-chrome, chromium, BraveSoftware/Brave-Browser, microsoft-edge, vivaldi>` and
`~/.mozilla/native-messaging-hosts`), and on Windows reads the default value of
`HKCU\Software\<Google\Chrome | Chromium | BraveSoftware\Brave-Browser | Microsoft\Edge | Vivaldi |
Mozilla>\NativeMessagingHosts\yomitan_api` (`reg query`) and reads the manifest it names.
`HostStatus` is `{os, installed, method, kimochiOutdated, browsers: [{browser, browserName,
manifestPath, hostPath, method, hostExists, problem, current}]}`. `current` (Kimochi's helper only)
says whether its program's sha256 is the pinned `HOST_VERSION` asset's; `kimochiOutdated` is true
when a working registration's is not. `method` is classified from the program the manifest names:
`'official'` (yomidevs/yomitan-api: `yomitan_api.py`, or its `yomitan_api.bat` wrapper),
`'kimochi'` (the Go helper: `yomitan-host-*`, `go-yomitan-native-messaging-host`) or `'unknown'`;
it is null when the manifest cannot be read as a `yomitan_api` manifest. `installed` is true when
at least one registration's program exists, and the top-level `method` prefers Kimochi's, then
the official one.

`yomitan_api_check` POSTs `/serverVersion` (answered by the helper itself, 1.5 s timeout), then
`/yomitanVersion` (a round trip into the extension, 4 s): `ApiStatus` is `{url, server, yomitan,
yomitanVersion, hostName, hostVersion, concurrent, latencyMs, error}`. The middle three are what
the running helper says it is on `/serverVersion`: Kimochi's helper from v3 answers
`{"version":1,"host":"kimochi","hostVersion":"v3","concurrent":true}`; older ones and the official
helper answer `{"version":1}`, so they read null, null, false. The setup uses them to tell a browser
still running an old helper (restart it) from one running the current one. Connection failures are answers, not errors; only an address
`validate_configured_api_url` refuses (`invalid:`) rejects. Not callable from `overlay`, like
`yomitan_request`. The setup wizard calls it every second while it is open (never overlapping),
Settings → Dictionary every five seconds.

`install_yomitan_native_host` is the only command that writes registrations. It runs from the
wizard's Install button, Settings → Dictionary's "Use Kimochi's helper" / "Update helper", and once
at startup when a working registration runs an older Kimochi helper (`update_if_outdated`; other
installers' helpers are never replaced unasked). It downloads the release asset
`yomitan-host-<os>-<arch>` of the pinned version (`reader/yomitan_install.rs` `HOST_VERSION`) of
[hamstu/go-yomitan-native-messaging-host](https://github.com/hamstu/go-yomitan-native-messaging-host)
and refuses it unless its sha256 is the one pinned for that asset (`HOST_SHA256`, from the release's
`SHA256SUMS`).
On macOS and Linux the binary's own `install` copies it into every browser's folder and writes the
manifests there; the download is then deleted. On Windows Kimochi keeps the binary at
`<app local data>/yomitan-host/yomitan-host.exe`, writes `yomitan_api.json` (Chromium
`allowed_origins`) and `yomitan_api_firefox.json` (Firefox `allowed_extensions`) beside it, and
sets each browser's `HKCU` key above with `reg add`. A running `yomitan-host.exe` (the browser has
it open) is renamed to `.exe.old` and the new one renamed into place; the browser runs the new one
the next time it starts the helper.

## Fushi

The Fushi engine (`popupType: 'fushi'`, experimental) runs Fushi's browser extension in the
extension host, as published, and looks words up in the reader's
[Fushi](https://github.com/hajisensai/Fushi). `yomitanSettings.fushiVia` (`'app' | 'server'`)
chooses which; without it, it is the app, unless an earlier Kimochi saved a `fushiUrl`. Kimochi
neither bundles nor starts either.

- **`app`**: the Fushi app on this computer, through its "Fushi API server", as its extension does in
  a browser. Plain HTTP on loopback only, at `fushiAppUrl` (empty: `http://127.0.0.1:19633`). There is
  no pairing: it answers as it is, or wants its API key. Its look-ups carry the reader's own pop-up
  style and audio sources. It has no `/api/media/dictionary` (as of 3.4.2), so no dictionary pictures;
  the route is asked for all the same, and will work once Fushi has it. Its sync server, which
  Kimochi 1.6 used, isn't used: it sends neither style nor audio sources.
- **`server`**: a headless `fushi-server` at `fushiUrl` (port 38765 by default), paired with.

| Command | Signature |
| --- | --- |
| `fushi_check` | `({via, url}) -> FushiStatus` |
| `fushi_app_key` | `({url, key}) -> FushiStatus`: uses the app with its API key, kept once the app accepts it |
| `fushi_pair_start` | `({url}) -> boolean`: asks a server to connect; whether it shows a six-digit PIN (`true`), or the reader approves it there |
| `fushi_pair_confirm` | `({pin}) -> FushiStatus`: finishes with the PIN, one try each, or `''` to wait up to two minutes for the approval. The app and one server are kept; pairing replaces the one of its kind |
| `fushi_forget` | `({via, url}) -> void`: deletes the app's key, or this computer's token for a server (Fushi lists the device until it is removed there) |
| `fushi_dictionaries` | `() -> number \| null`: how many dictionaries Fushi has; null when it doesn't say, as the app doesn't |
| `fushi_fetch` | `({method, path, body, profile}) -> ArrayBuffer`: a request of the extension's, answered by the chosen Fushi: JSON `{status, statusText, headers}`, a line break, then the body |

The extension is configured with a stand-in address, `http://fushi.invalid:19633`, and a stand-in
token; `host/ext/fushi.js` hands its requests to `fushi_fetch`. Native sends on only the routes looking
words up needs (`ROUTES` in `reader/fushi.rs`), only while Fushi is the dictionary, and
only to the one Settings names, with the real token or key, a timeout per route and a 48 MiB limit.
Pictures, fonts and stylesheets are loaded by URL, from `fushi://localhost/api/media/dictionary` and
`/api/extension/fonts/dictionary`, which native answers from the server (`fushi::media`): nothing that
could run there, and AVIF as PNG on Linux. Both reject with `fushi: …` when the server can't be used.

Fushi adds cards itself and names no note, so around `/api/mine` native asks Kimochi's AnkiConnect for
the notes added today, and the one new note holding the word gets what follows any dictionary's card
(`reader/fushi_cards.rs`): the session's list, sentence audio, tags and the screenshot. The request
itself carries the screenshot too (`Hub.withPicture`), for Fushi's own card fields, unless
`cardScreenshot.enabled` is off. A server
has no `/api/anki/open`, so native answers it through the same AnkiConnect.

`FushiStatus` is `{address, reachable, cards, name, paired, keyNeeded, connected, fingerprint,
certificateChanged, latencyMs, error}`: `keyNeeded` is an app that wants a key, or refused the one it was given; `cards` is where a connected server adds cards (`'anki'`,
`'review'`: its own reviews, `'unset'`: not set up on it yet, `'off'`: it can't, null: it doesn't say); a server that doesn't answer is an answer, and only a refused address
(`invalid:`; plain `http://` is for loopback only, and the app nowhere else) rejects. Pairing is Fushi's v2: the PIN is
proved with an HMAC over both sides' nonces and never sent. The token, the certificate's SHA-256
and the app's key are kept in `<app data>/fushi-server.json` (mode 600 on Unix) and never reach a webview, a log or a
diagnostic; each is sent only to the address it was entered for, and redirects are not
followed. A self-signed certificate is pinned when pairing and any other is refused
(`certificateChanged`) until the reader connects again; a certificate this system trusts (a server
behind a proxy) is checked the usual way. None of the five that connect is callable from `overlay`.

## Save dialogs

A save dialog given only a file name opens in the process's working directory, which for an
AppImage is the image's read-only mount (`/tmp/.mount_Kimoch…/usr`); saving there failed with
"Read-only file system (os error 30)". `src-tauri/src/save_location.rs` decides instead:

- Every save dialog opens in the first of the user's Downloads, Documents, Desktop and home
  folders that exists and can be written. The native dialogs (`debug_bundle_save`,
  `ext_save_file`) set it themselves; a page passes `save_default_path`'s answer as its dialog's
  `defaultPath` (`frontend/bridge/saveLocation.ts`).
- A file native writes itself (`debug_bundle_save`, `ext_save_file`) that cannot go where the
  user chose, because the place is read-only, not permitted, or inside the AppImage's mount,
  is written under the same name (`name (2).zip` when taken) to the first of those folders that
  can be written, else the temporary folder. The command's `path` is where it went. Any other
  failure, and nowhere to fall back to, is the error `could not write <chosen path>: …`.

| Command | Signature |
| --- | --- |
| `save_default_path` | `({name}) -> string`: `name` in the folder a save dialog should open in (just `name` when there is none) |

## AnkiConnect

Kimochi's own AnkiConnect requests (the Yomitan API pop-up and its card builder) go to
`superTexthooker.ankiConnectUrl` (default `http://127.0.0.1:8765`, set in Settings → Anki), with the
optional `superTexthooker.ankiConnectKey` (AnkiConnect's `apiKey`; a private setting, never synced).
The dictionary extensions' go where their own Anki settings say, with their own key. All of them
leave from Rust
(`src-tauri/src/reader/ankiconnect.rs`) on AnkiConnect's classic endpoint (`/`, API version 6), so
they carry no Origin header and AnkiConnect's `webCorsOriginList` never applies.

| Command | Signature |
| --- | --- |
| `anki_probe`, `anki_deck_names`, `anki_model_names`, `anki_model_field_names`, `anki_find_notes`, `anki_gui_browse`, `anki_store_media_file`, `anki_add_note` | `({url, …})`: Kimochi's own calls (the Yomitan API pop-up's Add to Anki and its card builder). `url` is validated; the configured key is added. `anki_store_media_file` answers the name the file was stored under, which fields must use (Manatan SRS renames every file). |
| `anki_connect_status` | `({url?, key?}) -> Status`: the connection check behind Settings → Anki; the configured address and key when omitted |
| `anki_connect_relay` | `({url, body}) -> {status, body}`: a dictionary extension's AnkiConnect request, to the `url` it asked for |

`anki_connect_status` asks `requestPermission` (no key needed; it reports whether AnkiConnect
wants one), then `version` with the key, and changes nothing. `Status` is tagged by `state`:
`connected {url, version, latencyMs, keyRequired}`, `keyRequired`, `keyRejected`,
`notRunning {suggestion}`, `timeout`, `notAnkiConnect {detail, suggestion}` (something else answers:
a wrong port), `blocked {status}` (HTTP 403), `invalidUrl {error}` or `error {message}`, each with
`url`. `suggestion` is the default address when the configured one fails and AnkiConnect answers
there.

`anki_connect_relay` exists because a webview request carries its page's Origin (`tauri://localhost`,
`http://tauri.localhost` on Windows, `hachidori://localhost`, …), plugin-http forwards it, and
AnkiConnect's default `webCorsOriginList` (`["http://localhost"]`) refuses it with HTTP 403.
`host/anki-relay.js` picks the extensions' AnkiConnect requests out of their remote `fetch` (Built-in
Yomitan's `hub.fetchRemote` in `host/network-entry.js`, the extension host's in `host/ext/network.js`):
a POST whose body is a JSON object with a string `action`, a numeric `version` and nothing but
`params` and `key` besides. Rust refuses any other body, validates `url` as it does the address in
Settings → Anki, and sends the body unchanged (the extension's API key in it), so the extension's
own Anki settings stay in charge. The extension windows may invoke it (`extensions::EXTENSION_WINDOW_COMMANDS`).
A card the relay adds may afterwards be given its line's audio (see "Sentence audio" below).

One thing the relay does change is the name of a media file the server stored under another name
than the extension sent (`src-tauri/src/reader/relay_media.rs`). `storeMediaFile` answers the
stored name: Anki's differs when another file already has the name, and Manatan SRS's always
does (it converts every file and names it after its content, `hachidori_<hash>.png` →
`mtn_<hash>.avif`). Hachidori requires the name it sent and otherwise refuses to add the card
("Anki stored media under a different filename"), so the relay answers such a `storeMediaFile`
(alone or in a `multi`) with the name sent and remembers the pair for that server, in memory.
After that, the sent name in a note's fields (`addNote`, `addNotes`, `canAddNotes`,
`canAddNotesWithErrorDetail`, `updateNoteFields`, `updateNote`, `updateNoteModel`) goes out as
the stored one, a note read back (`notesInfo`) shows the sent one again, and `deleteMediaFile`,
`retrieveMediaFile` and `getMediaFilesNames` for the sent name ask about the stored file. A
`getMediaFilesNames` the server answers with "unsupported action" (Manatan SRS has none) is
answered from those pairs: the name when it was stored through the relay, else nothing, so the
extension stores the file (again). Requests and replies that name no such file pass byte for
byte; a store that failed or answered no name is not remembered.

### The session's cards (the Anki tab)

Every card Kimochi sees added is recorded with the Log's open session (`sessions.json`'s
`activeId`), in `<profile>/sessions/<sid>/anki.json` (`{version: 1, cards: [AnkiCard]}`,
`src-tauri/src/anki_cards.rs`): Kimochi's own pop-up's through `anki_add_note` (which takes the
pop-up's `term` and `reading`), and a dictionary extension's through `anki_connect_relay` (an
`addNote` AnkiConnect accepted, whether or not sentence audio is on; its word is the field named
Expression, Word, Term, … or the note's shortest field, its reading a field named Reading or Kana).
When sentence audio fills a card's fields, its record notes which (`enhanced`). The record is only
a reference: nothing is read back from Anki, and Kimochi never edits or deletes the card. The
records sync with the session (the `anki` collection, see "Sync").

`AnkiCard` is `{noteId, term, reading?, deck?, addedAt, via: 'kimochi' | 'extension', engine,
enhanced: ('sentenceAudio' | 'wordAudio')[], deleted?, updatedAt}` (`deleted`: removed from the tab, kept so Sync
carries it; `merge` keeps it whichever side wins); `engine` is `yomitan-api` for the pop-up's
cards, else the selected engine (`yomitan`, `hachidori`, …). Times are Unix ms.

| Command | Signature |
| --- | --- |
| `anki_add_note` | also takes `term?` and `reading?`: the card's word, for its record (else read from the fields); and `sessionFields?`: the fields to fill with the open session's name (the `session-name` marker) |
| `anki_cards_list` | `({sessionId}) -> AnkiCard[]`: the cards recorded in that session of the profile in use, oldest first (deleted ones left out) |
| `anki_cards_delete` | `({sessionId, noteId, fromAnki})`: marks the card `deleted` in that session (kept so Sync carries it, never listed again) and announces it; with `fromAnki`, first deletes the note from Anki (`deleteNotes` through Kimochi's AnkiConnect), and if Anki refuses, nothing changes |

| Event | Payload |
| --- | --- |
| `anki-cards:changed` | `{sessionId, card: AnkiCard}`: a card was recorded, given audio, or deleted (`deleted: true`) |

## Sentence audio

While `sentenceAudio.enabled` is on, Kimochi keeps the last `sentenceAudio.seconds` (10–120,
default 30) of what the computer plays in memory, gives each Log line the clip of its voice, and
gives each new card the audio of the line it was mined from (`src-tauri/src/sentence_audio/`, with
the listener in `speech-core/`). `sentenceAudio` is a machine key: never synced, shared by every
profile. Its other fields: `voiceHook` (default true: prefer clean individual voices from the selected Windows Text Hooker game, with automatic system-audio fallback), `field` (the note field the line's audio goes in, default
`SentenceAudio`), `wordField` (the note field the mined word's audio goes in; empty, the default,
for none), `clips` (line clips kept on disk, 0–100, default 15; 0 skips clip saving), `startOffsetMs` and `endOffsetMs`
(−5000–5000, moving every clip's ends), `trim` (cut a clip placed by timing to its speech, default
on). The clip retention control is in Settings → Log & Sessions, beside image retention and
the line limit. Setting `clips` to 0 removes retained clips and skips saving new ones, including
clean hooked clips; recording in memory is controlled separately by `enabled`.

| Command | Signature |
| --- | --- |
| `sentence_audio_status` | `() -> Status`: the recording's state, for Settings → Anki |
| `sentence_audio_line` | `({uid, text, ts, source, scan})`: the Log added a line (or changed one's text, same `uid`); `ts` its arrival in Unix ms, `source` its `LineSource`, `scan` the OCR scan it was read in or null (a scan's lines are decided together: blocks said apart each get their own voice, parts of one box share it, and a block that looks like a name box needs a strong match of its own). Ignored while recording is off. |
| `sentence_audio_forget` | `({uids})`: the Log deleted these lines, or a fuller reading of the same text replaced them; their kept clips are removed and their voice is free for other lines again |
| `sentence_audio_debug` | `() -> {status: Status, clips, listener, hooked, hookError}`: for Diagnostics → Sentence audio. `listener` (null until recording starts) is `{heardUntil, transcribedUntil, speaking, speechDetection, recogniser, lines, heard}`: the newest 40 lines, newest first, each `{uid, text, ts, appeared, scan, outcome (waiting, voiced, silent, missed), how, score, heard, clip: [from, to], provisional, window: [from, to], decidedAt, changes, note}` (`note`: why it was decided as it was), and what the recogniser heard in the last minute, `{startMs, endMs, text}` |
| `sentence_audio_lines` | `() -> LineAudio[]`: what is known about recent lines' audio (the decided ones, and every kept clip), for the Log |
| `sentence_audio_clip` | `({uid}) -> string \| null`: line `uid`'s clip as base64 MP3, or null when none is kept |
| `sentence_audio_attach` | `({url, noteId, sentence, field, word, wordField, reading})`: the Yomitan API pop-up added note `noteId` at `url` (with the configured key) from `sentence` for `word`; its audio follows in the background into `field` (or `sentenceAudio.field` when null), and the word's into `wordField` (or `sentenceAudio.wordField`), looked for by `word`, then `reading`. Runs whenever sentence audio is on, recording or not: the line is the best match among the lines heard and the clips kept |
| `sentence_audio_add_to_note` | `({noteId}) -> ()`: the Anki tab's Add sentence audio: reads the note back through Kimochi's AnkiConnect and puts its line's kept clip in its empty sentence-audio field (and the word's in the word-audio field); errors say why not |

| Event | Payload |
| --- | --- |
| `sentence-audio-line` | `LineAudio`: the listener decided (or decided again) a line's audio. A line matched by its words keeps its clip (a later decision only ever brings a better match), and a line without one is tried again for 40 s as more speech is transcribed. |

`LineAudio` is `{uid, state, durationMs?, how?, message?}`: `state` `voiced` (a clip, `durationMs`
long, obtained directly from the game, `how: "hooked"`, found by its words, `"matched"`, or by timing, `"timed"`), `silent` (no voice was
detected near the line) or `missed` (its audio was no longer held; `message` says why).

`Status` is tagged by `state`: `off`, `needsModel` (legacy; recording and clean hooked clips now start while the fallback model downloads), `starting`, `recording {source, excludesOwnAudio}` (what is
recorded, and whether Kimochi's own sounds are left out), `noPermission {message}` (macOS: Screen
Recording not granted), `unavailable {message}` (this computer cannot record its audio now: no
PipeWire, no output device; retried every 30 s), `unsupported {message}` (no backend on this OS) or
`error {message}` (retried every 5 s), each with `platform` (`macos`, `windows`, `linux`), `held`
(seconds of audio held), `level` (0–1, the last half second), `recogniser` (the speech model in the
listener, tagged by `state`: `absent`, `otherLanguage` (the `language` setting is not Japanese:
the model is neither fetched nor loaded, lines are placed by timing and cards get no word audio),
`loading`, `ready` or `failed {message}`) and `last`
(`{at, ok, message}`: what happened to the last card's audio, or null).

Where the audio comes from (`capture-core/src/audio/`), with a screen or nothing selected: macOS, a
ScreenCaptureKit display stream with `capturesAudio` and `excludesCurrentProcessAudio`; Windows,
WASAPI process loopback of everything but Kimochi's process tree (WebView2 included; Windows 10
2004+), else loopback of the default output (Kimochi's sounds included), restarted when the default
output changes; Linux, a PipeWire capture stream on the default output's monitor
(`stream.capture.sink`; Kimochi's sounds included). With a window selected, only its app's sound:
- macOS: ScreenCaptureKit filtered to the window's process.
- Windows: process loopback of the window's process tree, once it has made a sound.
- Linux: the PipeWire playback streams of the app's processes (the ones game pause would stop: its
  children, its game folder's and its Wine prefix's), linked to a capture stream of Kimochi's own
  (`kimochi-app-audio`), once there is one; new streams join as they open. An app whose process is
  not known (a portal window the compositor does not name, an XWayland window on Niri from the
  Flatpak) is matched by its name.

Until the app is found, and for good when it cannot be, Windows and Linux record everything as for a
screen. `status` names which in `source`, and each step is in the log under `[sentence-audio]`,
with the streams heard on Linux. `kimochi --check-audio [seconds] [pid]` tries it on one process.

The listener (`speech-core/src/listener.rs`) follows its own copy of the recording, ten times a
second. Speech is Silero VAD's, helped by loudness against the background (Silero misses
drawn-out exclamations and gasps under music). With the speech model downloaded (the model store's
`sensevoice` engine, below), the recording is transcribed in chunks that end in pauses, each once.
A line is decided once its voice must be over (the next line has arrived and the speech before it
has been heard, or a quiet spell for the newest line, which is decided again when the next arrives):

- its window runs from 1 s before its anchor (never before the previous line's) to 300 ms after the
  next line's anchor. The anchor is when the line arrived, or for an OCR'd line when automatic
  OCR's quick readings (`capture_frame` with `observe`) first showed its text drawing in. An OCR'd
  line not seen drawing in is looked for up to 20 s back.
- matched: its text, folded (katakana as hiragana; punctuation, long-vowel marks, small vowels and
  small tsu dropped), is found in what was heard by local alignment, at half its characters (or a
  third and five characters, or its first three in a row). The clip is that speech, widened to the
  speech and loud bursts around it that are the line's own; every character gets a time, which is
  how a word's audio is cut out of it.
- otherwise timed: the speech near the anchor (leading speech that ends before the line arrived is
  the previous line's). An OCR'd line not seen drawing in is only timed without the model.
- no speech at all: `silent`.

A voiced line's clip is padded 150 ms before and 300 ms after, moved by the offsets, kept at
the loudness it was recorded at (as the game played it), faded over 50 ms and encoded as mono MP3 at 96 kbit/s into
`<app local data>/sentence-audio/` (the newest `clips` kept, with `clips.json`).

A card's audio: its line is the newest Log line whose text best matches the card's sentence (the
pop-up's) or any of its fields (an extension's), else the newest line. The card waits (up to 15 s
after the line arrived) for the line to be decided, then takes its clip. A word-audio field gets
the mined word (the pop-up's term; for an extension's card, a field named Expression, Word, Term,
… or its shortest field found in the line) cut from a matched clip, 80 ms before and 150 ms after.
Then `notesInfo`, `storeMediaFile` (`kimochi_<ms>.mp3`, `kimochi_<ms>_word.mp3`) and
`updateNoteFields` put `[sound:…]` in the fields, but only those the note has and that are empty.
An extension's card is noticed by `anki_connect_relay` (an `addNote` AnkiConnect accepted); its
follow-up calls use the address and key of the extension's request. Neither the extension's
request nor its reply changes for it.

## Screenshots

Each new OCR scan (`history_add` or `history_add_many`, not skipped) captures its source again, whole (its own frame is
cut to the OCR crop area), and keeps it as JPEG (longest edge 1920; 2560 at the `higher` and `highest` qualities) in
`<app local data>/screenshots/`, indexed by `shots.json`, the newest `cardScreenshot.kept` (0–500,
default 50) (`src-tauri/src/screenshots.rs`). A Quick Shot's source is its display. Each Log line
finds its scan's screenshot by `ocr.scanId` (or, for a scan read as one text, its ingest id).
Setting `cardScreenshot`: `{enabled (default on), field (default Picture), kept, cropBars (default on), quality}`;
`quality` sets how both the kept picture and the card's are encoded (longest edge, JPEG quality):
`low` (kept 1920 at 85, card 960 at 70), `standard` (kept 1920 at 85, card 1280 at 80), `high`
(default: both 1920 at 90), `higher` (both 2560 at 90) or `highest` (both 2560 at 95); from `high` up
a card's picture that needs no cut or shrinking is the kept file itself;
`screenshotAnnotations` (default on) is the viewer's eye. The image retention control is in
Settings → Log & Sessions. Setting `kept` to 0 removes retained screenshots and skips capturing,
encoding and saving new screenshots for retention, and skips the diagnostic `last-ocr-frame.png` write.

The `capture:` protocol serves `shot/<scan>` (the kept JPEG) and `shot/<scan>/card` (a card's
picture: the source's Anki crop area, from `ankiCropRegions`, when it has one; then, with `cropBars`,
without black letterbox or pillarbox bars (`src-tauri/src/letterbox.rs`: only plain, even bars that
end at a lit edge, so dark scenes and fades stay whole), at the card size of `quality`).
`capture_frame_source` (Hachidori's `tabs.captureVisibleTab`) answers with `shot/<scan>/card` while
the scan's screenshot is kept (the newest one without a scan), `id` 0, before falling back to the
image store's frames.

A card gets the screenshot of the kept scan whose text matches its fields best (newest on a tie),
in its empty picture field (`storeMediaFile`, then `updateNoteFields` with `<img>`), marked
`screenshot` in the Anki tab: after a relayed `addNote` while `cardScreenshot.enabled` is on, and
through the commands below.

| Command | Signature |
| --- | --- |
| `screenshots_list` | `() -> Shot[]`: every kept screenshot, oldest first: `{scan, url, at, width, height, text, crop: [x, y, w, h] \| null, marks: [{text, bbox: [x0, y0, x1, y1], vertical}], key}`, in the picture's pixels; `crop` is the OCR crop area, `key` the source's crop key (null for a Quick Shot) |
| `screenshot_status` | `() -> {kept, last: {at, ok, message} \| null}`: how the last card's screenshot went, for Settings |
| `screenshot_attach` | `({url, noteId, sentence, scan, field})`: the Yomitan API pop-up added note `noteId` at `url`; the screenshot of `scan` (or the scan matching `sentence`) follows into `field` (or `cardScreenshot.field`). Ignored while off |
| `screenshot_add_to_note` | `({noteId}) -> ()`: the Anki tab's Add screenshot: reads the note back through Kimochi's AnkiConnect and puts its scan's screenshot in its empty picture field; errors say why not |

| Event | Payload |
| --- | --- |
| `screenshot-added` | `Shot`: a scan's screenshot was kept |

## Dictionary engine downloads

Yomitan, Hachidori and 10ten are not bundled. Each is pinned to one upstream GitHub release by
`extensions/<id>.source.json` (version, tag, commit, asset URL, SHA-256, size) and
`extensions/<id>.sha256.json` (every file of the unpacked release and its SHA-256), both
compiled in, beside `extensions/<id>.previous.json` (the last few pins' maps, newest first,
written by `scripts/sync-extension.mjs` when the version moves; see "Updates" below).
Implementation: `src-tauri/src/extension_store.rs`.

`engine` is `"yomitan"`, `"hachidori"` or `"tenten"`. Every command answers with the engine's
`ExtensionStatus` after acting:

| Command | Signature |
| --- | --- |
| `extension_status` | `({engine}) -> ExtensionStatus` |
| `extension_download_start` | `({engine}) -> ExtensionStatus` — no-op while downloading or ready |
| `extension_download_pause` | `({engine}) -> ExtensionStatus` — keeps the `.part` |
| `extension_download_resume` | `({engine}) -> ExtensionStatus` — continues from the `.part` (HTTP Range) |
| `extension_download_retry` | `({engine}) -> ExtensionStatus` — after `failed`; also resumes |
| `extension_download_cancel` | `({engine}) -> ExtensionStatus` — stops and removes what was fetched; leaves a ready engine alone, and an update's earlier release |
| `extension_delete` | `({engine}) -> ExtensionStatus` — removes the downloaded engine, an earlier release and its update; refused (`invalid:`) for the engine the setting names |

```ts
ExtensionStatus = {
  engine, name, version,             // "tenten", "10ten Japanese Reader", "1.29.0"
  state: 'absent' | 'downloading' | 'paused' | 'failed' | 'verifying' | 'ready',
  source: 'downloaded' | 'development' | null,  // where a ready engine is served from
  file,                              // "<version>.zip" while downloading or verifying it; "unpacking"
  receivedBytes, totalBytes, overallReceived, overallTotal,  // bytes of the zip
  message,                           // why it failed
  update: ExtensionUpdate | null     // while an earlier release is in use (state is then 'ready')
}
ExtensionUpdate = {                  // the pinned release (`version`) downloading in the background
  from,                              // the release in use until then, "26.8.24.0"
  state: 'absent' | 'downloading' | 'paused' | 'failed' | 'verifying',  // absent: not started
  file, receivedBytes, totalBytes, overallReceived, overallTotal, message,
  retryAt                            // Unix seconds of the next automatic try, after a failure
}
```

The download commands act on an update the same way (`start`/`resume`/`retry` run it, `pause`
holds it); the UI offers no Cancel for one.

Emits `extension-download` with an `ExtensionStatus` on every state change and about four
times a second while bytes arrive, and posts to the activity feed ("Downloading Yomitan… 40%",
"Yomitan ready", "Yomitan download failed: …", key `extension:<id>`). An update posts only for
the engine the setting names ("Updating Yomitan to 26.10.22.0… 40%", "Yomitan update failed: ….
Still using 26.8.24.0; trying again later", "Yomitan updated to 26.10.22.0"); the others update
quietly.

**Store.** `<app local data>/extensions/<id>/`: the zip is downloaded as
`<version>.zip.part` with the OCR models' transfer (resume by Range, restart on 416 or an
ignored Range, Content-Length and size checks, SHA-256), renamed to `<version>.zip`, then
unpacked into `.staging-<version>-…` by a port of `scripts/sync-extension.mjs`'s reader
(stored and deflate only; ZIP64, encryption, symlinks, absolute paths, drive letters,
backslashes and `..` refused; size and CRC checked). Every file is hashed as it is written and
the set must equal the pinned map exactly (nothing missing, changed or added); then the
staging tree is renamed to `<version>/` (retried on Windows while an antivirus holds a file)
and `installed.json` records it. The `<version>/` directory is the commit point. Other
versions, stray parts and staging directories are removed after an install and at start-up,
except an earlier release still in use (below), and the one a switch just left, which goes at the
next start-up.
Removing an engine removes its program files only: its dictionaries (the WebView's storage for
its origin, and `chrome-local-<id>.json` or Yomitan's `chrome-local.json`) are kept.

**Serving.** Only paths in the pinned map are answered (`hachidori://`, `tenten://` and, at
the app origin root, Yomitan's paths through the app's asset provider), from the installed
tree; under `tauri dev` only, the developer cache `extensions/<id>/` is used when nothing is
installed (unless `KIMOCHI_EXTENSIONS_NO_DEV_TREE` is set). No component of the path may be a
link, and each file is hashed against the map the first time it is served in a session
(`{check: 'extension-file-refused', engine, file, reason}` when not).

**A switch that waits for its download** ("Use when downloaded"; `src-tauri/src/dictionary_switch.rs`).
Choosing an engine that is not downloaded makes it the *pending* switch, which native owns, so it
outlives the page it was chosen on, onboarding, and a restart:

| Command | Signature |
| --- | --- |
| `dictionary_switch_queue` | `({engine: 'yomitan' \| 'hachidori' \| 'tenten' \| null}) -> DictionarySwitchState` — records `engine` as pending and starts (resumes, retries) its download; one already ready is switched to at once. `null` forgets the pending switch and leaves its download running. Refused (`invalid:`) for an engine that cannot read the language being learned |
| `dictionary_switch_state` | `() -> DictionarySwitchState` |

```ts
DictionarySwitchState = {
  pending: 'yomitan' | 'hachidori' | 'tenten' | null,   // the setting `dictionaryEnginePending`
  switched: { engine, at } | null                       // the last switch native made this session (epoch ms)
}
```

The pending engine is the machine setting `dictionaryEnginePending` (never synced), so every
window follows it through `settings:changed`. One waits at a time; choosing again replaces it
(the earlier engine's download carries on and is then offered as "Use <name>"), and choosing an
engine that is ready clears it. When the pending engine's download becomes ready, native saves
`yomitanSettings.popupType`, clears the setting, emits `dictionary-switch` `{engine, popupType,
at}` (the main window records its view so the reload brings it back there), posts "<name>
downloaded. Now using it to look words up" (key `dictionary-switch`), and moves the windows as
below. The download going back to `absent` (cancelled, removed) drops the switch. At launch a
pending switch's download carries on (paused), starts again (failed, or its partial file gone), or
the switch is made (it finished just before the quit); `dictionary-engine-startup` reports it as
`pending`. Every decision is recorded as `{check: 'dictionary-switch', engine, when, download,
step}`.

**When the windows move.** Settings → Dictionary and onboarding switch (`dictionary_engine_apply`)
to an engine that is ready; one that is not becomes the pending switch above. A download finishing, or an engine
being removed, that changes the effective engine (the engine the setting already names became
usable, or the one in use went away) makes native write the mirror and reload the windows once
(`{check: 'dictionary-engine-follow', from, engine}`). At launch, when setup is complete and
the selected engine is not usable (an app update moved its pin, or the build the user upgraded
from bundled it), its download starts on its own (`dictionary-engine-startup`): the user
already chose it, and their dictionaries are untouched. A first run chooses in onboarding.

**Updates.** An app update that moves an engine's pin does not take the engine away. When the
user's download is one of the releases in `<id>.previous.json`, its tree is kept and served,
checked against that compiled-in map, while the new release downloads in the background; the
status says `ready` with `update` set. Each session serves one release per engine: the new tree
being renamed into place does not change what a window gets. When the new release is verified
the session moves to it (`{check: 'extension-update-switched', engine, from, to}`), and the
windows running that engine reload onto it (`{check: 'dictionary-engine-updated', engine,
effective, applied}`); their dictionaries and settings are in the origin's storage and stay.

Only engines the user downloaded and kept are updated (an earlier release's tree, or an
`installed.json` naming another version: a release too old to be in `previous.json` is
removed at start-up and downloaded anew). The engine the setting names goes first; the others
follow one at a time, quietly. `<app local data>/extensions/updates.json` records
`{<id>: {pin, failures}}`: an update fires once per app update, when the pin differs from the
recorded one (`{check: 'extension-update-planned', engine, from, to, new}`); a later launch with
the same pin carries an unfinished one on (from its `.part`, after a quit or while offline). A
failure is tried again after 1, 5, 15, then 30 minutes; after 5 failures in all it waits for the
user (Update or Retry in Settings → Dictionary). The earlier release stays in use throughout.
Removing the engine drops its record.

## OCR model downloads

The local engines' models (and sentence audio's speech model) are not bundled; only the ONNX
Runtime libraries are. They are
downloaded on demand into `<app local data>/models/<engine>/` (`app_local_data_dir`: the app
data directory on macOS and Linux, `%LOCALAPPDATA%` rather than the roaming profile on
Windows) from the pinned list in `src-tauri/ocr-models.json` (repository, revision, URL,
SHA-256 and size per file). Implementation: `src-tauri/src/model_store.rs`.

`engine` is `"meikiocr"`, `"mangaocr"`, `"ppocr"` (PaddleOCR), `"screenai"` (Chrome Screen AI, see below), `"vocr"` (VOCR6) or
`"sensevoice"` (SenseVoice-Small, sentence audio's speech recogniser; never an `ocrMode`). Every command answers with the engine's
`ModelStatus` after acting:

| Command | Signature |
| --- | --- |
| `model_status` | `({engine}) -> ModelStatus` |
| `model_download_start` | `({engine}) -> ModelStatus` — no-op while downloading or ready |
| `model_download_pause` | `({engine}) -> ModelStatus` — keeps the `.part` files |
| `model_download_resume` | `({engine}) -> ModelStatus` — continues from the `.part` files (HTTP Range) |
| `model_download_retry` | `({engine}) -> ModelStatus` — after `failed`; also resumes |
| `model_download_cancel` | `({engine}) -> ModelStatus` — stops and removes everything downloaded; leaves a ready engine alone |
| `model_delete` | `({engine}) -> ModelStatus` — unloads the engine and removes its downloaded models |

```ts
ModelStatus = {
  engine, name,                      // "meikiocr", "MeikiOCR"
  state: 'absent' | 'downloading' | 'paused' | 'failed' | 'verifying' | 'ready',
  source: 'downloaded' | 'bundled' | 'development' | 'browser' | null,  // where ready models live
  file, receivedBytes, totalBytes,   // the file in progress (downloading / verifying)
  overallReceived, overallTotal,     // bytes across every file of the engine
  message                            // why it failed
}
```

Emits `model-download` with a `ModelStatus` on every state change and about four times a
second while bytes arrive, and re-emits `platform-capabilities` on every state change (and
about once a second during a download) so the gate's reason stays current.

**Behaviour.** Each file is written as `<name>.part`, its size and SHA-256 are checked, and
only then is it renamed into place, so a final path never holds a partial file;
`verified.json` beside the files records what was verified. A checksum mismatch discards
that file's `.part` and fails; a dropped connection fails and keeps it, so Retry resumes. A
server that ignores the Range header restarts that file. Downloads run on their own thread,
outlive every panel, and are paused (not discarded) on quit; the next launch reports
`paused`. Setting `ocrMode` (`settings_set`) to a local engine whose models are `absent`
starts the download; a `paused` or `failed` one waits for Resume or Retry. The pickers (the
sidebar and the engine list in Settings → OCR, both through `frontend/bridge/useEngineSelection.ts`) ask first
when the picked engine is `absent` ("Download Manga OCR?", with the size) and save `ocrMode`
only on Download; Cancel leaves it unchanged. Nothing starts at launch: an engine selected
before its models were downloaded (an upgrade from a build that bundled them) reports
`absent`, and that engine's panel in Settings → OCR offers "Download (539 MB)". Auto OCR
never starts a download either: it watches with an engine that is already here (`ui/watcher.ts`),
and with none, compares pictures instead.

**Resolution order** for an engine's models: the downloaded store when complete and
verified, then `<resources>/<engine>/models` (a build that still bundles them), then
`src-tauri/resources/<engine>/models` (development). Bundled and development copies make the
status `ready` with that `source`; they cannot be deleted from the app.

**Gating.** While an engine's models are not usable, `platform_capabilities` reports it
`available: false` with a human `reason` — `Model not downloaded`, `Downloading model… 32%`,
`Verifying model…`, `Model download paused`, `Model download failed: <message>` — and adds
`model: <state>` so pickers keep the engine selectable, listed by name alone. Every scan
path refuses with the same reason: `ocr_frame` and `scan` fail with
`"<Engine> is not ready: <reason>"`, and the observer as above. Switching to an engine whose
models are ready scans at once.

**Packages.** A manifest file may be listed for some platforms only (`platforms`: `mac-arm64`,
`mac-amd64`, `windows-amd64`, `windows-arm64`, `linux-amd64`, `linux-arm64`); an engine with no
file for this computer cannot be downloaded (`model_download_start` fails it with "Not available
for this computer"). A file with `unpack: true` is a zip: once verified it is unpacked into
`<engine>/<name without .zip>/` and the zip is deleted; that directory then stands for the file.

### Chrome Screen AI (`screenai`)

Google's on-device OCR library from Chrome (`src-tauri/src/screen_ai.rs`, the `screenai/` crate).
Kimochi never bundles it. It uses, in order: its own download (Google's package for this
platform from Google's CIPD servers, pinned by version and SHA-256 in `ocr-models.json`;
Windows on ARM gets the x64 package), the copy owocr and GameSentenceMiner keep in
`~/.config/screen_ai/`, then a Chromium browser's component (`<user data>/screen_ai/<version>/`,
Chrome first). With a browser's copy, `model_status` reports `ready` with `source: 'browser'` and
nothing to download or delete. Google publishes no Linux ARM64 package: there only a browser's
copy works, and without one the engine is unavailable and not selectable.

The library runs in the `kimochi-screenai-worker` helper (bundled under `screenai/`; two on
Windows, `kimochi-screenai-x64.exe` and `-arm64.exe`, picked by the library's architecture),
started on the first scan (or at launch when Screen AI is the engine in use) and kept running.
Frames go to it as raw RGBA over a pipe, scaled down first when larger than the library reads
(2048 px). A worker that crashes or hangs fails that scan and is replaced on the next; a copy
whose worker cannot start is not offered again that session.

`platform_capabilities` reports `ocrEngines.screenai` as `{available: true, accelerator: 'cpu',
version, source, runtimePath}` with a copy (`source`: `'downloaded'`, `'shared'` for
`~/.config/screen_ai`, or the browser's name, such as `'Google Chrome'`), and otherwise
`{available: false, selectable, reason}`, plus `model: <state>` while only the download is
missing. It is re-sent as `platform-capabilities` when the download changes state; a copy a
browser installs meanwhile is found the next time the capabilities are asked for (the panel's
"Look again").

## Text Hooker (Windows, macOS and Linux)

The `inputSource` `"hook"`: the game behind a chosen window is hooked and its text read from
inside it. Implementation: `src-tauri/src/text_hook/` (session, process resolution, thread
choice, download store) and the `kimochi-hookd` sidecar (`hookd/`). macOS runs the same Windows helpers inside
the selected game’s Wine/CrossOver prefix. Process inspection uses `proc_pidpath` and
`KERN_PROCARGS2`; only prefix/runtime variables are inherited, and the existing wineserver
socket must be reachable. Mac bundles cross-build the helpers with a pinned, checksum-verified LLVM-MinGW download
(build tool only; Rust targets `x86_64-pc-windows-gnullvm`, `i686-pc-windows-gnullvm`).

On Linux a window is hookable when its process is a Wine loader running a Windows game
(`text_hook/wine.rs`): Proton (including Steam Deck Gaming Mode's `gamescope:window:{appid}:{pid}`
sources) or any Wine. The same Windows sidecar runs with the game's own `wine`, in its prefix
(`WINEPREFIX`, the sync mode and Wine's library path copied from the game's environment), which
reaches the game's wineserver from outside Proton's runtime container. Its paths are passed on
the prefix's `Z:` drive. Process ids in the protocol are then the prefix's, found by running
`kimochi-hookd processes` there and matching the game's Windows image path; `exe` is the game's
Linux path (through the prefix's drive links), which keys what is remembered per game. Linux x64
bundles ship the sidecar (cross-built with MinGW); Linux ARM64 bundles do not.

A game in a Flatpak sandbox (Bottles, Lutris, Heroic or Steam from Flathub; `/.flatpak-info` in
its root) has its own `/tmp`, where its wineserver listens, and sees little of the home folder.
There the sidecar runs inside the sandbox (`flatpak enter <game pid> env … <wine> …`), and it and
the hooker's folder are copied into the prefix
(`drive_c/users/<user>/AppData/Local/kimochi-texthook/<name>-<content hash>/`), each copy made
once per content. The game's paths (its Wine, prefix and image) are the sandbox's, read through
`/proc/<pid>/root`. A non-Flatpak game with a private Wine socket in a separate user/mount
namespace (NixOS Steam) uses `nsenter --target <pid> --user --mount --preserve-credentials --
<wine> …`, keeping the reader's uid/gid. Its helper files use the same reachability/staging path;
util-linux's `nsenter` must be on PATH (included by the Nix package wrapper). Other unreachable
Wine sessions remain unhookable, rather than starting a second wineserver on their prefix.
On X11 a window's process is the one the X
server reports for its client (XRes), else `_NET_WM_PID`, which a sandboxed client sets to its id
inside the sandbox.

On macOS, sentence audio uses ScreenCaptureKit to record the selected window's app, or everything
the Mac plays but Kimochi itself for a display. Voice DLL injection stays disabled: testing found that it crashes a 32-bit
Wine WoW64 game. System audio capture remains available for native games, Wine and emulators.

Native macOS Apple Silicon games and emulators use Agent scripts only when a script matches.
LunaHook and Textractor are Windows engines and are not offered for native Mac targets.
Native attach works for unhardened ARM64 targets; hardened and Rosetta processes may refuse
injection and report the injector’s reason. Kimochi does not change signing, SIP or entitlements.
Native Frida is pinned as `agent-macos-arm64`. The host uses POSIX paths, and applies Citra
(main module) and Yuzu (libc++ symbol) ARM64 overlays while reading libraries, leaving the pinned
archive unchanged. Native Mono also falls back to exact export enumeration when named lookup
misses an exported function. For Rosetta Gadget hooks, the Mono overlay also preserves
originally writable JIT allocations across script disposal (only ranges observed as rwx;
read-only code is never made writable by this restoration). These overlays do not guarantee support for every emulator/game version.

Settings → Text Hooker → **Launch through Kimochi…** is an opt-in launch for a native Mac `.app`
with an indexed PC script (including Rosetta Higurashi). Close the game first. Kimochi downloads
checksum-pinned universal Frida Gadget, launches with `DYLD_INSERT_LIBRARIES` and the matched
Steam app id when available, and verifies the process id and executable written by Gadget. It
does not alter the game bundle, signing, entitlements or system permissions. Select the launched
window, then use Agent as usual. Gadget uses script reload mode, with no network listener; its
private directory is mode 0700 under `texthook/gadget-<random>/`. Each hook run writes the normal
Agent protocol to its own event file, read through the same text pipeline. Stop or switching sources
replaces the script with an idle script, unloading hooks without terminating the game. Closing the
game ends the session and removes its launch directory while Kimochi is running. Relaunch through
Kimochi after restarting Kimochi; a still-running game is not adopted. Hardened games may refuse
to load Gadget, in which case launch reports the failure without changing security settings.

Native Linux x64 emulators recognised by the Agent index can also be hooked, when their
window title matches a script. They use `agent-linux-x64` (Frida 17.27.4), native process ids and
POSIX collection paths. Their engine list contains only `agent`: no Windows DLL fallback,
engine switch or voice-hook injection. The emulator must allow same-user ptrace attachment;
Kimochi does not change system ptrace policy. Script helpers need their expected emulator
symbols/signatures: a conventional PPSSPP 1.18.1 build with symbols was validated; AppImage
packaged runtimes and other builds need separate compatibility testing.

**Agent scripts** (`text_hook/agent/`). A game the Agent collection (https://github.com/0xDC00/scripts,
MIT) has a script for is hooked by that script first, LunaHook and Textractor following if it
cannot hook the game. The match is native and needs no download (`text_hook/agent/index.rs`, over
the index compiled in from `src-tauri/agent-scripts.json`, or that of an update, below): an emulator (Yuzu and its successors,
Ryujinx, PPSSPP, PCSX2, RPCS3, Vita3K, Citra/Azahar, DOSBox-X) by its executable, then the title id
or disc serial in its window title, else the game's name there; a Steam game by its app id
(`steam_appid.txt`, else the library's `appmanifest_<id>.acf` for its install folder); any other
PC game by its exact title only. Off with `textHookerAgentScripts: false`; per game,
`textHookerGames.<exe>.engine` (`'agent'` (default) | `'luna'`) says which comes first. On first
use it downloads Frida's `frida-inject` (texthook manifest `agent-x64` / `agent-arm64`, Frida 17;
under Wine on macOS and Linux `agent-wine`, Frida 16, which starts inside Wine where 17 does not; xz-compressed, pinned
both packed and unpacked) and the collection at its index's commit (GitHub's archive, every file
checked against the index, into `<app local data>/texthook/agent-scripts-<commit>/`). Then
`frida-inject -p <pid> -s <script> -R qjs` runs (under Wine, the Windows build in the game's
prefix, as the sidecar does) a script built per session in `texthook/agent-run/`: `prelude.js`
(answers the collection's runtime inside the game: its files from the collection folder only,
writes refused, storage for the session), `frida16.js` (the Frida 16 API on 17), the collection's
`libLoader.js` (with the prelude's `send`/`recv`), which loads the game's script. It reports on
standard error, unbuffered, one line per event: `K <JSON, ASCII-escaped>`, with `cmd`
`ready` (loaded: the session is `hooked`, one thread `AGENT:<file>` selected at once,
`selectedBy: 'agent'`), `copy` (a line, whole; over 2000 characters cut, over 8000 dropped),
`log`, `error` (the script threw while loading: frida-inject would stay, so it is stopped) and
`detach`. An `error`, or exiting, before `ready` (or before any text, unless frida-inject says the game
terminated) falls back to the next engine; a Unity game whose runtime is not up yet ("Mono not
found") is tried again for up to 20 s. Stopping kills frida-inject, which takes the script out of
the game. A watcher notices the game closing, or frida-inject stopping, within half a second (a Frida
helper can keep its standard error open after it exits); a script that neither loads nor fails within
45 s hands over too. Debug builds only: `KIMOCHI_AGENT_SCRIPT=<file>` gives every game that script
(a file put in the collection folder), for trying the engine on a game the collection does not know.

**Script updates** (`agent/updates.rs`). Between releases the collection is updated straight from
upstream. A check asks `api.github.com` for the newest commit; it is offered when it is neither in
use nor older than the pinned one. An update downloads GitHub's archive of that commit, checks that
it is that commit's and whole (every file's CRC), indexes it as `scripts/agent-scripts-package.mjs`
does, refuses it if the runtime or most of the games are missing, unpacks it into its own
`texthook/agent-scripts-<commit>/`, and only then writes `texthook/agent-scripts-update.json` (its
index, atomically), which puts it in use. A failure at any step changes nothing. The pinned scripts
return when the update on disk is unreadable or not whole, and once a release pins scripts at least
as new. A game already hooked keeps the scripts it started with; older collections are removed at
launch. With `textHookerAgentScriptsAutoUpdate` on (default `true`), a release build checks 25
seconds after launch and every six hours and applies what it finds, quietly: failures go to
`evidence.jsonl` (`agent-scripts-check`, `agent-scripts-update`). Off (or with
`textHookerAgentScripts: false`), nothing is asked until the reader does; a `tauri dev` binary never
checks on its own.

| Command | Signature |
| --- | --- |
| `agent_scripts_status` | `() -> AgentScriptsStatus` |
| `agent_scripts_check` | `() -> AgentScriptsStatus` — the reader's own check; its failure is shown. Returns `checking` at once; the result follows on the event. Updates at once when automatic updates are on. No-op while checking or updating |
| `agent_scripts_update` | `() -> AgentScriptsStatus` — updates to the scripts on offer (`latest`), or tries again after a failure; an error without any |

```ts
AgentScriptsStatus = {
  state: 'idle' | 'checking' | 'current' | 'available' | 'updating' | 'failed',
  stage, message,                    // which step failed ('check' | 'update'), and why
  commit, date, scripts,             // the collection in use, when its commit was made, how many game scripts
  bundled,                           // whether it is the one pinned with this build
  latest: { commit, date } | null,   // the newer one on offer
  receivedBytes,                     // while updating
  checkedAt,                         // the last successful check, ms since the epoch
  automatic                          // whether this build checks on its own
}
```

Emits `agent-scripts-status` with an `AgentScriptsStatus` on every change.

**The reader's own scripts** (`agent/custom.rs`), off unless `textHookerCustomScripts: true` (Settings
→ Text Hooker → Agent scripts → Custom scripts, which asks for confirmation; `kimochi scripts enable`): `.js` files
in `<app data>/agent-scripts/`, made with an inactive `example-unity-text.js.example` (a Unity
TextMeshPro / UI.Text reader) the first time it is asked for. A script's `==UserScript==` header
says what it is for, each key repeatable: `@exe` (executable file name, any case), `@steam` (app
id), `@window` (exact window title, normalised as the collection's titles), `@platform` with `@id`
for emulated games (title id or serial; the title's name too, at least four letters, via `@window`),
`@lang`, `@name`. One without a match line, or with a bad one, never runs; a `lib*.js` or a file
without a header is a helper. A matching script of the reader's comes before the collection's
(and works with `textHookerAgentScripts: false`); its `AgentScript` has `custom: true`. The folder is
listed whenever games are matched (each file parsed once per size and modification time) and a
script is read at each start; `texthook_engine('agent')` looks for the game's script again. It runs
as the collection's do, with `__kimochi.user` the folder (as the game sees it; under a Wine sandbox,
staged like the collection): the prelude reads that folder too, and a file required from it that is
not there is the collection's of the same name (`./libMono.js`). The collection and Frida download as
for any Agent script. `texthook-agent-start|ready|error` traces carry `script` and `custom`.

| Command | Signature |
| --- | --- |
| `texthook_custom_scripts` | `({reveal?}) -> {dir, scripts: [{file, title, platform, matches, error, helper}]}` — the reader's own Agent scripts folder (made, with the example, if missing) and what is in it; `reveal` opens it in the file manager |
| `texthook_launch` | `() -> {launched, pid?, title?}` — macOS only: native application picker, pinned Gadget download, opt-in launch; cancelled picker returns `launched: false`. Select the game window afterward |
| `texthook_targets` | `({sourceIds}) -> {[sourceId]: {hookable, bits?, exe?, emulator?, reason?, agent?, via?}}` — which windows can be hooked; `reason` says why not (Windows' own apps, Store apps, protected or elevated processes, native ARM64 processes without a matching Agent script, Kimochi; on Linux, anything not a Windows game under Proton or Wine or a recognised native emulator with a matching Agent script; on macOS, anything not a Windows game under Wine or a native game/emulator with a matching Agent script). A window shared through the Wayland portal (`portal:window:*`) names no process: it is the one KWin or Hyprland linked the stream to, so it is not hookable until linked, after its first frames. `emulator` is `true` for recognised emulator windows so the sidebar can detect when a game boots in an already-selected emulator; `agent` (an `AgentScript`) when the game has an Agent script. A window whose game is another process (see Games shown through another app's window below) is that game's: `exe` and `bits` are the game's, and `via: {app, auto}` names the window's program and whether the game was found under gamescope (`auto`) or is the program's Custom hook process |
| `texthook_processes` | `({sourceId?}) -> {window: string \| null, windowExe: string \| null, processes: [{pid, name, exe, bits, wine}]}` — the running processes that can be hooked, one per program, by name: for the reader to choose a Custom hook process. `window` and `windowExe` are the file name and path of `sourceId`'s window's program (its own process is left out of the list); the choice is kept in that program's record, `textHookerGames.<windowExe>` |
| `texthook_start` | `({sourceId, observerEngine?, engine?}) -> HookStatus` — hooks the window's process (or the game it shows, as `texthook_targets` resolves it; a `texthook-through` trace says so) and its engine children (a launcher's `.bin`/`.log`/`.dat`, an Electron or NW.js game's renderers); replaces any session, except one already hooking (or hooked to) the same window, which goes on as it is (with the same engine first). `engine` (`'agent'` | `'luna'`) asks for that engine first, over the game's `engine` setting. `observerEngine` is the local OCR the thread choice reads the window with (the Auto OCR watcher). When the game cannot be hooked at all, the session becomes the window's, `failed` with the reason in `detail`, and the command rejects with it |
| `texthook_engine` | `({engine}) -> HookStatus` — hooks the game being hooked again with `engine` (`'agent'` | `'luna'`) first, its processes as found; threads start afresh. For `'agent'` the game's script is looked for again first (a script of the reader's just added or edited). Fails when nothing is hooked, or for `'agent'` when the game has no script. The card keeps the choice in `textHookerGames.<exe>.engine` |
| `texthook_stop` | `() -> HookStatus` — detaches and stops the sidecar |
| `texthook_status` | `() -> HookStatus` |
| `texthook_select` | `({key}) -> HookStatus` — the thread the Log reads, remembered for the game; `key: null` forgets it and chooses automatically again |
| `texthook_insert` | `({code}) -> ()` — inserts an H-code into every process of the hooked game now (Settings keeps it in the game's `hookCodes` too); fails when nothing is hooked |
| `texthook_game` | `({exe}) -> {thread: string | null}` — the hook code of the thread remembered for the game |
| `texthook_game_icon` | `({exe}) -> string | null` — the game's icon as a PNG data URI, saved from its window when it was last hooked (`<app local data>/texthook/icons/`) |
| `texthook_forget` | `({exe, all}) -> ()` — forgets the thread remembered for the game; with `all`, its icon too |

**Games shown through another app's window** (`text_hook/through.rs`, #459). gamescope (upscaling)
and ShaderGlass (shaders) own the window the reader captures; the game is another process. Whenever
a window is resolved for hooking, if the `textHookerGames` record of the window's program has
`customHookProcess: true`, the program named by its `hookProcess` is hooked instead while it runs
(programs matched by file name, lowercased, so other folders, Wine drive letters and sandboxes still
match). Failing that, a gamescope window that cannot be hooked itself is its deepest hookable
descendant (gamescope starts the game). Otherwise the window's own process. Set under Settings →
Text Hooker → the app → Hooking → Custom hook process, or from the source panel's Text menu (Hook,
for a window that cannot be hooked itself; Hook → Choose process… or Reset process while hooking).

```ts
HookStatus = {
  supported, phase: 'idle' | 'starting' | 'downloading' | 'attaching' | 'hooked' | 'ended' | 'failed',
  detail,                         // why it failed or ended, or which engine it fell back from
  helpUrl?,                       // a page that helps with `detail` (how to update Wine, when the game's is too old)
  sourceId, exe, pids,
  engine: {id: 'agent' | 'luna' | 'textractor', name, version} | null,
  engines,                        // the engines tried, in order ('agent' first for a game with a script)
  agent: AgentScript | null,      // the game's Agent script, when it has one
  download: {done, total} | null, // bytes, while downloading the hooker (Agent: Frida and the scripts)
  selected, selectedBy: 'saved' | 'auto' | 'manual' | 'agent' | null,
  pickNote,                       // why no thread was chosen automatically yet
  fallback,                       // why the first engine was given up for the one in use
  hookFailures,                   // hook codes the hooker found but could not insert (LunaHook's
                                  // "钩子注入失败 <code>"); with nothing selected, the sidebar
                                  // suggests restarting the game
  unityText,                      // true while the voice hook DLL reads a Unity game's text
  threads: [{key, name, hookcode, preview, count, japanese, generic, selected}]
}                                 // engine hooks first, then in the order the hooker found them
                                  // (stable: not reordered by new text); `japanese` once any of a
                                  // thread's text has read as the `language` setting (sticky; the
                                  // name is from when that was always Japanese), the menu's filter
AgentScript = {file, title, platform: 'switch' | 'psp' | 'ps2' | 'ps3' | 'vita' | '3ds' | 'pc' | 'pc98',
  author, version, download /* bytes still to fetch, 0 when ready */, collection /* its repository */}
```

Events: `texthook-status` (a `HookStatus`, on every change and every hooked sentence) and
`texthook-line` (`{text, key, at, id, replaces, screen}`: a sentence of the selected thread, consecutive
repeats dropped; `replaces` is the id of the line it finishes, or null; `screen` is the whole text box
when the line is a sentence the game added under the ones it already shows, or null: the Log takes
`text`, the card shows `screen`), which the texthooker ingests as source `"hook"` while `inputSource` is `"hook"`.
A line is finished by the rest of a line still typing out when its burst ended, and, with the
game's `joinLines` on, by a piece from the same thread that carries on the line
(`clean::continues`: the line's 「 or 『 is still open and the piece does not open another 「, or
the line does not end in `。！？`, a closing bracket, `…`, `～` or a dash) and comes within
300 ms + 100 ms per character of the piece before it (the time that row takes to type out at ten
characters a second; at most 5 s), where a line the reader clicked on to comes later.
SiglusEngine sends its text box a row at a time, breaking at each line break and ruby. The joined
line replaces the line before it; for a `language` that spaces its words the rows are joined with
a space. Choosing a thread automatically, handing over to a cleaner thread and the hook menu's
filter all ask for text in the `language`'s scripts (`pick::japanese_ratio`), and for a spaced
language the menu also wants a space in the text (an asset name or a path has none).

**Lines with their translations.** A multilingual release can hand a hook each line together with
its translations: Yuzusoft's KiriKiri games send the line drawn four times, each translation drawn
over, and the scene's name (`「あっ、はい。」`×4 `「啊，好的。」`×2 `「啊，好的。」`×2
`■自動車（車内／走行）`), sometimes after a sound effect's or the new scene's label. Before
anything else (`text_hook/translations.rs`), such a piece is kept to the `language`: for a line drawn
over in parts, the first part drawn over, wherever it is drawn again (the same line with its ruby as
text, labels and translations go); for one sentence beside its translation, the whole sentences in
the language, when another language's whole sentences there are at least a quarter as long. For
Japanese a sentence is Japanese with kana in it, and Chinese with none and a sign of Chinese (a
character only Chinese writes, `，您们吗呢这说`…, or two kanji Shift_JIS has no code for); Chinese
text never reads as Japanese elsewhere either (`pick::japanese_ratio`).

**Thread choice.** A thread is selected as soon as it speaks if it matches the one remembered
for this exe (`<app local data>/texthook/games.json`: `hookcode`, `ctx & 0xFFFF`, `ctx2 & 0xFFFF`).
Otherwise, 700 ms after new text, the window is captured and read with the local OCR, the lines
grouped into blocks, and each thread's latest sentence looked for in each block after
normalising width, punctuation and whitespace (exact containment, never fuzzy). Matches in the
largest block count double; a block found inside a longer sentence counts only for the share of
the sentence it is; engine hooks beat the generic Windows API hooks, a thread repeating itself
rapidly is halved, and of two copies of a line the one with fewer line breaks wins; a thread that
has sent more pieces gains up to 1 (some hooks start a thread per line, which never speaks again),
and one whose pieces held script codes (`clean::has_codes`) loses up to 3. Threads
under 30 % kana and kanji are never chosen, and at least 6 effective matched characters are
needed. A choice made this way or by hand is remembered for the game. A thread chosen
automatically or remembered (never one chosen by hand) is replaced while the game runs when at
least a fifth of its pieces (two or more) held script codes and another engine thread that has
sent three pieces and never a code sends at least 70 % of its latest text, codes aside: the new
thread is selected (`selectedBy: 'auto'`) and remembered, logged as `texthook-reselected`. So is an
engine thread in the language when the chosen one (not by hand) has sent three pieces in a row
that are not, and both spoke within 2 s (the game switched to its translation). When no thread
matches the screen, the screen may show a translation: if a thread not in the language is on it
(12 characters or more, its pairs of letters 80 % found in one block) and exactly one engine thread
in the language spoke within 2 s of it, that one is chosen (`pick::translated_screen`). The window is read with
`observerEngine`, else the first local engine available (`oneocr`, `ppocr`, `meikiocr`,
`livetext`).

**Game settings.** `textHookerDefaults` (`HookSettings`) and each game's record,
`textHookerGames[<exe path, lowercased>]`, edited in Settings → Text Hooker; `ui/hook-games.ts`
types both and resolves a game's settings (its own value, else the default, else Kimochi's). A
game's record holds what the reader changed for it and what was learned about it:

```ts
HookSettings = { autoHook: true, flushMs: 100, repeats: 'auto' | 'off' | 2 | 3 | 4,
                 joinLines: true, stripCodes: true,
                 speakerNames: true, autoAlign: true, opacity: 1, textSize: 0.034 }
textHookerGames[exe] = Partial<HookSettings> (textSize is `text`) & {
  exe, name, sessionId, addedAt, hookedAt,            // the game, its Log session, when hooked
  hookCodes: string[],                                 // inserted on every attach
  replacements: [{find, replace, regex?, enabled?}],   // applied in order to each line
  text, leading, box, ocrBox, surface, namesApart, nameBox   // the card (below)
}
```

`flushMs` (the Line delay, 100 ms unless the reader chose another) is LunaHook's `--flush-ms`,
how long a thread's text may pause before LunaHook hands it over as a line; it is passed when the
sidecar starts, and a change to the hooked game's value (or the default it follows) is sent to a
running sidecar with `flush`, so it applies at once. Each hooked line is cleaned
natively before it is sent (`text_hook/clean.rs`): markup engines leave in their text is taken
out, keeping the text it marks up (HTML-like tags, `<rt>` readings, `{漢字/かんじ}`, Ren'Py's
`{w}`, Tyrano's `[r]`, `｜漢字《かんじ》`; the ruby forms `{a/b}`, `[a/b]` and `《》` only for a
language with ruby, Japanese, so `[he/she]` is text elsewhere); with `stripCodes` (unset, it is on
unless the `language` spaces its words, where `Level10` or `user_name` are words; a value the
reader set wins), script codes are taken out (ASCII
runs of letters, digits and `_ $ | -` with a `$`, a `_` beside a letter or digit, or letters and
digits mixed over 5 characters or more: such as `chr00chr01`, `$fx_shake_fa`, `VOK_`),
and a line that was nothing else is dropped; repeated characters are undone (`auto`: only when
every run of a character in the line, three runs at least, is a multiple of the same count); the
game's replacements apply; and a line over 300 characters (a backlog or skip sent at once) is
dropped, logged as `texthook-dropped` with verbose logging on.

**Hook automatically.** While `inputSource` is `"hook"`, the source panel looks at the open
windows every 3 s (`source_catalog`, `texthook_targets`) and hooks the first whose exe is a game
with `autoHook` on, trying each window once. With nothing hooked, any such window counts; with a
game hooked, only a window opened since the last look, so a game started later takes over (one
hook at a time: `texthook_start` stops the session before it). Clearing a Text Hooker source
pauses it until the app next starts, or until the reader chooses a game to hook from the menu.

**Sessions.** With **Auto switch sessions** on, a game is tied to a Log session
(`frontend/texthooker/host.ts` `linkHookedGame`): hooked for the first time, it takes the session
chosen for its window by name; hooked again, it switches to its own session whatever its window
is called, and the window's name no longer picks one while it is hooked. A game's name is its
session's name, so renaming either renames both. Deleting a game in Settings removes its record
and calls `texthook_forget(all)`; its session goes too only when asked.

**Typewriter text.** A game that types text out sets it again every frame, and the hooker joins
those calls into one sentence ("「", "「旅", "「旅人", …). A sentence made only of prefixes of its
last part that never get shorter (line breaks ignored) is reduced to that last part, before it
is shown, matched or sent to the Log.

**Downloads.** `src-tauri/texthook-manifest.json` (written by `scripts/texthook-package.mjs`)
pins each engine file by size and SHA-256 with its sources in order: the upstream release
zip's entry (read by HTTP range: the zip's size, its tail and directory, the entry), then the
mirror's copy (`https://downloads.kimochiapp.com/texthook/<engine>/<version>/<file>`). Files
land in `<app local data>/texthook/.staging-…` and the directory is renamed to
`<engine>-<version>/` once every file is verified. LunaHook is tried first; if it cannot be
downloaded, started or attached, Textractor is.

### On the game: the card

While `inputSource` is `"hook"` the overlay draws nothing OCR read. The hooked line is shown in a
card on the overlay (`ui/hook-card.js`, `ui/hook-card.css`): one element of its own, not drawn by
the OCR renderer, always visible while **Show overlay** is on and the game is in front (or Read
along holds it), its text looked up like any text on the overlay. It is published with the
overlay's hit regions, so presses on it never reach the game. It looks the same however it is
placed: a bar along its top moves it, its corner resizes it, −/+ beside the corner change the
text's size, and ⋯ opens a menu with the background's opacity and **Text Hooker settings…** (the
game's page in Settings → Text Hooker, through `textHookerSettingsGame`). Any of these by the reader turns Auto align off and keeps the card where it is.

- `overlay_drag({ active: boolean }) -> ()`: the overlay is dragging the card. While it is, the
  pointer poll sends the overlay every move (`pointer`) rather than every other one, and the
  overlay's hit region is its whole display.
- Gaming Mode: with the Text Hooker as the source the radial menu has no Scan or Auto OCR, and
  starts on Read along, which steps through the card's text (`extraUnits`) or, as the full-screen
  dictionary, shows the hooked line across the top (`sections`). The card stays up while it does.
  Its items are Read along, **Text Hooker**, Recent text, Kimochi and **App settings** (Settings →
  Text Hooker, at the hooked game's page). Text Hooker opens `ui/controller-card.js`: first the
  hooked text as the sidebar's select shows it (`hookSummary`, live from `texthook-status`: the
  phases with a spinner, the line in use and how it was chosen), whose A opens the threads
  (`threadChoices`: Choose automatically, then each thread; A calls `texthook_select`, B goes back);
  then Show card, Move and resize (left stick
  moves the text box's top-left, right stick drags its bottom-right, the D-pad nudges 4 pt; A or B
  keeps it as a move does, turning Auto align off, if it moved), Auto align, Text size (the −/+ step),
  Background (the opacities) and Look (`overlayStyle.appearance`: app, light, dark, blend). Every
  change is saved as it is made; A does nothing on a stepped row (left/right step it), and no press
  counts in the panel's first 300 ms (the press that chose Card). The card
  stays up while the panel is open or it is being placed (`holdsCard`); before any line has come,
  as an example (`HOOK_EXAMPLE`, marked "Example", `data-example`) in the reader's settings,
  replaced live by the first line. In Gaming Mode the card is
  drawn bare (`data-bare`: no bar, −/+, ⋯ or corner), since nothing can point at them.
- `showCard` (`HookSettings`, so in `textHookerDefaults` and each game's record; Settings → Text
  Hooker → Card → Show card, and the panel's Show card, which sets the hooked game's):
  `'always'`, `'hold'` (only while the overlay's lookup key is held: the pointer feed's `gate`, which
  follows `overlayLookupKey` and a controller's lookup button; the card stays while a pop-up opened
  from it is up, and where the key can't be read or in Gaming Mode it is always shown), or `false`
  `'never'` (the card is not drawn except while Read along or the panel holds it, and Auto align's
  background OCR does not run). Lines still reach the Log. `ui/hook-games.ts` `hookCardShow` reads
  it. The global `textHookerShowCard` it replaced (true / `'hold'` / false) stays the default until
  `textHookerDefaults` has a `showCard` (`withLegacyShowCard`).
- `textHookerListWidth`: the width of Settings → Text Hooker's games column (150–360, default 192).
- The controller's Recent text lists the Log's newest lines (`log_recent`), whatever their source,
  falling back to `scannedTextHistory` when the Log has no open session.

Per game, `textHookerGames[<exe path, lowercased>]` (`ui/overlay.js`):

- `autoAlign` (the default's when unset; the older `placeWithOcr`, or `ocr: "none"` for off, are
  read first): **Auto align**, in Settings → Text Hooker and under Show overlay in the sidebar
  (both set the game's own value; one equal to the default is not stored, so the game follows
  the default, and no setting shows as changed while it equals the default). On, Auto OCR runs in the background
  with the scan engine (`ocrMode`, shown in the sidebar again), whatever the Auto OCR switch says,
  and each reading is matched against the newest line (`ui/hook-match.ts` `hookAnnotations`:
  groups, runs of stacked groups and runs of lines within a group, scored by LCS recall and
  precision after folding width and dropping punctuation; recall ≥ 0.6, precision ≥ 0.55). A new
  line does not wait for the loop to see the screen settle: the overlay reads at once
  (`SceneScanner.refresh`) and again at 0.3, 0.7, 1.2 and 2 s while no reading has found it whole,
  the later reads looking again at text already read (`Scene.lookAgain`: it may have been read
  while fading in), and logs `hook-line-chase` `{placed, reads, ms}` (with OCR's blocks when it
  never was). Turning it back on (Settings, or the game menu's Text Hooker panel) forgets `text` and
  `leading` (a size set by hand) but keeps `ocrBox` and `surface`, so the card goes straight back to
  where it last found the game's text; the overlay then forgets which line it placed and reads at
  once (`realignHookCard`, logged `hook-card-realign`), so the line is measured again and the card
  follows if the text has moved.
- `text`, `leading`: the text's size (a fraction of the window's height) and line pitch (in ems).
  Auto align sets them from the first whole reading (recall ≥ 0.9, precision ≥ 0.8: the size from a
  line's ink width over its characters, the hooked line's when OCR read exactly it on one line) and
  then keeps them; only whole readings of two different lines, both more than 30% off and within
  15% of each other, replace the size. Each reading counts once, however often it is applied. The card's −/+ set `text` a tenth at a time. Resizing the card
  never changes it.
- **Glyph by glyph** (`ui/hook-glyphs.ts`, `overlay.js` `hookGlyphsFrom`): from a whole reading whose
  engine boxes characters or words (OneOCR's fragments, Screen AI's and Google Lens's segments;
  `scene.ts` keeps them on the groups it composes from), each of the game's rows is matched to the
  hooked line's characters and a line fitted through their centres (medians, brackets and
  punctuation left out): the game's pitch, where each row's first character's centre is, and
  where each glyph is from top to bottom. The card then takes the pitch as its spacing (less an
  em), starts each row there (`indents`: a quote's second row under the character after 「), and
  puts each glyph's ink, as its own font draws it, on the game's, which also sets its line pitch.
  The newest reading of the line wins (a game may slide each glyph into place as it appears); one
  within 0.75 px of the last changes nothing. A line of fewer than 14 glyphs takes the pitch the
  game's longer lines have had. OneOCR centres its boxes a fifth of a glyph left of the ink
  (`CENTRE_BIAS`). Curly quotes are a whole em wide, as Japanese fonts draw them (`hook-card-fw`).
  Without such a reading, the line's box places the card as below.
- `ocrBox`: where Auto align puts the text, `{x, y, width, height}` of its ink, fractions of the
  game window. The first whole reading of a new line puts it there; after that, where it starts
  moves only when two whole readings in a row put the text more than a line away, and its width and
  height only grow, to the furthest the text has reached. Once a reading has placed the line, the
  card wraps it onto no more lines than the game does (its ink's height), shrinking the text for
  that line, by up to a fifth, if it must. Until then the card is on the last line's box, and while the overlay is looking
  for the new line it holds it on one line, faded out where it runs past the box, rather than
  wrapping it into a box made for another line; if no reading finds it, it wraps as it is.
- `box`: where the reader left the card's text box, same units. Kept apart from `ocrBox`, so turning
  Auto align off puts the card back. With neither, the card is centred along the bottom.
- `surface`: what the game's text sits on (`{ink, top, bottom}`, surface.rs), from the last whole
  reading. With the overlay look set to Blend the card takes those colours, but only while it is
  over the game window; otherwise, and before a reading, it is the app's light or dark. The card
  fades between colours (500 ms).
- `opacity`: the card's background opacity (1, 0.85, 0.7, 0.55 or 0.4); the text stays opaque.
- `namesApart`, `nameBox`: the game shows its speakers' names apart from what they say (a
  nameplate over the text box), and where the last one was (same units as `ocrBox`). A hooked
  line a short name leads, then one quote and nothing else (`アキ「……」`, `【アキ】「……」`;
  `hook-match.ts` `splitSpeaker`), is placed by its quote alone when OCR finds the name on a line
  of its own above the quote, before it on its row, or near `nameBox`: the card shows the quote,
  and the name is drawn where the game shows it as OCR text is (hovered and looked up the same),
  carrying the hooked name. That sets `namesApart`, after which such a line's card shows the quote
  from the start, and the quote alone wherever it is found whole even if OCR missed the name. A
  name the game shows inline, and narration that only looks like a speech (`そして「……」`), stay
  whole: their quote alone is not a whole reading. The Log keeps the line as hooked.

Lines reach the Log and the card after a game's typewriter effect is undone (`text_hook/pick.rs`
`typewriter_lines`): a burst of frames, each a prefix of the next, short at first and growing a
little at a time, is the sentence it ends on, and a burst holding two such runs (a line finished
with a click, the next typed out) is two lines. Of the ways to read a burst, the one taken leaves the
least text in sentences, so a row of one character ("ーーー", "……") is not mistaken for frames. A
line whose typing pauses longer than the hooker waits arrives in two bursts: the second carries
on the first (`typewriter_lines_after`, within 5 s), and its line is sent with `replaces`, the id
of the line it finishes, which the Log replaces rather than adding to. With verbose logging on,
each burst of the chosen thread is logged as `texthook-burst` (`{text, lines, carriesOn}`).

### Sidecar protocol (`kimochi-hookd`)

`kimochi-hookd-x64.exe luna --dir <LunaHook dir> [--flush-ms N] [--codepage N]` or
`… textractor --dir <Textractor dir>` reads one JSON command per line on stdin and writes one
JSON event per line on stdout; closing stdin detaches every process and exits.
`--codepage` is the code page LunaHook decodes a game's multibyte (ANSI) text with when its hook
code names none (`HS949#…` names one, and wins): the app passes the language's Windows ANSI code
page (`language::hook_code_page`: 949 Korean, 936 Simplified Chinese, 950 Traditional Chinese and
Cantonese, 1251 Cyrillic, 874 Thai, 1250/1252/1253/1254/1257/1258 for Latin and Greek), and 932
(Shift-JIS) for Japanese and for languages Windows has no ANSI code page for (their games' text
comes through Unicode hooks; ASCII reads alike in every code page). Absent, it is 932, so an app
from before languages gets what it always did; an older sidecar ignores the argument. Textractor's
CLI always decodes Shift-JIS.
`--flush-ms` is LunaHook's flush delay, the game's Line delay: how long a thread's text may pause
before it is handed over as a line (absent, 100 ms, LunaHook's own default). A sidecar that takes
it reports it in `ready` as `flushMs`, and takes a new value with `flush` while it runs.
Textractor's CLI keeps Textractor's own (500 ms); Line delay doesn't reach it.
`kimochi-hookd-{x64,x86}.exe inject --pid N --dll <path>` injects one DLL
(`CreateRemoteThread(LoadLibraryW)`); the x64 sidecar runs the x86 build for 32-bit games.
`kimochi-hookd-x64.exe processes` writes one `process` event per running process
(`pid`, `parent`, `name`, `path` or null, `bits` 32/64 or null) and exits; on Linux the app runs
it in a Wine game's prefix to learn the game's id there.

| Command | Fields |
| --- | --- |
| `attach` | `pid`, `bits` (32/64, from the process; the other bitness is tried if the first never connects), `pcHooks`: `"auto"` (default: the generic Windows API hooks only when no engine is detected) / `"on"` / `"off"` |
| `detach` | `pid` |
| `insert` | `pid`, `code` (an H-code) |
| `pchooks` | `pid` |
| `codepage` | `codepage` (decode ANSI text with this code page from the next line; sent when the language changes, and only to a sidecar whose `ready` carried `codepage`) |
| `flush` | `ms` (LunaHook's flush delay from now on; sent when the hooked game's Line delay changes, and only to a sidecar whose `ready` carried `flushMs`) |
| `quit` | |

| Event | Fields |
| --- | --- |
| `ready` | `engine`, `version`, `codepage?` (LunaHook: the code page in use; its presence means `codepage` is understood), `flushMs?` (LunaHook: the flush delay in use; its presence means `flush` is understood) |
| `connected` / `disconnected` | `pid` |
| `attached` | `pid`, `bits`, `reused?` |
| `attach_error` | `pid`, `text` |
| `thread` / `thread_removed` | `key` (`pid:addr:ctx:ctx2`, hex), `pid`, `addr`, `ctx`, `ctx2`, `hookcode`, `name` |
| `text` | `key`, `pid`, `text` (one sentence) |
| `hook` | `pid`, `addr`, `hookcode` (a hook was inserted) |
| `info` | `level` (`console`, `warning`, `engine`, `emulator`), `text` |
| `error` | `text` |

## App updates

Kimochi updates itself from its download mirror and the project's GitHub Releases through
`tauri-plugin-updater` (`src-tauri/src/updater.rs`). `plugins.updater.endpoints` in
`tauri.conf.json` lists two manifests, asked one at a time: the mirror's
`https://downloads.kimochiapp.com/app/latest.json` (whose bundle URLs are the mirror's copies,
`app/v<version>/<file>`), then the *latest* GitHub release's `latest.json`, which GitHub resolves
to the newest published, non-prerelease release: pre-releases and the draft a `v*` tag creates are
never offered, so only a release someone published by hand is. The first offer wins; "no update"
or a failure from the mirror still asks GitHub. A bundle download that fails on the mirror is
retried once from the same GitHub release. CI signs each platform's bundle with the minisign key
whose public half is `plugins.updater.pubkey`, composes `latest.json`
(`scripts/updater-artifacts.mjs`, the `manifest` job in `ci.yml`) and, once the release is
published, copies it to the mirror (the `mirror` job, which never fails a release); the app
verifies the signature before anything is installed, wherever the bundle came from. The user starts
every download and every restart.

Every command answers with the `UpdateStatus` after acting:

| Command | Signature |
| --- | --- |
| `update_status` | `() -> UpdateStatus` |
| `update_check` | `() -> UpdateStatus` — the user's own check; its failure is shown. Returns `checking` at once; the result follows on the event. No-op while downloading, ready or installing |
| `update_download` | `() -> UpdateStatus` — from `available` (or a failed download); no-op while downloading or once ready |
| `update_cancel` | `() -> UpdateStatus` — stops a download; the offer stays |
| `update_install` | `() -> UpdateStatus` — from `ready`: swaps the bundle in and restarts. Replies `installing`; the process is replaced when the swap is done (on Windows the installer relaunches the app) |
| `update_retry` | `() -> UpdateStatus` — the failed step again: the download, the install (without a new download), or the check |
| `update_dismiss` | `() -> UpdateStatus` — "Not now": hides the sidebar notice for this run (Settings still shows it); a download, or a different version, brings it back |
| `changelog` | `() -> string` — `CHANGELOG.md` as built into this binary, for What's new (not an `UpdateStatus`) |

```ts
UpdateStatus = {
  state: 'idle' | 'checking' | 'none' | 'available' | 'downloading' | 'ready' | 'installing' | 'failed',
  currentVersion,                    // the running build
  version, notes, date, size,        // the offered release (available and later); size when the manifest names it
  receivedBytes, totalBytes,         // the download in progress
  message, stage,                    // why it failed, at which step: 'check' | 'download' | 'install'
  checkedAt,                         // the last successful check, ms since the epoch
  dismissed,                         // "Not now" was pressed for this offer
  automatic                          // whether this build checks on its own
}
```

Emits `update-status` with an `UpdateStatus` on every state change and about four times a
second while bytes arrive. Posts "Kimochi 0.2.0 is available" / "… is ready to install" on the
activity feed (key `update`).

**Behaviour.** A bundle checks on its own twenty seconds after launch and every six hours;
a failed automatic check goes to `evidence.jsonl` (`update-check`) and leaves the status alone
(`idle` before any successful check, `none` after one), so a laptop that is offline never nags.
A `tauri dev` binary (`debug_assertions`) does not check on its own (there is no `.app` or
AppImage to replace) and says so in Settings. It may check by hand, but Download fails at once
(`failed`, stage `install`): installing would replace the installed Kimochi, not the dev build.
`KIMOCHI_UPDATE_ENDPOINT` replaces the endpoint and turns automatic checks and installing on, for
testing against a local manifest. The download is held in memory until the user restarts;
quitting discards it. On Windows the NSIS installer runs passively
(`plugins.updater.windows.installMode`) and relaunches the app. Kimochi starts it itself, with
`CREATE_BREAKAWAY_FROM_JOB` and the plugin's arguments (`/P /UPDATE /R /ARGS …`), so a launcher,
terminal or dev server that kills its job object when it ends cannot kill the installer partway
through replacing `kimochi.exe`; when it cannot be started that way, the plugin's own
`ShellExecuteW` runs it (`update-install` `fallback` in `evidence.jsonl`). On Linux an AppImage is replaced in place and a `.deb` goes through `pkexec dpkg -i`
(`latest.json` carries a `linux-<arch>-deb` entry beside `linux-<arch>`; the plugin picks by
the installed bundle type). Before the process is replaced the platform's own threads are
stopped exactly as `app_quit` does.

**What's new.** One dialog over the main window (`frontend/main/WhatsNewDialog.tsx`) with two
views. The **tour** (`WhatsNewTour.tsx`) is the running version's highlights: slides of a 16:9
picture or looping, muted video with a tag, title and a few lines. Their text is bundled from
`site-docs/public/whats-new/<version>/whats-new.md` (`ui/whats-new.ts`; `next/` while the version
has none of its own), so it opens offline; the media load from
`https://docs.kimochiapp.com/whats-new/<version>/` (in development from the checkout, `/__whats-new/`),
with a loading sheen and an offline placeholder. A version without a tour shows the **changelog**
instead: `changelog` returns the embedded `CHANGELOG.md` (Keep a Changelog); the panels
parse it (`ui/changelog.ts`) and show the released versions newest first, marking the running one. While the changelog
has no released section yet, the Unreleased section is shown under the running version, so the
dialog is never empty. Settings → About → Updates has **What's new** (the tour) and **Changelog**,
and the tour's footer opens the changelog too; while an update is
offered (`version` set; `available`, `downloading`, `ready` or `failed`) the offered release's
`notes` from the manifest come first, as "Coming in Kimochi x.y.z". The main window also opens it once on the first launch of a new version: the `lastSeenVersion`
setting holds the version last announced; when it is unset (a fresh install, or the first build
that has the setting), it is updated silently. When updating to a patch in the same `major.minor`
line that has no tour of its own (`1.5.0` → `1.5.1`), it opens the **Changelog** modal and updates
`lastSeenVersion`. When updating across minor or major lines — even directly to a patch
(`1.4.0` → `1.5.1`) — or to a patch with its own tour, it opens on that release line's **What's
new** tour (`1.5.0`) and updates `lastSeenVersion`.

## App location (macOS)

`src-tauri/src/app_location.rs`. Run from anywhere but `/Applications` or `~/Applications`
(Downloads, which macOS *translocates* to a random read-only path; a disk image; any other
folder), Kimochi is missing from the Screen Recording and System Audio Recording lists in System
Settings and from Spotlight, and the updater cannot replace it. The panels offer to move it.

| Command | Signature |
| --- | --- |
| `app_location` | `() -> AppLocation` — where the running bundle is. Elsewhere than macOS, and in a binary outside a `.app` (`tauri dev`), `needsMove` is false |
| `app_move_to_applications` | `() -> ()` — moves (from a disk image or a read-only folder: copies) the bundle to `destination`, relaunches from there and quits about 300 ms after replying. Rejects with a sentence for the dialog, or `cancelled` when the administrator prompt was dismissed |
| `app_location_dismiss` | `() -> AppLocation` — "Not now" for this run: `dismissed` is set and `app-location` is emitted, so no other window offers the move again until the next launch |

```ts
AppLocation = {
  needsMove,      // outside an Applications folder, or translocated
  path,           // the bundle where the user put it (a translocated path resolved to its original)
  translocated,   // macOS is running a translocated copy of `path`
  copyOnly,       // `path` is under /Volumes or not writable: copied, the original left alone
  diskImage,      // `path` is on a mounted disk image, ejected after the move
  destination,    // /Applications/<Name>.app
  replaces,       // something is already at `destination`; it goes to the Trash
  needsAdmin,     // /Applications (or the copy there) is not the user's: osascript asks for a password
  dismissed       // "Not now" was pressed this run
}
```

Emits `app-location` with an `AppLocation` after `app_location_dismiss`.

**The move** follows LetsMove: a translocated path is resolved with Security's
`SecTranslocateIsTranslocatedURL` / `SecTranslocateCreateOriginalPathForURL` (looked up with
`dlsym`; `/AppTranslocation/` in the path is the fallback test); an existing copy at the
destination goes to the Trash (`NSFileManager trashItemAtURL`); `ditto` copies the bundle, which
keeps its signature, symlinks and extended attributes; `xattr -dr com.apple.quarantine` clears
the quarantine from the copy so it is not translocated again. Without write access the same steps
run once through `osascript … with administrator privileges` (the destination is checked to be
exactly `/Applications/<Name>.app` before its `rm -rf`). The original then goes to the Trash
unless it was only copied. A detached `/bin/sh` waits for this process to end, `open`s the new
copy and, for a disk image, `hdiutil detach`es it; the process stops the platform's threads and
quits as `app_quit` does. Each attempt is recorded as `app-move` in `evidence.jsonl`.

**In the panels** (`frontend/components/MoveToApplicationsDialog.tsx`, in the main and onboarding
windows): the dialog opens first, in What's new's look. The main window holds What's new back
until the location is known, and for the whole run while the move is offered, without recording
`lastSeenVersion`, so What's new opens on the next launch from Applications. When the move fails
the dialog shows why and the steps to drag Kimochi to Applications by hand, with Quit Kimochi.

## Command line

The `kimochi` command (`src-tauri/src/cli/`; the user's guide is
`site-docs/src/content/docs/reference/cli.mdx`). It is the app's own executable: `main` calls
`cli::run_if_invoked()` before anything else, and a first argument that is a bare word (or
`-h`, `--help`, `-V`, `--version`) runs the client and exits instead of the app. The app is only
ever launched with no arguments, a `kimochi://` URL or an internal `--flag`, none of them a bare
word (`cli::is_cli_args`); a typo is an unknown command, never a launch. Because it returns before
`platform::instance::take_over` and the single-instance plugin, a command never quits the running
app (macOS) or exits for it (elsewhere). macOS's take-over sweep reads each `kimochi` process's
arguments (`KERN_PROCARGS2`) and leaves command-line processes alone, so starting the app does not
kill a `kimochi watch`.

| Command | Signature |
| --- | --- |
| `cli_status` | `() -> CliStatus` |
| `cli_install` | `() -> CliStatus` — macOS may show the system's administrator prompt; `invalid: cancelled` when it is dismissed |
| `cli_uninstall` | `() -> CliStatus` — removes only a link or shim that is Kimochi's |

`CliStatus` is `{installed, builtIn, stale, path, target, onPath, note}`: `path` is where the
command lives, `target` what it runs, `builtIn` the Linux `.deb`'s own `/usr/bin/kimochi`,
`stale` a Kimochi command that runs another copy (a moved app), `note` a sentence for the page.
macOS links `/usr/local/bin/kimochi` (privileged through `osascript … with administrator
privileges` when the folder isn't writable); Linux links `~/.local/bin/kimochi` to `$APPIMAGE` or
the executable; Windows copies the console launcher (`cli-launcher/`, staged into the bundle's
`cli/kimochi-cli.exe` by `scripts/prepare-cli-launcher.mjs`) to
`%LOCALAPPDATA%\dev.kimochi.app\bin\kimochi.exe`, writes the app's executable path beside it as
`kimochi.target`, and adds that folder to the user's PATH (PowerShell, keeping `%VARIABLES%`
unexpanded, then a `WM_SETTINGCHANGE`). A release build on Windows is a GUI program, which a shell
neither waits for nor hands its standard handles (so no redirect or pipe would reach it); the
launcher is a console program, runs the app's executable with its own handles and exit code, and
`cli/console.rs` attaches the app's executable to the launcher's console (Ctrl+C reaches both). The
installed launcher counts as out of date when it differs from the bundled one or names another
executable.

**The wire.** At startup the app binds `127.0.0.1:0` and writes `cli-endpoint.json`
(`cli-endpoint-dev.json` for a development build) to its data folder, 0600:
`{port, token, pid, version, flavor, protocol}`; it removes the file at exit when it is still its
own. Each connection carries one request line `{token, method, params}` and gets one reply line,
`{ok: true, result}` or `{ok: false, error}` with the usual error prefixes (`timeout:` too).
A wrong token is refused. It is not HTTP, so no web page can drive it. The client tries its own
flavor's file, then the other's, and treats an endpoint that does not answer `ping` as not running;
a command that needs the app then starts it (`open` on the bundle on macOS, the AppImage or the
executable detached elsewhere) and waits for `ping`.

| Method | Params | Result |
| --- | --- | --- |
| `ping` | — | `{version, pid, profileDir}`. `kimochi log`, `session` and `session list` read the Log's files from the answering app's `profileDir` (a development or test build has its own), falling back to the files' profile when no app runs or its `ping` has none |
| `status` | — | `{running, pid, version, source, cropEnabled, ocrEngine, input, dictionary, dictionaryChosen?, autoOcr, scanning, overlay, textOverlay, status, lastScan, session, profileDir}`. `dictionary` is the pop-up engine in use (`yomitanSettings.popupType`: `builtin`, `custom-api`, `fushi`, `hachidori`, `tenten`); in a language the stored engine cannot read (10ten: Japanese only; Hachidori: its language packs) it is `builtin` and `dictionaryChosen` is the stored choice |
| `settings.get` | `{key?}` | the value (defaults merged), or every setting |
| `settings.set` | `{key, value}` | the stored value; through `apply_setting`, as `settings_set`. A write of `yomitanSettings` (whole, or a dotted key such as `yomitanSettings.popupType`) also applies the pop-up engine as Settings → Dictionary does: a chosen engine that is not downloaded starts downloading (`{check: 'dictionary-engine-download', engine, from: 'setting'}`), and the windows move to the effective engine (`dictionary-engine-follow`), then onto the chosen one when its download is ready |
| `action` / `actions` | `{name}` / — | `actions::dispatch`; `ACTIONS` |
| `toggle` | `{flag: autoOcr\|overlay\|textOverlay, to: on\|off\|toggle}` | `{<flag>: bool}`, after the overlay has written the new state back (`view_flags`). `textOverlay` (here, in `status` and in `watch`'s `state`) is whether text is drawn: the session flag `textOverlayVisible` *and* the persisted `liveOverlayEnabled` (`isOverlayTextVisible`), as the main window's Show overlay switch reads it; setting it dispatches `toggleTextOverlay`, which moves both (`nextOverlayToggle`). `overlay` on also turns `textOverlay` on |
| `scan` | `{wait?, timeout?}` | dispatches `triggerScan`; with `wait`, the next published scan's `{text, engine, id}`. Refused at once (`invalid: the <engine> OCR engine cannot read this language (<code>)…`) while `ocrMode` cannot read the `language` and the input is not the Text Hooker |
| `ocr.engines` / `ocr.set` | — / `{engine}` | `{selected, engines}` from `platform_capabilities`; an engine held back only by its model may be chosen (its download starts); an engine that cannot read the `language` is refused: `invalid: <engine> cannot read the language being read (<code>); engines here that can: <available engines that read it>` |
| `source.list` / `source.set` / `source.clear` / `source.choose` | — / `{query}` / — / — | `sources::catalog`; `select_keeping_crop` on the source matched by id, title or app; `sources::clear`; `choose_source` |
| `open` | `{view: main\|log\|notebook\|anki\|settings\|sources\|mini\|expand\|dictionary, page?}` | `{opened}`; `log`, `notebook` and `anki` emit `main:show-view` `{view}`, which leaves Settings |
| `quit` | — | replies, then quits as `app_quit` |
| `log.recent` | `{limit?}` | `log_lines::recent` |
| `log.add` | `{text}` | `{added}`: the Log's `host.ingest` with source `cli`; `added` is false when the Log's filters dropped it (its line count and last text are unchanged) |
| `session.list` / `session.switch` / `session.new` / `session.rename` | — / `{query}` / `{name?}` / `{name, query?}` | the manifest; the Log's `sessions` module |
| `stats.add` / `stats.update` / `stats.delete` | `{entry}` / `{id, entry}` / `{id}` | the entry (`stats_api::Backend`, client `cli`): the same writes, checks and errors as the local stats API ("Stats entries and the local stats API") |
| `scripts.reload` | — | `texthook_engine('agent')`: the hooked game's Agent script looked for again and run afresh (`kimochi scripts reload`) |
| `watch` | `{events?}` | a first reply, then one JSON line per event until the client closes: `scan`, `line`, `source`, `state`, `session`, `action` |

`kimochi stats`, `stats days|sessions|entries` read the files (`stats_store::totals`, `list`) with
the rules from `settings.json`, whether or not the app runs; `stats add|update|delete` go through
the app, because an entry for a new game makes its Log session.

`kimochi scripts [list|path|check|install|remove]` work on the reader's Agent scripts folder
(`<data dir>/agent-scripts`, made with the example if missing) with `custom::scan` / `custom::parse`,
whether or not the app runs: `install` copies a `.js` in after the same header check the app makes
(refusing one that would run for no game), `remove` takes a file name only. `enable` / `disable`
set `textHookerCustomScripts` as `settings set` does (through the app while it runs), `enable`
printing the warning the Settings confirmation shows; `reload` is `scripts.reload`.

**The Log owns its files**, so session changes and `log.add` go through its request channel:
native emits `reader:request` `{id, module, method, args}` and waits for the `reader:response` with
that `id` (frontend/texthooker/host.ts), after a `host.snapshot` has answered (the Log window may
still be loading on a cold start). Reads (`session list`, `log`) come from the files, which the Log
writes a moment after each change, and work while the app is closed (`account::profile_dir_offline`
finds the profile in `accounts.json`). A line with source `cli` is taken whatever the Log's input is
(`acceptsInput`). `watch` follows `state` for scans, sources and switches, `reader:snapshot` for
lines and sessions (only lines newer than the last one it saw, never history), and `hotkey` for
actions.

## Stats entries and the local stats API

**Entries** (`stats_store.rs`) are reading told rather than read line by line: a session, a start,
a duration, characters, and optionally lines and a note. They come from `kimochi stats add` and
from the local stats API, both through `stats_api::Backend`, which validates (`stats_store::
parse_fields`: types, ranges, timestamps, lengths, control characters; unknown fields refused)
and writes in one place. They are stored in the reading history as `op: "entry"` events under the
uid `entry:<id>` (`ts` the start, `tz`, `session`, `sessionName`, `chars`, `durationMs`, `lines`,
`note`, `client`); a change appends the entry's whole new state, a delete appends `delete`. So they
sync with the history, and app versions from before them drop the op in `tidy`. Writes are
serialised (`stats_store::WRITE`) so an id is checked and appended at once. An entry's session is
the Log session it names (by id, else name in any case); a new name is made by the Log's
`sessions.ensureSession` (`reader:request`, as above), which adds the session without switching
to it. `reading_history_stats` counts entries in the buckets of the reading day and local hour they
started, with exactly their characters, time and lines (the reading-time rule is for lines).
After a write native emits `reading-history:changed` `{kind: "entry"}`, and the Stats tab reloads.

**The local stats API** (`stats_api.rs`; the user's reference is
`site-docs/src/content/docs/reference/stats-api.mdx`) is an axum server that runs only while
`statsApi.enabled` is on (Settings → Stats; machine-local, off by default):
`statsApi: {enabled, port (4649), lan (false), apiKey ("")}`. `lan` binds `0.0.0.0`, otherwise
`127.0.0.1`; a port below 1024 or one in use is a status error, never a crash. `apiKey` is private
by name (never synced, redacted from debug reports) and never logged; when set, every request
needs `Authorization: Bearer <key>`, compared in constant time (SHA-256 of both, then a fold), and
a new key applies without a restart. On localhost the `Host` must be a loopback name (DNS
rebinding). Without a key, a request with an `Origin` other than localhost is refused; CORS echoes
the origin otherwise. Bodies: `application/json`, at most 64 KB; 20 s per request. Paths are
`/v1/…` (`ping`, `entries`, `entries/{id}`, `totals`, `sessions`); errors are
`{error: {code, message}}`. `setting_side_effects` on `statsApi*` restarts it only when `enabled`,
`port` or `lan` changed.

| Command | Signature |
| --- | --- |
| `stats_api_status` | `() -> {running, url, lanUrl, lan, port, keySet, error}` — `url` from this computer; `lanUrl` this computer's address on its network when `lan`; `error` a sentence when it is on but cannot listen |

| Event | Payload |
| --- | --- |
| `stats-api:status` | as `stats_api_status`, on every start, stop and failure |
| `reading-history:changed` | `{kind: "entry"}` after an entry was added, changed or deleted |

## Game pause

"Pause the game while reading" (`pauseGameWhileReading`, Settings → Overlay; machine-local, off by
default). While it is on, the game's processes are suspended while the reader is busy with the
overlay and resumed when they are done. Native: `src-tauri/src/game_pause/`. Input isolation
(focus, hooks, Gamescope focus, Steam's controller reader) is unchanged and stays the fallback.

Holds, by reason: `lookup` (a lookup started, or a dictionary pop-up is up), `navigation`
(controller navigation: taken by `controller_nav`/`set_navigation`, after the overlay has taken
activation), `regionEditor` (`region_keys(true)` until `region_keys(false)`), `manual` (Pause
game: the radial menu's optional `pause` item or its shortcut `menuPause`, toggled in the overlay,
`setManualPause`; `pause-scan` / `menuPauseScan` and `pause-read-along` / `menuPauseReadAlong` take
it and, once the game is paused, run Scan or Read along; with the Text Hooker as the input both run
Read along on the hooked line, and `pause-scan` is left out of the radial menu). An item's shortcut
pressed while the item cannot run shows the reason on the overlay's badge (the controller's `unavailable`). A pause is wanted while the setting is on
and any hold is live, or while `manual` is live whatever the setting (the reader asked for it
outright); a hold lapses 2 s after its last refresh. The overlay follows `game-pause` for a manual
pause: when `manual` leaves `holds` (a forced resume) or a `refusal` comes with it, it lets go and
says so on its badge. While the reader has the game paused (`paused` with `manual` held), Escape
pressed on it resumes it and never reaches the game, unless the region editor or the controller
menu has Escape; so does the controller's Back button (`controllerButtons.back`, B) pressed alone
while controller navigation is off. A pause that `pause-scan` or `pause-read-along` began belongs to
the reading it opened (`ui/reading-pause.js`): leaving that reading (Back, Escape, the menu button,
Read along's shortcut again; the controller's `left`) resumes the game in the same press. A pause
the reader had made before it is kept, and so is one whose scan found nothing to read. Controller navigation ending while the reader has the game
paused does not resume it to hand it the focus: Kimochi keeps the focus and hands it back once the
pause ends, if Kimochi is still in front. The shortcuts only pause the game while its window is in
front; `menuPause` resumes from anywhere. Forced resumes: the setting
turned off, `select_source` to another source, another application in front (not in Gaming
Mode), `overlayVisible` set false, the paused game exiting, quit, and `game_pause_resume_all`.
After a forced resume nothing pauses again until the overlay beats with no reason. Resuming
waits (at most 1.5 s) for controller buttons, the macOS menu keys and the lookup button to be
released.

| Command | Arguments | Returns |
| --- | --- | --- |
| `game_pause_status` | — | `{capability: {supported, backend, note?}, enabled, status: Status \| null}` |
| `game_pause_beat` | `{reasons: ("lookup" \| "navigation" \| "regionEditor" \| "manual")[]}` | — |
| `game_pause_resume_all` | — | `{running, recovered: [{pid, exe, outcome, since}]}` |
| `game_pause_spans` | `{since?: number}` | `PauseSpan[]` |

`game_pause_beat` is the overlay's (`ui/overlay.js` `beatGamePause`; with the setting off it
sends only `manual`): every 500 ms while any reason is held, at once when one starts or ends, and once with `[]` when all end. It is the proof
the overlay is alive. A beat refreshes the listed reasons and releases `lookup` and
`regionEditor` when absent. A pop-up in the `popup-host` window counts for `lookup` only while
that window keeps sending `overlay-reading-popup-alive` to the overlay (every second while a
reading pop-up is up; heard within 3 s). Only a selected window names the game: with a display
source (or nothing) selected, a pause is refused as `noPid` (Gaming Mode uses Steam's app id).

Events:
- `game-pause` — `Status {enabled, phase: "idle"|"pausing"|"paused"|"resuming", holds, game?,
  processes, mechanism?, refusal?: {kind, detail}}`, on every change.
- `pause-escape` — `{}`, Escape pressed on the game the reader paused (Windows: the keyboard hook,
  on the selected window only; elsewhere a global Escape shortcut held while paused), or the
  controller's Back pressed alone with controller navigation off. The overlay resumes the game.
- `game-pause-notice` — `{game, title?, kind, detail}`, once per game and refusal kind per run,
  when a game cannot be paused. `kind`: `unsupported`, `noPid`, `notFound`, `protected`,
  `antiCheat`, `elevated`, `denylisted`, `permissionDenied`, `other`. The main window shows it.
- `game-pause-span` — `PauseSpan {id, startMs, endMs: number|null, startMono?, endMono?}` when a
  span opens and when it closes. `startMs`/`endMs` are Unix wall-clock ms (the audio clock,
  `kimochi_capture::audio::now_ms`). A span opens when the suspend is sent to the guard and closes
  when the app learns the game runs again (resumed, rolled back, or the guard went away). Native
  consumers: `game_pause::spans_since(ms)`, `paused()`, `wait_until_resumed(timeout)`.

**Guard.** Every pause is owned by a separate process, the app binary run as
`--game-pause-guard <journal path>` (its own session on Unix, no window on Windows), spoken to in
JSON lines on stdin/stdout: requests `{op:"suspend", id, plan}`, `{op:"resume", id, reason}`,
`{op:"beat"}`, `{op:"quit"}`; replies `{event:"ready"|"suspended"|"failed"|"resumed"|"retried"|"refreshed", …}`.
Every `resume` is answered (`count: 0` when nothing was held). A resume that fails is retried by the
guard with backoff (`retried`) and its processes stay in the journal until they run. The app
recovers the journal itself when its guard exits without resuming.
It resumes on `resume`/`quit`, 3 s without a request while paused, stdin EOF (the app died),
SIGTERM/SIGINT/SIGHUP, and a panic. Before it stops anything it writes the plan to
`game-pause-journal.json` in the app data folder; the app and every new guard resume what that
names at start, only where pid and process start time still match.

**Backends** (`game_pause/platform/<os>.rs`, behind `game_pause::backend::Backend`): `plan` (in the
app), `suspend`/`resume`/`refresh` (in the guard), `identity`. Stubs refuse as `unsupported`
until a platform's backend lands; `capability.supported` follows.

Logs (`{"check":"game-pause", …}` in the evidence log): each pause (`paused`, processes,
mechanism, micros) and resume (`resumed`, heldMs, reason, `by: "guard"` when the guard did it),
every refusal (once per game and kind; later ones verbose), orphans recovered, guard failures.
Verbose: the full plan (pid, exe, role, why; excluded processes), per-pid results, hold changes,
waits for release.

## Game cursor

"Keep the mouse cursor visible in games" (`showGameCursor`, machine-local, off by default;
Windows). Native: `src-tauri/src/game_cursor.rs`; the hook is `voicehook/cursor`
(`kimochi-cursorhook-<arch>.dll`, built by `scripts/prepare-hookd.mjs`). Once a second, with the
setting on and a Windows window selected (still open as its pid), Kimochi loads the hook into
that process once per run (through `kimochi-hookd-<arch>.exe inject`, from a staged copy) and
holds the named event `Local\kimochi_cursor_<pid>`. While the event exists, the hook keeps
the cursor visible whenever the pointer moves (and for 3 s after); resting, the game may hide it
again, as an idle hide would. Setting off, another source selected, or Kimochi quit: the event closes and the
game hides its cursor again as it meant to. Nothing is loaded into a game Kimochi has paused.

| Command | Arguments | Returns |
| --- | --- | --- |
| `game_cursor_status` | — | `{supported, active: pid \| null, error: string \| null}` |

Logs: `{"check":"game-cursor", pid, ok, error}` for each load attempt. The hook writes
`%LOCALAPPDATA%\kimochi-voicehook\cursor\<exe>.log`.

## Capabilities

`capabilities/core.json` grants `core:event:default` plus a few read-only window
queries (`is-visible`, `is-focused`, `is-minimized`, `scale-factor`) to our own window
labels. Without `core:event:default` a React panel's `event.listen` would build fine and
fail silently at runtime.

`capabilities/network.json` scopes `http:default` to `overlay`, `log`, `settings`,
`dictionary` and `popup-host` — `dictionary` because dictionary downloads from the
dictionary settings window go through the same plugin —
allowing only the local Yomitan API (`19633`), plus the dictionary hosts the engines
download from (GitHub for Yomitan and Hachidori, `api.jiten.moe`, `data.10ten.life`, `jitendex.org`, and
`huggingface.co`, where Yomitan's recommended dictionaries for languages other than Japanese live). It is deliberately not a general internet grant.
AnkiConnect is not in it: plugin-http sends the webview's Origin, which AnkiConnect's default
`webCorsOriginList` refuses with HTTP 403, so every AnkiConnect request comes from Rust (the
`anki_*` commands at the address in Settings → Anki, and `anki_connect_relay` for the dictionary
extensions at the address in their own settings). Kimochi's own server (cloud OCR,
text to speech, translation, explanations, accounts and backup) is deliberately absent: it takes
an account token, so only Rust calls it. Google Lens
(`ocrMode: 'googlelens'`) needs nothing here either: `ocr_frame` posts the frame to
`lensfrontend-pa.googleapis.com` from Rust (`src-tauri/src/google_lens.rs`), never from a webview.

## Platform gaps

Real limitations, recorded rather than papered over.

- **macOS only.** Capture, overlay geometry, icons, cursors, power and window tracking
  are all macOS 14+ implementations. No cross-platform capture
  behaviour is claimed or implemented; Windows and Linux need separate backends.
- **Panels on a captured display.** Own-process exclusion covers Kimochi's windows in
  display captures; it has not been observed at runtime.
- **Inactive-window hover** is handled for panel button affordances through the native
  pointer hit test. It does not make arbitrary webview hover work in background windows.
- **Transparent windows** use Tauri's macOS private API feature, which is unsuitable for
  a Mac App Store claim.

## Native Wayland capture: sources by window identity (Linux only)

Where the compositor has its own capture API, `platform_backend()` returns capture-core's
`NativeCapture` (`capture-core/src/linux_native/`) instead of the ScreenCast portal:
`capabilities.session.captureBackend` is `native-mutter` (GNOME, through Kimochi's Shell extension
and `org.gnome.Mutter.ScreenCast`), `native-kwin` (KDE Plasma 6, `zkde_screencast_unstable_v1` and
`org_kde_plasma_window_management`), `native-niri` (Niri JSON IPC and its Mutter-compatible
ScreenCast API), or `native-ext` (Hyprland, Sway ≥1.12, COSMIC:
`ext-image-copy-capture` with `ext-foreign-toplevel-list`, plus Hyprland's or Sway's IPC for
geometry). Then `capture.pickerRequired` is false, `sources.catalog`, `thumbnails`, `icons`,
`foregroundTracking`, `activateWindow` and `nativeWindows` are true, and
`capture.isolatedWindows` says a window's stream holds that window alone.

`sources.followWindowBounds` is conservative on Niri: older builds omit tiled window
positions, while current unstable builds supply them. Native `source_window_state`/`source-bounds` includes `geometryAvailable` for the
selected window; the sidebar uses this per-window answer (floating windows may have geometry
when tiled ones do not). Missing geometry produces a hidden window state, never guessed bounds.
XWayland-satellite PIDs are resolved through unique title and WM_CLASS matches on X11; ambiguous
windows have no hook PID. X11 coordinates are not used for Wayland overlay placement.

Source ids are `wayland:window:{handle}:{pid}` and `wayland:display:{connector}` (the handle is the
compositor's own window id: Mutter's, KWin's uuid, or the ext identifier). `source_catalog`,
`source_thumbnail`, `source_icon`, `source_window_state` and `activate_source` answer for them as
on X11; `linux_window_geometry`'s link dialog and **Relink window overlay…** exist only for portal
sources. A minimised window, or one on another workspace, captures as `unavailable` (`gone: hidden:`);
a closed one as `stale_source`. `KIMOCHI_WAYLAND_CAPTURE=portal|mutter|kwin|ext|niri` forces a choice.
A portal session on Niri also offers DMA-BUF formats from the start (Niri 26.04 has nothing else);
any other stream offers shared memory and reconnects once offering DMA-BUF too if the producer
refuses it. `KIMOCHI_PORTAL_DMABUF=1|0|fallback` forces a portal session to offer it at once, never,
or only if refused.
On GNOME, `gnome_overlay` `track` takes `{operation: "bind", sourceId}` for a native window (the
Shell's overlay then follows it by id) and the extension's `Windows` method lists and activates
windows; startup updates an older extension in place (`gnome::refresh_for_native`). On Plasma ≤6.7
an AppImage or dev build writes a hidden `dev.kimochi.KWinCapture.desktop` naming its executable
(`native::authorize_kwin`); the .deb ships `kimochi-screencast.desktop`.

## Optional Wayland window geometry: Hyprland, Niri and KDE Plasma (Linux only)

`linux_window_geometry({operation, sourceId, windowAddress?}) -> Value` operates on
the current portal window share, through `platform/linux/tracking.rs`: Hyprland's IPC socket
(`hyprland.rs`), Niri’s IPC socket (`tracking/niri.rs`) or a KWin script bridge (`kwin.rs`). `status` reports
availability/link state (`{available, linked, bounds, visible}`); `candidates` lists windows
matching the real captured frame size (`{address, title, app}`; on KDE `address` is KWin's
window id); `link` explicitly associates the selected candidate for this app/share lifetime.
`pointer` returns optional read-only compositor `{x,y}` coordinates (overlay-local) without
capturing a frame or claiming knowledge of buttons/modifiers. The layer overlay uses these to
recover missed leave events and clear stale hover/reading holds where Shift is not gated (with
the gate, the native pointer feed below replaces that poll). Unique matches are automatic;
ambiguous matches use the source panel's **Relink window overlay…** dialog. Capture permission
still comes from the portal. Missing/unsupported geometry retains the source-image crop fallback
and does not place annotations at an invented origin. See `platform/linux/DEPS.md` for limits.

- **Hyprland:** native layer-shell follows the client’s output, including offset and rotated
  outputs. Native Wayland and XWayland
  clients (Proton/Wine games) match; an XWayland buffer is either the window's logical size or, with
  `xwayland:force_zero_scaling`, the output's scale. Kimochi's own windows never make a size
  ambiguous (a tiled Log and game often split the screen equally).
- **Niri:** native layer-shell uses window IDs from `NIRI_SOCKET`. The portal path reads the
  inventory independently of the ScreenCast D-Bus interface. Select a candidate explicitly if
  another window has unknown geometry or the same frame size. Older Niri builds can place
  floating windows but omit tiled positions. Scanning still works in that case.
- **KDE Plasma (KWin 6; 5.27 best-effort):** Kimochi serves `dev.kimochi.KWinBridge` at
  `/dev/kimochi/KWinBridge` on its own session-bus connection and loads a KWin script
  (`org.kde.kwin.Scripting`, plugin `kimochi-bridge`) that pushes window snapshots on change
  (`Push(s json)`) and long-polls commands (`Next() -> s`, answered by `Reply(i seq, s json)`:
  `snapshot`, `pointer`, `activate`). Only KWin's own bus name may call it. KWin's window
  streams are the whole frame (title bar included) at the output's scale, so the frame is
  matched; native Wayland and XWayland windows, fractional scales and several outputs are
  supported: Kimochi's layer surfaces move to the linked window's output
  (`gtk_layer_set_monitor`) and bounds/pointer are relative to it. A linked window stream holds
  only that window, so captures of it no longer hide the overlay (no flicker).
  `activate_source` on a linked `portal:window:` source asks the script to restore, switch
  desktop to and activate it. `KIMOCHI_KWIN_WINDOW_TRACKING=0` disables the bridge.

### Wayland Shift gate

A keyboard-NONE layer overlay sees no Shift, so the native pointer poll (`spawn_cursor_poll`) gets
one from `platform/linux/shift.rs` and the pointer from `tracking::pointer()`; with both,
`platform::cursor()` answers on Wayland as on X11 and the overlay's words are Shift-gated
(`View::live_regions`, `state::ShiftGate`) exactly as on macOS/Windows.
`capabilities().overlay.shiftGate` says so and `overlay.shiftSource` names the source (`x11`,
`xwayland`, `portal`); without one both are off and the words take the mouse.

- **KDE Plasma:** KWin hands XWayland the modifier keys whichever window has the keyboard while
  `[Xwayland] XwaylandEavesdrops` (Legacy X11 App Support) is not `None` (Plasma 6 default:
  `Combinations`), so a private X11 connection reads them from `QueryPointer`'s mask. The poll
  relays Shift's edges as `linux-dictionary-modifier` for the overlay's DOM-event path. When the
  setting is `None`, `overlay.lookupOnHover` is true instead and the overlay's text looks up on
  hover (`host/linux-scan-input.js` `hover`).
- **Hyprland:** the two `dictionaryShift*` portal bindings, once one has fired. Hyprland fires
  only bindings its config names, so Kimochi binds them itself while it runs (below); until a press
  arrives, `overlay.lookupOnHover` is true and the overlay's text looks up on hover, as on KDE.
- **Niri:** without a modifier feed, `overlay.lookupOnHover` enables the same automatic hover
  fallback. The overlay treats this as hover mode even when `overlayHoverLookup` is false:
  no full-display popup click catcher, so leaving the words and popup can trigger dismissal.

**Hyprland binds** (`platform/linux/hyprland_binds.rs`). Hyprland's GlobalShortcuts portal
registers `dev.kimochi.app.*` but ignores `preferred_trigger`. After `BindShortcuts`, Kimochi adds a
runtime-only bind per shortcut over the IPC socket, dispatching `global` to the name Hyprland listed
(`j/globalshortcuts`, `<app id>:<id>`): `keyword bindd …` on a `hyprland.conf` session, `eval
hl.bind(…)` on a Lua one (which refuses `keyword`). The Shift pair is non-consuming, transparent
and ignores mods. Each bind's description starts `Kimochi: `, so one left by a crash is taken back.
A combination the config already binds is left alone and reported in
`globalShortcutReport.failed` (`hyprland: true`, shown as `globalShortcutRemediation`) unless the
bind dispatches to that shortcut (legacy binds say so; a Lua bind is opaque, so a description
naming Kimochi counts, and a shortcut that then fires drops its failure). The binds are re-added on
the event socket's `configreloaded` and removed by `shortcuts::stop` (re-apply and quit). Nothing
is written to the config.

**Global shortcut backends** (`platform/linux/shortcuts/`). One generic layer (`mod.rs`) turns the
shortcut settings into `Shortcut`s, `plan` picks the backends to try from the session's `Facts`,
and the first whose `Backend::bind` succeeds publishes `globalShortcutReport` (its `backend` is
`globalShortcutBackend`); a backend that fails is stopped before the next is tried, so a shortcut
never fires twice. `stop` (quit) and a suspend stop every backend; a re-apply stops all but those that rebind in place. The plans:
Kimochi's GNOME extension when it runs (`gnome.rs`); Hyprland, the portal plus its binds
(`hyprland.rs`, reported as `portal`); niri, the portal first only where it can grab keys, then
the kdl binds (`niri.rs`); anywhere else the portal (`portal.rs`).

**`xx-hotkey-v1`** (`platform/linux/shortcuts/xx_hotkey.rs`, protocol XML vendored in
`src-tauri/protocols/`). Where the compositor's registry has `xx_hotkey_manager_v1` (Hyprland 0.57,
niri after 26.04, FlakeWM) and the GNOME extension doesn't win, the plan is `xx-hotkey` followed by
the session's usual plan, unchanged. Kimochi keeps one Wayland connection of its own for it (so a
new set's commits always follow the last set's `destroy`s), sets the app id (`Kimochi`, or
`dev.kimochi.app` in the Flatpak), and per shortcut creates a hotkey, sets the description and key
trigger (an unshifted keysym plus Shift 1 / Ctrl 2 / Alt 4 / Super 8) and commits, waiting up to 3 s
for `bound` or `denied`. `triggered` dispatches the action (`global-shortcut-activated`, `backend:
xx-hotkey`); `released` is ignored. The compositor decides which keys it takes (#477): a `denied`
commit (niri and Hyprland deny a key one of their own binds holds, and a key that types text without
Ctrl, Alt or Super), a revoked one, and a key the protocol can't name (a mouse button, AltGr, a name
Kimochi has no keysym for) are reported in `failed`, each with `compositor: true`, `reason`
(`denied`, `revoked`, `unnamed`), the compositor's `message` (maybe empty) and `error`; Settings
shows the reason under that shortcut's row and outlines its key. They are never handed to the next
backend: on niri that is the GlobalShortcuts portal, whose dialog then asked the user again, every
time the set was re-applied (recording a key suspends and restores the whole set), for keys the
compositor had just refused. A shortcut with no key is not offered at all (handed to the portal, its
dialog asked for one). Only an unanswered commit is handed on (`Bound::handed_on`, listed in the
report's `handedOn` with why), and on Hyprland (`hands_on_taken_in`: the plan goes on to Hyprland's
backend) a key Hyprland already binds, denied `already_bound` or revoked since: Hyprland's backend
asks nothing (its portal shows no dialog), and gives the key to Kimochi when that bind is the user's
own `global, Kimochi:dev.kimochi.app.<name>` (`hyprland_binds` reads a Lua bind's
`HL.Dispatcher(global)`, as 0.57 lists it, like `__lua`: by a description naming Kimochi), or
reports it taken. A key that types text is refused there too, never bound some other way. What is
handed on, and only that, goes to the next backend in the plan (`settle`); a backend handed nothing runs only if it binds something of its own (`binds_extras`:
Hyprland's held Shift, which the protocol can't give, since it fires a lone modifier only as a tap
on release). The keysyms (`keysym`): letters, digits and punctuation as their Latin-1 keysym, F1 to
F35, the named keys, Pause, Scroll Lock, Print, Menu, Num Lock, the keypad (a digit as its first
level, `Num1` as `KP_End`, so it fires whatever Num Lock is; `Plus` and the `Numpad…` operators and
Enter) and media and browser keys by their DOM names (`MediaPause` as `XF86AudioPause`,
`MediaPlay`/`MediaPlayPause` as `XF86AudioPlay`, `AudioVolumeUp`, `BrowserBack`, …). Where the plan
starts with `xx-hotkey`, `platform_capabilities` `keys.anyKey` is true and Settings records any of
these, with or without modifiers (`acceleratorFromEvent`'s `anyKey`); elsewhere today's rules
(`standsAlone`). The report is the first backend's with the others' `registered`, `failed`
and extra fields merged in, and `backend: xx-hotkey`. A `revoked` hotkey (Hyprland revokes one a
reloaded config now binds, niri one its config now binds) is recorded (`global-shortcut-revoked`)
and never committed again with the same key: the set is re-applied with it failed, with the
compositor's message, until its key changes in Settings or Kimochi restarts. If binding fails
outright (the connection closed), the usual plan takes the whole set. Before committing, Kimochi
removes binds of its own that a crashed run left (Hyprland's runtime binds; niri's `kimochi.kdl`,
emptied and given a second to reload), which the compositor would otherwise deny the keys for as
its own. `KIMOCHI_XX_HOTKEY=0` skips the protocol.

**niri binds** (`platform/linux/shortcuts/niri.rs`). niri 26.04 has no GlobalShortcuts portal (its
portals.conf hands it to xdg-desktop-portal-gnome, which grabs keys through `org.gnome.Shell`) and
no runtime binds. Kimochi writes each enabled action shortcut as a bind to
`$XDG_CONFIG_HOME/niri/kimochi.kdl` (`Alt+Z repeat=false hotkey-overlay-title="Kimochi: Scan text"
{ spawn "<AppImage or executable>" "action" "triggerScan" "--no-start"; }`, the command line's
`action`), writes it again only when its text changes (each write makes niri reload, so a
re-apply never empties it first: `Backend::rebinds_in_place`), and empties it on suspend, on quit
and when another backend binds. A file of that name
without Kimochi's header is never replaced. niri reloads an included file when it changes; the
user's config (`$NIRI_CONFIG`, else `config.kdl` there) must include it, which the report's `niri`
says (`status: active | needsSetup | unsupported`, `includeLine`, `nixIncludeLine`, `config`,
`binds`, `blocked: missing | nix | notFile | readOnly`). `include optional=true` needs niri 26.04
(`niri msg --json version`, else `niri --version`); 25.11 to 26.03 get a plain include, and older
niri none. Where `org.gnome.Shell` has an owner on the session bus (a niri with niri#4744), the
portal is tried first and the file stays empty.

`niri_shortcuts({operation}) -> Value` (Linux; elsewhere `not applicable:`): `status` re-reads
whether the config includes the binds and returns `globalShortcutReport.niri`; `append` (Settings →
Shortcuts & Controls, and the main window's one-time notice, dismissed with
`niriShortcutsPromptDismissed`) adds the line itself, and only when the config, symlinks resolved,
is a writable regular file outside `/nix/store` that `niri validate` accepts and that doesn't include
the binds yet: it copies the
file to `<name>.bak-kimochi-<UTC yyyymmdd-hhmmss>` beside it, appends a comment and the include
line (never rewriting the file), runs `niri validate -c`, and writes the original back if niri
rejects it, returning the error. Both re-emit `platform-capabilities`.

The compositor is asked for positions (≤ ~80/s) only while Shift is held or the gate is still open
(`platform::pointer_demand`); otherwise the poll reads the modifiers alone. Buttons are known only
over an X11 window; over Wayland ones the overlay takes them from its own surface's DOM events.
`KIMOCHI_WAYLAND_SHIFT=0` turns the gate off. The gate follows `overlayLookupKey` where every
modifier is readable (X11, XWayland; `platform::lookup_keys_readable`); with Hyprland's portal it is
always Shift, and Settings offers the Lookup key row on Wayland only for `shiftSource: "xwayland"`.
On KDE `sources.activateWindow` is true while the KWin bridge is up (`tracking::can_activate`).

## Optional GNOME Shell overlay (Linux only)

`gnome_overlay({operation, payload}) -> Value` supports status/install/update, annotation
present/clear/highlight, own-window placement, crop, window tracking, controller and shortcuts.
The optional GNOME46 Wayland extension provides the compositor geometry and non-activating
placement unavailable through standard Wayland. It supports a screen or a linked portal window
on one monitor; window streams are never placed at guessed desktop coordinates.

When status advertises `sharedOverlay`, `surface` with `{operation:"open",sourceKind,sourceId}`
leases the calling app's already-created annotation WebView after a validated `present`.
It returns the mapped surface rectangle (the requested monitor before first map), which native
uses for size/origin. Pointer samples and native input shapes use that same actual origin,
including compositor panel/dock constraints; source capture bounds remain independent.
Placement is requested once per surface/monitor allocation, rather than repeatedly fighting
Mutter's constraints. Shell verifies the owner
and PID, controls stacking and visibility, and emits bounded `Pointer` samples (every 20 ms
while the surface is up, and on each change). Native keeps the last one as GNOME's desktop
cursor (`gnome::pointer_sample`), so the cursor poll's Shift gate (`state::ShiftGate`,
`overlay.shiftGate`, `shiftSource: "gnome-shell"`) works as on macOS, Windows and X11: the words
let clicks through to the game until Shift is held, and the overlay hears them as ordinary
`pointer` samples. Where the Shell placed the surface reaches the overlay as `gnome-surface`
`{sourceId, origin, bounds, visible, down}`, only when it changes. While the source window moves,
the text fades out and comes back at its new place once the button (`down`) is up and the window
has been still for 250 ms; the overlay publishes nothing to the Shell meanwhile, and a `present`
the Shell refuses because the window moved after its bounds were read keeps the surface
(`ui/gnome-overlay.js`). GTK refuses keyboard focus and applies only the renderer's live word input
regions, through the widget (`gtk_widget_input_shape_combine_region`): GTK rewrites the GDK
window's input shape from its client-side decoration on every allocation, and only a widget
shape survives it. Clutter keeps the actor it last picked under the pointer until the pointer
leaves the area that answer holds for or something there redraws, and a new input region
redraws nothing, so while the surface is up the Shell compares that actor with a fresh pick
every 20 ms and, when they disagree about the surface, relayouts it to make Clutter pick again
(`_repickSurface`): otherwise Wayland input goes on to the window under the old region. A
click on the surface focuses it for a moment; the Shell hands the focus straight back to the
window the reader focused last and keeps the text up meanwhile. With a dictionary pop-up open,
the overlay takes the next click anywhere else (`onFreeClick`), once per pop-up. The original
floating dictionary host owns its own popup input and focus.
`{operation:"close"}` releases the surface. Missing heartbeats, source changes/closure, owner
loss, lock and extension disable hide it; capture suspension hides the WebView along with the
other annotation surfaces. Native layer-shell and X11 retain the same existing renderer.

With `windowPolicy`, the GNOME46 adapter removes only the validated passive annotation
surface from Shell app/window lists and overview previews. Its per-window property and
per-app list filters are restored on unmanagement or extension disable; the ordinary
reader remains selectable. No Shell/dock files, modal state or global prototypes change.
Filtering never synthesizes native `skip-taskbar` notifications or application
`windows-changed` signals: GNOME46 counts native property transitions, and a notification
without a real native transition corrupts its application window accounting.
`own-window` also accepts `{label,pinned:boolean}` for ordinary Kimochi panels; native
pin/unpin and inspection use Mutter's actual above state. Saved pins are restored after
startup and extension updates, and owner loss releases the bridge's pin requests.
`present.textRects` supplies up to 2000 mapped text rectangles, independently of the
controller's bounded word metadata. The source remains visible with Kimochi focused
unless one of its ordinary windows intersects a text rectangle (including its 8-point
margin). Coverage geometry survives hiding so it cannot trigger a hide/show cycle.

Legacy `gnome-overlay-lookup` still serves controller navigation and older annotation adapters.
The versioned extension loader reloads implementation updates without logout; initial discovery
or a loader change may require login. Installation never logs out the user automatically.
Loader imports carry an enable-generation token, so disabling or superseding an update
cancels stale imports before they can create another implementation. A recognized loader
upgrade preserves a hash-named backup and reports `needsLogin:true` even if the old loader
is still serving the previous implementation.

`status` also reports `installed` (the extension's files are in place) and `current` (they are
this build's metadata, loader and implementation), and, when installed, `enabled` (GNOME's
`enabled-extensions` lists it; off once the reader turns it off in the Extensions app). The welcome guide's GNOME step calls
`install`, as does the source panel's notice while the overlay is unavailable for want of the
extension; there is no Settings control. At launch, before the capture backend is chosen, native
updates an installed extension that isn't `current` or isn't running this build's revision
(`gnome::keep_current`). It never installs one that isn't there, and leaves one alone that the
reader turned off in GNOME's Extensions app (`install` would turn it back on). A live `install`
or `update` emits `platform-capabilities`.

## Gaming Mode sources

In Gaming Mode, when Gamescope's PipeWire node is present, capture uses it directly instead of the
portal (`capabilities.session.captureBackend: "gamescope-pipewire"`, `capture.pickerRequired:
false`, `sources.catalog`/`thumbnails`/`icons: true`). `source_catalog` lists
`gamescope:window:{appid}:{pid}` for each running game or app (Gamescope's
`GAMESCOPE_FOCUSABLE_APPS`, without Steam's client and Kimochi), named as Steam's library names it
(`appmanifest_<appid>.acf`, or the non-Steam shortcut), and `gamescope:display:0` ("Screen",
whatever is in front). `source_icon` returns Steam's cached icon for those names. Capturing an app
asks Gamescope to compose only that app (its `focus_appid` format property), so a game is read even
while Kimochi is in front; the one stream switches apps on demand. While another client (Steam's
game recording) reads the node, capturing an app other than the streamed one fails with `busy`.
`activate_source` on an app switches Gamescope to it and hands input back to Steam; on the screen
it is `return_to_game`. At launch the saved source is restored if that app is running, else the
game being played, else the screen. Afterwards the source follows the game Gamescope brings to the
front (switching through Steam): when the selected source is another game's window, the game now in
front is selected with its own saved crop (`gaming_sources::follow`); the screen and other sources
stay.

The screen has no Log session of its own. While it is the source and a game is being played,
`state` carries `sessionSource`: `{sourceId, type: "window", name, appName}` with the game's name
(the screen's id), else null; each reading's `source` is that too. The Log files the lines under
the session of that name, as it does for a window source (`gaming_sources::session_source`).

Event `gamescope-shown` (a bool): whether Gamescope is showing Kimochi rather than a game or Steam,
emitted on every change and again every 5 s. The main window pauses its CSS animations while it
is false (`[data-behind-game]`): mapped behind the game, WebKit would otherwise keep painting them.

## Gaming Mode touch input

In Gaming Mode `platform_prelude` also carries `host/gaming-input.js`, so it runs in every frame
of every window (Kimochi's pages and the dictionary extensions' own). It does two things by touch:

- A `<select>` opens as a list inside the page rather than WebKitGTK's GTK menu, a second X window
  Gamescope does not show or route touch to reliably. The choice is reported with the usual
  `input` and `change` events. List boxes (`multiple`, `size > 1`) are left alone.
- A tap on a text field (text-like `<input>`, `<textarea>`, editable content; not `readonly`,
  `disabled` or `inputmode="none"`) calls `gaming_keyboard_show({x, y, width, height, multiline})`:
  the field's place as fractions (0–1) of the top window, which fills the screen there; a field that takes the focus within a second of a
  tap (a button that opens one) asks the same. A frame
  on another origin posts `{__kimochiGamingKeyboard: rect}` to its parent, which adds the frame's
  offset and passes it on. Native asks the running Steam client for its on-screen keyboard
  (`steam -ifrunning steam://open/keyboard?XPosition=…&YPosition=…&Width=…&Height=…&Mode=0|1`, in
  output pixels; `Mode=1` for a multi-line field), at most once per 400 ms. Outside Gaming Mode
  the command does nothing.

## Dictionary setup relay

The overlay's one Yomitan backend serves app-owned `__setupDictionaries` relay
requests: `catalog`, `start({dictionaryId})`, `status({id})`, and `practice`.
`active` returns the running job or null without querying the dictionary database. Engine
selection waits on this job before saving a different engine or reloading its host. A newer
choice supersedes the waiting choice; leaving the chooser cancels its pending switch.
`catalog` returns the recommended dictionaries and the installed ones, each marked `enabled`
when the current profile looks words up with it, and `job`: the latest job (running, failed or
complete) or null, so a guide step that was left, hidden or reloaded resumes its progress.
`start` returns a job ID immediately; download/import outlives the requesting panel,
then verifies import success/counts and enables the dictionary through granular
profile updates. Jobs live for the app process, not across crashes/restarts.

## Steam library (Linux)

`src-tauri/src/steam_library.rs`. Both commands are registered on every platform; outside Linux
they answer `supported: false` / `state: "unsupported"`.

`steam_library_status() -> SteamLibraryStatus`:
`{supported, steamDeck, steamOs, steamInstalled, steamRunning, gamingMode, added, appId, artwork, launcher, reason}`.
`steamDeck` is DMI `board_vendor` Valve with `product_name` Jupiter or Galileo; `steamOs` is
os-release `ID=steamos`. `steamInstalled` means a Steam root (`~/.local/share/Steam`,
`~/.steam/steam`, or the Flatpak's) exists; `steamRunning` that a `steam` process of this user does.
`gamingMode` is gamescope. `added`/`appId` come from a read-only parse of the signed-in user's
binary `userdata/<id>/config/shortcuts.vdf` (the user `config/loginusers.vdf` marks `MostRecent`, or
the only one): an entry whose Exe, LaunchOptions or ShortcutPath names the gaming-mode launcher
(`kimochi/gaming-mode/launch.sh`), `applications/kimochi-gaming-mode.desktop` or this executable.
`artwork`: all four grid images exist for that app ID. `launcher`: `$XDG_DATA_HOME/kimochi/gaming-mode/current`
points at this executable (`$APPIMAGE`, else the binary) with the embedded scripts.

`steam_library_add() -> {state, message, appId, status}`, `state` one of `added`, `pending`,
`steamNotRunning`, `failed`, `unsupported`; `status` is the status afterwards. Runs off the main
thread, one at a time. It (1) refreshes the launcher bundle when it is not current by running the
embedded `scripts/steam-deck/install-gaming-mode.sh --link <executable>` (a new `releases/<id>`
holding a symlink, `current` swapped atomically, `launch.sh` unchanged, earlier releases kept,
`kimochi-gaming-mode.desktop` with `Name=Kimochi`, `dev.kimochi.app.desktop` only when absent);
(2) if the entry already exists, only fills in missing art (no duplicate entry); (3) if Steam is
not running, returns `steamNotRunning` (the launcher stays installed for the manual route);
(4) asks the running client to add the desktop file: `steamos-add-to-steam <desktop>` when on
`PATH`, else touch `/tmp/addnonsteamgamefile` and `steam steam://addnonsteamgame/<percent-encoded path>`
(`flatpak run com.valvesoftware.Steam …` for the Flatpak); never writes `shortcuts.vdf`; (5) polls
`shortcuts.vdf` for up to 20 s and writes the missing grid art (`<appid>p.png` 600×900,
`<appid>.png` 920×430, `<appid>_hero.png` 1920×620, `<appid>_logo.png`) into
`userdata/<id>/config/grid/`, never replacing an existing image. No entry in time: `pending`.
Records `{"check":"steam-library-add", state, message, appId}` in the evidence log. At launch
(`steam_library::start`, Linux) the same missing-art fill runs once for an existing entry.
Steam shows new grid art after it restarts (switching to Gaming Mode).

### Overlay reading hold

Automatic OCR pauses both observations and recognition application while the pointer is on
overlay text or a lookup from that overlay is visible. It resumes with a fresh observation
after both have been left. Manual scans remain explicit, and source/crop changes reset the hold.
Both text and image observer modes honor pauses that begin during a capture.
`popup-host` sends `overlay-reading-popup` `{visible:boolean, rects}` to `overlay` for the full
visible desktop lookup chain (`rects`: its pop-ups' desktop rectangles, sent again when they
move); reader-only lookups do not hold the overlay. On GNOME the overlay takes a click away from
that chain everywhere except `rects`, as it does for its own pop-ups. Embedded engine
popups and the API lookup report their visibility locally. This is shared across platforms.

On GNOME, a linked portal window stream contains the selected window actor alone. Those
captures preserve annotation/popup visibility; screen streams and unlinked shares retain
Linux hide-during-capture suppression and freshness fencing. General own-window exclusion
capabilities remain false.

### Clean game voices

On Windows, sentence audio injects the matching x86/x64 voice DLL through the existing hookd
helper into the explicitly selected Text Hooker game processes. The DLL injected is a copy keyed
by its content under `%LOCALAPPDATA%/kimochi-voicehook/bin/<hash>/` (a game keeps an injected
file locked until it exits, which would stop Kimochi from being updated). Captures are
discovered under `%LOCALAPPDATA%/kimochi-voicehook/<pid>-<time>`; DirectSound buffers made before
injection (Kimochi attaches to running games) are asked for their size, so streaming rings are
not taken for loops. The build stages both DLLs with the helpers. Unsupported engines, failed
injection, missing/invalid clips and ambiguous timing all use the existing system-audio
listener. Linux and macOS retain that listener. Web-game launch adapters are outside this
integration.

Unity (Mono) games, attached while running: the DLL takes each `AudioSource` internal call from
Mono's table and repoints the compiled wrapper that calls it, and names each clip by its
AudioSource's GameObject when that is an asset path (`Sound/Voice/ch01_003.ogg`), so the voice
folder groups and names the voice. Their text is read by the DLL as well: for a Unity Mono game
(`UnityPlayer.dll` and `<name>_Data/Managed`), or once LunaHook reports a `…:JIT:UNITY` hook it
could not insert, Kimochi creates the event `Local\voicehook_text_<pid>`, injects the DLL (even
with sentence audio off) and starts the hooker only once the DLL watches
`TMPro.TMP_Text.set_text` (a breakpoint on its first instruction, so no memory near the JIT code
is needed; up to 10 s). The DLL writes `{"ev":"text","obj","text","t"}` events; each `TMP_Text`
object is a thread with hookcode `UNITY:TMP_Text.set_text`, its lines sent with the DLL's time,
whole (never joined as rows). The thread choice skips objects that have said one thing only
(labels) and hands the choice from a hooker thread over to a Unity object showing the same text.

The `hooked` diagnostics object is `{captures, clipsSeen, matched, lagMs, leadMs, typingMs,
rejected, groups, error}`; groups carry `{group, voice, clips, medianDur, named, reasons}`.
`hookError` describes helper failures separately. A hooked line is shown as `how: "hooked"` in
the Log and Diagnostics, kept as MP3, and used for sentence audio on cards. Hooked clips have no
character alignment, so they do not invent word-audio boundaries. Typewriter text updates
retain the same clip. `sentence_audio_debug` runs off the main thread.

Matching uses names/channels, looping, duration, mono format and repeated alignment with text
anchors; groups are judged only on clips played within 20 s of a Log line. Unnamed streams need
at least three clips and a clear score advantage over groups large enough to judge. A voice may
start `leadMs` before its line arrives (700 ms at first, learned within 0.4–1.5 s) or `lagMs`
after (1.5 s, learned up to 4 s), each clip measured from its nearest line. Engines that hand a
row over once it is typed (KiriKiri, NScripter) start its voice earlier the longer it is: a typing
delay (`typingMs`, 0–200 ms a character) is learned when it explains clearly more voice starts
than none, and moves hook lines' anchors back. Until five voices have settled the timing, a late
start (or a narration row's claim on a voice a quote row arriving soon after may own) waits.
Lines opening a quote (「 or 『, after a name at most) are preferred, and a row carrying on a quote
opened by an earlier row shares that quote's clip. A match waits while a sound of the voice's
stream that started in the line's window is still playing. Simultaneous ambiguous candidates
fall back. With speech detection available (Silero, not the speech model), a candidate of 1.5 s
or more with essentially no speech (effects in the voice's format) is set aside (`rejected`).
Lines stay matchable as long as clips are kept, so a slow pass catches up.

Once the game's voices are established (a stream named as voice, three matches, or a stream
remembered from an earlier session while its capture runs), a line given no clip is kept silent
rather than given system audio placed by timing alone; a match by the line's words still
counts, on every path (the listening pass and cards). Each game's voice stream and typing delay
are remembered by executable in `%LOCALAPPDATA%/kimochi-voicehook/games.json` (`{exe: {group,
typingMs}}`). Unfinished streams wait at most 15 seconds before fallback; a card waits up to 30 s
while the game's own voice for its line is still expected. Speech recognition is skipped while
all recent lines are hooked or waiting for their hooked clip. Disabling `voiceHook` immediately
stops using captures; an already-loaded DLL stays until game exit, with at most 256 saved clips
and a 128 MiB clip budget per capture. The reader prunes clips older than ten minutes, and
captures untouched for an hour that belong to no hooked process are removed.
