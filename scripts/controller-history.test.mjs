import test from 'node:test'
import assert from 'node:assert/strict'
import { historyEntries, historyIndex, lineMenuItems } from '../ui/controller-history.js'
import { radialItemForHotkey } from '../ui/radial-items.js'
import { itemFor } from '../ui/radial-menu.js'
test('history ignores malformed and duplicate entries without editing durable text', () => {
  const text = '日本語\n<script>untouched</script>'
  const entry = { id: 'a', text }
  const values = [null, { id: 'empty', text: ' ' }, entry, { id: 'a', text: 'duplicate' }, { id: 5, text: 'bad' }]
  assert.deepEqual(historyEntries(values), [entry])
  assert.equal(entry.text, text)
  assert.equal(values.length, 5)
  assert.deepEqual(historyEntries(null), [])
})
test('history is bounded and navigation does not wrap at the ends', () => {
  assert.equal(historyEntries(Array.from({ length: 100 }, (_, id) => ({ id: String(id), text: '猫' }))).length, 50)
  assert.equal(historyIndex(0, 'up', 3), 0)
  assert.equal(historyIndex(0, 'down', 3), 1)
  assert.equal(historyIndex(2, 'right', 3), 2)
  assert.equal(historyIndex(2, 'left', 3), 1)
  assert.equal(historyIndex(0, 'down', 0), -1)
})
test('D-pad can reach every expanded radial action and wrap both directions', () => {
  let current = -1
  const visited = new Set()
  for (let step = 0; step < 6; step++) {
    current = itemFor('right', 6, current)
    visited.add(current)
  }
  assert.equal(visited.size, 6)
  assert.equal(itemFor('right', 6, current), 0)
  assert.equal(itemFor('left', 6, 0), 5)
  assert.equal(itemFor('invalid', 6, 2), 2)
  assert.equal(itemFor('down', 4, 0), 2)
})

// Exercise the real controller state machine and history DOM together. Geometry is
// deterministic here; native input and dictionary rendering remain device gates.
import { createController, MOUSE_IDLE_MS } from '../ui/controller.js'
import { load } from './load.mjs'

const { applyTerms } = await load('notebook-terms.js')

class Element {
  constructor(tag, text = '') {
    this.tagName = tag
    this.nodeType = tag === '#text' ? 3 : 1
    this.children = []
    this.style = {
      setProperty(name, value) {
        this[name] = value
      }
    }
    this.dataset = {}
    this.attributes = new Map()
    this.listeners = new Map()
    this.className = ''
    this.value = text
    this.parentElement = null
    this.classList = {
      add: (...names) => {
        this.className = [...new Set([...this.className.split(' '), ...names])].join(' ')
      },
      remove: (...names) => {
        this.className = this.className
          .split(' ')
          .filter((name) => !names.includes(name))
          .join(' ')
      },
      contains: (name) => this.className.split(' ').includes(name),
      toggle: (name, enabled) => (enabled ? this.classList.add(name) : this.classList.remove(name))
    }
  }
  get childNodes() {
    return this.children
  }
  get textContent() {
    return this.value + this.children.map((child) => child.textContent).join('')
  }
  set textContent(text) {
    this.replaceChildren()
    this.value = text
  }
  set innerHTML(value) {
    this.replaceChildren()
    for (const match of value.matchAll(/class="([^"]+)"/g)) {
      const child = new Element('span')
      child.className = match[1]
      this.append(child)
    }
  }
  get length() {
    return this.textContent.length
  }
  get isConnected() {
    return this.connected || Boolean(this.parentElement?.isConnected)
  }
  prepend(child) {
    child.parentElement = this
    this.children.unshift(child)
  }
  append(...children) {
    for (const child of children) {
      child.parentElement = this
      this.children.push(child)
    }
  }
  replaceChildren(...children) {
    for (const child of this.children) child.parentElement = null
    this.children = []
    this.append(...children)
  }
  after(sibling) {
    const parent = this.parentElement
    sibling.remove()
    sibling.parentElement = parent
    parent.children.splice(parent.children.indexOf(this) + 1, 0, sibling)
  }
  remove() {
    if (this.parentElement) this.parentElement.children = this.parentElement.children.filter((child) => child !== this)
    this.parentElement = null
  }
  setAttribute(name, value) {
    this.attributes.set(name, value)
  }
  addEventListener(name, fn) {
    this.listeners.set(name, fn)
  }
  scrollIntoView() {}
  scrollBy() {}
  getBoundingClientRect() {
    return { x: 10, y: 20, left: 10, top: 20, width: 240, height: 30 }
  }
  querySelector(selector) {
    if (selector === '.cm-hud-message' && !this.message) {
      this.message = new Element('span')
      this.message.className = 'cm-hud-message'
      this.append(this.message)
    }
    return (
      this.children.find((child) => child.classList.contains(selector.slice(1))) ??
      this.children.map((child) => child.querySelector(selector)).find(Boolean) ??
      this.message ??
      null
    )
  }
}

