/** Gaming Mode's pop-ups inside the page that asked for them (ui/popup-frames.ts, #513). */
import { test, beforeEach, afterEach } from 'node:test'
import assert from 'node:assert/strict'
import { transform } from 'esbuild'
import { readFile } from 'node:fs/promises'

const source = await readFile(new URL('../ui/popup-frames.ts', import.meta.url), 'utf8')
const { code } = await transform(source, { loader: 'ts', format: 'esm' })
const { installPopupFrames, POPUP_FRAME_CLASS } = await import(
  'data:text/javascript;base64,' + Buffer.from(code).toString('base64')
)

class FakeElement {
  constructor() {
    this.style = {}
    this.focused = 0
    this.contentDocument = { documentElement: {} }
    this.contentWindow = { focus: () => this.focused++ }
  }
  blur() {
    document.activeElement = null
  }
}

let frames, presses, send
beforeEach(async () => {
  frames = []
  presses = []
  globalThis.window = {}
  globalThis.Element = FakeElement
  globalThis.MutationObserver = class {
    observe() {}
  }
  globalThis.getComputedStyle = () => ({ colorScheme: 'dark' })
  globalThis.document = {
    activeElement: null,
    createElement: () => new FakeElement(),
    body: { append: (element) => frames.push(element) },
    addEventListener: (type, handler) => type === 'pointerdown' && presses.push(handler)
  }
})
afterEach(() => {
  for (const name of ['window', 'document', 'Element', 'MutationObserver', 'getComputedStyle']) delete globalThis[name]
})

const install = (options = {}) =>
  installPopupFrames({
    host: 'overlay',
    listen: async (_event, handler) => {
      send = (level, event, payload, host = 'overlay') => handler({ payload: { host, level, event, payload } })
    },
    ...options
  })
const PLACE = { x: 40, y: 60, width: 352, height: 582 }

test('a pop-up opens in a frame where native placed it, and what came before it loaded is not lost', async () => {
  await install()
  send(0, 'place', PLACE)
  send(0, 'popover:show', { kind: 'notebook' })
  send(0, 'show', { focus: true })
  assert.equal(frames.length, 1)
  const [frame] = frames
  assert.equal(frame.className, POPUP_FRAME_CLASS)
  assert.match(frame.src, /reader-popup\.html\?level=0$/)
  assert.deepEqual(
    [frame.style.left, frame.style.top, frame.style.width, frame.style.height],
    ['40px', '60px', '352px', '582px']
  )
  assert.equal(frame.style.visibility, 'visible')

  const heard = []
  window.__kimochiPopupFrames.ready(0, (event, payload) => heard.push([event, payload]))
  assert.deepEqual(heard, [['popover:show', { kind: 'notebook' }]])
  assert.equal(frame.focused, 1)
  assert.equal(frame.style.colorScheme, 'dark')

  send(0, 'popover:media', { lookupId: 1 })
  assert.deepEqual(heard.at(-1), ['popover:media', { lookupId: 1 }])
  send(0, 'place', { ...PLACE, x: 90 })
  assert.equal(frames.length, 1, 'the next lookup uses the same frame')
  assert.equal(frame.style.left, '90px')
})

test("another window's pop-ups are not drawn here", async () => {
  await install()
  send(0, 'place', PLACE, 'log')
  send(0, 'show', {}, 'log')
  assert.equal(frames.length, 0)
})

test('a word looked up inside a pop-up opens above it, and each closes on its own', async () => {
  await install()
  for (const level of [0, 1]) {
    send(level, 'place', PLACE)
    send(level, 'show', {})
  }
  assert.ok(Number(frames[1].style.zIndex) > Number(frames[0].style.zIndex))
  document.activeElement = frames[1]
  const heard = []
  window.__kimochiPopupFrames.ready(1, (...event) => heard.push(event))
  send(1, 'hide')
  assert.deepEqual(heard, [['popover:hide', { level: 1 }]], 'nothing of it is left for the controller to press')
  assert.equal(frames[1].style.visibility, 'hidden')
  assert.equal(document.activeElement, null, 'the page has its keys back')
  assert.equal(frames[0].style.visibility, 'visible')
})

test('a press beside an open pop-up is reported, and none while all are closed', async () => {
  const outside = []
  await install({ pressedOutside: (target) => outside.push(target) })
  const target = new FakeElement()
  presses[0]({ target })
  assert.deepEqual(outside, [])
  send(0, 'place', PLACE)
  send(0, 'show', {})
  presses[0]({ target })
  assert.deepEqual(outside, [target])
  send(0, 'hide')
  presses[0]({ target })
  assert.equal(outside.length, 1)
})
