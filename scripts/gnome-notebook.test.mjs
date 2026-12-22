/**
 * The Notebook's terms on GNOME (#496): Read along's stops in the Shell's controller host
 * (ui/gnome-notebook.js), and what the Shell does for the card, a window of its own there.
 */
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import vm from 'node:vm'
import { load } from './load.mjs'

const { cellsIn, createGnomeNotebook } = await load('gnome-notebook.js')
const { besideRect } = await load('popup-geometry.js')

/** A line as the Shell reports it: a cell for each character, 20 px wide. */
const cells = (text, index = 0, x = 0) =>
  [...text].map((_, at) => ({ index: index + at, offset: at, x: x + at * 20, y: 0, width: 20, height: 20 }))
const TERM = { patterns: [{ entryId: 'e', text: '星見図書館', priority: 1 }] }

async function fixture({ overlay = async () => true } = {}) {
  const heard = {}
  const calls = []
  const notebook = createGnomeNotebook({
    listen: async (name, handler) => void (heard[name] = handler),
    emit: async (name, payload) => void calls.push([name, payload]),
    overlay: (args) => {
      calls.push(['overlay', args])
      return overlay(args)
    },
    unmark: async (index) => void calls.push(['unmark', index]),
    words: () => ({ spaces: false })
  })
  await notebook.ready
  heard['notebook:terms']({ payload: TERM })
  return { notebook, heard, calls }
}

/** The host's page: one element per line, its text two elements down. */
function rangeOver(text, start, end, index = 0) {
  const line = { cells: cells(text, index), nextElementSibling: null }
  const node = { parentElement: { parentElement: line } }
  return { startContainer: node, startOffset: start, endContainer: node, endOffset: end }
}

test('the cells of a stretch of text, where a cell holds more than one character too', () => {
  const pair = [
    { index: 4, offset: 0 },
    { index: 5, offset: 2 },
    { index: 6, offset: 4 }
  ]
  assert.deepEqual(
    cellsIn(pair, 1, 3).map((cell) => cell.index),
    [4, 5]
  )
  assert.deepEqual(
    cellsIn(pair, 4, 9).map((cell) => cell.index),
    [6]
  )
})

test('a term the dictionary split is one stop, also where the Shell shows it in two touching boxes', async () => {
  const { notebook } = await fixture()
  const unit = (text, x) => ({
    text,
    element: { cells: cells(text, 0, x) },
    tokens: [...text].map((char, at) => ({ start: at, end: at + 1, text: char, word: true }))
  })
  const stops = (units) =>
    notebook.apply(units).flatMap((u) => u.tokens.filter((t) => t.notebook).map((token) => token.text))
  assert.deepEqual(stops([unit('は星見図書館へ', 0)]), ['星見図書館'])
  assert.deepEqual(stops([unit('は星見', 0), unit('図書館へ', 60)]), ['星見図書館'])
})

test("opening a term takes the Shell's own mark off and asks for the card at the term's place", async () => {
  const { notebook, calls, heard } = await fixture()
  calls.length = 0
  const range = rangeOver('今日は星見図書館へ', 3, 8, 7)
  assert.equal(await notebook.lookUp({ entryId: 'e', text: '星見図書館', sentence: 's', range }), true)
  assert.deepEqual(calls[0], ['unmark', 10])
  assert.deepEqual(calls[1][1].rect, { x: 60, y: 0, width: 100, height: 20 })
  assert.deepEqual(calls[1][1].at, { x: 70, y: 10 })
  assert.equal(notebook.open, true)
  // Only the card itself closing counts, not a pop-up opened from it.
  heard['popover:hide']({ payload: { level: 1 } })
  assert.equal(notebook.open, true)
  heard['popover:hide']({ payload: { level: 0 } })
  assert.equal(notebook.open, false)
})

test('a card that opens after the reader stepped on is not taken as open', async () => {
  let answer
  const { notebook, calls } = await fixture({
    overlay: (args) => (args.op === 'lookup' ? new Promise((resolve) => (answer = resolve)) : Promise.resolve())
  })
  const opening = notebook.lookUp({ entryId: 'e', text: '星見図書館', range: rangeOver('星見図書館', 0, 5) })
  await new Promise((resolve) => setImmediate(resolve))
  notebook.leave()
  answer(true)
  await opening
  assert.equal(notebook.open, false)
  assert.deepEqual(calls.at(-1), ['overlay', { op: 'leave' }])
})

test('a card that cannot open says so', async () => {
  const { notebook } = await fixture({ overlay: () => Promise.reject(new Error('timed out')) })
  assert.equal(await notebook.lookUp({ entryId: 'e', text: '星', range: rangeOver('星', 0, 1) }), false)
  assert.equal(notebook.open, false)
})