function controllerHarness(t, history, overrides = {}) {
  const saved = {
    document: globalThis.document,
    window: globalThis.window,
    Node: globalThis.Node
  }
  globalThis.window = { innerWidth: 1280, innerHeight: 800 }
  globalThis.Node = { TEXT_NODE: 3 }
  globalThis.document = {
    createElement: (tag) => new Element(tag),
    createElementNS: (_, tag) => new Element(tag),
    createTextNode: (text) => new Element('#text', text),
    createRange: () => ({
      setStart(node, offset) {
        this.node = node
        this.start = offset
      },
      setEnd(node, offset) {
        this.node = node
        this.end = offset
      },
      getClientRects() {
        return [this.getBoundingClientRect()]
      },
      getBoundingClientRect() {
        return {
          left: 10 + this.start * 10,
          top: 20,
          width: (this.end - this.start) * 10,
          height: 30
        }
      },
      toString() {
        return this.node.textContent.slice(this.start, this.end)
      }
    })
  }
  const host = new Element('main')
  host.connected = true
  const words = new Element('div')
  const listeners = new Map()
  const nav = [],
    lookups = [],
    textVisible = [],
    logs = []
  let scans = 0,
    actions = 0
  let dictionary = null
  const controller = createController({
    host,
    words,
    native: {
      listen: (name, fn) => {
        listeners.set(name, fn)
        return Promise.resolve(() => listeners.delete(name))
      },
      controllerNav: async (active) => {
        nav.push(active)
      }
    },
    status: () => ({
      hasText: true,
      autoOcr: false,
      autoAvailable: true,
      textVisible: true,
      center: { x: 640, y: 400 },
      area: null,
      origin: null
    }),
    history,
    run: () => {
      actions++
    },
    scan: async () => {
      scans++
      return true
    },
    popupControl: () => {},
    redraw: () => {},
    dictionary: () => dictionary,
    buttons: () => ({}),
    popupType: () => 'builtin',
    lookupRange: async (range) => {
      lookups.push(range.toString())
      return true
    },
    dismiss: () => {},
    quietText: () => {},
    setText: async (visible) => {
      textVisible.push(visible)
    },
    nearText: () => false,
    log: (record) => {
      logs.push(record)
    },
    ...overrides
  })
  t.after(async () => {
    await controller.close()
    Object.assign(globalThis, saved)
  })
  return {
    controller,
    host,
    nav,
    lookups,
    textVisible,
    logs,
    effects: () => ({ scans, actions }),
    setDictionary(api) {
      dictionary = api
    },
    send(payload) {
      listeners.get('controller-nav')({ payload })
    },
    async press(button) {
      listeners.get('controller-nav')({
        payload: {
          pressed: [button],
          released: [],
          held: [button],
          stick: { x: 0, y: 0 },
          rstick: { x: 0, y: 0 }
        }
      })
      await new Promise((resolve) => setImmediate(resolve))
      listeners.get('controller-nav')({
        payload: {
          pressed: [],
          released: [button],
          held: [],
          stick: { x: 0, y: 0 },
          rstick: { x: 0, y: 0 }
        }
      })
      await new Promise((resolve) => setImmediate(resolve))
    }
  }
}

test('recent text reads archived words, B returns to its list, and B closes without altering the live scan', async (t) => {
  const h = controllerHarness(t, async () => [{ id: 'old', text: '猫 犬', timestamp: 1 }])
  await h.controller.recentText()
  assert.equal(h.controller.mode, 'history')
  assert.deepEqual(h.nav, [true])
  assert.ok(h.host.textContent.includes('猫 犬'))
  await h.press(0)
  assert.equal(h.controller.mode, 'words')
  assert.equal(h.controller.holdsText, false, 'archived words do not force live annotations on')
  assert.deepEqual(h.lookups, ['猫 犬'])
  const lookups = h.lookups.length
  h.controller.scanChanged(true)
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(h.lookups.length, lookups, 'live scan updates never replace the historical cursor')
  await h.press(15)
  assert.equal(h.lookups.at(-1), '犬')
  await h.press(1)
  assert.equal(h.controller.mode, 'history')
  assert.deepEqual(h.nav, [true], 'returning to the list retains navigation ownership')
  await h.press(1)
  assert.equal(h.controller.mode, 'idle')
  assert.deepEqual(h.nav, [true, false])
  assert.deepEqual(h.controller.hitRects(), [])
  assert.deepEqual(h.textVisible, [], 'closing archived text does not hide the live overlay')
  assert.deepEqual(h.effects(), { scans: 0, actions: 0 })
})

test('a Notebook term is one stop: its card opens instead of a lookup, and A steps into it', async (t) => {
  const opened = []
  const left = []
  const controls = []
  const terms = [{ unit: 0, start: 0, end: 3, text: 'マリエ', entryId: 'marie' }]
  const h = controllerHarness(t, async () => [{ id: 'old', text: 'マリエ 犬', timestamp: 1 }], {
    notebook: {
      apply: (units) => (units[0]?.text.startsWith('マリエ') ? applyTerms(units, terms) : units),
      lookUp: async (term) => {
        opened.push([term.entryId, term.text])
        return true
      },
      leave: () => left.push(true),
      card: async () => null
    },
    popupFocusable: () => true,
    popupControl: (control) => {
      controls.push(control)
      return true
    }
  })
  await h.controller.recentText()
  await h.press(0)
  assert.deepEqual(opened, [['marie', 'マリエ']])
  assert.deepEqual(h.lookups, [], 'the dictionary is not asked')
  await h.press(0)
  assert.deepEqual(controls.at(-1), { focus: 'enter' })
  await h.press(1)
  assert.deepEqual(controls.at(-1), { focus: 'exit' })
  assert.equal(h.controller.mode, 'words', 'B leaves the card, not the text')
  await h.press(15)
  assert.equal(h.lookups.at(-1), '犬', 'one step on is past the whole term')
  assert.ok(left.length, 'the card makes way for the dictionary')
})

test('history fetched after cancellation cannot reopen the reader or reclaim input', async (t) => {
  let resolveHistory
  const h = controllerHarness(
    t,
    () =>
      new Promise((resolve) => {
        resolveHistory = resolve
      })
  )
  const opening = h.controller.recentText()
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(h.controller.mode, 'history')
  await h.controller.close()
  resolveHistory([{ id: 'late', text: '古い文字' }])
  await opening
  assert.equal(h.controller.mode, 'idle')
  assert.deepEqual(h.nav, [true, false])
  assert.deepEqual(h.controller.hitRects(), [])
  assert.equal(h.host.textContent, '')
})

test('failed history fetch releases navigation ownership and reports the exact failure', async (t) => {
  const h = controllerHarness(t, async () => {
    throw Error('fixture: history read failed')
  })
  await h.controller.recentText()
  assert.equal(h.controller.mode, 'idle')
  assert.deepEqual(h.nav, [true, false])
  assert.deepEqual(h.logs, [
    {
      check: 'controller-history-failed',
      error: 'fixture: history read failed'
    }
  ])
})

