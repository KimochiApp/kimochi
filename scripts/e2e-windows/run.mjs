import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { readFile, writeFile, mkdir, open, rm } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { root, page, invoke, click, desktop, sleep, closeAll, targets, verifyIsolation } from './app.mjs'
import { alignmentMetrics } from '../overlay-alignment-metrics.mjs'
import { acquireDesktop } from './desktop-lock.mjs'
const [scenario = 'scan', source = 'window', renderer = 'gdi', mode = 'windowed'] = process.argv.slice(2)
assert(
  [
    'scan',
    'hover',
    'scroll',
    'auto',
    'windows',
    'quickshot',
    'focus',
    'keys',
    'alt',
    'selfocr',
    'hook',
    'hook-agent',
    'cursor'
  ].includes(scenario),
  'known scenario'
)
assert(['window', 'display'].includes(source), 'source must be window or display')
assert(scenario !== 'windows' || source === 'window', 'window lifecycle requires a window source')
assert(scenario !== 'selfocr' || source === 'display', 'selfocr checks a display source')
const hooks = scenario === 'hook' || scenario === 'hook-agent'
assert(!hooks || source === 'window', "the Text Hooker hooks a window's game")
// The hook scenario runs the game as a real x64 (default) or x86 process: KIMOCHI_E2E_HOOK_BITS.
const hookBits = process.env.KIMOCHI_E2E_HOOK_BITS === '32' ? 'x86' : 'x64'
// "magpie" and "magpie-windowed": the windowed game, scaled by Magpie full screen or in a window of
// its own (KIMOCHI_E2E_MAGPIE is Magpie.exe; its default Alt+Shift+A / Alt+Shift+Q shortcuts).
const magpie = mode.startsWith('magpie')
assert(!magpie || ['scan', 'hover'].includes(scenario), 'Magpie modes run the scan and hover scenarios')
if (renderer !== 'gdi' || !['windowed', 'borderless', 'magpie', 'magpie-windowed'].includes(mode))
  throw Error('This harness currently supports GDI windowed/borderless only; DXGI prototype remains external')
const desktopLease = await acquireDesktop()
const stamp = `${scenario}-${source}-${renderer}-${mode}-${Date.now()}`
const out = path.join(root, 'evidence', stamp)
await mkdir(out, { recursive: true })
const result = {
  scenario,
  source,
  renderer,
  mode,
  started: Date.now(),
  checks: [],
  out
}
let app, overlay
/** Checks to leave out while working on another (`KIMOCHI_E2E_SKIP=a,b`): only ones whose result nothing after them reads. */
const skipped = new Set((process.env.KIMOCHI_E2E_SKIP ?? '').split(',').filter(Boolean))
async function check(name, fn) {
  if (skipped.has(name)) {
    result.checks.push({ name, skipped: true })
    return undefined
  }
  const start = Date.now()
  try {
    const value = await fn()
    result.checks.push({ name, pass: true, ms: Date.now() - start, value })
    return value
  } catch (error) {
    result.checks.push({
      name,
      pass: false,
      ms: Date.now() - start,
      error: String(error)
    })
    throw error
  }
}
async function until(fn, ms = 15000) {
  const end = Date.now() + ms
  let last
  while (Date.now() < end) {
    last = await fn()
    if (last) return last
    await sleep(100)
  }
  throw Error('Condition timed out: ' + JSON.stringify(last))
}
const command = async (text) => {
  await writeFile(path.join(root, 'game/command.txt'), text)
  await sleep(350)
}
/** What the game drew, where it drew it: physical pixels over its own window. */
/**
 * The game's ground truth. The game rewrites the file as it draws, and Windows refuses a read
 * while the write holds it (EBUSY), or a read can land on a half-written file: read again.
 */
async function gameTruth() {
  for (let tries = 0; ; tries++) {
    try {
      return JSON.parse(await readFile(path.join(root, 'game/truth.json'), 'utf8'))
    } catch (error) {
      // ENOENT: between File.Replace's steps, for a moment there is no file.
      const passing = ['EBUSY', 'EPERM', 'ENOENT'].includes(error?.code) || error instanceof SyntaxError
      if (!passing || tries >= 20) throw error
      await sleep(25)
    }
  }
}
/** Magpie's session (Desktop.cs `magpie`), or null while it scales nothing. */
const magpieSession = () => JSON.parse(desktop('magpie') || 'null')
/** A rectangle of the game where Magpie draws it: Src stretched onto Dest. */
function shownByMagpie(s, r) {
  const sx = (s.dest.right - s.dest.left) / (s.src.right - s.src.left)
  const sy = (s.dest.bottom - s.dest.top) / (s.src.bottom - s.src.top)
  const out = { ...r, x: s.dest.left + (r.x - s.src.left) * sx, y: s.dest.top + (r.y - s.src.top) * sy }
  for (const [key, scale] of [
    ['w', sx],
    ['width', sx],
    ['h', sy],
    ['height', sy],
    ['size', sy]
  ])
    if (typeof r[key] === 'number') out[key] = r[key] * scale
  return out
}
/** The truth where the reader sees it: on Magpie's picture while it scales the game. */
const truth = async () => {
  const t = await gameTruth()
  const s = magpie ? magpieSession() : null
  if (!s || s.source !== t.hwnd) return t
  return {
    ...t,
    client: shownByMagpie(s, t.client),
    words: t.words.map((w) => shownByMagpie(s, w)),
    lines: t.lines.map((l) => ({ ...shownByMagpie(s, l), glyphs: l.glyphs.map((g) => shownByMagpie(s, g)) }))
  }
}
async function startMagpie() {
  const exe = process.env.KIMOCHI_E2E_MAGPIE
  // Also what makes app.mjs's pointer moves Magpie-aware (`desktop("mouse")`).
  assert(exe, 'set KIMOCHI_E2E_MAGPIE to Magpie.exe')
  const t = await gameTruth()
  let s = magpieSession()
  assert(!s || s.source === t.hwnd, 'Magpie is scaling another window; stop it first')
  if (s && s.windowed !== (mode === 'magpie-windowed')) {
    desktop('focus', t.hwnd)
    desktop('chord', 18, 16, s.windowed ? 81 : 65)
    await until(async () => !magpieSession(), 5000)
    s = null
  }
  if (!s) {
    if (!JSON.parse(desktop('windows')).some((w) => w.title === 'Magpie')) {
      spawn(exe, [], { detached: true, stdio: 'ignore' }).unref()
      await sleep(3000)
    }
    // Magpie draws a windowed session centred on the game, larger: from the corner the game
    // starts in, half of it would be off screen.
    if (mode === 'magpie-windowed') await command('center')
    desktop('focus', t.hwnd)
    await sleep(200)
    desktop('chord', 18, 16, mode === 'magpie-windowed' ? 81 : 65)
    s = await until(async () => {
      const v = magpieSession()
      return v?.source === t.hwnd && v
    }, 10000)
  }
  // Kimochi follows the session: its window state says scaled (full screen only).
  return s
}
const state = () => invoke(overlay, 'snapshot')
async function clearUiSource(p) {
  const r = await p.eval(
    `(()=>{const e=document.querySelector('button.src-card');if(!e)return null;const r=e.getBoundingClientRect();return {x:(screenX*${SCREEN_SCALE}+r.x+20)*devicePixelRatio,y:(screenY*${SCREEN_SCALE}+r.y+20)*devicePixelRatio}})()`
  )
  if (r) {
    desktop('mouse', Math.round(r.x), Math.round(r.y))
    await sleep(150)
  }
  await click(p, 'button[aria-label="Clear source"]')
  await until(() => p.eval(`Boolean(document.querySelector('button[aria-label="Choose a source"]'))`), 3000)
}
async function activateMain() {
  let w = JSON.parse(desktop('windows')).find((w) => w.pid === app && w.title === 'Kimochi')
  assert(w, 'main HWND exists')
  // SW_RESTORE: SW_SHOW leaves a minimized window minimized.
  desktop('show', w.hwnd, w.iconic ? 9 : 5)
  await sleep(150)
  const p = await page('panel.html')
  try {
    // Mini mode, at any display scale (its width in physical pixels says nothing at 200%).
    if (await p.eval(`Boolean(document.querySelector('button[aria-label="Expand Kimochi"]'))`)) {
      await click(p, 'button[aria-label="Expand Kimochi"]')
      await sleep(200)
    }
    // A click into the window, so its page has the keyboard: on the title bar, where nothing
    // takes it. Found in the page rather than at a fixed offset, which at 200% landed on
    // Kimochi's own Minimize button.
    const at = await p.eval(
      `(()=>{const s=${SCREEN_SCALE},d=devicePixelRatio,y=14,mid=innerWidth/2;const busy=(e)=>!e||e.closest('button,a,input,select,textarea,[role=button],[role=switch],[role=menuitem],[role=tab]');for(let step=0;step<mid;step+=8)for(const x of [mid-step,mid+step]){if(!busy(document.elementFromPoint(x,y)))return {x:Math.round((screenX*s+x)*d),y:Math.round((screenY*s+y)*d)}}return null})()`
    )
    // A game that was just clicked can take the foreground back a moment later: tried again.
    for (let tries = 0; tries < 4; tries++) {
      desktop('focus', w.hwnd)
      await sleep(100)
      if (at) desktop('mouse', at.x, at.y, 'click')
      await sleep(200)
      const now = JSON.parse(desktop('windows')).find((x) => x.hwnd === w.hwnd)
      if (now && !now.iconic && now.foreground) break
    }
  } finally {
    p.close()
  }
  w = JSON.parse(desktop('windows')).find((x) => x.hwnd === w.hwnd)
  assert(w && !w.iconic && w.foreground, 'the main window is in front')
}
async function chooseSource() {
  await activateMain()
  let p = await page('panel.html')
  try {
    let clear = await p.eval(`Boolean(document.querySelector('button[aria-label="Clear source"]'))`)
    if (clear) {
      await clearUiSource(p)
    }
    if (await p.eval(`Boolean(document.querySelector('button[aria-label="Choose a source"]'))`))
      await click(p, 'button[aria-label="Choose a source"]')
    else await click(p, 'button.src-card')
    await sleep(100)
    await click(p, '[role="menuitem"]', 'Window or screen')
    await sleep(350)
    await click(p, '[role="menuitem"]', source === 'window' ? 'Kimochi E2E Fake Game' : 'Display 1')
    await sleep(300)
    // These scenarios read the window with OCR. A game hooked before (the hook scenario's) comes
    // back hooked when its window is chosen: Text hooking off, as a reader would turn it off.
    if (source === 'window') {
      const textHooking = 'button[aria-label="Text hooking"]'
      const on = () =>
        p.eval(`document.querySelector(${JSON.stringify(textHooking)})?.getAttribute('aria-checked')==='true'`)
      // Whether the game is hookable is asked natively; the switch shows a moment after.
      await sleep(1500)
      for (let tries = 0; tries < 3 && (await on()); tries++) {
        await click(p, textHooking)
        await sleep(600)
      }
      assert(!(await on()), 'the window is read with OCR, not hooked')
    }
    if (
      await p.eval(
        `document.querySelector('button[aria-label="Show overlay"]')?.getAttribute('aria-checked')==='false'`
      )
    ) {
      await click(p, 'button[aria-label="Show overlay"]')
      await sleep(200)
    }
  } finally {
    p.close()
  }
}
async function scan() {
  let prior
  let p = await page('panel.html')
  try {
    await activateMain()
    if (
      await p.eval(
        `document.querySelector('button[aria-label="Show overlay"]')?.getAttribute('aria-checked')==='false'`
      )
    ) {
      await click(p, 'button[aria-label="Show overlay"]')
      await sleep(150)
    }
    await until(() => p.eval(`Boolean(document.querySelector('button.src-scan:not(:disabled)'))`), 30000)
    const registration = await invoke(p, 'hotkeys_save', {
      hotkeys: {
        triggerScan: { accelerator: 'Shift+F8', enabled: true },
        openControllerMenu: { accelerator: 'Shift+F9', enabled: true }
      }
    })
    assert.equal(registration.failed.length, 0, 'isolated shortcuts register')
    prior = (await state()).scan?.id
  } finally {
    p.close()
  }
  await focusGame()
  if (mode === 'borderless') {
    await command(mode)
    await focusGame()
  }
  desktop('chord', 16, 119)
  return await until(async () => {
    let s = await state()
    if (s.scan?.id !== prior && s.scan?.ocr?.fullText)
      return { id: s.scan.id, text: s.scan.ocr.fullText, status: s.status }
    return false
  }, 30000)
}
async function focusGame() {
  const t = await truth()
  const g = JSON.parse(desktop('windows')).find((w) => w.hwnd === t.hwnd)
  if (g.iconic) desktop('show', t.hwnd, 9)
  desktop('focus', t.hwnd)
  await sleep(100)
  // Under Magpie the click would land on its picture (or a black bar beside it): focus alone.
  if (!magpie) desktop('mouse', t.client.x + 300, t.client.y + 220, 'click')
  await sleep(180)
  const w = JSON.parse(desktop('windows')).find((w) => w.hwnd === t.hwnd)
  assert(w.foreground, 'game is foreground')
}
// Desktop points from a page's screen coordinates. Chromium's screenX/Y are at WebView2's own
// device scale, which Windows Text size raises above the display's (the page's CSS pixels are
// zoomed back, screenX is not); native reports the factor (COMMANDS.md, "Webview scale"),
// 1 wherever nothing is off. A physical point is (screenX * this + x) * devicePixelRatio.
const SCREEN_SCALE = '(window.__KIMOCHI_PLATFORM__?.screenScale||1)'
async function rendered() {
  return overlay.eval(
    `({x:screenX*${SCREEN_SCALE},y:screenY*${SCREEN_SCALE},dpr:devicePixelRatio,words:[...document.querySelectorAll('.ocr-word')].map(e=>({text:e.querySelector('.ocr-word-current')?.textContent,rect:e.getBoundingClientRect().toJSON(),vertical:e.classList.contains('ocr-vertical')}))})`
  )
}
/**
 * The dictionary pop-up scrolls and the game under it does not advance: the wheel, the scrollbar's
 * arrows, its track and its thumb, over a game that advances on the wheel and on a press however it
 * reads them (window messages and raw input). Any engine: the pop-up's scroller is found through
 * closed shadow roots and frames, as DevTools sees them.
 */