test('a pop-up looked up inside the card goes beside it, on whichever side has room', () => {
  const screen = { left: 0, top: 0, right: 1000, bottom: 800 }
  const popup = { x: 150, y: 300, width: 300, height: 200 }
  const beside = (card, at = popup) => besideRect(at, card, screen)
  assert.deepEqual(beside({ x: 100, y: 100, width: 300, height: 500 }), { ...popup, x: 408 })
  assert.deepEqual(beside({ x: 600, y: 100, width: 300, height: 500 }, { ...popup, x: 650 }), { ...popup, x: 292 })
  assert.deepEqual(beside({ x: 50, y: 100, width: 900, height: 300 }), { ...popup, y: 408 })
  assert.deepEqual(beside({ x: 50, y: 250, width: 900, height: 500 }), { ...popup, y: 42 })
  // Clear of the card already, or no room anywhere: where Yomitan put it.
  assert.equal(beside({ x: 600, y: 100, width: 300, height: 500 }), popup)
  assert.equal(beside({ x: 50, y: 50, width: 900, height: 700 }), popup)
})

// --- the Shell --------------------------------------------------------------------------------

const source =
  (await readFile(new URL('../src-tauri/gnome-extension/implementation.js', import.meta.url), 'utf8'))
    .replace(
      "import * as Config from 'resource:///org/gnome/shell/misc/config.js';\n",
      "const Config = {PACKAGE_VERSION: '46.0'};\n"
    )
    .replace(/^import .*;\n/gm, '')
    .replace('export default class', 'class') + '\nKimochiOverlay'

function shell() {
  const actors = []
  const display = { focus_window: null }
  const signals = []
  const Overlay = vm.runInNewContext(source, {
    Extension: class {},
    global: { display, get_window_actors: () => actors },
    Clutter: { ModifierType: { SHIFT_MASK: 1 } },
    Shell: { WindowTracker: { get_default: () => ({ get_window_app: () => null }) } },
    GLib: { get_monotonic_time: () => 1, Variant: class {} }
  })
  const overlay = new Overlay()
  overlay._bus = { emit_signal: (name) => signals.push(name) }
  overlay._words = []
  const add = (title, pid, [x, y, width, height]) => {
    const win = {
      raised: 0,
      above: false,
      minimized: false,
      get_title: () => title,
      get_pid: () => pid,
      get_id: () => 1,
      get_stable_sequence: () => 1,
      get_gtk_application_id: () => null,
      get_frame_rect: () => ({ x, y, width, height }),
      get_buffer_rect: () => ({ x, y, width, height }),
      showing_on_its_workspace: () => true,
      is_override_redirect: () => false,
      is_above: () => win.above,
      make_above: () => (win.above = true),
      raise: () => win.raised++,
      move_frame() {},
      get_compositor_private: () => actor
    }
    const actor = {
      meta_window: win,
      get_paint_visibility: () => true,
      get_resource_scale: () => 1,
      hide() {}
    }
    actors.push(actor)
    return win
  }
  const card = add('Kimochi · reader-popup', 9, [100, 100, 300, 400])
  overlay._readerPlacements = new Map([['reader-popup', { pid: 9, rect: {} }]])
  return { overlay, add, card, display, signals }
}

test('a press on the card leaves the dictionary up; a press elsewhere closes it', () => {
  const { overlay, add, signals } = shell()
  overlay._nativePopup = add('Kimochi · popup-host', 9, [500, 100, 200, 200])
  overlay._outsidePress(200, 200)
  assert.deepEqual(signals, [])
  overlay._outsidePress(20, 20)
  assert.deepEqual(signals, ['Dismiss'])
})

test('the dictionary opened from the card is raised over it once, not on every tick', () => {
  const { overlay, add } = shell()
  const popup = add('Kimochi · popup-host', 9, [500, 100, 200, 200])
  overlay._watchPopupButtons = () => {}
  overlay._popupOverCard = true
  for (let i = 0; i < 5; i++) overlay._placePopup(popup, { x: 500, y: 100, width: 200, height: 200 })
  assert.equal(popup.raised, 1)
})

test("the card pressed: Kimochi's main window behind the game does not count as over the text", () => {
  const { overlay, add, card, display } = shell()
  const game = add('Game', 5, [0, 0, 800, 600])
  const main = add('Kimochi · log', 9, [0, 0, 800, 600])
  overlay._captureBounds = () => game.get_frame_rect()
  overlay._tracked = { window: game, sequence: 1, sourceId: 's', pid: 9 }
  overlay._coverage = { sourceId: 's', bounds: { x: 0, y: 0 }, rects: [{ x: 50, y: 50, width: 100, height: 20 }] }
  display.focus_window = card
  assert.equal(overlay._trackedStatus().visible, true)
  display.focus_window = main
  assert.equal(overlay._trackedStatus().visible, false)
})

test('unmark takes the last match away, and a late answer cannot bring it back', () => {
  const { overlay } = shell()
  overlay._owner = ':1.2'
  overlay._controller = { owner: ':1.2' }
  overlay._serial = 3
  overlay._words = [{ text: 'a' }, { text: 'b' }]
  overlay._lastLookup = 0
  overlay._match = { index: 0, length: 1 }
  let painted = 0
  overlay._paintHighlight = () => painted++
  const invocation = {
    get_sender: () => ':1.2',
    return_value() {},
    return_dbus_error: (_name, message) => assert.fail(message)
  }
  overlay.ControllerAsync([JSON.stringify({ operation: 'unmark', index: 1 })], invocation)
  assert.equal(overlay._match, null)
  assert.equal(painted, 1)
  overlay.HighlightAsync([JSON.stringify({ serial: 3, index: 0, length: 1 })], invocation)
  assert.equal(overlay._match, null)
})