test('late archived-word segmentation cannot replace the list after B returns to it', async (t) => {
  let finishParse
  const h = controllerHarness(t, async () => [{ id: 'old', text: '猫' }])
  h.setDictionary(
    () =>
      new Promise((resolve) => {
        finishParse = resolve
      })
  )
  await h.controller.recentText()
  await h.press(0)
  assert.equal(h.controller.mode, 'words')
  await h.press(1)
  assert.equal(h.controller.mode, 'history')
  finishParse([{ source: 'scanning-parser', content: [[{ text: '猫', headwords: [] }]] }])
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(h.controller.mode, 'history')
  assert.deepEqual(h.lookups, [])
  assert.deepEqual(h.nav, [true])
  await h.press(1)
  assert.deepEqual(h.nav, [true, false])
})

test('Gaming Mode opens controls before releasing radial ownership', async (t) => {
  let panelReady
  const events = []
  const h = controllerHarness(t, async () => [], {
    panelInputHandoff: true,
    run: async (id) => {
      events.push(id)
      await new Promise((resolve) => {
        panelReady = resolve
      })
      events.push('panel-focused')
    }
  })
  await h.controller.toggle()
  for (let i = 0; i < 5; i++) await h.press(15)
  await h.press(0)
  assert.deepEqual(events, ['controls'])
  assert.deepEqual(h.nav, [true], 'lease must remain live while panel is opening')
  panelReady()
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(events, ['controls', 'panel-focused'])
  assert.deepEqual(h.nav, [true, false])
  assert.equal(h.controller.mode, 'idle')
})

test('Scan from the menu lands quiet, so the text is not lit and put out again as reading starts', async (t) => {
  const events = []
  const h = controllerHarness(t, async () => [], {
    quietText: (quiet) => events.push(`quiet:${quiet}`),
    scan: async () => {
      events.push('scan')
      return true
    }
  })
  await h.controller.toggle()
  await h.press(12)
  await h.press(0)
  await new Promise((resolve) => setTimeout(resolve, 200))
  assert.equal(events[0], 'quiet:true')
  assert.equal(events[1], 'scan')
  assert.ok(!events.slice(2).includes('quiet:false'), `held quiet into reading: ${events}`)
  assert.equal(h.controller.mode, 'words')
})

test('a menu scan that brings no text puts the text back to its ordinary look', async (t) => {
  const events = []
  const h = controllerHarness(t, async () => [], {
    quietText: (quiet) => events.push(`quiet:${quiet}`),
    scan: async () => {
      events.push('scan')
      return false
    },
    status: () => ({ hasText: false, autoOcr: false, autoAvailable: true, center: { x: 640, y: 400 } })
  })
  await h.controller.toggle()
  await h.press(12)
  await h.press(0)
  await new Promise((resolve) => setTimeout(resolve, 200))
  assert.deepEqual(events, ['quiet:true', 'scan', 'quiet:false'])
  assert.equal(h.controller.mode, 'idle')
})

test('leaving reading leaves Show overlay as it was', async (t) => {
  const h = controllerHarness(t, async () => [])
  await h.controller.toggle()
  await h.press(12)
  await h.press(0)
  await new Promise((resolve) => setTimeout(resolve, 200))
  assert.equal(h.controller.mode, 'words')
  // B: out of reading, back to the game.
  await h.press(1)
  assert.equal(h.controller.mode, 'idle')
  assert.deepEqual(h.textVisible, [], "the overlay's own switch is never turned off")
})

test('read along asks the engine for each word directly, and says so when it has no entry', async (t) => {
  const asked = []
  const h = controllerHarness(t, async () => [{ id: 'old', text: '猫 犬' }], {
    lookupText: async (request) => {
      asked.push({ text: request.text, sentence: request.sentence, offset: request.offset })
      return request.text.startsWith('猫') ? { shown: true, length: 1 } : { shown: false, length: 0 }
    }
  })
  await h.controller.recentText()
  await h.press(0)
  assert.equal(h.controller.mode, 'words')
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(asked[0], { text: '猫 犬', sentence: '猫 犬', offset: 0 })
  await h.press(15)
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(asked.at(-1), { text: '犬', sentence: '猫 犬', offset: 2 })
  assert.ok(h.host.textContent.includes('No entry for 犬'), 'a miss is said, not left to look like a hang')
  assert.deepEqual(h.lookups, [], 'no pointer-style lookup while the engine answers directly')
  assert.ok(
    h.logs.some((record) => record.check === 'controller-lookup' && record.direct === true && record.length === 0)
  )
})

test('by character, the outline covers what the dictionary matched while the cursor stays on its character', async (t) => {
  const asked = []
  const h = controllerHarness(t, async () => [{ id: 'old', text: '時よ過ぎゆけ' }], {
    lookupText: async (request) => {
      asked.push(request.offset)
      return { shown: true, length: request.text.startsWith('よ過ぎ') ? 3 : 1 }
    }
  })
  await h.controller.recentText()
  await h.press(0)
  await new Promise((resolve) => setImmediate(resolve))
  await h.press(3) // Y: by character
  await h.press(15)
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(asked.at(-1), 1, 'looked up from よ, where the reader put it')
  assert.ok(h.logs.some((record) => record.check === 'controller-fit-match' && record.character && record.length === 3))
  // The next step is the next character, 過, not past the match.
  await h.press(15)
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(asked.at(-1), 2)
})

test('by character, an engine that does not say how much it matched is fitted to the match it marks', async (t) => {
  // 10ten answering from its cache, or Hachidori's answer lost: the length is not known, and the
  // outline stayed on the one character. The engine's mark on the page says how far it goes.
  let marked = null
  const h = controllerHarness(t, async () => [{ id: 'old', text: '時よ過ぎゆけ' }], {
    lookupText: async ({ range, text }) => {
      if (text.startsWith('よ過ぎ'))
        marked = {
          startContainer: range.node,
          startOffset: range.start,
          endContainer: range.node,
          endOffset: range.start + 3
        }
      return { shown: true, length: null }
    },
    matchedRange: () => marked
  })
  await h.controller.recentText()
  await h.press(0)
  await new Promise((resolve) => setImmediate(resolve))
  await h.press(3) // Y: by character
  await h.press(15)
  await new Promise((resolve) => setTimeout(resolve, 120))
  assert.ok(h.logs.some((record) => record.check === 'controller-fit-match' && record.character && record.length === 3))
})

