import { test } from 'node:test'
import assert from 'node:assert/strict'
import { DRAG_THRESHOLD, installWindowsPointer } from '../host/windows-pointer.js'
import { ARROW_STEP, REPEAT_DELAY, REPEAT_EVERY } from '../host/scrollbar-press.js'

class Event {
  constructor(type, init) {
    this.type = type
    Object.assign(this, init)
  }
}
function fixture(label = 'overlay', bus = []) {
  const received = []
  const target = { tagName: 'BUTTON', dispatchEvent: (e) => received.push(e), contains: () => false }
  let hit = target
  const doc = { elementFromPoint: () => hit, defaultView: { PointerEvent: Event, MouseEvent: Event } }
  const win = {
    document: doc,
    __TAURI__: {
      window: { getCurrentWindow: () => ({ label }) },
      event: {
        listen: async (_, callback, options) => {
          bus.push({ callback, target: options?.target ?? { kind: 'Any' } })
        }
      }
    }
  }
  return {
    win,
    doc,
    target,
    received,
    point: (value) => {
      hit = value
    },
    send: (payload, destination = label) => {
      // Tauri delivers emit_to to Any subscriptions as well as matching targets.
      for (const listener of bus)
        if (listener.target.kind === 'Any' || listener.target.label === destination) listener.callback({ payload })
    }
  }
}

test('popup presses stay in their window instead of clearing the Log source selection', async () => {
  const bus = []
  const log = fixture('log', bus)
  const overlay = fixture('overlay', bus)
  const popup = fixture('popup-host', bus)
  for (const f of [log, overlay, popup]) await installWindowsPointer(f.win)
  popup.send({ x: 40, y: 57, button: 0, down: true })
  popup.send({ x: 40, y: 57, button: 0, down: false })
  assert.deepEqual(log.received, [], 'popup-local presses must never hit the Log scanner')
  assert.deepEqual(overlay.received, [], 'popup-local presses must never hit the overlay')
  assert.deepEqual(
    popup.received.map((e) => e.type),
    ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click']
  )
  overlay.send({ x: 12, y: 18, button: 0, down: true })
  overlay.send({ x: 12, y: 18, button: 0, down: false })
  assert.deepEqual(log.received, [])
  assert.equal(popup.received.length, 5, 'the popup must not replay overlay presses either')
  assert.equal(overlay.received.at(-1).type, 'click')
})

test('consumed clicks deliver a complete gesture to the DOM button', async () => {
  const f = fixture()
  await installWindowsPointer(f.win)
  f.send({ x: 12, y: 18, button: 0, down: true })
  f.send({ x: 12, y: 18, button: 0, down: false })
  assert.deepEqual(
    f.received.map((e) => e.type),
    ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click']
  )
  assert.deepEqual(
    f.received.map((e) => e.buttons),
    [1, 1, 0, 0, 0]
  )
})

test('release outside the page ends the gesture without activating the button', async () => {
  const f = fixture()
  await installWindowsPointer(f.win)
  f.send({ x: 12, y: 18, button: 0, down: true })
  f.point(null)
  f.send({ x: -10, y: -10, button: 0, down: false })
  assert.deepEqual(
    f.received.map((e) => e.type),
    ['pointerdown', 'mousedown', 'pointerup', 'mouseup']
  )
})

test('dictionary button in a closed-shadow popup receives local frame coordinates', async () => {
  const f = fixture()
  const host = { tagName: 'DIV', dispatchEvent: () => assert.fail('must not click shadow host') }
  f.point(host)
  const frame = {
    tagName: 'IFRAME',
    clientLeft: 2,
    clientTop: 3,
    contentDocument: f.doc,
    getBoundingClientRect: () => ({ left: 100, top: 200, right: 200, bottom: 300 })
  }
  const rootDoc = { elementFromPoint: () => host }
  f.win.document = rootDoc
  let sampled
  f.doc.elementFromPoint = (x, y) => {
    sampled = [x, y]
    return f.target
  }
  await installWindowsPointer(f.win, () => [{ isVisibleSync: () => true, _frame: frame, child: null }])
  f.send({ x: 120, y: 230, button: 0, down: true })
  f.send({ x: 120, y: 230, button: 0, down: false })
  assert.deepEqual(sampled, [18, 27])
  assert.equal(f.received.at(-1).type, 'click')
  assert.deepEqual([f.received.at(-1).clientX, f.received.at(-1).clientY], [18, 27])
})

