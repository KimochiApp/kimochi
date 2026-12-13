<p align="center">
  <a href="https://kimochiapp.com"><img src="branding/icon-macos.png" width="144" height="144" alt="Kimochi icon"></a>
</p>

<h1 align="center">Kimochi</h1>

<p align="center">Read and play in the language you're learning: on-screen OCR, pop-up dictionaries and a reading log, beside any game or visual novel.</p>

<p align="center">
  <a href="https://github.com/hamstu/kimochi/releases/latest"><img src="https://img.shields.io/github/v/release/hamstu/kimochi?sort=semver&label=release" alt="Latest release"></a>
  <a href="https://github.com/hamstu/kimochi/actions/workflows/ci.yml"><img src="https://github.com/hamstu/kimochi/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <img src="https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-3e63dd" alt="Platforms: macOS, Windows, Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-3e63dd" alt="License: GPL-3.0"></a>
</p>

<p align="center">
  <a href="https://kimochiapp.com"><b>Download Kimochi and learn more at kimochiapp.com →</b></a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site-docs/src/assets/screenshots/main-window-dark.webp">
  <img src="site-docs/src/assets/screenshots/main-window-light.webp" alt="Kimochi's main window: the source and its switches in the sidebar, and the Log of scanned lines.">
</picture>

## What it is

Kimochi is a free desktop app for reading games and visual novels in the language you're
learning. It reads the text on screen, draws it back over the game so you can point at any word to
look it up, and keeps a running log of every line with audio, Anki export and a notebook for names
and places. It was made for Japanese, the default; 48 other left-to-right languages can be chosen
in Settings → Language, experimentally, with a few features still Japanese-only
([Language in the docs](https://docs.kimochiapp.com/language/)). It is a Tauri 2 app (Rust and
React), built for macOS first, with Windows and Linux builds.

- **OCR where the text is**: Google Lens by default (captures are sent to Google), or local
  engines (PaddleOCR, Screen AI, Apple Live Text on macOS, OneOCR on Windows 11, and for Japanese
  MeikiOCR, Manga OCR and VOCR6 for visual-novel dialogue). The engine list follows the language
  you're learning. Auto OCR watches for new text with a local engine, waits for it to settle, then
  reads it once.
- **Pop-up dictionaries**: Yomitan, Hachidori (Japanese and, experimentally, about twenty other
  languages) or 10ten (Japanese), downloaded on demand from their upstream releases, hash-checked
  and run unmodified, with your own dictionaries; or the Yomitan API, which looks words up through
  the Yomitan already in your browser. Look words up with a key, the middle, back or forward mouse
  button (not on Linux with Wayland), or on hover, and fade the pop-up so the game shows through.
- **An overlay that stays out of the way**: hover cards and the Text Hooker card can be
  Transparent, so you see the game's own text, and Auto Game Pausing (opt-in, experimental) freezes
  the game while you look up a word, use the radial menu or draw a region.
- **Text hooking**: reads a Windows game's text straight from the game (LunaHook, with Textractor
  as a fallback), on Windows and, through Proton or Wine, on Linux (NixOS Steam's own Wine sessions
  included) and the Steam Deck. See
  [Text hooking on Linux and Steam Deck](https://kimochiapp.com/linux-steam-deck-text-hooker).
- **Audio hooking and sentence audio**: Anki cards get the line's voice. With Audio hooking on, it
  is the game's own voice line, without music or sound effects (hooked games on Windows, and
  through Proton or Wine on Linux and the Steam Deck); otherwise, or when a line can't be hooked,
  it is recorded from your speakers.
- **Reading log**: a built-in texthooker with sessions, a notebook and VNDB import; clipboard and
  WebSocket texthookers work too.
- **Stats and reading history**: a Stats tab with a reading heatmap and streaks, characters and time
  per day, reading speed and your most-read kanji. Every line is kept, and can be exported for
  exSTATic or as CSV or JSON.
- **Controller-friendly**: a radial menu (choose its actions, order, buttons, shortcuts and
  colours) and gamepad navigation, with PlayStation button names on DualSense and DualShock pads,
  including Steam Deck Gaming Mode, where Kimochi runs beside your game with a layout made for the
  Deck.

