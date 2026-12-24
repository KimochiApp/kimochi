#!/usr/bin/env node
// Kimochi's Appearance against the desktop's colour scheme, on real KWin with the real settings
// portal: every webview's `prefers-color-scheme`, which the dictionaries' pop-ups draw by, must be
// Kimochi's Light or Dark whatever the desktop is, and the desktop's with System. Each pair is
// checked at startup, after a window opens later (the Yomitan API card), after the desktop's scheme
// changes and changes back, and after Appearance is changed while the app runs.
//
//   node scripts/e2e-kde/appearance.mjs                # this repo's debug build (KIMOCHI_BIN)
//   node scripts/e2e-kde/appearance.mjs --desktop dark # half of it (light or dark), to run the
//                                                      # halves side by side in two rigs
//   node scripts/e2e-kde/appearance.mjs --keep         # reuse the running session
//
// A screenshot of the card per pair goes to $KIMOCHI_KDE_RIG/out. Exit code 1 when a check fails.
import { spawn } from 'node:child_process'
import { mkdirSync } from 'node:fs'
import { createServer } from 'node:net'
import { join } from 'node:path'
import { rig, until, sleep, RIG } from './rig.mjs'
import { evaluate, targets } from './wk.mjs'

const HERE = new URL('.', import.meta.url).pathname
const only = process.argv.includes('--desktop') ? process.argv[process.argv.indexOf('--desktop') + 1] : null
if (!process.argv.includes('--keep')) rig.up()
mkdirSync(join(RIG, 'out'), { recursive: true })

const portal = () =>
  /uint32 (\d)/.exec(
    rig.sh(
      ...['x', 'gdbus', 'call', '--session', '--dest', 'org.freedesktop.portal.Desktop'],
      ...['--object-path', '/org/freedesktop/portal/desktop', '--method', 'org.freedesktop.portal.Settings.Read'],
      ...['org.freedesktop.appearance', 'color-scheme']
    )
  )?.[1]

/** The desktop's scheme, set as System Settings does; Plasma also names GTK's theme to match. */
async function desktop(scheme) {
  const theme = scheme === 'dark' ? 'Breeze-Dark' : 'Breeze'
  rig.sh('x', 'gsettings', 'set', 'org.gnome.desktop.interface', 'gtk-theme', theme)
  rig.sh('x', 'plasma-apply-colorscheme', scheme === 'dark' ? 'BreezeDark' : 'BreezeLight')
  await until(`the portal to say ${scheme}`, () => portal() === (scheme === 'dark' ? '1' : '2'), { every: 100 })
}

let failed = 0
/** Every webview's answer, once they agree with `expected` or two seconds have passed. */
async function check(what, expected) {
  const read = async () =>
    Object.fromEntries(
      await Promise.all(
        (await targets()).map(async (page) => [
          `${page.url.replace(/^.*?:\/\/[^/]*\//, '')} ${page.path}`,
          (await evaluate(page, `matchMedia('(prefers-color-scheme: dark)').matches`, { timeout: 4000 }))
            ? 'dark'
            : 'light'
        ])
      )
    )
  // Long enough for an unwanted change to arrive: the portal's signal takes a few milliseconds.
  await sleep(500)
  const right = (seen) => Object.values(seen).length > 0 && Object.values(seen).every((v) => v === expected)
  let seen = await read()
  for (let i = 0; i < 3 && !right(seen); i++) {
    await sleep(500)
    seen = await read()
  }
  const ok = right(seen)
  if (!ok) failed++
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}: expected ${expected}${ok ? '' : `, got ${JSON.stringify(seen)}`}`)
}

const invoke = (cmd, args) =>
  evaluate('panel.html', `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`)
const setAppearance = (value) => invoke('settings_set', { key: 'appearance', value })

// The card's entry comes from a mock Yomitan API of this run's own, on a free port.
const port = await new Promise((done) => {
  const server = createServer().listen(0, '127.0.0.1', () => {
    const { port } = server.address()
    server.close(() => done(port))
  })
})
const CARD = {
  ...{ term: '食べる', cursorX: 900, cursorY: 650, width: 480, height: 360, level: 0 },
  ...{ baseUrl: `http://127.0.0.1:${port}`, focus: false, anchor: { x: 890, y: 640, height: 40 } }
}

async function start() {
  rig.app()
  await until('the panel webview', () => evaluate('panel.html', '1', { timeout: 2500 }), { timeout: 60000 })
  await until('the overlay', () => evaluate('overlay.html', '1', { timeout: 2500 }))
}

const mock = spawn(process.execPath, [join(HERE, 'mock-yomitan.mjs'), '--port', port], { stdio: 'ignore' })
try {
  const schemes = ['light', 'dark'].filter((scheme) => !only || scheme === only)
  await desktop(schemes[0])
  await start()
  for (const scheme of schemes) {
    const other = scheme === 'dark' ? 'light' : 'dark'
    for (const appearance of ['dark', 'light', 'system']) {
      const name = `Appearance ${appearance}, desktop ${scheme}`
      const expected = appearance === 'system' ? scheme : appearance
      await setAppearance(appearance)
      await desktop(scheme)
      await start()
      await check(`${name}: at startup`, expected)
      // Refused with "still loading; retry shortly" until the card's page is up.
      await until('the card', () => invoke('show_popover', CARD).then(() => true))
      await until('its entry', () => evaluate('reader-popup', `document.body.innerText.trim().length > 20`))
      await check(`${name}: after the card opened`, expected)
      rig.shot(join(RIG, 'out', `appearance-${appearance}-desktop-${scheme}.png`))
      await desktop(other)
      await check(`${name}: after the desktop turned ${other}`, appearance === 'system' ? other : appearance)
      await desktop(scheme)
      await check(`${name}: after it turned back`, expected)
    }
    // No restart: Light and Dark take hold at once, and System lets go of them.
    for (const appearance of ['light', 'system', 'dark', 'system']) {
      await setAppearance(appearance)
      await check(`Changed to ${appearance}, desktop ${scheme}`, appearance === 'system' ? scheme : appearance)
    }
  }
} catch (error) {
  failed++
  console.log(`FAIL ${error.message}`)
} finally {
  mock.kill()
}
console.log(failed ? `\n${failed} failed` : '\nall ok')
process.exit(failed ? 1 : 0)