test('every window the Windows mouse hook delivers to replays the presses it consumed', async () => {
  const { readFile } = await import('node:fs/promises')
  const read = (path) => readFile(new URL(`../${path}`, import.meta.url), 'utf8')
  const guard = await read('src-tauri/src/platform/windows/mouseguard.rs')
  const labels = JSON.parse(guard.match(/for label in (\[[^\]]+\])/)[1])
  const pages = { overlay: 'ui/overlay.js', 'popup-host': 'ui/popup-host.js' }
  assert.deepEqual(labels.toSorted(), Object.keys(pages).toSorted())
  for (const label of labels) {
    assert.match(await read(pages[label]), /installWindowsPointer\(/, `${label} drops every click on Windows`)
  }
})

// A line of text 10 px a character, in a document whose selection and mouse moves are recorded.
function textFixture({ interactive = false, userSelect = 'auto' } = {}) {
  const f = fixture()
  const text = { nodeType: 3, data: 'ああいうえお' }
  const moves = []
  const view = {
    PointerEvent: Event,
    MouseEvent: class extends Event {
      preventDefault() {
        this.defaultPrevented = true
      }
    },
    getComputedStyle: () => ({ userSelect }),
    addEventListener: (type, listener) => moves.push(listener),
    removeEventListener: (type, listener) => moves.splice(moves.indexOf(listener), 1)
  }
  const selection = {
    calls: [],
    collapse: (node, offset) => selection.calls.push(['collapse', offset]),
    removeAllRanges: () => selection.calls.push(['clear']),
    setBaseAndExtent: (a, ao, b, bo) => selection.calls.push(['extent', ao, bo]),
    modify: (alter, direction, granularity) => selection.calls.push([alter, direction, granularity])
  }
  Object.assign(f.target, { nodeType: 1, closest: () => (interactive ? f.target : null), ownerDocument: f.doc })
  Object.assign(f.doc, {
    defaultView: view,
    getSelection: () => selection,
    caretPositionFromPoint: (x) => ({ offsetNode: text, offset: Math.floor(x / 10) })
  })
  const move = (x, y = 5) => {
    for (const listener of [...moves]) listener({ clientX: x, clientY: y })
  }
  const press = (x, down) => f.send({ x, y: 5, button: 0, down })
  return { ...f, selection, moves, move, press, types: () => f.received.map((e) => e.type) }
}