test('read along falls back to the pointer-style lookup for an engine without a direct one', async (t) => {
  const h = controllerHarness(t, async () => [{ id: 'old', text: '猫 犬' }], {
    lookupText: async () => null
  })
  await h.controller.recentText()
  await h.press(0)
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(h.lookups, ['猫 犬'])
})

test("Text Hooker: the menu starts on Read along, and offers the Text Hooker panel and the app's settings", async (t) => {
  const card = fakeCard()
  const h = controllerHarness(t, async () => [], {
    status: () => ({
      hasText: true,
      hooked: true,
      autoOcr: false,
      autoAvailable: true,
      textVisible: true,
      center: { x: 640, y: 400 },
      area: null,
      origin: null
    }),
    card
  })
  await h.controller.toggle()
  const found = []
  const walk = (element) => {
    if (element.className === 'cm-label') found.push(element.value)
    element.children.forEach(walk)
  }
  walk(h.host)
  const labels = found
  assert.deepEqual(labels, ['Read along', 'Text Hooker', 'Recent text', 'Kimochi', 'App settings'])
})

test("Text Hooker: Card's panel switches the card, and the sticks place it until A keeps it", async (t) => {
  const card = fakeCard()
  const frames = []
  const savedFrame = globalThis.requestAnimationFrame
  globalThis.requestAnimationFrame = (fn) => frames.push(fn)
  globalThis.cancelAnimationFrame = () => {}
  t.after(() => {
    globalThis.requestAnimationFrame = savedFrame
  })
  const h = controllerHarness(t, async () => [], {
    status: () => ({
      hasText: true,
      hooked: true,
      autoOcr: false,
      autoAvailable: true,
      textVisible: true,
      center: { x: 640, y: 400 },
      area: null,
      origin: null
    }),
    card
  })
  await h.controller.toggle()
  await h.press(15) // right: Read along → Card
  await h.press(0)
  assert.equal(h.controller.mode, 'card')
  assert.ok(h.controller.holdsCard, 'the card stays up while its panel is open')
  await h.press(0)
  assert.deepEqual(card.calls, [], 'the press that opened the panel presses nothing in it')
  await settle()
  await h.press(0)
  assert.deepEqual(card.calls, [], 'the hooked text cannot be opened while nothing is hooked')
  await h.press(13) // down: Show card
  await h.press(0) // Show card: off
  assert.deepEqual(card.calls.at(-1), ['setShown', false])
  await h.press(13) // down: Move and resize
  await h.press(0)
  assert.equal(h.controller.mode, 'place')
  assert.deepEqual(card.calls.at(-1), ['steer', { x: 100, y: 500, width: 400, height: 60 }])
  // Left stick right and up: the card moves right and up; right stick right: wider.
  h.send({ pressed: [], released: [], held: [], stick: { x: 1, y: 1 }, rstick: { x: 1, y: 0 } })
  let at = performance.now()
  for (let i = 0; i < 5 && frames.length; i++) frames.shift()((at += 40))
  const moved = card.calls.filter(([name]) => name === 'steer').at(-1)[1]
  assert.ok(moved.x > 100 && moved.y < 500 && moved.width > 400 && moved.height === 60, JSON.stringify(moved))
  h.send({ pressed: [], released: [], held: [], stick: { x: 0, y: 0 }, rstick: { x: 0, y: 0 } })
  await h.press(1) // B: kept too, as every change in the panel is
  assert.deepEqual(card.calls.at(-1), ['release', true])
  assert.equal(h.controller.mode, 'card')
  // A on a row with a value to step does nothing; left and right step it.
  await h.press(13)
  await h.press(13) // Text size
  const before = card.calls.length
  await h.press(0)
  assert.equal(card.calls.length, before, 'A does not change the text size')
  await h.press(15)
  assert.deepEqual(card.calls.at(-1), ['textSize', 1])
  await h.press(1) // B: close
  assert.equal(h.controller.mode, 'idle')
  assert.ok(
    !card.calls.some(([name, on]) => name === 'setAutoAlign' && on === false),
    'Auto align was never turned off'
  )
})

test('Text Hooker: leaving Move and resize without moving the card leaves it as it was', async (t) => {
  const card = fakeCard()
  const h = controllerHarness(t, async () => [], {
    status: () => ({
      hasText: true,
      hooked: true,
      autoOcr: false,
      autoAvailable: true,
      textVisible: true,
      center: { x: 640, y: 400 },
      area: null,
      origin: null
    }),
    card
  })
  await h.controller.toggle()
  await h.press(15)
  await h.press(0)
  await settle()
  await h.press(13)
  await h.press(13)
  await h.press(0)
  assert.equal(h.controller.mode, 'place')
  await h.press(1)
  assert.deepEqual(card.calls.at(-1), ['release', false], 'nothing moved, so Auto align is left alone')
  assert.equal(h.controller.mode, 'card')
})