async function popupScrollScenario() {
  // `popupTakesFocus`: on, nothing reaches the game; off (the default), the pop-up scrolls just the
  // same and the game stays in front, so only its raw input still hears the mouse.
  const takesFocus = process.env.KIMOCHI_E2E_POPUP_FOCUS === 'on'
  await invoke(overlay, 'settings_set', { key: 'popupTakesFocus', value: takesFocus })
  await sleep(400)
  /** The Yomitan API's pop-up, which takes the foreground by itself, whatever the setting. */
  let ownWindow = false
  const gameInFront = async () => {
    const { hwnd } = await truth()
    return JSON.parse(desktop('windows')).find((w) => w.hwnd === hwnd).foreground
  }
  const SCROLLERS = ['#content-scroll', '.gsm-hoshidicts-content-scroll', '.content', '.popover-scroll']
  const d = await rendered()
  /** Runs `body` with `this` the open pop-up's scroller; null with none open. */
  // The Yomitan API's pop-ups are windows of their own, built at the first lookup: one showing, and
  // the next level's, hidden.
  const onScroller = async (body) => {
    const found = await scrollerIn(overlay, body)
    if (found) return found
    // Looked up afresh: DevTools lists them in an order that changes as they are built.
    for (const nth of [0, 1]) {
      const popup = await page('reader-popup.html', nth).catch(() => null)
      if (!popup) continue
      try {
        // A hidden window's page still says it is visible: ask Windows.
        const [x, y] = await popup.eval(`[screenX,screenY].map(v=>Math.round(v*${SCREEN_SCALE}*devicePixelRatio))`)
        const near = (w) => Math.abs(w.rect.x - x) < 3 && Math.abs(w.rect.y - y) < 3
        if (!JSON.parse(desktop('windows')).some((w) => w.title === 'Dictionary' && w.visible && near(w))) continue
        const value = await scrollerIn(popup, body)
        if (value) {
          ownWindow = true
          return value
        }
      } finally {
        popup.close()
      }
    }
    return null
  }
  const scrollerIn = async (view, body) => {
    const { root: doc } = await view.send('DOM.getDocument', { depth: -1, pierce: true })
    const found = []
    const walk = (node) => {
      const attribute = (name) => node.attributes?.[node.attributes.indexOf(name) + 1] ?? ''
      const names = node.attributes
        ? [
            '#' + attribute('id'),
            ...attribute('class')
              .split(/\s+/)
              .map((name) => '.' + name)
          ]
        : []
      const rank = SCROLLERS.findIndex((selector) => names.includes(selector))
      if (rank >= 0) found.push({ rank, backendNodeId: node.backendNodeId })
      for (const child of [
        ...(node.shadowRoots ?? []),
        ...(node.contentDocument ? [node.contentDocument] : []),
        ...(node.children ?? [])
      ])
        walk(child)
    }
    walk(doc)
    // An engine's own name for it first: `.content` is 10ten's scroller, and a wrapper in Yomitan.
    found.sort((a, b) => a.rank - b.rank)
    for (const { backendNodeId } of found) {
      const { object } = await view.send('DOM.resolveNode', { backendNodeId }).catch(() => ({}))
      if (!object) continue
      const { result, exceptionDetails } = await view.send('Runtime.callFunctionOn', {
        objectId: object.objectId,
        returnByValue: true,
        functionDeclaration: `function(){
          const r=this.getBoundingClientRect(); let x=r.x,y=r.y
          for(let w=this.ownerDocument.defaultView;w.frameElement;w=w.parent){
            const f=w.frameElement,b=f.getBoundingClientRect()
            if(getComputedStyle(f).visibility==='hidden')return null
            x+=b.x+f.clientLeft;y+=b.y+f.clientTop
          }
          x+=top.screenX*${SCREEN_SCALE}-${d.x};y+=top.screenY*${SCREEN_SCALE}-${d.y}
          if(this.ownerDocument.visibilityState==='hidden')return null
          if(!r.width||!r.height||!this.checkVisibility({visibilityProperty:true}))return null
          ${body}
        }`
      })
      if (exceptionDetails) throw Error(exceptionDetails.exception?.description ?? exceptionDetails.text)
      if (result.value) return result.value
    }
    return null
  }
  const measure = () =>
    onScroller(
      `return {x,y,width:r.width,height:r.height,top:this.scrollTop,max:this.scrollHeight-this.clientHeight,bar:this.offsetWidth-this.clientWidth-this.clientLeft*2,page:this.clientHeight}`
    )
  const w = d.words.find((w) => /今日|明日|日本|青い/.test(w.text)) ?? d.words[0]
  const at = (x, y, ...rest) => desktop('mouse', Math.round((d.x + x) * d.dpr), Math.round((d.y + y) * d.dpr), ...rest)
  const pop = await check('popup-opens-and-overflows', async () => {
    await focusGame()
    desktop('key', 16, 'down')
    const wx = w.rect.x + Math.min(12, w.rect.width / 2)
    const wy = w.rect.y + w.rect.height / 2
    at(wx - 2, wy - 1)
    await sleep(120)
    at(wx, wy)
    await until(measure, 10000)
    await sleep(600)
    desktop('key', 16, 'up')
    // Tall whatever dictionaries the test profile has.
    await onScroller(
      `const e=this.ownerDocument.createElement('div');e.style.cssText='height:3000px;flex:none';this.append(e);return true`
    )
    const m = await until(async () => {
      const m = await measure()
      return m && m.max > 1000 && m
    }, 3000)
    at(m.x + m.width / 2, m.y + m.height / 2)
    await sleep(400)
    assert(await measure(), 'the pop-up stays open under the pointer')
    return m
  })
  await command('mouse on')
  const advances = async () => (await truth()).advances
  const input = path.join(root, 'game/input.jsonl')
  const lines = async () => (await readFile(input, 'utf8')).trim().split(/\r?\n/)
  /** Whether `act` scrolled the pop-up and how often it advanced the game; both are asserted. */
  const scrolls = async (name, act, direction) =>
    check(name, async () => {
      const before = (await measure()).top
      const [pages, logged] = [await advances(), (await lines()).length]
      await act()
      await sleep(700)
      const after = (await measure())?.top
      const reasons = (await lines())
        .slice(logged)
        .map((line) => JSON.parse(line))
        .filter((e) => e.kind === 'advance')
        .map((e) => e.reason)
      const value = { before, after, advanced: (await advances()) - pages, reasons }
      if (takesFocus || ownWindow) assert.equal(value.advanced, 0, `the game advanced: ${JSON.stringify(value)}`)
      else {
        assert(
          reasons.every((reason) => reason.endsWith('-raw')),
          `the game was sent the mouse: ${JSON.stringify(value)}`
        )
        assert(await gameInFront(), 'the game keeps the focus')
      }
      assert(Math.sign(after - before) === direction, `the pop-up did not scroll: ${JSON.stringify(value)}`)
      return value
    }).catch((error) => failures.push(`${name}: ${error.message}`))
  // Every way is tried whatever the ones before it did, so a run shows all that is broken.
  const failures = []
  const center = [pop.x + pop.width / 2, pop.y + pop.height / 2]
  const press = async (x, y, ms = 60) => {
    at(x, y)
    await sleep(120)
    at(x, y, 'down')
    await sleep(ms)
    at(x, y, 'up')
  }
  const barX = pop.x + pop.width - pop.bar / 2 - 1
  await scrolls(
    'wheel-down',
    async () => {
      for (let i = 0; i < 3; i++) {
        desktop('wheel', -1)
        await sleep(80)
      }
    },
    1
  )
  await scrolls('wheel-up', async () => desktop('wheel', 1), -1)
  // "Scroll inactive windows when hovering over them" off: Windows sends the wheel to the game, which
  // has the keyboard, and never to the pop-up (#488). Put back as it was, for this session only.
  const routing = desktop('wheelrouting', 0)
  try {
    await scrolls('wheel-down-sent-to-the-focused-window', async () => desktop('wheel', -2), 1)
  } finally {
    desktop('wheelrouting', routing)
  }
  if (pop.bar > 0) {
    const arrows = await onScroller(
      `const v=this.ownerDocument.defaultView.getComputedStyle(this,'::-webkit-scrollbar-button');return {height:v.height,color:getComputedStyle(this).scrollbarColor,width:getComputedStyle(this).scrollbarWidth}`
    )
    result.scrollbar = { width: pop.bar, ...arrows }
    const arrowDown = [barX, pop.y + pop.height - 4]
    // Hachidori's resize handle covers its bottom arrow: nothing to press there.
    const covered = await onScroller(
      `const hit=this.getRootNode().elementFromPoint(r.right-${pop.bar / 2 + 1},r.bottom-4);return hit===this?'no':String(hit?.className)`
    )
    result.bottomArrowCoveredBy = covered
    if (covered === 'no') {
      await scrolls('arrow-down', () => press(...arrowDown), 1)
      await scrolls('arrow-down-held', () => press(...arrowDown, 900), 1)
    }
    await scrolls('arrow-up', () => press(barX, pop.y + 4), -1)
    await onScroller(`this.scrollTop=0;return true`)
    await scrolls('track', () => press(barX, pop.y + pop.height * 0.8), 1)
    await scrolls('track-up', () => press(barX, pop.y + pop.bar + 3), -1)
    await onScroller(`this.scrollTop=0;return true`)
    await scrolls(
      'thumb-drag-leaving-the-popup',
      async () => {
        const y = pop.y + pop.bar + 10
        at(barX, y)
        await sleep(120)
        at(barX, y, 'down')
        // Off the pop-up's side and longer than it takes to close when left.
        for (let i = 1; i <= 10; i++) {
          at(barX + i * 12, y + i * 8)
          await sleep(90)
        }
        at(barX + 120, y + 80, 'up')
        at(...center)
      },
      1
    )
  }
  await scrolls(
    'wheel-past-the-end',
    async () => {
      await onScroller(`this.scrollTop=this.scrollHeight-this.clientHeight-5;return true`)
      for (let i = 0; i < 3; i++) {
        desktop('wheel', -1)
        await sleep(80)
      }
    },
    1
  )
  // With `popupTakesFocus` the pop-up's window is in front; off it the game is again, for real: it hears keys, and is
  // told when the reader moves on to another app (#27, the `focus` scenario's checks after a lease).
  await check('off-the-popup-the-game-gets-the-wheel', async () => {
    const t = await truth()
    desktop('mouse', t.client.x + 300, t.client.y + 220)
    await sleep(900)
    const before = await advances()
    desktop('wheel', -1)
    await sleep(500)
    assert((await advances()) > before, 'the wheel is the game’s away from the pop-up')
    if (takesFocus || !ownWindow) assert(await gameInFront(), 'the game is in front again')
    // With click-through the pop-up stays until a click away, and until then the whole overlay takes
    // the keys and that click: close it.
    desktop('mouse', t.client.x + 300, t.client.y + 220, 'click')
    await until(async () => !(await measure()), 5000)
    await sleep(500)
    const page = (await truth()).page
    desktop('chord', 32)
    await sleep(400)
    assert.equal((await truth()).page, page + 1, 'Space reaches the game')
    await activateMain()
    await sleep(300)
    await command('say 別の窓')
    assert.equal((await truth()).believesActive, false, 'the game knows the reader left it')
    return true
  }).catch((error) => failures.push(error.message))
  await command('mouse off')
  await invoke(overlay, 'settings_set', { key: 'popupTakesFocus', value: false })
  assert.equal(failures.length, 0, failures.join('\n'))
}
/** The Log's lines, oldest first, as the main window shows them (its newest 100). */
async function logEntries() {
  const p = await page('panel.html')
  try {
    return await p.eval(
      `[...document.querySelectorAll('[data-line-text]')].map(e=>({id:e.dataset.lineId,text:e.dataset.lineText,ocr:Boolean(e.dataset.ocrScan)}))`
    )
  } finally {
    p.close()
  }
}
const logLines = async () => (await logEntries()).map((e) => e.text)
/** The texts of lines added since `seen` (a set of line ids). */
// The hooked lines added since `seen`: a line OCR read (`data-ocr-scan`) is not the hook's. Since
// the unified sidebar, the card's OCR readings of the game reach the Log in Hook mode too.
const newLines = async (seen) => (await logEntries()).filter((e) => !seen.has(e.id) && !e.ocr).map((e) => e.text)
const hookStatus = () => invoke(overlay, 'texthook_status')
/**
 * A dialogue line no earlier run has shown (the Log drops repeats of recent lines): hiragana
 * words, one per digit of a counter, which OCR reads reliably.
 */