test('a press without movement on dictionary text still clicks, and collapses the selection', async () => {
  const f = textFixture()
  await installWindowsPointer(f.win)
  f.press(21, true)
  f.move(21 + DRAG_THRESHOLD - 1)
  f.press(22, false)
  assert.deepEqual(f.types(), ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click'])
  assert.deepEqual(f.selection.calls, [['collapse', 2]], 'nothing extended below the threshold')
  assert.equal(f.moves.length, 0, 'moves are no longer followed after the release')
})

test('a drag across dictionary text selects from the press to the pointer, without a click (#373)', async () => {
  const f = textFixture()
  await installWindowsPointer(f.win)
  f.press(5, true)
  f.move(25)
  f.move(45)
  f.press(52, false)
  assert.deepEqual(f.selection.calls, [
    ['collapse', 0],
    ['extent', 0, 2],
    ['extent', 0, 4],
    ['extent', 0, 5]
  ])
  assert.deepEqual(f.types(), ['pointerdown', 'mousedown', 'pointerup', 'mouseup'], 'a drag is not a click')
  assert.equal(f.moves.length, 0)
})

test('presses on buttons and links, unselectable text or a claimed press never touch the selection', async () => {
  for (const options of [{ interactive: true }, { userSelect: 'none' }]) {
    const f = textFixture(options)
    await installWindowsPointer(f.win)
    f.press(5, true)
    f.move(45)
    f.press(45, false)
    assert.deepEqual(f.selection.calls, [], JSON.stringify(options))
    assert.equal(f.types().at(-1), 'click', 'the mine button and kanji links click as before')
  }
  const f = textFixture()
  f.target.dispatchEvent = (e) => {
    f.received.push(e)
    if (e.type === 'mousedown') e.preventDefault()
  }
  await installWindowsPointer(f.win)
  f.press(5, true)
  f.move(45)
  f.press(45, false)
  assert.deepEqual(f.selection.calls, [], 'a page that prevents the press keeps its selection')
})

test('moves in the document around a pop-up frame extend the selection in the frame', async () => {
  const f = textFixture()
  const outerMoves = []
  const frame = {
    tagName: 'IFRAME',
    clientLeft: 0,
    clientTop: 0,
    contentDocument: f.doc,
    getBoundingClientRect: () => ({ left: 100, top: 200, right: 300, bottom: 300 })
  }
  f.win.document = {
    elementFromPoint: () => ({ tagName: 'DIV', dispatchEvent: () => {}, contains: () => false }),
    defaultView: {
      PointerEvent: Event,
      MouseEvent: Event,
      addEventListener: (type, listener) => outerMoves.push(listener),
      removeEventListener: (type, listener) => outerMoves.splice(outerMoves.indexOf(listener), 1)
    }
  }
  await installWindowsPointer(f.win, () => [{ isVisibleSync: () => true, _frame: frame, child: null }])
  f.send({ x: 145, y: 205, button: 0, down: true })
  // The pointer left the frame to its left: the move arrives in the outer page's coordinates.
  for (const listener of outerMoves) listener({ clientX: 90, clientY: 205 })
  f.send({ x: 95, y: 205, button: 0, down: false })
  assert.deepEqual(f.selection.calls, [
    ['collapse', 4],
    ['extent', 4, -1],
    ['extent', 4, -1]
  ])
  assert.equal(outerMoves.length, 0)
})

test('a double-click on dictionary text selects the word under it', async () => {
  const f = textFixture()
  await installWindowsPointer(f.win)
  for (let i = 0; i < 2; i++) {
    f.press(31, true)
    f.press(31, false)
  }
  assert.deepEqual(f.selection.calls.slice(-3), [
    ['collapse', 3],
    ['move', 'backward', 'word'],
    ['extend', 'forward', 'word']
  ])
  assert.equal(f.types().filter((t) => t === 'click').length, 2)
})

// `あい[辞書]うえ`, 10 px a character: a dictionary tag (a label in a tag, as OwOtan and Yomitan build
// it) between two runs of text.
function tagFixture(userSelect = 'all') {
  const f = textFixture()
  const styles = new Map()
  const element = (name, parentElement) => {
    const el = {
      name,
      nodeType: 1,
      ownerDocument: f.doc,
      parentElement,
      closest: () => null
    }
    el.dispatchEvent = (e) => f.received.push(e)
    el.contains = (other) => other === el
    return el
  }
  const body = element('body', null)
  const tag = element('tag', body)
  const label = element('label', tag)
  styles.set(tag, userSelect).set(label, userSelect)
  const textIn = (name, parentElement) => ({ name, nodeType: 3, parentElement, ownerDocument: f.doc })
  const before = textIn('before', body)
  const inside = textIn('inside', label)
  const after = textIn('after', body)
  const hit = (x) => (x < 20 ? [body, before, 0] : x < 40 ? [label, inside, 20] : [body, after, 40])
  f.doc.defaultView.getComputedStyle = (el) => ({ userSelect: styles.get(el) ?? 'auto' })
  f.doc.elementFromPoint = (x) => hit(x)[0]
  f.doc.caretPositionFromPoint = (x) => ({ offsetNode: hit(x)[1], offset: Math.floor((x - hit(x)[2]) / 10) })
  const { selection } = f
  selection.collapse = (node, offset) => selection.calls.push(['collapse', node.name, offset])
  selection.selectAllChildren = (node) => selection.calls.push(['all', node.name])
  selection.setBaseAndExtent = (a, ao, b, bo) => selection.calls.push(['extent', a.name, ao, b.name, bo])
  return f
}

test('a click on a `user-select: all` tag selects all of it, and still clicks (#530)', async () => {
  const f = tagFixture()
  await installWindowsPointer(f.win)
  f.press(31, true)
  f.press(31, false)
  assert.deepEqual(f.selection.calls, [['all', 'tag']], 'the outermost element, not the label under the pointer')
  assert.deepEqual(f.types(), ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click'])
  f.press(31, true)
  f.press(31, false)
  assert.deepEqual(f.selection.calls.at(-1), ['all', 'tag'], 'a double-click does not narrow it to a word')
  f.press(5, true)
  f.press(5, false)
  assert.deepEqual(f.selection.calls.at(-1), ['collapse', 'before', 0], 'a click on other text clears it')
})

test('without `user-select: all` a click on a tag selects nothing', async () => {
  const f = tagFixture('auto')
  await installWindowsPointer(f.win)
  f.press(31, true)
  f.press(31, false)
  assert.deepEqual(f.selection.calls, [['collapse', 'inside', 1]])
})

test("a drag from a `user-select: all` tag starts at the tag's start and follows the pointer, as in Chrome", async () => {
  for (const [from, to, expected] of [
    [31, 55, ['extent', 'tag', 0, 'after', 1]],
    [31, 5, ['extent', 'tag', 0, 'before', 0]],
    [5, 31, ['extent', 'before', 0, 'inside', 1]],
    [55, 5, ['extent', 'after', 1, 'before', 0]]
  ]) {
    const f = tagFixture()
    await installWindowsPointer(f.win)
    f.press(from, true)
    f.move(to)
    f.press(to, false)
    assert.deepEqual(f.selection.calls.at(-1), expected, `${from} to ${to}`)
    assert.ok(!f.types().includes('click'))
  }
})

test("a drag in a shadow-root pop-up (Hachidori, 10ten) finds carets inside the pop-up's shadow root", async () => {
  const f = textFixture()
  const root = { elementFromPoint: () => f.target }
  const host = { tagName: 'HACHIDORI-HOST', shadowRoot: root }
  f.doc.elementFromPoint = () => host
  const seen = []
  f.doc.caretPositionFromPoint = (x, y, options) => {
    seen.push(options?.shadowRoots)
    // Without the root a caret lookup stops at the host, outside the pop-up.
    return options?.shadowRoots?.includes(root) ? { offsetNode: {}, offset: Math.floor(x / 10) } : null
  }
  await installWindowsPointer(f.win)
  f.press(5, true)
  f.move(45)
  f.press(45, false)
  assert.deepEqual(f.selection.calls, [
    ['collapse', 0],
    ['extent', 0, 4],
    ['extent', 0, 4]
  ])
  assert.ok(seen.every((roots) => roots?.length === 1 && roots[0] === root))
})

/** A 200×100 box scrolling 1000 px of content, its scrollbar 16 px wide at the right: arrows at y 0–16 and 84–100. */
function scrollFixture(styles = {}) {
  const f = fixture()
  const own = { overflowX: 'hidden', overflowY: 'scroll', borderLeftWidth: '0px', borderTopWidth: '0px', ...styles.own }
  const pseudo = {
    '::-webkit-scrollbar': { width: 'auto', height: 'auto', ...styles.bar },
    '::-webkit-scrollbar-button': { width: 'auto', height: 'auto', ...styles.button }
  }
  const view = {
    PointerEvent: Event,
    MouseEvent: Event,
    getComputedStyle: (_, name) => (name ? pseudo[name] : own)
  }
  Object.assign(f.doc, { defaultView: view })
  Object.assign(f.target, {
    nodeType: 1,
    isConnected: true,
    ownerDocument: f.doc,
    closest: () => null,
    offsetWidth: 200,
    offsetHeight: 100,
    clientWidth: 184,
    clientHeight: 100,
    scrollWidth: 184,
    scrollHeight: 1000,
    scrollTop: 0,
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 200, height: 100 }),
    scrollTo: ({ top }) => {
      f.target.scrollTop = Math.max(0, Math.min(900, top))
    }
  })
  const press = (y, down, x = 192) => f.send({ x, y, button: 0, down })
  const move = (x, y) => f.send({ x, y, button: 0, move: true })
  return { ...f, press, move, types: () => f.received.map((e) => e.type) }
}