/** Past the moment after opening the Card panel when it takes no press. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 320))

function fakeCard() {
  const calls = []
  const state = {
    shown: true,
    autoAlign: true,
    opacity: 1,
    fontPx: 24,
    look: 'app',
    box: { x: 100, y: 500, width: 400, height: 60 }
  }
  return {
    calls,
    opacities: [1, 0.85, 0.7, 0.55, 0.4],
    state: () => ({ ...state }),
    setShown: async (on) => {
      calls.push(['setShown', on])
      state.shown = on
    },
    setAutoAlign: async (on) => calls.push(['setAutoAlign', on]),
    textSize: async (step) => calls.push(['textSize', step]),
    setOpacity: async (value) => calls.push(['setOpacity', value]),
    setLook: async (value) => calls.push(['setLook', value]),
    steer: (box) => {
      calls.push(['steer', box])
      return box
    },
    release: (commit) => calls.push(['release', commit]),
    status: null,
    hook() {
      return this.status
    },
    selectThread: async (key) => calls.push(['selectThread', key])
  }
}

test("Text Hooker: the panel's hooked text opens the threads, and A uses the one chosen", async (t) => {
  const card = fakeCard()
  card.status = {
    phase: 'hooked',
    selectedBy: 'auto',
    threads: [
      { key: 'a', name: 'TextRender', preview: 'わたしは見守る。', selected: true },
      { key: 'b', name: 'KiriKiriZ', preview: 'わわわたし', selected: false }
    ]
  }
  const h = controllerHarness(t, async () => [], {
    status: () => ({
      hasText: true,
      hooked: true,
      autoOcr: false,
      autoAvailable: true,
      textVisible: true,
      center: { x: 640, y: 400 },
      area: null,
      origin: null
    }),
    card
  })
  await h.controller.toggle()
  await h.press(15)
  await h.press(0)
  await settle()
  assert.ok(h.host.textContent.includes('わたしは見守る。'), 'the line in use is shown')
  assert.ok(h.host.textContent.includes('Matched to the screen'))
  await h.press(0)
  assert.ok(h.host.textContent.includes('Choose automatically'))
  await h.press(13)
  await h.press(13) // the second thread
  await h.press(0)
  assert.deepEqual(card.calls.at(-1), ['selectThread', 'b'])
  assert.ok(!h.host.textContent.includes('Choose automatically'), 'back to the settings')
  await h.press(0)
  await h.press(1) // B: back from the threads, not out of the panel
  assert.equal(h.controller.mode, 'card')
  // Live: the status changing redraws the open panel.
  card.status = { phase: 'attaching', threads: [] }
  h.controller.hookChanged()
  assert.ok(h.host.textContent.includes('Hooking…'))
})

test("read along over the Text Hooker card's rows gives Anki the whole line as the sentence", async (t) => {
  // The card shows 昨日は自転 / 車で行った, one unit per row (ui/overlay.js `hookCardUnits`).
  const sentence = '昨日は自転車で行った'
  const row = (text, sentenceOffset, y) => {
    const node = new Element('#text', text)
    node.connected = true
    return {
      element: null,
      node,
      text,
      sentence,
      sentenceOffset,
      vertical: false,
      box: { x: 10, y, width: 200, height: 30 }
    }
  }
  const asked = []
  const h = controllerHarness(t, async () => [], {
    extraUnits: () => [row('昨日は自転', 0, 100), row('車で行った', 5, 140)],
    lookupText: async (request) => {
      asked.push({ sentence: request.sentence, offset: request.offset })
      return { shown: true, length: 1 }
    }
  })
  await h.controller.toggle()
  await h.press(12)
  await h.press(0)
  await new Promise((resolve) => setTimeout(resolve, 200))
  assert.equal(h.controller.mode, 'words')
  for (let i = 0; i < 6; i++) await h.press(15)
  await new Promise((resolve) => setImmediate(resolve))
  assert.ok(asked.length > 1, JSON.stringify(asked))
  // Every word, on either row, is looked up with the whole line, at its place in it.
  for (const { sentence: given } of asked) assert.equal(given, sentence)
  assert.equal(asked[0].offset, 0)
  assert.ok(
    asked.some(({ offset }) => offset >= 5),
    "a word on the second row counts from the line's start"
  )
})

test('Back from reading tells the host the reader left; one mode making way for another does not (#317)', async (t) => {
  let left = 0
  const h = controllerHarness(t, async () => [{ id: 'old', text: '猫 犬', timestamp: 1 }], { left: () => left++ })
  await h.controller.runItem('scan')
  assert.equal(h.controller.mode, 'words')
  // Scan again from reading: it closes to scan the game as it looks, and reading carries on.
  await h.controller.runItem('scan')
  assert.equal(h.controller.mode, 'words')
  await h.controller.recentText()
  assert.equal(h.controller.mode, 'history')
  assert.equal(left, 0)
  await h.controller.runItem('dictionary')
  assert.equal(h.controller.mode, 'words')
  await h.press(1)
  assert.equal(h.controller.mode, 'idle')
  assert.equal(left, 1, 'Back closed the reading')
  await h.controller.runItem('dictionary')
  await h.controller.runItem('dictionary')
  assert.equal(h.controller.mode, 'idle')
  assert.equal(left, 2, 'Read along’s own shortcut again closes it, as Back does')
  await h.controller.close()
  assert.equal(left, 2, 'nothing was open to leave')
})

test('Scan & read along toggles the hooked line and scans again on OCR (#465)', async (t) => {
  const id = radialItemForHotkey('menuScan').id
  assert.equal(radialItemForHotkey('triggerScan'), undefined)
  let hooked = true
  const node = new Element('#text', '猫')
  node.connected = true
  const h = controllerHarness(t, async () => [], {
    status: () => ({ hasText: true, hooked, textVisible: true }),
    extraUnits: () => [{ node, text: '猫', vertical: false, box: { x: 10, y: 20, width: 30, height: 30 } }]
  })
  await h.controller.runItem(id)
  assert.equal(h.controller.mode, 'words')
  assert.deepEqual(h.lookups, ['猫'])
  await h.controller.runItem(id)
  assert.equal(h.controller.mode, 'idle')
  assert.equal(h.effects().scans, 0)

  hooked = false
  await h.controller.runItem(id)
  await h.controller.runItem(id)
  assert.equal(h.effects().scans, 2)
  assert.equal(h.controller.mode, 'words')
})

test('Scan & read along reports a missing hooked line without scanning (#465)', async (t) => {
  const said = []
  const h = controllerHarness(t, async () => [], {
    unavailable: (label, reason) => said.push([label, reason]),
    status: () => ({ hasText: false, hooked: true })
  })
  await h.controller.runItem(radialItemForHotkey('menuScan').id)
  assert.equal(h.controller.mode, 'idle')
  assert.deepEqual(said, [['Read along', 'No line yet']])
  assert.deepEqual(h.effects(), { scans: 0, actions: 0 })
})

test('Text Hooker: Pause & scan and Pause & read along both run, as there is a line to read', async (t) => {
  const ran = []
  const h = controllerHarness(t, async () => [], {
    run: (id) => ran.push(id),
    status: () => ({ hasText: true, hooked: true, autoAvailable: true, textVisible: true, center: null, area: null })
  })
  await h.controller.runItem('pause-scan')
  await h.controller.runItem('pause-read-along')
  assert.deepEqual(ran, ['pause-scan', 'pause-read-along'], 'the host pauses and reads along for either')
})

/** Read along over recent text, in Gaming Mode or not, with frames run by hand. */
async function readingHarness(t, gamescope, overrides = {}) {
  const saved = { raf: globalThis.requestAnimationFrame, caf: globalThis.cancelAnimationFrame }
  globalThis.requestAnimationFrame = () => 1
  globalThis.cancelAnimationFrame = () => {}
  t.after(() => {
    globalThis.requestAnimationFrame = saved.raf
    globalThis.cancelAnimationFrame = saved.caf
  })
  const h = controllerHarness(t, async () => [{ id: 'old', text: '猫 犬', timestamp: 1 }], {
    status: () => ({
      gamescope,
      hasText: true,
      autoOcr: false,
      autoAvailable: true,
      textVisible: true,
      center: { x: 640, y: 400 },
      area: null,
      origin: null
    }),
    ...overrides
  })
  await h.controller.recentText()
  await h.press(0)
  assert.equal(h.controller.mode, 'words')
  return h
}
/** The free cursor's element, if drawn (the fake DOM's querySelector falls back to the HUD). */
function freeCursor(element) {
  if (element.classList.contains('cm-free-cursor')) return element
  for (const child of element.children) {
    const found = freeCursor(child)
    if (found) return found
  }
  return null
}
const dwell = () => new Promise((resolve) => setTimeout(resolve, 120))

