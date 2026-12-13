# Contributing

Kimochi is open source under the GPL, built mostly by one person for their own reading. Bug reports
and small fixes are welcome, but I'm not building a team or taking feature requests, so an idea may
be declined or a PR may sit for a while.

- **Bugs**: open an issue with your OS, the Kimochi version (Settings → General), the OCR engine
  and dictionary engine you use, and what you expected to happen.
- **Pull requests**: small and focused, one change each, with tests where the code has them. For
  anything large (a new engine, a new window, a refactor), open an issue first and describe the
  change, so neither of us wastes an afternoon.
- **Licence**: contributions are accepted under the project's [GPL-3.0](LICENSE).

## Development workflow

Set up as in the README's [Building from source](README.md#building-from-source).

Branch from `main`, then before opening a PR run:

```sh
npm test             # node --test over scripts/*.test.mjs (first run downloads the dictionary engines)
npm run typecheck    # TypeScript 7
npm run lint         # oxlint
npm run format       # oxfmt for JS, TS, CSS, HTML, JSON and YAML; rustfmt for Rust
npm run check:rust   # cargo clippy -D warnings
```

**Formatting is automatic.** `npm install` points git at `.githooks/`, whose pre-commit hook
formats what you commit (oxfmt, rustfmt) and lints it (oxlint). It works on the staged version of
each file, so a partly staged file keeps its unstaged changes; `git commit --no-verify` skips it.
The style lives in `.oxfmtrc.json`, `rustfmt.toml` and `.oxlintrc.json`; Markdown is not
formatted. Editors with the oxc extension (VS Code, Zed, JetBrains) can format on save from the
same config.