test("a press on a scrollbar's arrows scrolls a step, repeating while held, and is not a click", async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const f = scrollFixture()
  await installWindowsPointer(f.win)
  f.press(95, true)
  assert.equal(f.target.scrollTop, ARROW_STEP)
  t.mock.timers.tick(REPEAT_DELAY)
  t.mock.timers.tick(REPEAT_EVERY)
  assert.equal(f.target.scrollTop, 3 * ARROW_STEP)
  f.press(95, false)
  t.mock.timers.tick(1000)
  assert.equal(f.target.scrollTop, 3 * ARROW_STEP, 'the release stops it')
  f.press(5, true)
  f.press(5, false)
  assert.equal(f.target.scrollTop, 2 * ARROW_STEP)
  assert.ok(!f.types().includes('click'))
})

test('a press on the track scrolls towards the pointer and stops when the thumb reaches it', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const f = scrollFixture()
  await installWindowsPointer(f.win)
  f.press(60, true)
  assert.equal(f.target.scrollTop, 87.5)
  for (let i = 0; i < 40; i++) t.mock.timers.tick(REPEAT_DELAY)
  const reached = f.target.scrollTop
  assert.ok(reached > 300 && reached < 900, `stopped under the pointer, not at the end: ${reached}`)
  f.press(60, false)
  f.press(20, true)
  assert.ok(f.target.scrollTop < reached, 'above the thumb scrolls back')
  f.press(20, false)
})