test('Gaming Mode: the system cursor is the free cursor, drawn only by Gamescope (#326)', async (t) => {
  const h = await readingHarness(t, true)
  const looked = h.lookups.length
  // Where the cursor was as Read along opened, and a nudge from there, are not the reader.
  h.controller.pointer(600, 500)
  h.controller.pointer(602, 501)
  assert.equal(freeCursor(h.host), null)
  // Moved onto 犬 (the range at x 30–40): the free cursor is there, hidden, and looks it up once it rests.
  h.controller.pointer(35, 35)
  const cursor = freeCursor(h.host)
  assert.ok(cursor?.classList.contains('cm-free-cursor-mouse'), 'ours is not drawn over the system cursor')
  assert.equal(cursor.style.transform, 'translate(35px, 35px)')
  assert.ok(h.logs.some((record) => record.check === 'controller-pointer-mouse'))
  await dwell()
  assert.ok(h.lookups.length > looked)
  assert.ok(h.lookups.at(-1).includes('犬'), h.lookups.at(-1))
  // Hovering or clicking the text never hands Read along to the mouse in Gaming Mode.
  h.controller.mouseActivity()
  h.controller.mouseUsed()
  assert.ok(!h.logs.some((record) => record.check === 'controller-driver'))
  // The stick carries on from the system cursor's point, drawn again,
  h.send({ pressed: [], released: [], held: [], stick: { x: 0.9, y: 0 }, rstick: { x: 0, y: 0 } })
  assert.equal(freeCursor(h.host), cursor)
  assert.ok(!cursor.classList.contains('cm-free-cursor-mouse'))
  assert.equal(cursor.style.transform, 'translate(35px, 35px)')
  h.send({ pressed: [], released: [], held: [], stick: { x: 0, y: 0 }, rstick: { x: 0, y: 0 } })
  // and the system cursor takes it back only once it moves again.
  h.controller.pointer(36, 35)
  assert.ok(!cursor.classList.contains('cm-free-cursor-mouse'))
  h.controller.pointer(60, 35)
  assert.ok(cursor.classList.contains('cm-free-cursor-mouse'))
  assert.equal(cursor.style.transform, 'translate(60px, 35px)')
})

test('Gaming Mode: the system cursor over the pop-up is reading it, not moving the free cursor', async (t) => {
  const h = await readingHarness(t, true, { overPopup: (x, y) => y > 100 })
  h.controller.pointer(600, 500)
  h.controller.pointer(640, 560)
  assert.equal(freeCursor(h.host), null)
  // Off the pop-up it follows at once: the anchor moved with it.
  h.controller.pointer(35, 35)
  assert.ok(freeCursor(h.host)?.classList.contains('cm-free-cursor-mouse'))
})

test('Off Gaming Mode the mouse never becomes the free cursor', async (t) => {
  const h = await readingHarness(t, false)
  h.controller.pointer(600, 500)
  h.controller.pointer(35, 35)
  assert.equal(freeCursor(h.host), null)
})

test('Gaming Mode: once Gamescope hides the resting system cursor, ours is drawn on the same spot', async (t) => {
  const h = await readingHarness(t, true)
  t.mock.timers.enable({ apis: ['setTimeout'] })
  h.controller.pointer(600, 500)
  h.controller.pointer(35, 35)
  const cursor = freeCursor(h.host)
  t.mock.timers.tick(MOUSE_IDLE_MS - 1)
  assert.ok(cursor.classList.contains('cm-free-cursor-mouse'), 'not while Gamescope still draws its own')
  t.mock.timers.tick(1)
  assert.ok(!cursor.classList.contains('cm-free-cursor-mouse'))
  assert.equal(cursor.style.transform, 'translate(35px, 35px)')
  // Moved again: Gamescope shows its cursor, and ours steps aside.
  h.controller.pointer(45, 35)
  assert.ok(cursor.classList.contains('cm-free-cursor-mouse'))
  t.mock.timers.tick(MOUSE_IDLE_MS)
  assert.ok(!cursor.classList.contains('cm-free-cursor-mouse'))
  assert.equal(cursor.style.transform, 'translate(45px, 35px)')
})

/** Open the radial menu and answer its root element, as the overlay would show it. */
async function openRadialMenu(t, overrides) {
  const h = controllerHarness(t, async () => [], overrides)
  await h.controller.toggle('keys')
  assert.equal(h.controller.mode, 'menu')
  return { ...h, root: h.host.querySelector('.cm-root') }
}

test('the radial menu takes the mouse over its ring alone unless the overlay asks for the whole screen', async (t) => {
  const h = await openRadialMenu(t)
  assert.deepEqual(h.controller.hitRects(), [{ x: 10, y: 20, width: 240, height: 30 }])
  assert.equal(h.root.classList.contains('cm-whole-screen'), false)
  assert.equal(h.root.listeners.has('click'), false)
})