## Install

Download the app from [kimochiapp.com](https://kimochiapp.com). Builds are published on
[GitHub Releases](https://github.com/hamstu/kimochi/releases), and the app updates itself.

On Linux, releases after 1.3.0 also have a Flatpak (`Kimochi_<version>_x86_64.flatpak`, or `_aarch64`):
`flatpak install --user ./Kimochi_<version>_x86_64.flatpak`, then `flatpak run dev.kimochi.app`.
It has the AppImage's features, text hooking and Add to Steam included, by reaching outside its
sandbox where it must; see [packaging/flatpak/README.md](packaging/flatpak/README.md).

## Building from source

### NixOS / Nix on Linux

From the repository root, run:

```sh
nix run .
```

This builds the release application in the Nix sandbox and runs the installed executable.
The package includes its frontend, OCR runtime, Screen AI worker and (on x86_64) the
Wine/Proton text and voice hook helpers. It needs no writable checkout, npm, development
server or compiler at runtime. The first build downloads the pinned build dependencies and
can take some time. Dictionary engines and OCR models are downloaded by the app on demand.

`nix build .#kimochi` produces the package under `result/`; `nix run .#kimochi` and
`nix run .` both run that same package.
`nix flake check` also verifies resource discovery by querying the installed app in a
temporary virtual desktop.

To install it through a NixOS flake, add this repository as an input and select its package
for your system:

```nix
{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.kimochi.url = "github:hamstu/kimochi";

  outputs = { nixpkgs, kimochi, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix
        ({ pkgs, ... }: {
          environment.systemPackages = [
            kimochi.packages.${pkgs.stdenv.hostPlatform.system}.kimochi
          ];
        })
      ];
    };
  };
}
```

The same package works in Home Manager's `home.packages`. To build from a local checkout,
use an input such as `path:/home/you/src/kimochi`.

For an interactive development environment instead:

```sh
nix develop
npm ci
npm run dev
```

The flake supports `x86_64-linux` and `aarch64-linux`. On x86_64 it includes both MinGW
compilers and Windows Rust targets for the Wine/Proton text and voice hook helpers.
Use your existing Wine/Proton installation to run games. On Wayland, your desktop needs
working PipeWire and an appropriate ScreenCast portal; these are host services, not started
by the flake. Native overlays also depend on your compositor's support (see the
[Linux notes](src-tauri/src/platform/linux/DEPS.md)).

If flakes are not enabled, add `--extra-experimental-features 'nix-command flakes'` to the
`nix` command. A flake in a Git checkout sees only tracked files, so `git add` new files before
`nix run .` or `nix build`.

### Nix on macOS

The dev shell works on Apple Silicon Macs. It provides Node, Rust and the Rust
targets for the Wine hook helpers. Install the Xcode Command Line Tools for Apple's SDK,
compiler and signing tools. From the repository root, run:

```sh
nix develop
npm ci
APPLE_SIGNING_IDENTITY=- npm run bundle
npm start
```

Quit any running copy of Kimochi before `npm start`. For live reload during development, use
`npm run dev` after `npm ci`.

### Other source builds

You need Node 22+ and stable Rust, plus per OS:

- **macOS 14+**: the Xcode Command Line Tools and the Rust targets for the Wine hook helpers
  (`rustup target add x86_64-pc-windows-gnullvm i686-pc-windows-gnullvm`). Launch the `.app` bundle
  so WebKit opens the app's existing dictionary storage.
- **Windows 10 22H2 or 11** (x64 or ARM64): the Visual Studio Build Tools "Desktop development
  with C++" workload. For the OneOCR helpers also `rustup target add x86_64-pc-windows-msvc
  aarch64-pc-windows-msvc` and the MSVC ARM64 build tools.
- **Ubuntu 24.04+**: `sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev patchelf pkg-config
  libpipewire-0.3-dev libpipewire-0.3-modules pipewire-bin libspa-0.2-dev libclang-dev libudev-dev
  libgstreamer1.0-dev gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad
  libavif-dev`
  (details in [src-tauri/src/platform/linux/DEPS.md](src-tauri/src/platform/linux/DEPS.md)).

The OCR engines are separate crates ([kimochi-meikiocr](https://github.com/hamstu/kimochi-meikiocr),
[kimochi-mangaocr](https://github.com/hamstu/kimochi-mangaocr),
[kimochi-ppocr](https://github.com/hamstu/kimochi-ppocr)); Cargo fetches them at the exact
revisions pinned in `src-tauri/Cargo.toml`, so there is nothing else to clone. VOCR6's port lives
in this repository (`vocr-core/`):

```sh
git clone https://github.com/hamstu/kimochi
cd kimochi
npm ci
npm run dev      # the app with live reload
npm run bundle   # a debug bundle for this OS, under src-tauri/target/debug/bundle/
```

No dictionary engine or OCR model is in the repository. The app downloads the engine you choose
(Yomitan, Hachidori or 10ten) from its pinned upstream release (`extensions/<id>.source.json`),
checks every file against `extensions/<id>.sha256.json` and runs it unmodified; OCR models are
downloaded the same way (`src-tauri/ocr-models.json`). For development,
`node scripts/sync-extension.mjs --all --if-missing` fills a gitignored copy of the engines in
`extensions/<id>/`; `npm test` runs it first, so the first test run needs the network.

`npm run dev` serves every window from a Vite dev server at `http://127.0.0.1:1430`: React
panel edits hot-reload, `ui/` edits reload their window, and `src-tauri/` or `host/` edits
rebuild and relaunch the app. Set `KIMOCHI_DEV_PORT` to run a second checkout alongside.
Local bundles are signed with an Apple Development certificate if one is installed (ad-hoc
otherwise) on macOS and unsigned on Windows. CI signs with Developer ID and notarises on macOS
(tauri's own signing, from the `APPLE_*` secrets) and signs with Azure Artifact Signing on
Windows (`scripts/sign-windows.mjs`); setting the same variables locally does the same.

## How it is put together

| Folder | What lives there |
| --- | --- |
| `src-tauri/` | The native app: windows, settings, capture, OCR, input, tray, updater and the texthooker server. Its command interface is documented in [COMMANDS.md](COMMANDS.md). |
| `capture-core/` | Screen and window capture (ScreenCaptureKit, Windows Graphics Capture, PipeWire). |
| `speech-core/` | Sentence audio: finds each line's voice in recorded system audio, the fallback when Audio hooking can't take it from the game ([README](speech-core/README.md)). |
| `frontend/` | The React windows: controller, settings, log/texthooker, notebook, welcome. Built from the kit in [frontend/kit](frontend/kit/README.md). |
| `ui/` | The always-present overlay: scanning, change detection, OCR backends and the boxes drawn over the game. |
| `host/` | The extension host that runs the downloaded dictionary engines unmodified. |
| `oneocr-worker/` | Small helpers that run Windows' built-in OneOCR. |
| `site/` | The marketing site. |
| `site-docs/` | The user documentation at docs.kimochiapp.com ([README](site-docs/README.md)). |

Settings, history and downloaded engines live in the app's data folder (on macOS,
`~/Library/Application Support/dev.kimochi.app/`); dictionaries live in the webview's IndexedDB.

## Reporting a problem

Open an issue with the **Bug report** template, or ask in the
[Discord](https://discord.gg/vdMge6TBZQ). In Kimochi, **Settings → About → Debug info → Copy**
gives you the details a report needs (version, OS, hardware, displays, language, OCR engine,
dictionary, recent errors), with tokens and your user name left out. **Save debug bundle** adds the recent logs
as a zip; turn on **Verbose logging** first to record more while you make the problem happen.

## Contributing

Kimochi is open source under the GPL, but it isn't looking for features or collaborators. Read
[CONTRIBUTING.md](CONTRIBUTING.md) before opening anything large.

## License

[GPL-3.0](LICENSE). Kimochi includes Apache-2.0 code ([LICENSE-APACHE](LICENSE-APACHE)) and
fonts under the SIL Open Font License ([LICENSE-OFL.txt](LICENSE-OFL.txt)); the third-party
notices, including the OCR models and the dictionary engines it downloads, are in
[NOTICE](NOTICE). The licence files ship inside the app.
