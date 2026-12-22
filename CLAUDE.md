# Kimochi (Tauri) — notes for agents

- **Workflow**: `main` is the dev line (every app-changing push runs the checks on every
  platform but builds nothing; `site/`- and Markdown-only pushes skip CI; there is no nightly). Releases
  happen only through `npm run release -- <x.y.z>` on a clean `main`; CI builds, signs and
  publishes on its own. Read `RELEASING.md` (maintainer's local copy) or CONTRIBUTING.md's
  Releases paragraph before touching versions, tags, `CHANGELOG.md` or
  `.github/workflows/ci.yml`. Never bump the version or tag by hand.
- **Development builds** (a fix for one person to try, before a release): push the branch, then
  `npm run dev-build -- --ref <branch> [--platform linux-x64] [--flatpak] [--name <folder>]`
  (`--flatpak` adds the Flatpak made from that build's .deb; `--save <dir>` keeps the files to
  upload from a machine where `cf` is signed in). It runs CI's trial
  release bundles and uploads the platform's bundle to
  `https://downloads.kimochiapp.com/dev/<folder>/` (Steam Deck: `linux-x64`, the AppImage). Needs
  `gh` and Cloudflare's `cf` CLI signed in (`npm i -g cf`, `cf auth login`). Not a release: no
  version bump, nothing announced, and the updater never offers it.
- **Hot reload on the Steam Deck** (UI work in Gaming Mode): `scripts/steam-deck/hot-reload.sh`
  runs a development build on the Deck that loads its UI from Vite on this computer over an SSH
  tunnel, so `ui/` and `frontend/` edits show there in a second. `setup <binary>` once per Rust
  change (a `cargo build --release` without `custom-protocol`, on a Linux x64 machine), then
  `serve`; `off` points the Steam shortcut back at the installed AppImage.
- **Testing on KDE Plasma** (any Linux machine with Podman, headless): `scripts/e2e-kde/` runs the
  real app in a real KWin session. For changes to how Linux places or sizes pop-ups (layer-shell:
  `platform/linux/layer.rs`, `reader/popover.rs`), `node scripts/e2e-kde/popups.mjs` checks the
  Yomitan API card and popup-host in seconds, at several scales and on two monitors, and can
  compare two builds. Hyprland accepts layer-shell requests KWin rejects (a pop-up that worked on
  Hyprland froze the app on KDE), so check both. `scripts/e2e-kde/mock-yomitan.mjs` stands in for
  the Yomitan API on any desktop. See its README.
- **Changelog**: a user-visible change gets a `- ` line under `## [Unreleased]` in `CHANGELOG.md`,
  written for the app's users (it becomes the release notes and the in-app "What's new").
- **Checks before merging**: `npm test`, `npm run typecheck`, `npm run lint`, `npm run format:check`,
  `npm run check:rust`. Changes land through pull requests: CI (Blacksmith runners, plus GitHub's
  `windows-11-arm`) must pass
  the required `CI` status, and `gh pr merge --auto --squash` merges once it does. The pre-commit
  hook (`.githooks/`, installed by `npm install`) formats and lints what is staged.
- **Formatter is oxfmt, not Prettier.** Format with `npx oxfmt <files>` or `npm run format`; lint
  with oxlint (`npm run lint`). The repo has no Prettier, so never run `npx prettier`: npx
  downloads it and rewraps whole files in a style oxfmt keeps. Markdown is not formatted.
  (see [CONTRIBUTING.md](CONTRIBUTING.md)).
- **Contracts**: native commands and events are documented in [COMMANDS.md](COMMANDS.md); every
  `invoke('…')` literal must be a registered command (`scripts/command-contract.test.mjs`).
  UI uses the kit ([frontend/kit/README.md](frontend/kit/README.md)) and the tokens in
  [DESIGN.md](DESIGN.md). Browser preview of every window: `npm run preview:ui`;
  `npm run studio` puts them, the overlay and Gaming Mode in one movable, stateful frame (the
  overlay pages, `/dev/stage.html?scene=…`, also open on their own for testing).
- **Screenshots in PRs**: `gh` uploads images itself. Use `gh pr create|edit|comment --attach
  './shot.png#Alt text'` (up to 50 per command). A Markdown `![alt](./shot.png)` in the body is
  rewritten to the uploaded `user-attachments` URL; an `<img src>` tag is not, and the upload is
  appended instead. Never push images to a branch (the old `pr-assets/*` branches are gone) and
  never commit them to the tree.
- **Private notes stay local**: `docs/`, `evidence/` and every root `.md` not allowlisted in
  `.gitignore` exist only on the maintainer's machine and are never committed. Write plans,
  handoffs, bring-up reports and research there; anything the public needs goes in README.md or
  CONTRIBUTING.md.