test('on Wayland the open radial menu takes the mouse everywhere, so a confined pointer can reach it', async (t) => {
  const h = await openRadialMenu(t, { menuTakesScreen: () => true })
  assert.deepEqual(h.controller.hitRects(), [{ x: 0, y: 0, width: 1280, height: 800 }])
  assert.equal(h.root.classList.contains('cm-whole-screen'), true)
  const click = h.root.listeners.get('click')
  // Centred on 640, 400: the hub, a segment and the rim are the ring's own.
  for (const [clientX, clientY] of [
    [640, 400],
    [640, 250],
    [880, 400]
  ])
    click({ clientX, clientY })
  assert.equal(h.controller.mode, 'menu', 'a click on the ring is not a click away')
  click({ clientX: 60, clientY: 700 })
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(h.controller.mode, 'idle', 'a click outside the ring closes the menu')
  assert.deepEqual(h.controller.hitRects(), [], 'the mouse goes straight back to the game')
  assert.deepEqual(h.nav, [true, false])
})

const WHOLE = [{ x: 0, y: 0, width: 1280, height: 800 }]
const LOG = async () => [{ id: 'a', text: '日本語' }]
const HOOKED = {
  hasText: true,
  hooked: true,
  textVisible: true,
  center: { x: 640, y: 400 },
  area: null,
  origin: null
}
const cardContext = {
  state: () => ({ shown: true, autoAlign: false, look: 'app', opacity: 1, fontPx: 20, box: null }),
  opacities: [0.5, 1]
}

for (const [name, open] of [
  ['Recent text', (h) => h.controller.recentText()],
  ["the Text Hooker's panel", (h) => h.controller.runItem('card')]
]) {
  test(`${name} takes the mouse everywhere on a layer-shell desktop, and a click outside closes it`, async (t) => {
    const h = controllerHarness(t, LOG, { panelsTakeScreen: () => true, card: cardContext, status: () => HOOKED })
    await open(h)
    assert.deepEqual(h.controller.hitRects(), WHOLE)
    const backdrop = h.host.querySelector('.cm-backdrop')
    assert.ok(backdrop?.classList.contains('cm-backdrop'))
    backdrop.listeners.get('click')()
    await new Promise((resolve) => setImmediate(resolve))
    assert.equal(h.controller.mode, 'idle')
    assert.deepEqual(h.controller.hitRects(), [], 'the mouse goes straight back to the game')
    assert.equal(
      h.host.children.some((child) => child.classList.contains('cm-backdrop')),
      false
    )
  })

  test(`${name} takes the mouse over itself alone elsewhere`, async (t) => {
    const h = controllerHarness(t, LOG, { card: cardContext, status: () => HOOKED })
    await open(h)
    assert.deepEqual(
      h.controller.hitRects().map(({ x, y, width, height }) => ({ x, y, width, height })),
      [{ x: 10, y: 20, width: 240, height: 30 }]
    )
    assert.equal(h.controller.takesScreen, false)
    assert.equal(
      h.host.children.some((child) => child.classList.contains('cm-backdrop')),
      false
    )
  })
}

test('Read along takes the mouse everywhere on a layer-shell desktop, with nothing over its words', async (t) => {
  const h = controllerHarness(t, LOG, { panelsTakeScreen: () => true })
  await h.controller.runItem('dictionary')
  assert.equal(h.controller.mode, 'words')
  assert.deepEqual(h.controller.hitRects(), WHOLE)
  assert.equal(
    h.host.children.some((child) => child.classList.contains('cm-backdrop')),
    false
  )
  assert.equal(h.controller.clickedAway(), true)
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(h.controller.mode, 'idle')
  assert.equal(h.controller.clickedAway(), false, 'nothing open: the click is not ours')
})

test('elsewhere a click away leaves Read along open: it was the game that got it', async (t) => {
  const h = controllerHarness(t, LOG)
  await h.controller.runItem('dictionary')
  assert.deepEqual(h.controller.hitRects(), [])
  assert.equal(h.controller.clickedAway(), false)
  assert.equal(h.controller.mode, 'words')
})

// --- Recent text's line menu (#512) -------------------------------------------------------------

test('a line menu offers Read words, then the Log actions the overlay can do for that line', () => {
  const entry = { id: 'a', text: '猫' }
  assert.deepEqual(
    lineMenuItems(entry).map((item) => item.id),
    ['read'],
    'nothing else here: A reads the words at once'
  )
  assert.deepEqual(
    lineMenuItems(entry, { copy: true, speak: true, translate: true, remove: true }).map((item) => item.label),
    ['Read words', 'Copy', 'Read aloud', 'Translate', 'Delete line']
  )
  assert.deepEqual(
    lineMenuItems({ ...entry, translation: 'Cat', showTranslation: true }, { copy: true }).map((item) => item.label),
    ['Read words', 'Copy', 'Hide translation'],
    'a shown translation can be hidden even with no way to translate now'
  )
  assert.equal(lineMenuItems(entry, { remove: true }).at(-1).danger, true)
})

const A = 0,
  B = 1,
  UP = 12,
  DOWN = 13
const tick = () => new Promise((resolve) => setImmediate(resolve))

function recentHarness(t, can = {}, overrides = {}) {
  const calls = []
  const lineActions = {
    can: () => ({ copy: true, speak: true, translate: true, remove: true, ...can }),
    copy: async (text) => void calls.push(['copy', text]),
    speak: async (text) => void calls.push(['speak', text]),
    translate: async (entry) => {
      calls.push(['translate', entry.id])
      return 'A cat and a dog'
    },
    showTranslation: async (entry, visible) => void calls.push(['showTranslation', entry.id, visible]),
    remove: async (entry) => void calls.push(['remove', entry.id]),
    ...overrides
  }
  const h = controllerHarness(
    t,
    async () => [
      { id: 'new', text: '猫 犬', timestamp: 2 },
      { id: 'old', text: '鳥', timestamp: 1 }
    ],
    { lineActions }
  )
  // (The fake querySelector falls back on the HUD's message, so the class is checked.)
  const menu = () => {
    const found = h.host.querySelector('.cm-history-menu')
    return found?.className === 'cm-history-menu' ? found : null
  }
  const labels = () => menu()?.children.map((button) => button.textContent) ?? []
  const chosen = () => menu()?.children.find((button) => button.attributes.get('aria-current') === 'true')?.textContent
  const footer = () => h.host.children.find((child) => child.className === 'cm-history')?.children.at(-1)?.textContent
  return { ...h, calls, menu, labels, chosen, footer }
}