**Pull requests** run CI on GitHub's runners: `Lint` (formatting, oxlint, typecheck, the
workflows), then `Checks` (the tests, clippy and the native crates' tests) on macOS, Windows x64
and Linux x64; a change to the website or Markdown alone runs `Lint` only. The `CI` status sums
the run up and is the one `main` requires, so a pull request set to auto-merge
(`gh pr merge --auto --squash`) merges as soon as it is green. Pushes to `main` run the checks on
all five platforms (adding the ARM64 builds).

The `Nix` workflow (`.github/workflows/nix.yml`) runs `nix flake check` when a pull request or a
push to `main` touches the flake or something its build reads (manifests, lockfiles, build
scripts, `src-tauri/resources/`, the Screen AI worker and Windows helpers), weekly, and by hand.
It is not part of `CI`, so it never blocks a merge; when it fails, the Nix package needs
attention (often a pin `nix/package.nix` repeats, such as ONNX Runtime's, which
`scripts/nix-pins.test.mjs` also checks).

On macOS, local debug bundles and CI trial bundles install as **Kimochi Dev.app**. Add it in
System Settings → Privacy & Security → Screen & System Audio Recording to give it its own grant
alongside **Kimochi**. The dev bundle uses its own settings and dictionaries under
`~/Library/Application Support/dev.kimochi.app.development`. Launching either app closes the other.

`npm run bundle` prefers an installed Developer ID certificate, then Apple Development, then
ad-hoc signing. If you switch signing identities and macOS shows **Kimochi Dev** as allowed while
capture fails, clear its grant and add it again:

```sh
tccutil reset ScreenCapture dev.kimochi.app.development
```

**UI work without the native app.** `npm run preview:ui` serves every window in Chrome against
mocked native commands, so panels can be designed and checked in a browser. The mocks and the
preview state live in [frontend/dev/preview-setup.ts](frontend/dev/preview-setup.ts).
`npm run studio` opens the same pages in the UI studio: each window on a desktop where it can be
moved and resized, the overlay and Gaming Mode on a screen of their own, a side panel that sets the
state the page starts in (with JSON for anything bigger), and a copy-edit mode that collects text
changes made in place. Its catalogue of states is in [frontend/dev/studio/](frontend/dev/studio/).

**Design rules.** Components come from the kit, whose usage rules are in
[frontend/kit/README.md](frontend/kit/README.md); colours, type and spacing are in
[DESIGN.md](DESIGN.md). Native commands and events are documented in [COMMANDS.md](COMMANDS.md):
update it alongside any change to the interface.

**Working on the OCR crates.** `src-tauri/Cargo.toml` pins
[kimochi-meikiocr](https://github.com/hamstu/kimochi-meikiocr),
[kimochi-mangaocr](https://github.com/hamstu/kimochi-mangaocr) and
[kimochi-ppocr](https://github.com/hamstu/kimochi-ppocr) to exact git revisions, so every
build names the source it was made from. To build against local checkouts instead, clone them
beside this repository and create the gitignored `.cargo/config.local.toml` (paths are relative
to the repository root):

```toml
paths = ["../kimochi-meikiocr", "../kimochi-mangaocr", "../kimochi-ppocr"]
```

Cargo then compiles your checkouts, and the OCR staging scripts copy their licences and model
manifest from them (they ask `cargo metadata`, see `scripts/ocr-crates.mjs`); `Cargo.lock` keeps
the pinned revisions. The override applies to cargo run from inside this repository (npm scripts,
`tauri`), and needs the checkouts to keep the pinned revision's dependencies; while you change a
crate's dependencies, use a `[patch."https://github.com/hamstu/kimochi-mangaocr"]` table there
instead, and don't commit the `Cargo.lock` it rewrites. Delete the file to build the pins again.
To move a pin, push the crate change, set the new full commit SHA as `rev` in `src-tauri/Cargo.toml`
(both `mangaocr` lines), then run `cargo update -p mangaocr` (or `meikiocr`) in `src-tauri/` and
commit both files.

**Moving a dictionary extension's pin.** Hachidori, 10ten and Yomitan are pinned releases
(`extensions/<id>.source.json`, refreshed by `node scripts/sync-extension.mjs <id> --replace`).
Kimochi reaches into each one for the controller's lookups, and patches one Hachidori file as it
serves it (`host/ext/patches.json`). After moving a pin, run `npm test` (it checks every patch still
fits) and `npm run test:engines`, which runs each engine in headless Chrome against a small
JMdict excerpt (`$KIMOCHI_YOMITAN_DICTS`, default `../yomitan-dicts`) and checks the lookups, the
pop-up placement and the misses. Both must pass before the new pin ships.

**Downloads and the mirror.** Every file the app downloads at runtime is pinned by SHA-256
(`extensions/<id>.source.json`, `src-tauri/ocr-models.json`, `src-tauri/texthook-manifest.json`,
the Yomitan API helper in `src-tauri/src/reader/yomitan_install.rs`). The app asks Kimochi's mirror,
`downloads.kimochiapp.com`, first and falls back to the upstream URL in the pin
(`src-tauri/src/download_mirror.rs`); both must match the pin. When a pin moves on `main`, the
`Download mirror` workflow copies the new file there (`scripts/download-mirror.mjs`), so a pull
request only changes the pin. `KIMOCHI_DOWNLOAD_MIRROR=off` skips the mirror; a URL replaces it.

**Changelog.** If a user would notice your change, add a `- ` line under `## [Unreleased]` in
[CHANGELOG.md](CHANGELOG.md), written for the person using the app. These lines become the
release notes and the app's Changelog. Refactors, CI and tests don't need one.

**What's new.** The highlights of a release also get a picture tour, shown once after an update:
`site-docs/public/whats-new/next/whats-new.md` (its format is at the top of `ui/whats-new.ts`)
and the pictures and videos it names, rendered from the browser preview by
`npm run whats-new:media` (shots in `site-docs/shots/whats-new.config.mjs`; needs ffmpeg).
`npm run studio` → What's new shows it as the app will. The release renames `next/` to the
version, and the docs site (docs.kimochiapp.com/whats-new/) serves the media to the app.

**Releases** are cut by the maintainer. `main` is the development line: every push that changes the app
runs the checks on every platform (on GitHub's runners) but builds no bundles (website- and documentation-only pushes run nothing), and nothing on `main` is offered to users as an update. A release
is a `v<x.y.z>` tag made by `npm run release -- <x.y.z>` on a clean `main`; CI builds, signs and
publishes it, and installed copies update to it. Never bump the version or tag by hand.

## Commands

| Command | What it does |
| --- | --- |
| `npm run bundle` | Debug bundle for this OS: `.app` (macOS), NSIS `-setup.exe` (Windows), `.deb` + `.AppImage` (Linux), under `src-tauri/target/debug/bundle/`. Stages the OCR runtime and licences first; the OCR models are downloaded by the app on demand, not bundled. |
| `npm run release:bundle` | Optimised bundle for this OS, under `src-tauri/target/release/bundle/`. |
| `npm run release -- <x.y.z>` | Cuts a release: bumps the version, moves `CHANGELOG.md`'s Unreleased entries under it, commits, tags `v<x.y.z>` and pushes; CI builds and publishes it (see Releases above). `--dry-run` checks and shows the changes without writing anything. |
| `npm start` | Launches the latest debug bundle (`Kimochi Dev.app` on macOS) or the debug executable on Windows and Linux. Rebuild after changes. |
| `npm run dev` | Rebuilds `dist/` (`prepare.mjs`), then `tauri dev` with live reload (see the README). Stages OCR assets only if they have never been staged. The main window and panels can be screenshotted and screen-recorded; the OCR overlay and pop-ups are excluded from capture while the source is a whole display or Quick Shot (on Windows, only then; with a window source they can be recorded too). |
| `npm run dev:local` | `npm run dev` against a local Kimochi server, for account and cloud work (maintainers only: the server's source is not public). Finds the server repository (`KIMOCHI_SERVER_DIR`, else `../kimochi-server`), applies its new local D1 migrations, starts the server (wrangler on :3000) and the website (`site:dev`, Vite on :1450) unless they already answer, then runs the app with `KIMOCHI_SERVER=local`. A debug build reads that over the server setting; Settings → Account shows the server in use and, in debug builds, switches between production and local without a restart (each keeps its own sign-in). Quitting the app or Ctrl-C stops only what the script started. `npm run dev:local -- --servers-only` starts just the server and website. |
| `npm run bench:startup -- [binary] [--runs 5]` | Launches the app several times and prints the median time, from process start, of each step to the main window showing its content (native setup, window shown, page loaded, rendered, painted). Every launch records these as a `startup` line in `evidence.jsonl`; `KIMOCHI_BOOT_TRACE=1` prints the native ones as they happen. Defaults to the debug binary, whose pages need the dev server running; pass `target/release/kimochi(.exe)` or a `.app` for a release build. Uses your real app data. |
| `npm run check:rust` | `cargo clippy -D warnings` for `src-tauri`. |
| `npm run check:all` | `check:rust`, plus `cargo check` of `capture-core` for `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` and `x86_64-unknown-linux-gnu` (each skipped with a hint unless `rustup target add` has been run). A convenience only: native CI on each OS is the real compile gate. |
| `npm run prepare:meikiocr -- --target <triple>` | Stage the ONNX Runtime for another Rust target (also `KIMOCHI_TARGET`); `MEIKIOCR_DEST` stages into another directory. `prepare:mangaocr` accepts the same flag (its models are platform-neutral). |

Also: `npm run bundle -- --target <triple>` cross-builds when the toolchain allows it and stages the matching OCR runtime; `npm run preview:ui` renders every window in Chrome against mocked native commands.