const WORDS = ['そら', 'うみ', 'やま', 'かわ', 'もり', 'はな', 'ほし', 'つき', 'かぜ', 'あめ']
let said = Date.now() % 100000
const freshLine = () => 'きょうは' + [...String(++said).padStart(5, '0')].map((d) => WORDS[d]).join('と') + 'をみます。'
const say = () => command('say ' + freshLine())
async function chooseThread(text) {
  const p = await page('panel.html')
  try {
    await click(p, 'button[aria-label="Hooked text"]')
    await sleep(300)
    await click(p, '[role="menuitemradio"]', text)
  } finally {
    p.close()
  }
}
/** The fake game's window chosen in the real source menu, and Hook in the Text menu under its card. */
async function pickHook() {
  await check('hook-pick-in-real-ui', async () => {
    await activateMain()
    const p = await page('panel.html')
    try {
      if (await p.eval(`Boolean(document.querySelector('button[aria-label="Clear source"]'))`)) await clearUiSource(p)
      if (await p.eval(`Boolean(document.querySelector('button[aria-label="Choose a source"]'))`))
        await click(p, 'button[aria-label="Choose a source"]')
      else await click(p, 'button.src-card')
      await sleep(150)
      // A game is hooked from its window: choose the window, then choose Hook in the Text menu
      // under its card (the Text hooking switch it replaced went with the unified sidebar).
      await click(p, '[role="menuitem"]', 'Window or screen')
      await sleep(350)
      await click(p, '[role="menuitem"]', 'Kimochi E2E Fake Game')
      const textMode = 'button[aria-label="Text"]'
      const mode = () => p.eval(`document.querySelector(${JSON.stringify(textMode)})?.innerText.trim() ?? ''`)
      // The select appears once the source is chosen; Hook is enabled once the window is known to
      // be hookable.
      const was = await until(mode, 20000)
      const on = async () => (await mode()).startsWith('Hook')
      for (let tries = 0; tries < 3 && !(await on()); tries++) {
        await click(p, textMode)
        await sleep(300)
        const hook = await until(
          () =>
            p.eval(
              `Boolean([...document.querySelectorAll('[role="menuitem"]')].find(o=>o.innerText.startsWith('Hook')&&!o.hasAttribute('data-disabled')))`
            ),
          10000
        ).catch(() => false)
        if (hook) await click(p, '[role="menuitem"]', 'Hook')
        await sleep(500)
      }
      await until(on, 5000)
      return { textHookingWas: was }
    } finally {
      p.close()
    }
  })
}
/**
 * Text Hooker: choose the fake game's window in the real source menu and turn Text hooking on
 * under its card, let it hook, check the dialogue thread is chosen by matching the screen (not the nameplate, HUD or menu threads), that the
 * Log gets exactly the dialogue lines, and that choosing another thread by hand takes effect.
 */