test('A on a line opens its menu under it; B closes the menu, then B closes Recent text', async (t) => {
  const h = recentHarness(t)
  await h.controller.recentText()
  assert.match(h.footer(), /A: actions/)
  await h.press(A)
  assert.equal(h.controller.mode, 'history', 'A no longer jumps straight into the words')
  assert.deepEqual(h.labels(), ['Read words', 'Copy', 'Read aloud', 'Translate', 'Delete line'])
  assert.equal(h.chosen(), 'Read words')
  const content = h.menu().parentElement
  assert.equal(content.children.indexOf(h.menu()), 1, 'the menu sits under the first line')
  assert.match(h.footer(), /A: pick · B: close/)
  await h.press(B)
  assert.equal(h.menu(), null)
  assert.equal(h.controller.mode, 'history')
  await h.press(B)
  assert.equal(h.controller.mode, 'idle')
  assert.deepEqual(h.calls, [])
})

test('Read words from the menu reads the line, and B comes back to the list, not the menu', async (t) => {
  const h = recentHarness(t)
  await h.controller.recentText()
  await h.press(DOWN)
  await h.press(A)
  await h.press(A)
  assert.equal(h.controller.mode, 'words')
  assert.deepEqual(h.lookups, ['鳥'])
  await h.press(B)
  assert.equal(h.controller.mode, 'history')
  assert.equal(h.menu(), null)
})

test('the D-pad moves through the menu without wrapping; Copy copies the line and says so', async (t) => {
  const h = recentHarness(t)
  await h.controller.recentText()
  await h.press(A)
  await h.press(UP)
  assert.equal(h.chosen(), 'Read words')
  await h.press(DOWN)
  assert.equal(h.chosen(), 'Copy')
  await h.press(A)
  await tick()
  assert.deepEqual(h.calls, [['copy', '猫 犬']])
  assert.equal(h.menu(), null, 'done: the menu closes')
  assert.equal(h.footer(), 'Copied')
  assert.equal(h.controller.mode, 'history')
})

test('Read aloud reads the line and keeps the menu open; a failure is said in the footer', async (t) => {
  const h = recentHarness(
    t,
    {},
    {
      speak: async () => {
        throw new Error('network: Kimochi cloud is unreachable')
      }
    }
  )
  await h.controller.recentText()
  await h.press(A)
  await h.press(DOWN)
  await h.press(DOWN)
  assert.equal(h.chosen(), 'Read aloud')
  await h.press(A)
  await tick()
  assert.ok(h.menu(), 'the menu stays open, as the Log keeps its menu open while it plays')
  assert.equal(h.chosen(), 'Read aloud', 'its label is back')
  assert.equal(h.footer(), 'Read aloud failed: Kimochi cloud is unreachable')
})

test('Translate shows the English under the line, and the menu then offers to hide it', async (t) => {
  const h = recentHarness(t)
  await h.controller.recentText()
  await h.press(A)
  for (let i = 0; i < 3; i++) await h.press(DOWN)
  await h.press(A)
  await tick()
  assert.deepEqual(h.calls, [['translate', 'new']])
  assert.equal(h.menu(), null)
  assert.equal(h.host.querySelector('.cm-history-translation')?.textContent, 'A cat and a dog')
  await h.press(A)
  assert.equal(h.labels()[3], 'Hide translation')
  for (let i = 0; i < 3; i++) await h.press(DOWN)
  await h.press(A)
  await tick()
  assert.deepEqual(h.calls.at(-1), ['showTranslation', 'new', false])
  assert.equal(h.host.querySelector('.cm-history-translation'), null)
})

test('Delete line asks again; moving away takes the question back, and a second A deletes it', async (t) => {
  const h = recentHarness(t)
  await h.controller.recentText()
  await h.press(A)
  for (let i = 0; i < 4; i++) await h.press(DOWN)
  await h.press(A)
  assert.deepEqual(h.calls, [], 'one press deletes nothing')
  assert.equal(h.chosen(), 'Delete line? Press again')
  await h.press(UP)
  await h.press(DOWN)
  assert.equal(h.chosen(), 'Delete line')
  await h.press(A)
  await h.press(A)
  await tick()
  assert.deepEqual(h.calls, [['remove', 'new']])
  assert.equal(h.menu(), null)
  assert.equal(h.footer(), 'Line deleted')
  assert.ok(!h.host.textContent.includes('猫 犬'))
  assert.ok(h.host.textContent.includes('鳥'), 'the next line is chosen')
  await h.press(A)
  assert.equal(h.chosen(), 'Read words')
})

test('signed out with no translation route, the menu has only what works there', async (t) => {
  const h = recentHarness(t, { speak: false, translate: false, remove: false })
  await h.controller.recentText()
  await h.press(A)
  assert.deepEqual(h.labels(), ['Read words', 'Copy'])
})

test('a click on a line opens its menu and a second click closes it; a click on an item does it', async (t) => {
  const h = recentHarness(t)
  await h.controller.recentText()
  const rows = () =>
    h.host.querySelector('.cm-history-content').children.filter((c) => c.className === 'cm-history-entry')
  rows()[1].listeners.get('click')({ preventDefault() {} })
  assert.equal(h.menu().parentElement.children.indexOf(h.menu()), 2, 'under the line clicked')
  rows()[1].listeners.get('click')({ preventDefault() {} })
  assert.equal(h.menu(), null)
  rows()[0].listeners.get('contextmenu')({ preventDefault() {} })
  h.menu().children[1].listeners.get('mouseenter')()
  assert.equal(h.chosen(), 'Copy')
  h.menu().children[1].listeners.get('click')({ stopPropagation() {} })
  await tick()
  assert.deepEqual(h.calls, [['copy', '猫 犬']])
})