test('the thumb follows the pointer, past the edge of the window too', async () => {
  const f = scrollFixture()
  await installWindowsPointer(f.win)
  // The track is 68 px and the thumb its least, 17: 51 px of travel for 900 of content.
  f.press(20, true)
  assert.equal(f.win.__windowsScrollbarHeld, true, 'the overlay keeps moves from the engine')
  f.move(400, 20 + 25.5)
  assert.equal(Math.round(f.target.scrollTop), 450)
  f.point(null)
  f.press(500, false, 400)
  assert.equal(f.target.scrollTop, 900)
  assert.equal(f.win.__windowsScrollbarHeld, false)
  f.move(192, 20)
  assert.equal(f.target.scrollTop, 900, 'no longer held')
  assert.ok(!f.types().includes('click'))
})

test('a scrollbar styled without arrows has none, and the content beside it is not a scrollbar', async () => {
  const f = scrollFixture({ bar: { width: '16px' } })
  await installWindowsPointer(f.win)
  f.press(2, true)
  f.move(192, 12)
  assert.ok(f.target.scrollTop > 0, 'the thumb starts at the very top')
  f.press(12, false)
  // `scrollbar-color` turns that styling off: arrows again.
  const standard = scrollFixture({ bar: { width: '16px' }, own: { scrollbarColor: 'red blue' } })
  await installWindowsPointer(standard.win)
  standard.press(95, true)
  standard.press(95, false)
  assert.equal(standard.target.scrollTop, ARROW_STEP)
  const text = scrollFixture()
  await installWindowsPointer(text.win)
  text.press(95, true, 100)
  text.press(95, false, 100)
  assert.equal(text.target.scrollTop, 0)
  assert.equal(text.types().at(-1), 'click')
})