async function hookScenario() {
  await pickHook()
  const hooked = await check('hook-attached', async () => {
    const { pid } = await truth()
    // This game's session: an earlier one may still report "hooked" for a moment.
    const status = await until(async () => {
      const s = await hookStatus()
      if (!s.pids?.includes(pid)) return false
      assert.notEqual(s.phase, 'failed', s.detail)
      return s.phase === 'hooked' ? s : false
    }, 90000)
    assert.equal(status.engine?.id, 'luna', 'LunaHook is the first engine')
    return { engine: status.engine, pids: status.pids, exe: status.exe }
  })
  // Forget a thread remembered by an earlier run, so the choice below is made by the screen.
  await invoke(overlay, 'texthook_select', { key: null })
  await focusGame()
  const before = new Set((await logEntries()).map((e) => e.id))
  await say()
  const picked = await check('hook-auto-selects-dialogue', async () => {
    const status = await until(async () => {
      const s = await hookStatus()
      return s.selected ? s : false
    }, 30000)
    const t = await truth()
    const thread = status.threads.find((x) => x.key === status.selected)
    assert.equal(status.selectedBy, 'auto', 'chosen by matching the screen')
    assert.equal(thread.name, 'TextOutW', "the dialogue's thread, not a decoy's")
    assert.equal(thread.preview, t.dialogue)
    return {
      selected: thread,
      threads: status.threads.map((x) => ({ name: x.name, preview: x.preview })),
      hooked
    }
  })
  await check('hook-log-receives-dialogue', async () => {
    const first = await truth()
    await until(async () => (await newLines(before)).includes(first.dialogue), 10000)
    await say()
    const second = await truth()
    assert.notEqual(second.dialogue, first.dialogue)
    const lines = await until(async () => {
      const all = await newLines(before)
      return all.at(-1) === second.dialogue ? all : false
    }, 15000)
    // Exactly the dialogue: no nameplate, HUD or menu text, no repeats.
    assert.deepEqual(lines, [first.dialogue, second.dialogue])
    return { lines }
  })
  await check('hook-manual-override', async () => {
    const t = await truth()
    await chooseThread(t.speaker)
    const status = await until(async () => {
      const s = await hookStatus()
      return s.selectedBy === 'manual' ? s : false
    }, 5000)
    const thread = status.threads.find((x) => x.key === status.selected)
    assert.equal(thread.preview, t.speaker)
    const lines = await until(async () => {
      const all = await logLines()
      return all.at(-1) === t.speaker ? all : false
    }, 10000)
    // Back to choosing automatically, which also forgets the manual choice for this game.
    await chooseThread('Choose automatically')
    await focusGame()
    await say()
    const auto = await until(async () => {
      const s = await hookStatus()
      return s.selectedBy === 'auto' ? s : false
    }, 30000)
    return {
      manual: thread.name,
      logged: lines.at(-1),
      backTo: auto.threads.find((x) => x.selected)?.name
    }
  })
  // --- the card: the hooked line over the game (ui/hook-card.js) ---------------------------------
  const status = await hookStatus()
  // Pixel tolerances are at 100% (96 dpi): the game's own DPI scales them, as it scales its text.
  const scale = ((await truth()).dpi || 96) / 96
  const key = status.exe.toLowerCase()
  const games = async () => (await invoke(overlay, 'settings_get', { key: 'textHookerGames' })) ?? {}
  const game = async () => (await games())[key] ?? {}
  const setGame = async (value) => {
    const all = await games()
    all[key] = value
    await invoke(overlay, 'settings_set', { key: 'textHookerGames', value: all })
    await sleep(400)
  }
  // The card on screen in physical pixels: its text box, the top of its glyphs' em box, its text
  // size, and where its controls are.
  const card = () =>
    overlay.eval(
      `(()=>{const c=document.querySelector('.hook-card');if(!c||c.hidden)return null;const t=c.querySelector('.hook-card-text');const s=${SCREEN_SCALE},d=devicePixelRatio;const at=(e)=>{const r=e.getBoundingClientRect();return {x:(screenX*s+r.left+r.width/2)*d,y:(screenY*s+r.top+r.height/2)*d}};const r=t.getBoundingClientRect();const cs=getComputedStyle(t);const font=parseFloat(cs.fontSize),lh=parseFloat(cs.lineHeight);return {text:t.textContent,x:(screenX*s+r.left)*d,y:(screenY*s+r.top)*d,emTop:(screenY*s+r.top+(lh-font)/2)*d,font:font*d,bar:at(c.querySelector('.hook-card-bar')),smaller:at(c.querySelectorAll('.hook-card-button')[0]),larger:at(c.querySelectorAll('.hook-card-button')[1]),more:at(c.querySelector('.hook-card-more')),menu:c.querySelector('.hook-card-menu').hidden?null:[...c.querySelectorAll('.hook-card-opacity')].map(o=>({value:Number(o.dataset.opacity),...at(o)}))}})()`
    )
  const compact = (text) => String(text ?? '').replace(/\s/g, '')
  const shown = async (text) => {
    try {
      return await until(async () => {
        const c = await card()
        return c && compact(c.text) === compact(text) ? c : false
      }, 8000)
    } catch {
      const c = await card()
      const st = await state()
      const why = (st.logs ?? []).filter((l) => l.check === 'hook-card-shown').slice(-3)
      throw Error(
        `the card shows ${JSON.stringify(c?.text ?? null)}, not ${JSON.stringify(text)} (focus ${JSON.stringify(st.sourceFocus)}, ${JSON.stringify(why)})`
      )
    }
  }
  /**
   * The card showing `text`, once it has stopped moving: a new line shows at once, then Auto
   * align's reading may refine where it sits a moment later (a few pixels). A check that measures
   * from where the card is must start from where it stays.
   */
  const settled = async (text) => {
    let last = await shown(text)
    // Still across a reading or two (Auto align reads the screen about once a second).
    let still = 0
    return until(async () => {
      await sleep(300)
      const c = await card()
      still = c && Math.abs(c.x - last.x) < 0.5 && Math.abs(c.y - last.y) < 0.5 ? still + 1 : 0
      last = c ?? last
      return still >= 5 ? c : false
    }, 10000)
  }
  // A press on one of the card's controls. Over the game they take the mouse only with the
  // lookup key held (click-through), as the reader holds it; the open menu takes it anyway.
  const press = async (point) => {
    desktop('key', 16, 'down')
    try {
      desktop('mouse', Math.round(point.x), Math.round(point.y))
      await sleep(150)
      desktop('mouse', Math.round(point.x), Math.round(point.y), 'click')
      await sleep(200)
    } finally {
      desktop('key', 16, 'up')
    }
    await sleep(300)
  }
  const p = await page('panel.html')
  try {
    if (
      await p.eval(
        `document.querySelector('button[aria-label="Show overlay"]')?.getAttribute('aria-checked')==='false'`
      )
    )
      await click(p, 'button[aria-label="Show overlay"]')
  } finally {
    p.close()
  }

  // The card's look is the profile's (Settings → Text Hooker → Card style): pinned here, so the
  // checks below see the card they expect. Transparent takes out its bar, buttons and corner and
  // keeps Auto align on, so dragging, the size buttons and the menu need the ordinary card; the
  // indent check sets Transparent itself. The profile's own look is put back at the end.
  const style = (await invoke(overlay, 'settings_get', { key: 'overlayStyle' })) ?? {}
  const look = (hookAppearance) =>
    invoke(overlay, 'settings_set', { key: 'overlayStyle', value: { ...style, hookAppearance } })
  await look('app')
  try {
    await check('hook-card-shows-line', async () => {
      // From nothing learned: Auto align on, no size, no place.
      await setGame({ autoAlign: true })
      await focusGame()
      await say()
      const t = await truth()
      const c = await shown(t.dialogue)
      return { text: c.text, font: c.font }
    })

    await check('hook-card-auto-aligns-steadily', async () => {
      // Several lines, long and short: once aligned, the card's text sits on the game's, at the
      // game's size, and neither moves from line to line.
      await until(async () => (await game()).ocrBox, 20000)
      const seen = []
      for (const line of [freshLine(), 'はい。', freshLine(), 'そうか。']) {
        await focusGame()
        await command('say ' + line)
        const t = await truth()
        await shown(t.dialogue)
        await sleep(3000)
        const c = await card()
        const first = t.lines.find((l) => l.text === line)
        // How the overlay placed it, for a failure to say why it moved.
        const placed = ((await state()).logs ?? [])
          .filter((l) => l.check === 'hook-card-aligned' || l.check === 'hook-glyphs' || l.check === 'hook-glyphs-miss')
          .slice(-2)
        seen.push({
          line,
          x: c.x - first.x,
          y: c.emTop - first.y,
          font: c.font / first.size,
          at: [c.x, c.emTop],
          placed
        })
      }
      for (const s of seen) {
        assert(
          Math.abs(s.x) <= 8 * scale,
          `the text starts where the game's does (${s.x.toFixed(1)} px off): ${JSON.stringify(seen)}`
        )
        assert(Math.abs(s.y) <= 8 * scale, `the glyphs sit on the game's (${s.y.toFixed(1)} px off)`)
        assert(Math.abs(s.font - 1) <= 0.1, `at the game's size (${s.font.toFixed(3)})`)
      }
      const xs = seen.map((s) => s.at[0]),
        ys = seen.map((s) => s.at[1])
      assert(
        Math.max(...xs) - Math.min(...xs) <= 2 * scale && Math.max(...ys) - Math.min(...ys) <= 2 * scale,
        'the card does not move between lines: ' + JSON.stringify(seen)
      )
      return seen
    })

    // Where each of the card's rows starts: its first character that is not whitespace, in physical
    // pixels (a row's margin, or a leading full-width space it shows, moves it).
    const cardRows = () =>
      overlay.eval(
        `(()=>{const s=${SCREEN_SCALE},d=devicePixelRatio;return [...document.querySelectorAll('.hook-card .hook-card-row')].map((row)=>{const w=document.createTreeWalker(row,NodeFilter.SHOW_TEXT);let n;while((n=w.nextNode())){const m=/\\S/u.exec(n.data);if(!m)continue;const r=document.createRange();r.setStart(n,m.index);r.setEnd(n,m.index+1);const b=r.getBoundingClientRect();return {text:row.textContent,x:(screenX*s+b.left)*d,y:(screenY*s+b.top)*d}}return {text:row.textContent,x:null,y:null}})})()`
      )
    await check('hook-card-indented-row', async () => {
      // A wrapped line whose second row the game draws an em in (Muv-Luv Alternative's
      // 決起の目的を… over 現実的な…, a full-width space in): the card's second row starts where the
      // game's does, whether the hooked text holds the indent (`indent hooked`: drawn with a leading
      // U+3000) or not (`indent bare`: drawn an em to the right). OCR's geometry places the rows, not
      // the hooked text's whitespace. Both rows are new text each time: a row that only moved may keep
      // an earlier reading where Auto OCR reads only what changed. KIMOCHI_E2E_HOOK_OCR reads with
      // another engine for this check (`ppocr`, `meikiocr`: engines that box lines, not glyphs).
      const engine = process.env.KIMOCHI_E2E_HOOK_OCR
      const ocrMode = engine ? await invoke(overlay, 'settings_get', { key: 'ocrMode' }) : null
      const seen = { engine: engine ?? ocrMode ?? 'profile' }
      try {
        // Transparent, Auto align on: Ice's setup, where the card must sit exactly on the game's text.
        await look('transparent')
        if (engine) {
          await invoke(overlay, 'settings_set', { key: 'ocrMode', value: engine })
          await sleep(2000)
        }
        for (const kind of ['bare', 'hooked']) {
          await command('indent ' + kind)
          await focusGame()
          await command(`say ${freshLine()}|${freshLine().replace('きょうは', 'あしたは')}`)
          const t = await truth()
          await shown(t.dialogue)
          await sleep(3000)
          // The rows with text (PaddleOCR may take in the small line above the box: an empty row).
          const rows = (await cardRows()).filter((r) => r.text.trim())
          const first = t.lines.find((l) => l.text.length > 3 && t.dialogue.startsWith(l.text))
          const second = t.lines.find((l) => l !== first && l.text.length > 3 && t.dialogue.endsWith(l.text))
          const ink = (line) => line.glyphs.find((g) => g.c.trim())
          const want = [ink(first), ink(second)]
          seen[kind] = {
            hooked: t.dialogue,
            rows: rows.map((r) => r.text),
            x: rows.slice(0, 2).map((r, i) => (r.x === null ? null : Math.round(r.x - want[i].x))),
            gameIndent: want[1].x - want[0].x,
            cardIndent: rows[1]?.x != null && rows[0]?.x != null ? Math.round(rows[1].x - rows[0].x) : null
          }
        }
      } finally {
        await command('indent off')
        await look('app')
        if (engine) await invoke(overlay, 'settings_set', { key: 'ocrMode', value: ocrMode })
      }
      for (const kind of ['bare', 'hooked']) {
        const s = seen[kind]
        assert.equal(s.rows.length, 2, `${kind}: the card shows the game's two rows: ${JSON.stringify(s)}`)
        assert(
          s.x.every((dx) => dx !== null && Math.abs(dx) <= 8 * scale),
          `${kind}: each row starts where the game's does: ${JSON.stringify(s)}`
        )
      }
      return seen
    })

    // Every glyph of the card's rows, in order, and where its ink box's centre is, in physical
    // pixels (a glyph set in a cell of its own, `hook-card-cell`, by its own box, not its margins).
    const cardGlyphs = () =>
      overlay.eval(
        `(()=>{const s=${SCREEN_SCALE},d=devicePixelRatio;const out=[];for(const row of document.querySelectorAll('.hook-card .hook-card-row')){const w=document.createTreeWalker(row,NodeFilter.SHOW_TEXT);let n;while((n=w.nextNode())){let i=0;for(const c of n.data){const r=document.createRange();r.setStart(n,i);r.setEnd(n,i+c.length);i+=c.length;if(!c.trim())continue;const b=r.getBoundingClientRect();out.push({c,x:(screenX*s+b.left+b.width/2)*d,y:(screenY*s+b.top+b.height/2)*d})}}}return out})()`
      )
    await check('hook-card-glyph-cells', async () => {
      // A game that sets its dialogue in cells of its own, as Muv-Luv does (`cells game`): a ―
      // in half a cell, an ASCII digit in a whole one (#323). Every glyph of the card sits on the
      // game's, on both sides of the dashes, and so do the glyphs of ordinary lines, ！？ and
      // ideographic spaces among them in a game that sets everything in one grid (`cells off`);
      // each line is placed glyph by glyph (`hook-glyphs`), not as a block (`hook-glyphs-miss`).
      // Shift over 兵 in the game looks up 兵站. Transparent, Auto align on: Ice's setup. Lines
      // marked `known` are measured and kept in the evidence, not asserted: a line as short as
      // 「はい」 may still be placed a cell off. Punctuation a line opens on (「――, ……), before any
      // kana or kanji that places it, is measured (`lead`) but not asserted either: it may sit up to a
      // cell off, as it did before #323.
      const word = () => freshLine().slice(4, 10)
      const lines = [
        { said: '【国連軍衛士2】「――兵站を軽視するとは……貴様は|訓練校で何を学んで来たんだッ！？」', cells: 'game' },
        { said: '「それは――' + word() + '、2026年の話だ」', cells: 'game' },
        { said: freshLine(), cells: 'game' },
        { said: '……' + word() + 'と' + word() + '……', cells: 'game' },
        { said: '「なんだと！？　' + word() + 'は何を学んだ」', cells: 'off' },
        { said: '「どうして？　' + word() + 'があったの！？」', cells: 'off' },
        { said: '「――' + word() + 'の話だ」', cells: 'game' },
        { said: '「はい」', cells: 'off', known: true }
      ]
      const seen = []
      let lookup = null
      await look('transparent')
      try {
        for (const { said, cells, known } of lines) {
          await command('cells ' + cells)
          await focusGame()
          const since = Date.now()
          await command('say ' + said)
          const t = await truth()
          await shown(t.dialogue)
          // Auto align's readings for this line, as they come (the app keeps only its last 60 logs).
          const logs = new Map()
          for (let n = 0; n < 12; n++) {
            await sleep(400)
            for (const l of (await state()).logs ?? [])
              if (String(l.check).startsWith('hook-glyphs') && l.at >= since) logs.set(l.at, l)
          }
          const rows = t.lines.filter((l) => l.text.length > 1 && t.dialogue.includes(l.text) && l.size === 28)
          const want = rows.flatMap((l) => l.glyphs).filter((g) => g.c.trim())
          const got = await cardGlyphs()
          // The card's glyphs against the game's, from where the card's text starts in the line.
          const from = want
            .map((g) => g.c)
            .join('')
            .indexOf(got.map((g) => g.c).join(''))
          const off = got.map((g, i) => {
            const w = want[from + i]
            return w ? { c: g.c, dx: g.x - (w.x + w.w / 2), dy: g.y - (w.y + w.h / 2) } : { c: g.c, dx: null }
          })
          const lead = Math.max(
            0,
            off.findIndex((o) => /[\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Han}]/u.test(o.c))
          )
          const worst = off
            .slice(lead)
            .reduce((a, b) => (b.dx === null || Math.abs(b.dx) <= Math.abs(a?.dx ?? 0) ? a : b), null)
          seen.push({
            said,
            cells,
            known: Boolean(known),
            card: got.map((g) => g.c).join(''),
            matched: from >= 0,
            worst: worst && { c: worst.c, dx: Math.round(worst.dx * 10) / 10 },
            lead: off.slice(0, lead).map((o) => `${o.c}${o.dx === null ? '?' : Math.round(o.dx)}`),
            dx: off.map((o) => `${o.c}${o.dx === null ? '?' : Math.round(o.dx)}`).join(' '),
            readings: [...logs.values()].map((l) => (l.check === 'hook-glyphs' ? 'hook-glyphs' : `miss:${l.why}`))
          })
          if (said.includes('兵站')) {
            // The game's 兵, the pointer arriving from the left with Shift held: the dictionary's
            // match (the CSS highlight 10ten and Hachidori mark it with) is 兵站, on the game's 兵站.
            const g = want.find((w) => w.c === '兵')
            const match = () =>
              overlay.eval(
                `(()=>{const s=${SCREEN_SCALE},d=devicePixelRatio;for(const name of ['tenten-selection','tenten-selection-blue','gsm-hoshidicts-match']){const h=CSS.highlights?.get(name);for(const r of h??[]){const q=document.createRange();q.setStart(r.startContainer,r.startOffset);q.setEnd(r.endContainer,r.endOffset);const b=q.getBoundingClientRect();if(b.width)return {text:q.toString(),left:(screenX*s+b.left)*d,right:(screenX*s+b.right)*d}}}return null})()`
              )
            const key = await invoke(overlay, 'settings_get', { key: 'overlayLookupKey' })
            await invoke(overlay, 'settings_set', { key: 'overlayLookupKey', value: 'shift' })
            await sleep(500)
            const x = Math.round(g.x + g.w / 2),
              y = Math.round(g.y + g.h / 2)
            desktop('mouse', x - 30, y)
            await sleep(200)
            desktop('key', 16, 'down')
            try {
              for (let dx = -24; dx <= 0; dx += 6) {
                desktop('mouse', x + dx, y)
                await sleep(60)
              }
              const m = await until(match, 5000).catch(() => null)
              lookup = m && {
                text: m.text,
                left: Math.round(m.left - g.x),
                right: Math.round(m.right - (g.x + 2 * g.w))
              }
            } finally {
              desktop('key', 16, 'up')
              await invoke(overlay, 'settings_set', { key: 'overlayLookupKey', value: key })
            }
            desktop('mouse', 2, 2)
            await sleep(600)
          }
        }
      } finally {
        await command('cells off')
        await look('app')
      }
      await writeFile(path.join(out, 'glyph-cells.json'), JSON.stringify({ seen, lookup }, null, 1))
      // A third of the game's 28 px cell: a glyph a cell or half a cell off (what this checks for) is
      // well past it, while OneOCR's boxes, centred a few pixels off each glyph by its shape (い
      // 6 px left, き none), put the pitch it measures a percent off, a few pixels by a long line's end.
      const tolerance = (28 / 3) * scale
      for (const s of seen.filter((s) => !s.known)) {
        assert(s.matched, `the card shows the line: ${JSON.stringify(s)}`)
        assert(s.readings.includes('hook-glyphs'), `placed glyph by glyph: ${JSON.stringify(s)}`)
        assert(
          s.worst === null || Math.abs(s.worst.dx) <= tolerance,
          `every glyph on the game's (worst ${JSON.stringify(s.worst)}): ${JSON.stringify(s)}`
        )
      }
      assert(lookup?.text === '兵站', `Shift over 兵 looks up 兵站: ${JSON.stringify(lookup)}`)
      assert(
        Math.abs(lookup.left) <= tolerance && Math.abs(lookup.right) <= tolerance,
        `its match is on the game's 兵站 (edges off by ${lookup.left}, ${lookup.right} px)`
      )
      return { seen, lookup }
    })

    await check('hook-typewriter-double-click', async () => {
      // A line typed out, skipped to its end, and the next one typed out, all in one burst: two
      // clean lines in the Log, the second on the card, nothing jumbled.
      const seen = new Set((await logEntries()).map((e) => e.id))
      const a = '「' + freshLine() + '」'
      const b = '「' + freshLine() + '」'
      await focusGame()
      await command(`type ${a}|${b}`)
      await until(async () => !(await truth()).typing, 10000)
      const lines = await until(async () => {
        const l = await newLines(seen)
        return l.includes(b) ? l : false
      }, 10000)
      assert(lines.includes(a), 'the first line reaches the Log whole: ' + JSON.stringify(lines))
      assert(
        lines.every((l) => l === a || l === b),
        'nothing jumbled reaches the Log: ' + JSON.stringify(lines)
      )
      await shown(b)
      return lines
    })

    await check('hook-typewriter-pause', async () => {
      // A line that holds for a second before a drawn-out "ーーー", longer than the hooker waits: it
      // arrives in two bursts, the second carrying on the first. One whole line in the Log (the
      // part before the pause replaced, never left as a fragment) and on the card.
      const seen = new Set((await logEntries()).map((e) => e.id))
      const line = '「' + freshLine() + '、ん' + 'ーーーーーっ」'
      // Each webview hears a broadcast once per webview: kept once per id.
      await overlay.eval(
        `window.__hookLines=new Map();window.__TAURI__.event.listen("texthook-line",(e)=>window.__hookLines.set(e.payload.id,e.payload))`
      )
      await focusGame()
      await command(`typeout ${line.replace('、んー', '、ん‖ー')}`)
      await until(async () => !(await truth()).typing, 15000)
      const lines = await until(async () => {
        const l = await newLines(seen)
        return l.includes(line) ? l : false
      }, 10000)
      const sent = await overlay.eval(`JSON.stringify([...window.__hookLines.values()])`).then(JSON.parse)
      assert(
        lines.length === 1,
        'one line in the Log, the part before the pause replaced: ' + JSON.stringify({ lines, sent })
      )
      assert(
        sent.length >= 2 && sent.at(-1).replaces === sent.at(-2).id,
        'it came in two pieces, the second replacing the first: ' + JSON.stringify(sent)
      )
      await shown(line).catch((error) => {
        throw Error(error.message + ' after ' + JSON.stringify(sent))
      })
      return lines
    })

    // Furigana (#325, #332). `{漢字/かんじ}` in a line is a word with furigana: the game draws the
    // reading above it and, typing out, shows the word whole; `ruby plain|tag|word` sets how it is
    // hooked (the word alone, Mahoyo's `<rかんじ>漢字</r>`, or `<r漢字|かんじ>`). The Log and the card
    // get the line as the game shows it, with no tag and no reading.
    const plain = (line) => line.replace(/\{([^{}/]+)\/[^{}]*\}/gu, '$1')
    /**
     * Runs `cmd` (the game shows a line) and waits for the line as the game shows it (its truth, so
     * a `say`'s second row too) in the Log: what came, in order, and that line.
     */
    const hookedLines = async (cmd) => {
      const seen = new Set((await logEntries()).map((e) => e.id))
      await focusGame()
      await command(cmd)
      await until(async () => !(await truth()).typing, 20000)
      const t = await truth()
      try {
        const lines = await until(async () => {
          const l = await newLines(seen)
          return l.includes(t.dialogue) ? l : false
        }, 10000)
        return { lines, want: t.dialogue, hooked: t.hooked }
      } catch {
        throw Error(
          `the Log has ${JSON.stringify(await newLines(seen))}, not ${JSON.stringify(t.dialogue)} (hooked ${JSON.stringify(t.hooked)})`
        )
      }
    }
    /** Only the whole line, with no ruby tag, reached the Log. */
    const clean = ({ lines, want }) => {
      for (const l of lines) {
        assert(!/<\/?r/iu.test(l), 'no ruby tag in the Log: ' + JSON.stringify(lines))
        assert(l === want, 'only the whole line reaches the Log: ' + JSON.stringify({ lines, want }))
      }
    }
    // Three hiragana words from the counter, so each line is new to the Log.
    const fresh = () => [...String(++said).padStart(3, '0').slice(-3)].map((d) => WORDS[d]).join('と')

    await check('hook-ruby-name-typed-out', async () => {
      // #325: a game that types its text out shows a name with furigana of four kanji or more at
      // once (`「私は` then `「私は姫川風花`). The whole line reaches the Log, short ruby as before.
      await command('ruby plain')
      const seen = {}
      for (const line of [
        `「私は{姫川風花/ひめかわふうか}。{速瀬/はやせ}くんと${fresh()}」`,
        `「{東雲小百合子/しののめさゆりこ}さんと${fresh()}です」`,
        `{澄之江学園都市/すみのえがくえんとし}へ${fresh()}。`,
        `「{私/わたし}は{速瀬/はやせ}と${fresh()}」`
      ]) {
        const got = await hookedLines('typeout ' + line)
        assert.equal(got.want, plain(line))
        clean(got)
        await shown(got.want)
        seen[line] = got.lines
      }
      // Two lines in one burst (clicked through quickly), the second with the name.
      const a = `「${fresh()}です」`,
        b = `「私は{姫川風花/ひめかわふうか}。${fresh()}」`
      const { lines: both } = await hookedLines(`type ${a}|${b}`)
      assert(
        both.every((l) => l === a || l === plain(b)),
        'two clean lines: ' + JSON.stringify(both)
      )
      assert(both.includes(a), 'the first line whole: ' + JSON.stringify(both))
      seen.burst = both
      return seen
    })

    await check('hook-ruby-tags', async () => {
      // #332: Mahoyo sends its furigana as a tag with the reading in it. Shown at once and typed
      // out, the Log and the card have the word and no tag or reading.
      const seen = {}
      try {
        for (const kind of ['tag', 'word']) {
          await command('ruby ' + kind)
          for (const how of ['say', 'typeout']) {
            const line = `「よく{辛抱/しんぼう}したな。${fresh()}と{魔法使/まほうつか}いだ」`
            const got = await hookedLines(`${how} ${line}`)
            assert(got.want.startsWith(plain(line)), JSON.stringify(got))
            clean(got)
            const c = await shown(got.want)
            assert(!/[<>]/u.test(c.text), 'the card draws no tag: ' + c.text)
            seen[`${kind} ${how}`] = { hooked: got.hooked, lines: got.lines, card: c.text }
          }
        }
      } finally {
        await command('ruby plain')
      }
      return seen
    })

    await check('hook-plain-text-regressions', async () => {
      // Text near the new rules that must come through as it is: `<` that is not a tag, a word in
      // angle brackets, a line of dots, a short reply.
      const seen = {}
      for (const line of [`「<ランク>は3<5だ。${fresh()}」`, `……${fresh()}。`, `「……${fresh()}……」`]) {
        const got = await hookedLines('say ' + line)
        assert(got.want.startsWith(line), JSON.stringify(got))
        clean(got)
        await shown(got.want)
        seen[line] = got.lines
      }
      await focusGame()
      await command('say 「はい」')
      await shown((await truth()).dialogue)
      return seen
    })

    await check('hook-nvl-page', async () => {
      // #331: a novel that fills the screen a sentence a click (Mahoyo). Auto align puts the card on
      // the sentence just added: one starting partway along a row, one running on into the next
      // row, a short 「はい」 between two others, and one with furigana in Mahoyo's tags.
      const s1 = freshLine(),
        s2 = freshLine().replace('きょうは', 'あしたは'),
        s3 = '「はい」',
        s4 = `少女は{魔法使/まほうつか}いの${fresh()}を見上げた。`
      const seen = []
      try {
        for (const [kind, page] of [
          ['first', [s1]],
          ['mid-row, wrapping', [s1, s2]],
          ['short, mid-row', [s1, s2, s3]],
          ['ruby tags', [s1, s2, s3, s4]]
        ]) {
          if (kind === 'ruby tags') await command('ruby tag')
          await focusGame()
          await command('nvl ' + page.join('|'))
          const t = await truth()
          await settled(t.dialogue)
          await sleep(2500)
          const c = await settled(t.dialogue)
          const rows = (await cardRows()).filter((r) => r.text.trim())
          const want = []
          for (const g of t.current) if (!want.some((w) => w.row === g.row)) want.push(g)
          seen.push({
            kind,
            dialogue: t.dialogue,
            rows: rows.map((r) => r.text),
            dx: rows.map((r, i) => (r.x === null || !want[i] ? null : Math.round(r.x - want[i].x))),
            dy: rows.map((r, i) => (r.y === null || !want[i] ? null : Math.round(r.y - want[i].y))),
            font: c.font / 28
          })
        }
      } finally {
        await command('ruby plain')
        await command('advance')
      }
      for (const s of seen) {
        assert(!/[<>]/u.test(s.rows.join('')), `${s.kind}: the card draws no tag: ${JSON.stringify(s)}`)
        assert(
          s.dx.length > 0 && s.dx.every((dx) => dx !== null && Math.abs(dx) <= 8 * scale),
          `${s.kind}: each row of the card starts where the sentence's does: ${JSON.stringify(seen)}`
        )
      }
      return seen
    })

    await check('hook-card-drag-takes-over', async () => {
      await focusGame()
      await say()
      const before = await settled((await truth()).dialogue)
      const from = { x: Math.round(before.bar.x - 60), y: Math.round(before.bar.y) }
      // Over the game, the card takes the mouse only with the lookup key held (click-through, on by
      // default): a plain press on its bar goes to the game, as it should.
      desktop('key', 16, 'down')
      const trail = []
      try {
        desktop('mouse', from.x, from.y)
        await sleep(200)
        desktop('mouse', from.x, from.y, 'down')
        await sleep(120)
        for (let i = 1; i <= 8; i++) {
          desktop('mouse', from.x - i * 20, from.y - i * 12)
          await sleep(35)
          const c = await card()
          trail.push([Math.round(c.x - before.x), Math.round(c.y - before.y)])
        }
        desktop('mouse', from.x - 160, from.y - 96, 'up')
      } finally {
        desktop('key', 16, 'up')
      }
      await sleep(600)
      const after = await card()
      const g = await game()
      for (const [i, [dx, dy]] of trail.entries())
        assert(
          Math.abs(dx + (i + 1) * 20) <= 3 && Math.abs(dy + (i + 1) * 12) <= 3,
          'the card follows the pointer: ' + JSON.stringify(trail)
        )
      assert(
        Math.abs(after.x - before.x + 160) <= 3 && Math.abs(after.y - before.y + 96) <= 3,
        'and stays where it was let go'
      )
      assert(g.autoAlign === false && g.box, 'dragging turns Auto align off and keeps the place')
      // A new line keeps the reader's place.
      await focusGame()
      await say()
      const next = await shown((await truth()).dialogue)
      assert(
        Math.abs(next.x - after.x) <= 2 * scale && Math.abs(next.y - after.y) <= 2 * scale,
        'the next line stays there'
      )
      return { trail, box: g.box }
    })

    await check('hook-card-text-size-and-menu', async () => {
      const before = await card()
      await press(before.larger)
      const larger = await until(async () => {
        const c = await card()
        return c.font > before.font * 1.05 ? c : false
      }, 4000)
      await press(larger.smaller)
      const back = await until(async () => {
        const c = await card()
        return Math.abs(c.font - before.font) < 1 ? c : false
      }, 4000)
      await press(back.more)
      const open = await until(async () => {
        const c = await card()
        return c.menu ? c : false
      }, 4000)
      await press(open.menu.find((o) => o.value === 0.7))
      const g = await until(async () => {
        const g = await game()
        return g.opacity === 0.7 ? g : false
      }, 4000)
      const opacity = await overlay.eval(`getComputedStyle(document.querySelector('.hook-card'),'::before').opacity`)
      assert(Math.abs(Number(opacity) - 0.7) < 0.01, "the card's background fades, not its text")
      return { font: [before.font, larger.font, back.font], opacity: g.opacity }
    })

    await check('hook-auto-align-back-on', async () => {
      // Back on from the panel, it forgets the reader's size and aligns again. The reader's size is
      // made plainly bigger than the game's first, so taking the game's again shows.
      const reader = await game()
      await setGame({ ...reader, text: (reader.text ?? 0.035) * 1.4 })
      const p = await page('panel.html')
      try {
        let seen = null
        await until(async () => {
          seen = await p.eval(
            `(()=>{const b=document.querySelector('button[aria-label="Auto align"]');return b?{checked:b.getAttribute('aria-checked'),disabled:b.disabled}:null})()`
          )
          return seen?.checked === 'false'
        }, 4000).catch(async (error) => {
          throw Error(`${error.message}: the switch ${JSON.stringify(seen)}, the game ${JSON.stringify(await game())}`)
        })
        await click(p, 'button[aria-label="Auto align"]')
      } finally {
        p.close()
      }
      // On is the default, so turning it back on takes away the game's own setting (`withSetting`):
      // it follows the default again rather than storing `true`.
      await until(async () => (await game()).autoAlign !== false, 4000)
      await focusGame()
      await say()
      const t = await truth()
      await until(async () => (await game()).ocrBox, 20000)
      await sleep(800)
      const c = await card()
      const first = t.lines.find((l) => l.text.length > 3 && t.dialogue.startsWith(l.text))
      assert(
        Math.abs(c.font / first.size - 1) <= 0.1,
        `the game's text size again, not the reader's (${c.font} vs ${first.size})`
      )
      assert(
        Math.abs(c.x - first.x) <= 8 * scale && Math.abs(c.emTop - first.y) <= 8 * scale,
        "and lines up with the game's text again"
      )
      return { x: c.x - first.x, y: c.emTop - first.y, font: c.font / first.size }
    })

    // A pad button pressed and let go, as native reports the controller (src-tauri/src/gamepad.rs).
    const navEvent = (pressed, released, held) =>
      overlay.eval(
        `window.__TAURI__.event.emit('controller-nav',${JSON.stringify({ pressed, released, held, stick: { x: 0, y: 0 }, rstick: { x: 0, y: 0 } })})`
      )
    const nav = async (buttons) => {
      await navEvent(buttons, [], buttons)
      await sleep(80)
      await navEvent([], buttons, [])
    }
    let menuSeen = null
    const readAlong = async () => {
      await focusGame()
      // Out of the way: the menu's wedges follow the mouse, and a pad reader's is wherever it was.
      desktop('mouse', 2, 2)
      await sleep(150)
      await invoke(overlay, 'trigger_action', { name: 'openControllerMenu' })
      await until(() => overlay.eval(`Boolean(document.querySelector('#controller .cm-ring'))`), 4000).catch(() => null)
      await sleep(400)
      // What the menu offers and has selected, for a failure to say.
      menuSeen = await overlay.eval(
        `[...document.querySelectorAll("#controller .cm-item")].map((e) => (e.classList.contains("cm-selected") ? "*" : "") + e.textContent.trim())`
      )
      await nav([0]) // A: Read along, where the menu starts when the line is in
    }
    const leave = async () => {
      await nav([1]) // B
      await sleep(500)
      await nav([1])
      await sleep(500)
    }

    await check('hook-read-along', async () => {
      // Read along as the pop-up style, over the text (Settings → Overlay → Game Mode).
      const view = (await invoke(overlay, 'settings_get', { key: 'gameModeSettings' })) ?? {}
      await invoke(overlay, 'settings_set', { key: 'gameModeSettings', value: { ...view, dictionaryView: 'popup' } })
      await focusGame()
      await say()
      const t = await truth()
      await shown(t.dialogue)
      await readAlong()
      // Stepping through the card's words: the lit word is on the card, which stays up although the
      // game no longer has the focus.
      let miss = null
      const lit = await until(async () => {
        const v = await overlay.eval(
          `(()=>{const w=document.querySelector('#controller .cm-word');const c=document.querySelector('.hook-card');if(!w||!c||c.hidden)return {miss:{word:Boolean(w),card:c?!c.hidden:null,controller:document.querySelector('#controller')?.innerText.slice(0,80)}};const a=w.getBoundingClientRect(),b=c.querySelector('.hook-card-text').getBoundingClientRect();return a.left>=b.left-4&&a.right<=b.right+4&&a.top>=b.top-4&&a.bottom<=b.bottom+4?{word:a.toJSON(),card:b.toJSON()}:{miss:{word:a.toJSON(),card:b.toJSON()}}})()`
        )
        if (!v?.miss) return v
        miss = { ...v.miss, foreground: JSON.parse(desktop('windows')).find((w) => w.foreground)?.title }
        return false
      }, 8000).catch((error) => {
        throw Error(`no lit word on the card: ${JSON.stringify(miss)}, menu ${JSON.stringify(menuSeen)} (${error})`)
      })
      await leave()
      return lit
    })

    await check('hook-read-along-full-screen', async () => {
      const before = (await invoke(overlay, 'settings_get', { key: 'gameModeSettings' })) ?? {}
      await invoke(overlay, 'settings_set', {
        key: 'gameModeSettings',
        value: { ...before, dictionaryView: 'fullscreen' }
      })
      await sleep(300)
      try {
        const t = await truth()
        await readAlong()
        const text = await until(
          () =>
            overlay.eval(
              `(()=>{const e=document.querySelector('.gd-root');return e?[...e.querySelectorAll('.gd-line')].map(x=>x.textContent).join(''):null})()`
            ),
          8000
        )
        assert(compact(text) === compact(t.dialogue), 'the hooked line across the top: ' + text)
        await leave()
        return text
      } finally {
        await invoke(overlay, 'settings_set', { key: 'gameModeSettings', value: before })
      }
    })
  } finally {
    await invoke(overlay, 'settings_set', { key: 'overlayStyle', value: style })
  }
  await evidence('hook')
  return picked
}
/** The custom Agent script the hook-agent scenario installs: the fake game's own TextOutW calls. */
const AGENT_SCRIPT = `// ==UserScript==
// @name     Kimochi E2E fake game
// @exe      Desktop-x64.exe
// @exe      Desktop-x86.exe
// ==/UserScript==
let last = ''
let rows = []
const gdi = Process.getModuleByName('gdi32.dll')
Interceptor.attach(gdi.getExportByName('TextOutW'), {
  onEnter(args) {
    const text = args[3].readUtf16String(args[4].toInt32())
    if (rows.length === 0) setTimeout(send, 60)
    if (!rows.includes(text)) rows.push(text)
  }
})
// The rows of one frame are one line, as the game shows it.
function send() {
  const line = rows.join('')
  rows = []
  if (line === last) return
  last = line
  trans.send(line)
}
`
/**
 * Yomitan API lookups on a line an Agent script hooked (#487), against a stand-in for the API
 * (scripts/e2e-kde/mock-yomitan.mjs): with the lookup key over a word of the card, with the card
 * transparent, on the next line, and on hover alone; then outside Hook mode, on the OCR'd text.
 */
async function hookAgentScenario() {
  const main = await page('panel.html')
  const { roaming } = await verifyIsolation(main).finally(() => main.close())
  const folder = path.join(roaming, 'agent-scripts')
  const file = path.join(folder, 'kimochi-e2e.js')
  const mock = spawn(
    process.execPath,
    [fileURLToPath(new URL('../e2e-kde/mock-yomitan.mjs', import.meta.url)), '--port', '19733'],
    { windowsHide: true, stdio: 'ignore' }
  )
  const keys = [
    'yomitanSettings',
    'textHookerCustomScripts',
    'textHookerGames',
    'overlayStyle',
    'overlayLookupKey',
    'overlayHoverLookup'
  ]
  const before = {}
  for (const key of keys) before[key] = await invoke(overlay, 'settings_get', { key })
  const set = async (key, value) => {
    await invoke(overlay, 'settings_set', { key, value })
    await sleep(400)
  }
  /** What Settings does after saving another dictionary engine: the overlay's page loads again with it. */
  const applyEngine = async () => {
    await overlay.eval(`void window.__TAURI__.core.invoke('dictionary_engine_apply', {}).catch(() => {})`)
    await sleep(1500)
  }
  /** The API pop-up's window while it is up: its place, and the text it shows. */
  const popup = async () => {
    const w = JSON.parse(desktop('windows')).find((w) => w.pid === app && w.visible && w.title === 'Dictionary')
    if (!w) return null
    // Each level of nested pop-ups is a page at the same address, a spare one idling on "Looking up".
    for (const target of await targets()) {
      if (!target.url.includes('reader-popup.html')) continue
      const p = await page(target.id)
      try {
        const [label, text] = await p.eval(
          '[window.__TAURI_INTERNALS__.metadata.currentWindow.label, document.body.innerText]'
        )
        if (label === 'reader-popup') return text.trim() ? { rect: w.rect, text: text.slice(0, 200) } : null
      } finally {
        p.close()
      }
    }
    return null
  }
  /** The middle of the first glyph of `selector`'s text from character `at`, in physical pixels. */
  const glyph = (selector, at) =>
    overlay.eval(
      `(()=>{const root=document.querySelector(${JSON.stringify(selector)});if(!root||root.closest('[hidden]'))return null;const w=document.createTreeWalker(root,NodeFilter.SHOW_TEXT);let n,i=${at};while((n=w.nextNode())){if(i<n.data.length){const r=document.createRange();r.setStart(n,i);r.setEnd(n,i+1);const b=r.getBoundingClientRect();return {c:n.data[i],x:Math.round((screenX*${SCREEN_SCALE}+b.x+b.width/2)*devicePixelRatio),y:Math.round((screenY*${SCREEN_SCALE}+b.y+b.height/2)*devicePixelRatio)}}i-=n.data.length}return null})()`
    )
  const away = async () => {
    const t = await truth()
    desktop('key', 16, 'up')
    desktop('mouse', t.client.x + 300, t.client.y + 220)
    await sleep(200)
    desktop('mouse', t.client.x + 300, t.client.y + 220, 'click')
    await until(async () => !(await popup()), 5000)
  }
  /** Points at a glyph as a hand does (`shift`: with the lookup key), and waits for the pop-up. */
  const lookUp = async (selector, { shift = true, at = 4 } = {}) => {
    const g = await until(() => glyph(selector, at), 10000)
    await overlay.eval(
      `(()=>{if(!window.__e2eMoves)addEventListener('pointermove',e=>window.__e2eMoves.push({x:e.clientX,y:e.clientY,shift:e.shiftKey,real:e.isTrusted}),true);window.__e2eMoves=[]})()`
    )
    if (shift) desktop('key', 16, 'down')
    try {
      for (const dx of [-14, -8, -3, 0]) {
        desktop('mouse', g.x + dx, g.y)
        await sleep(80)
      }
      const shown = await until(popup, 6000).catch(async () => {
        // Whether the pointer, the text under it or the API is what was missing.
        const seen = await overlay.eval(
          `(()=>{const m=window.__e2eMoves??[];const l=m.at(-1);const c=l&&document.caretRangeFromPoint(l.x,l.y);return {moves:m.length,keyed:m.filter(e=>e.shift).length,last:l,under:l&&document.elementsFromPoint(l.x,l.y).slice(0,4).map(e=>e.className||e.id||e.tagName),caret:c&&{text:c.startContainer.data,offset:c.startOffset,in:c.startContainer.parentElement?.closest('.hook-card-text,[data-ocr-word-box]')?.className}}})()`
        )
        const asked = await (await fetch('http://127.0.0.1:19733/requests')).json().catch(String)
        throw Error(`no pop-up over ${JSON.stringify(g)}: ${JSON.stringify({ seen, asked: asked.slice(-4) })}`)
      })
      const selected = await overlay.eval('String(getSelection())')
      // Auto align goes on reading the screen under it: the pop-up stays while the word is read.
      await sleep(3000)
      const read = await popup()
      assert(read, 'the pop-up stays open over the word')
      assert(!read.text.startsWith('Looking up'), 'the definition loaded: ' + read.text)
      return { glyph: g, selected, ...shown, text: read.text }
    } finally {
      if (shift) desktop('key', 16, 'up')
    }
  }
  const cardShows = async (line) => {
    const now = () =>
      overlay.eval(
        `(()=>{const c=document.querySelector('.hook-card');return c&&{hidden:c.hidden,text:c.querySelector('.hook-card-text').textContent}})()`
      )
    await until(async () => {
      const c = await now()
      return c && !c.hidden && c.text === line
    }, 15000).catch(async () => {
      throw Error(`the card shows ${JSON.stringify(await now())}, not ${JSON.stringify(line)}`)
    })
  }
  const sayOnCard = async () => {
    await focusGame()
    const first = freshLine()
    await command('say ' + first)
    // The game draws a second row of its own under it.
    const line = await until(async () => {
      const { dialogue } = await truth()
      return dialogue?.startsWith(first) && dialogue
    }, 5000)
    await cardShows(line)
    // Auto align places a new line within a second or so; it moves little after that.
    await sleep(2500)
    return line
  }
  const word = '.hook-card-text'
  try {
    await mkdir(folder, { recursive: true })
    await writeFile(file, AGENT_SCRIPT)
    await set('textHookerCustomScripts', true)
    await set('overlayLookupKey', 'shift')
    await set('overlayHoverLookup', false)
    const apiSettings = {
      ...before.yomitanSettings,
      popupType: 'custom-api',
      customApiUrl: 'http://127.0.0.1:19733',
      prefetchScreen: false
    }
    await set('yomitanSettings', apiSettings)
    const look = (hookAppearance) => set('overlayStyle', { ...before.overlayStyle, hookAppearance })
    await look('app')
    const switched = Date.now()
    await applyEngine()
    await until(async () => {
      const logs = (await state().catch(() => null))?.logs ?? []
      return logs.some((l) => l.check === 'dictionary-api-ready' && l.at >= switched)
    }, 20000)
    await sleep(1000)
    await pickHook()
    await check('agent-script-hooks', async () => {
      const { pid } = await truth()
      const status = await until(async () => {
        const s = await hookStatus()
        if (!s.pids?.includes(pid)) return false
        assert.notEqual(s.phase, 'failed', s.detail)
        return s.phase === 'hooked' ? s : false
      }, 120000)
      assert.equal(status.engine?.id, 'agent', 'the custom Agent script hooked the game, not another engine')
      return { engine: status.engine, agent: status.agent }
    })
    await check('agent-api-lookup-on-card', async () => {
      const line = await sayOnCard()
      const shown = await lookUp(word)
      assert(line.includes(shown.selected) && shown.selected, 'the word looked up is on the hooked line')
      await away()
      return shown
    })
    await check('agent-api-lookup-on-next-line', async () => {
      await sayOnCard()
      const shown = await lookUp(word, { at: 8 })
      await away()
      return shown
    })
    await check('agent-api-lookup-on-transparent-card', async () => {
      await look('transparent')
      await sayOnCard()
      const shown = await lookUp(word)
      await away()
      await look('app')
      return shown
    })
    await check('agent-api-lookup-on-hover', async () => {
      await set('overlayHoverLookup', true)
      await sayOnCard()
      const shown = await lookUp(word, { shift: false })
      await set('overlayHoverLookup', false)
      await away()
      return shown
    })
    await check('agent-api-prefetch-on-card', async () => {
      const api = (prefetchScreen) => set('yomitanSettings', { ...apiSettings, prefetchScreen })
      await api(true)
      try {
        const line = await sayOnCard()
        // The pointer is off the card: only Pre-fetch lookups parses the whole line.
        return await until(async () => {
          const asked = await (await fetch('http://127.0.0.1:19733/requests')).json()
          return asked.find((request) => request.url === '/tokenize' && request.text === line)
        }, 10000)
      } finally {
        await api(false)
      }
    })
    await check('api-lookup-outside-hook-mode', async () => {
      await chooseSource()
      await scan()
      await sleep(800)
      const shown = await lookUp('.ocr-word .ocr-word-current', { at: 0 })
      await away()
      return shown
    })
  } finally {
    await evidence('hook-agent').catch(() => {})
    for (const key of keys) await invoke(overlay, 'settings_set', { key, value: before[key] ?? null }).catch(() => {})
    await applyEngine().catch(() => {})
    await rm(file, { force: true })
    mock.kill()
  }
}
async function evidence(name) {
  const s = await state()
  await writeFile(path.join(out, name + '-state.json'), JSON.stringify(s, null, 2))
  await writeFile(path.join(out, name + '-dom.json'), JSON.stringify(await rendered(), null, 2))
  await writeFile(path.join(out, name + '-truth.json'), JSON.stringify(await truth(), null, 2))
  await writeFile(path.join(out, name + '-windows.json'), desktop('windows'))
}
try {
  await check('app-ready-and-isolated', async () => {
    try {
      overlay = await page('overlay.html')
    } catch {
      const log = await open(path.join(out, 'app.log'), 'w')
      const child = spawn(
        process.env.KIMOCHI_E2E_EXE ||
          (() => {
            throw Error('Set KIMOCHI_E2E_EXE to an identifier-isolated debug build')
          })(),
        [],
        {
          detached: true,
          windowsHide: true,
          stdio: ['ignore', log.fd, log.fd],
          env: {
            ...process.env,
            WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
              '--remote-debugging-port=19333' + (process.env.KIMOCHI_E2E_DISABLE_GPU ? ' --disable-gpu' : '')
          }
        }
      )
      child.unref()
      await log.close()
      await until(async () => {
        try {
          overlay = await page('overlay.html')
          return true
        } catch {
          return false
        }
      })
    }
    let main = await page('panel.html')
    let paths
    try {
      paths = await verifyIsolation(main)
    } finally {
      main.close()
    }
    const caps = await invoke(overlay, 'platform_capabilities')
    if (scenario === 'hover') {
      const engine = await invoke(overlay, 'dictionary_engine_effective')
      assert.equal(
        engine.effective,
        'tenten',
        'hover oracle requires downloaded, active 10ten; select it in Settings first'
      )
      const readiness = await until(async () => {
        const status = await invoke(overlay, 'dictionary_runtime_status', {
          engine: 'tenten'
        })
        return status.phase === 'starting' ? false : status
      }, 15000)
      assert(
        readiness.phase === 'ready' && readiness.lookups === true,
        `10ten dictionary data must finish loading before hover tests: ${readiness.message}`
      )
    }
    app = caps.ownPids[0]
    assert(app)
    return {
      pid: app,
      paths,
      observer: caps.observer,
      engines: caps.ocrEngines,
      displays: await invoke(overlay, 'displays')
    }
  })
  await check('game-ready', async () => {
    let g = JSON.parse(desktop('windows')).find((w) => w.title.includes('E2E Fake'))
    // The hook scenario needs the hookable game of the chosen bitness, drawing its dialogue as it
    // does at first (one left setting it in cells, `cells game`, has a text hooker see its glyph
    // paths too); any other copy goes.
    if (g && hooks) {
      const t = await truth().catch(() => null)
      if (!t?.hookable || t.bits !== (hookBits === 'x86' ? 32 : 64) || t.cells === 'game') {
        await command('close')
        await until(async () => !JSON.parse(desktop('windows')).some((w) => w.hwnd === g.hwnd), 10000)
        g = null
      }
    }
    if (!g) {
      const [exe, extra] = hooks ? [`Desktop-${hookBits}.exe`, ['', 'hookable']] : ['Desktop.exe', []]
      spawn(path.join(root, exe), ['game', path.join(root, 'game'), ...extra], {
        detached: true,
        windowsHide: true,
        stdio: 'ignore'
      }).unref()
      g = await until(
        async () => JSON.parse(desktop('windows')).find((w) => w.title.includes('E2E Fake')),
        // An emulated x86 .NET game starts slowly on ARM64.
        30000
      )
    }
    desktop('show', g.hwnd, g.iconic ? 9 : 5)
    const ownedTruth = await until(async () => {
      try {
        const value = await truth()
        return value.hwnd === g.hwnd ? value : false
      } catch {
        return false
      }
    }, 3000)
    assert.equal(ownedTruth.hwnd, g.hwnd, 'fake game belongs to this run directory; close other fake games first')
    await command('windowed')
    return await truth()
  })
  if (magpie) await check('magpie-scaling', startMagpie)
  // A Magpie run leaves the game scaled; every other mode reads the game unscaled.
  else if (process.env.KIMOCHI_E2E_MAGPIE && magpieSession())
    await check('magpie-stopped', async () => {
      const t = await gameTruth()
      desktop('focus', t.hwnd)
      desktop('chord', 18, 16, magpieSession().windowed ? 81 : 65)
      await until(async () => !magpieSession(), 5000)
      return true
    })
  if (scenario === 'hook') await hookScenario()
  else if (scenario === 'hook-agent') await hookAgentScenario()
  else await check('pick-source-in-real-ui', chooseSource)
  if (magpie)
    await check('magpie-followed', async () => {
      const p = await page('panel.html')
      try {
        const window = await until(async () => {
          const w = await invoke(p, 'source_window_state')
          return w?.scaled === (mode === 'magpie') && w
        }, 5000)
        return window
      } finally {
        p.close()
      }
    })
  if (scenario === 'scan' || scenario === 'hover' || scenario === 'auto' || scenario === 'windows') {
    await check('manual-scan', scan)
    await focusGame()
    await sleep(300)
    await check('overlay-lines', async () => {
      const d = await rendered()
      assert(d.words.length > 2)
      return {
        words: d.words.length,
        text: d.words.map((w) => w.text).join('|')
      }
    })
    const measureAlignment = async (filename = 'alignment.json') => {
      // A scan with Auto OCR on starts the overlay over (force rescan): wait for the words.
      await until(async () => (await rendered()).words.length > 2, 30000)
      const chars = await overlay.eval(
        `(()=>{const out=[];for(const root of document.querySelectorAll('.ocr-word-current')){const walker=document.createTreeWalker(root,NodeFilter.SHOW_TEXT);let node;while(node=walker.nextNode()){let offset=0;for(const c of node.textContent){const r=document.createRange();r.setStart(node,offset);offset+=c.length;r.setEnd(node,offset);const b=r.getBoundingClientRect();const font=parseFloat(getComputedStyle(node.parentElement).fontSize);if(b.width&&b.height)out.push({c,cx:(screenX*${SCREEN_SCALE}+b.x+b.width/2)*devicePixelRatio,cy:(screenY*${SCREEN_SCALE}+b.y+b.height/2)*devicePixelRatio,fontSize:font*devicePixelRatio});}}}return out})()`
      )
      const t = await truth()
      const metrics = alignmentMetrics(t, chars)
      const lines = t.lines.map((line) => {
        const m = alignmentMetrics({ lines: [line] }, chars)
        return {
          text: line.text,
          ...m,
          alongMeanPixels: m.alongMean * line.size,
          acrossMeanPixels: m.acrossMean * line.size
        }
      })
      await writeFile(path.join(out, filename), JSON.stringify({ metrics, lines, chars }, null, 2))
      assert(metrics.coverage > 0.5, 'at least half truth glyphs render')
      assert(metrics.alongMean < 0.5 && metrics.acrossMean < 0.5, 'mean cell center error below half glyph')
      return { metrics, lines }
    }
    await check('alignment-physical-pixels', () => measureAlignment())
    await evidence('scan')
    if (scenario === 'hover') {
      const d = await rendered()
      const w =
        d.words.find((w) => w.text.includes('回想')) ||
        d.words.find((w) => w.text.includes('猫')) ||
        d.words.find((w) => /日本/.test(w.text))
      assert(w, 'lookup candidate')
      const popupState = () =>
        overlay.eval(
          `(()=>{const h=document.querySelector('#tenten-ja-window'),k=h?.shadowRoot?.querySelector('.container:not(.hidden)'),e=k?.querySelector('.window');if(!e)return null;const r=e.getBoundingClientRect();return {text:e.innerText,html:h.shadowRoot.innerHTML,rect:r.toJSON(),ghost:k.classList.contains('ghost'),x:screenX*${SCREEN_SCALE},y:screenY*${SCREEN_SCALE},dpr:devicePixelRatio,viewport:{width:innerWidth,height:innerHeight}}})()`
        )
      const popup = await check('hover-opens-dictionary', async () => {
        desktop('key', 16, 'down')
        const wx = Math.round((d.x + w.rect.x + Math.min(12, w.rect.width / 2)) * d.dpr)
        const wy = Math.round((d.y + w.rect.y + w.rect.height / 2) * d.dpr)
        // A hand arrives in more than one step. Landing on the word in one jump from far away
        // opened 10ten only one time in four on the Arcade PC (the replayed and the real move
        // then reach it within the same instant); a short second move, which a real approach
        // ends with anyway, opened it every time.
        desktop('mouse', wx - 2, wy - 1)
        await sleep(120)
        desktop('mouse', wx, wy)
        const pop = await until(popupState, 5000)
        assert(
          pop.text.includes('回想') || pop.text.includes('猫') || pop.text.includes('日本'),
          'lookup matches hovered text'
        )
        assert(pop.x + pop.rect.x >= 0 && pop.y + pop.rect.y >= 0) // CSS pixels: on screen
        assert(
          pop.rect.right <= pop.viewport.width && pop.rect.bottom <= pop.viewport.height,
          'popup fits the overlay viewport'
        )
        return { lookupWord: w.text, ...pop }
      })
      await evidence('hover')
      await check('enter-popup-keeps-it-open', async () => {
        // 10ten opens its pop-up as a "ghost": no pointer events, so a pointer moving into it
        // falls through to the page and the lookup under it clears. It becomes hoverable 400 ms
        // later, or, with hold-to-show keys set, when the key is released. Release Shift (the
        // leave check below does not need it held) and wait for the interactive pop-up, as a
        // reader does, before moving in.
        desktop('key', 16, 'up')
        await until(async () => {
          const p = await popupState()
          return p && !p.ghost
        }, 3000)
        desktop(
          'mouse',
          Math.round((popup.x + popup.rect.x + 18) * popup.dpr),
          Math.round((popup.y + popup.rect.y + 8) * popup.dpr)
        )
        await sleep(80)
        desktop(
          'mouse',
          Math.round((popup.x + popup.rect.x + popup.rect.width / 2) * popup.dpr),
          Math.round((popup.y + popup.rect.y + popup.rect.height / 2) * popup.dpr)
        )
        await sleep(600)
        assert(await popupState())
        return true
      })
      await check('leave-clears-popup', async () => {
        // Shift is already up. Clear of the pop-up and the word, wherever they are at this scale.
        desktop(
          'mouse',
          Math.round((popup.x + popup.rect.right) * popup.dpr + 200),
          Math.round((popup.y + popup.rect.top) * popup.dpr)
        )
        await until(async () => !(await popupState()), 5000)
        return true
      })
    }
    if (scenario === 'auto' || scenario === 'windows') {
      await activateMain()
      let p = await page('panel.html')
      await click(p, 'button[aria-label="Auto OCR"]')
      p.close()
      await until(async () => (await state()).autoOcrEnabled)
      await focusGame()
      await check('auto-text-change', async () => {
        const before = (await state()).scan?.id
        desktop('chord', 32)
        await sleep(150)
        const expected = (await truth()).lines
          .find((l) => l.text.startsWith('今日') || l.text.startsWith('明日'))
          .text.slice(0, 2)
        await until(async () => {
          let s = await state()
          return s.scan?.id !== before && s.scan?.ocr.fullText.includes(expected)
        }, 30000)
        return { expected }
      })
      await evidence('auto')
      if (scenario === 'windows') {
        await check('move-and-resize', async () => {
          await command('move 190 130 1127 809')
          await sleep(1000)
          let s = await state()
          return {
            sourceWindow: await invoke(overlay, 'source_window_state'),
            origin: s.origin,
            truth: await truth()
          }
        })
        await check('fresh-alignment-after-move', async () => {
          await scan()
          await sleep(300)
          return measureAlignment('moved-alignment.json')
        })
        await evidence('moved')
        await check('minimize-waits', async () => {
          await command('minimize')
          await sleep(Number(process.env.KIMOCHI_E2E_HIDDEN_MS || 4500))
          let s = await state()
          assert(s.autoOcrEnabled, 'Auto OCR stays enabled')
          assert(!/suspended/i.test(s.status), 'scanner has not silently suspended')
          assert(
            !s.logs.some((log) => log.reason === 'suspended' || log.state === 'suspended'),
            'no suspension in recent scanner logs'
          )
          return { enabled: s.autoOcrEnabled, status: s.status }
        })
        await evidence('minimized')
        await check('restore-resumes', async () => {
          await command('restore')
          await focusGame()
          const old = (await state()).scan?.id
          await command('advance')
          await until(async () => (await state()).scan?.id !== old, 30000)
          return true
        })
        await evidence('restored')
        // The closed window is let go; Auto OCR stays on for the next source (#427).
        await check('close-clears-source', async () => {
          await command('close')
          await until(async () => !(await state()).source, 10000)
          assert((await state()).autoOcrEnabled, 'Auto OCR stays enabled')
          return true
        })
      }
    }
  } else if (scenario === 'cursor') {
    // "Keep the mouse cursor visible in games" (src-tauri/src/game_cursor.rs, voicehook/cursor).
    // The game hides the cursor with .NET's Cursor.Hide: ShowCursor through P/Invoke, looked up
    // at run time, which no import slot sees, so this is the hook's fallback path.
    const t = await truth()
    const middle = [t.client.x + Math.round(t.client.width / 2), t.client.y + Math.round(t.client.height / 2)]
    const look = async () => {
      desktop('mouse', middle[0] + 8, middle[1])
      await sleep(60)
      desktop('mouse', ...middle)
      await sleep(500)
      return JSON.parse(desktop('cursorinfo')).showing
    }
    const status = () => invoke(overlay, 'game_cursor_status')
    try {
      await focusGame()
      await check('game-hides-the-cursor', async () => {
        await command('hidecursor')
        assert.equal(await look(), false, 'the game hid the cursor')
        return true
      })
      await check('kept-visible-when-on', async () => {
        await invoke(overlay, 'settings_set', { key: 'showGameCursor', value: true })
        const s = await until(async () => {
          const s = await status()
          return (s.active !== null || s.error !== null) && s
        }, 10000)
        assert.equal(s.error, null, 'the cursor hook was loaded')
        await until(look, 5000)
        return s
      })
      // Kept only while the pointer moves (and for 3 s after): resting, the game's hide stands,
      // and the next movement brings the cursor back.
      await check('game-hides-it-at-rest', async () => {
        await sleep(4200)
        assert.equal(JSON.parse(desktop('cursorinfo')).showing, false, 'hidden again with the pointer resting')
        assert.equal(await look(), true, 'visible again when the pointer moves')
        return true
      })
      await check('hidden-again-when-off', async () => {
        await invoke(overlay, 'settings_set', { key: 'showGameCursor', value: false })
        await until(async () => (await status()).active === null, 5000)
        await until(async () => !(await look()), 5000)
        return true
      })
    } finally {
      await invoke(overlay, 'settings_set', { key: 'showGameCursor', value: false }).catch(() => {})
      await command('showcursor')
    }
  } else if (scenario === 'focus') {
    // A hover leaves the game in front: keys after a lookup reach it, and a game that
    // reads the keyboard while it believes it is active is told when the reader leaves (#27).
    await check('manual-scan', scan)
    await command('skip active')
    const d = await rendered()
    const w = d.words.find((w) => /今日|明日|青い/.test(w.text)) ?? d.words[0]
    const t = await truth()
    // Clear of the words and of the pop-up, which takes the foreground while the pointer is on it (#488).
    const empty = [t.client.x + 600, t.client.y + 40]
    const game = () => JSON.parse(desktop('windows')).find((x) => x.hwnd === t.hwnd)
    await check('hover-keeps-game-in-front', async () => {
      await focusGame()
      desktop('key', 16, 'down')
      desktop(
        'mouse',
        Math.round((d.x + w.rect.x + w.rect.width / 3) * d.dpr),
        Math.round((d.y + w.rect.y + w.rect.height / 2) * d.dpr)
      )
      await sleep(900)
      const during = game().foreground
      desktop('key', 16, 'up')
      desktop('mouse', ...empty)
      await sleep(1200)
      assert(game().foreground, 'game is in front after the hover')
      return { word: w.text, inFrontDuringHover: during }
    })
    await check('keys-after-hover-reach-the-game', async () => {
      // With click-through the pop-up keeps the keys until a click away closes it.
      desktop('mouse', ...empty, 'click')
      await sleep(700)
      const before = (await truth()).page
      desktop('chord', 32)
      await sleep(500)
      assert.equal((await truth()).page, before + 1, 'Space advanced the game')
      return true
    })
    // The controller's lookup and menu take the foreground and hand it back as they close.
    const nav = (active) => invoke(overlay, 'controller_nav', { active })
    const front = () => JSON.parse(desktop('windows')).find((x) => x.foreground)
    const overlayWindow = () =>
      JSON.parse(desktop('windows')).find((x) => x.pid === app && x.title === 'Kimochi OCR Overlay')
    await check('controller-opened-over-the-overlay-returns-to-the-game', async () => {
      await focusGame()
      desktop('focus', overlayWindow().hwnd)
      await until(async () => front()?.hwnd === overlayWindow().hwnd, 2000)
      const { previousPid } = await nav(true)
      await sleep(300)
      await nav(false)
      await until(async () => front()?.hwnd === t.hwnd, 2500)
      return { previousPid }
    })
    await check('controller-hand-back-is-tried-again', async () => {
      await focusGame()
      await nav(true)
      await until(async () => front()?.hwnd === overlayWindow().hwnd, 2000)
      const { hwnd } = overlayWindow()
      await nav(false)
      // The overlay in front again at once, as when Windows refuses the change.
      desktop('focus', hwnd)
      await until(async () => front()?.hwnd === t.hwnd, 2500)
      return true
    })
    await check('controller-hand-back-leaves-kimochi-in-front', async () => {
      await focusGame()
      await nav(true)
      await sleep(300)
      await nav(false)
      await activateMain()
      await sleep(1500)
      assert.equal(front()?.title, 'Kimochi', 'the main window the reader opened stays in front')
      await focusGame()
      return true
    })
    const chatDir = path.join(root, 'chat')
    await check('keys-typed-into-another-app-do-not-reach-the-game', async () => {
      spawn(path.join(root, 'Desktop.exe'), ['game', chatDir, 'Kimochi E2E Chat'], {
        detached: true,
        windowsHide: true,
        stdio: 'ignore'
      }).unref()
      const chat = await until(async () => JSON.parse(desktop('windows')).find((x) => x.title === 'Kimochi E2E Chat'))
      desktop('move', chat.hwnd, t.client.x + t.client.width + 80, t.client.y, 700, 500)
      await sleep(300)
      desktop('mouse', t.client.x + t.client.width + 300, t.client.y + 250, 'click')
      await sleep(400)
      const before = await truth()
      desktop('key', 17, 'down')
      await sleep(700)
      desktop('key', 17, 'up')
      desktop('chord', 32)
      await sleep(400)
      const after = await truth()
      assert.equal(after.page, before.page, 'the game ignored Ctrl/Space typed into the chat window')
      return { gameBelievedActive: before.believesActive }
    })
    await writeFile(path.join(chatDir, 'command.txt'), 'close').catch(() => {})
    await command('skip off')
  } else if (scenario === 'scroll') {
    await check('manual-scan', scan)
    await popupScrollScenario()
  } else if (scenario === 'keys') {
    // What a game sees of Kimochi's shortcut (#16, #19).
    await check('manual-scan', scan)
    await command('skip focused')
    await focusGame()
    const input = path.join(root, 'game/input.jsonl')
    const lines = async () => (await readFile(input, 'utf8')).trim().split(/\r?\n/)
    const since = async (n) => (await lines()).slice(n).map((line) => JSON.parse(line))
    await check('bound-shortcut-key-down-never-reaches-the-game', async () => {
      const n = (await lines()).length
      const prior = (await state()).scan?.id
      desktop('chord', 16, 119)
      await until(async () => (await state()).scan?.id !== prior, 30000)
      const seen = await since(n)
      const keyDowns = seen.filter((e) => e.kind === 'message' && e.msg === 0x100).map((e) => e.wparam)
      assert(!keyDowns.includes(119), "F8's key-down is Kimochi's")
      return { keyDowns, keyUps: seen.filter((e) => e.kind === 'message' && e.msg === 0x101).map((e) => e.wparam) }
    })
    await check('a-ctrl-chord-would-skip-text', async () => {
      // Informational for #16: Ctrl+Shift+8 (unbound here) as a VN sees it.
      const before = (await truth()).page
      desktop('chord', 17, 16, 56)
      await sleep(700)
      return { pagesSkipped: (await truth()).page - before }
    })
    await command('skip off')
  } else if (scenario === 'alt') {
    await activateMain()
    await check('a-lone-alt-does-not-freeze-the-main-window', async () => {
      desktop('key', 18, 'down')
      desktop('key', 18, 'up')
      await sleep(400)
      const gui = JSON.parse(desktop('guiinfo'))
      const start = Date.now()
      await fetch('http://127.0.0.1:19333/json/version', { signal: AbortSignal.timeout(6000) }).catch(() => {})
      const devtoolsMs = Date.now() - start
      desktop('chord', 27)
      assert(!(gui.flags & 4), 'no menu loop after a lone Alt (GUI_INMENUMODE)')
      assert(devtoolsMs < 3000, 'WebView2 still answers')
      return { flags: gui.flags, devtoolsMs }
    })
  } else if (scenario === 'selfocr') {
    await check('manual-scan', scan)
    await check('a-display-scan-skips-kimochis-windows', async () => {
      const main = JSON.parse(desktop('windows')).find((w) => w.pid === app && w.title === 'Kimochi' && w.visible)
      assert(main, 'main window on screen')
      const d = await rendered()
      const over = d.words.filter((w) => {
        const x = (d.x + w.rect.x + w.rect.width / 2) * d.dpr
        const y = (d.y + w.rect.y + w.rect.height / 2) * d.dpr
        return (
          x >= main.rect.x &&
          x < main.rect.x + main.rect.width &&
          y >= main.rect.y &&
          y < main.rect.y + main.rect.height
        )
      })
      assert.equal(over.length, 0, "no overlay text drawn over Kimochi's own window")
      return { words: d.words.length, overMainWindow: over.length }
    })
  } else if (scenario === 'quickshot') {
    await activateMain()
    let p = await page('panel.html')
    try {
      await clearUiSource(p)
      await click(p, 'button[aria-label="Choose a source"]')
      await sleep(100)
      await click(p, '[role="menuitem"]', 'Quick Shot')
      await invoke(p, 'hotkeys_save', {
        hotkeys: {
          triggerScan: { accelerator: 'Shift+F8', enabled: true },
          openControllerMenu: { accelerator: 'Shift+F9', enabled: true }
        }
      })
    } finally {
      p.close()
    }
    const selecting = () => overlay.eval(`window.__kimochiOverlayState().regionSelecting`)
    await focusGame()
    await check('quickshot-open', async () => {
      desktop('chord', 16, 119)
      return until(selecting, 5000)
    })
    await check('quickshot-escape', async () => {
      desktop('chord', 27)
      await until(async () => !(await selecting()), 5000)
      return true
    })
    await evidence('quickshot-escape')
    await check('quickshot-second-press-closes', async () => {
      desktop('chord', 16, 119)
      await until(selecting, 5000)
      // Pressed again before a box is drawn, the shortcut closes the editor like Esc (0.3.0;
      // before that it was ignored, #25).
      desktop('chord', 16, 119)
      await until(async () => !(await selecting()), 5000)
      return true
    })
    await check('quickshot-draw-and-scan', async () => {
      const prior = (await state()).scan?.id
      await focusGame()
      const t = await truth()
      desktop('chord', 16, 119)
      await until(selecting, 5000)
      desktop('mouse', t.client.x + 25, t.client.y + t.client.height - 205, 'down')
      desktop('mouse', t.client.x + 650, t.client.y + t.client.height - 30)
      desktop('mouse', t.client.x + 650, t.client.y + t.client.height - 30, 'up')
      await sleep(250)
      desktop('chord', 13)
      await until(async () => !(await selecting()), 5000)
      const s = await until(async () => {
        const s = await state()
        return s.scan?.id !== prior && s.scan?.ocr.fullText ? s : false
      }, 30000)
      assert(/今日|明日|青/.test(s.scan.ocr.fullText))
      const expected = t.lines.filter((line) => !line.vertical && line.size === 28).map((line) => line.text)
      const compact = (text) => text.replace(/\s+/g, '')
      for (const line of expected)
        assert(compact(s.scan.ocr.fullText).includes(compact(line)), 'current selected dialogue is recognised')
      assert(
        !/Scanning|\blines\b|\bchars\b|Kimochi/i.test(s.scan.ocr.fullText),
        'selected game region contains no Kimochi UI'
      )
      return { text: s.scan.ocr.fullText, expected }
    })
    await evidence('quickshot-scanned')
  }
  result.pass = true
} catch (error) {
  result.pass = false
  result.error = String(error)
  try {
    await evidence('failure')
  } catch (e) {
    result.evidenceError = String(e)
  }
} finally {
  desktop('key', 16, 'up')
  overlay?.close()
  closeAll()
  desktopLease.close()
  result.ms = Date.now() - result.started
  await writeFile(path.join(out, 'result.json'), JSON.stringify(result, null, 2))
  console.log(
    JSON.stringify({
      scenario,
      source,
      mode,
      pass: result.pass,
      ms: result.ms,
      error: result.error,
      checks: result.checks.map((c) => ({
        name: c.name,
        pass: c.pass,
        ms: c.ms
      })),
      out
    })
  )
}
if (!result.pass) process.exitCode = 1
