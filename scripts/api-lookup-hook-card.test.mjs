/**
 * The Yomitan API on the Text Hooker's card (#487). In Hook mode the overlay draws no OCR boxes:
 * the hooked line is in the card (`.hook-card-text`, ui/hook-card.js), so the API's scanner and its
 * Pre-fetch lookups have to read the card as they read the boxes. Kimochi 1.4.0 read only the boxes,
 * and a lookup on a hooked line did nothing.
 *
 * Runs the real ui/api-lookup.js over a small stand-in for the overlay's page.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'

const { installApiLookup } = await load('api-lookup.js', { external: ['/spike/*'] })
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const GLYPH = 20
/** Text in an element matching `selectors`, its glyphs 20 px cells along a row from (0, 0). */
function textIn(selectors, data) {
  const element = {
    selectors,
    hidden: false,
    textContent: data,
    classList: { contains: (name) => selectors.includes(`.${name}`) },
    matches: (list) => list.split(',').some((one) => selectors.includes(one.trim())),
    closest: (list) =>
      element.matches(list) || (element.hidden && list.includes('.hook-card[hidden]')) ? element : null,
    querySelector: (one) => (one === '.ocr-word-current' ? { textContent: element.textContent } : null)
  }
  element.node = { nodeType: 3, data, parentElement: element, isConnected: true }
  return element
}

/** The overlay's page holding `elements`, the first of them under the pointer. */
async function overlayWith(elements, settings = {}) {
  const calls = []
  const listeners = {}
  const events = {}
  const observers = []
  const names = ['window', 'document', 'Node', 'NodeFilter', 'MutationObserver']
  const saved = Object.fromEntries(names.map((name) => [name, globalThis[name]]))
  const stored = {
    yomitanSettings: { popupType: 'custom-api', customApiUrl: '', ...settings },
    superTexthooker: {},
    overlayLookupKey: 'shift',
    language: 'ja'
  }
  const range = () => {
    const r = {
      setStart: (node, offset) => Object.assign(r, { startContainer: node, startOffset: offset }),
      setEnd: (node, offset) => Object.assign(r, { endContainer: node, endOffset: offset }),
      cloneRange: () => ({ ...r }),
      getClientRects: () => {
        const left = r.startOffset * GLYPH
        const right = r.endOffset * GLYPH
        return [{ left, right, top: 0, bottom: GLYPH, width: right - left, height: GLYPH }]
      },
      getBoundingClientRect: () => r.getClientRects()[0]
    }
    return r
  }
  globalThis.Node = { TEXT_NODE: 3, ELEMENT_NODE: 1 }
  globalThis.NodeFilter = { SHOW_TEXT: 4 }
  globalThis.MutationObserver = class {
    constructor(callback) {
      this.callback = callback
    }
    observe(root) {
      observers.push({ root, callback: this.callback })
    }
  }
  const body = { name: 'body' }
  globalThis.document = {
    body,
    // `#words`, which the card is not in.
    getElementById: () => ({ contains: (element) => element.selectors.includes('[data-ocr-word-box]') }),
    querySelectorAll: (list) => elements.filter((element) => element.matches(list)),
    createRange: range,
    createTreeWalker: (root) => {
      const nodes = [root.node]
      return { nextNode: () => nodes.shift() ?? null }
    },
    caretRangeFromPoint: (x) => ({ startContainer: elements[0].node, startOffset: Math.floor(x / GLYPH) })
  }
  globalThis.window = {
    __TAURI__: {
      core: {
        invoke: async (command, args) => {
          calls.push([command, args])
          if (command === 'settings_get') return stored[args.key]
          // The word is the first two characters from where the pointer is.
          if (command === 'yomitan_tokenize') return [{ content: [[{ text: args.body.text.slice(0, 2) }]] }]
          return null
        }
      },
      event: { listen: async (name, callback) => (events[name] = callback) }
    },
    addEventListener: (type, callback) => (listeners[type] = callback),
    getSelection: () => ({ removeAllRanges() {}, addRange() {}, rangeCount: 0 })
  }
  await installApiLookup({ embedded: false })
  return {
    calls: (command) => calls.filter(([name]) => name === command).map(([, args]) => args),
    point: (x, init = {}) =>
      listeners.pointermove({ clientX: x, clientY: 10, screenX: x, screenY: 10, buttons: 0, shiftKey: true, ...init }),
    changed: (element) => {
      for (const { root, callback } of observers)
        if (root === body || root.contains(element)) callback([{ type: 'childList', target: element }])
    },
    restore: () => {
      for (const name of names)
        if (saved[name] === undefined) delete globalThis[name]
        else globalThis[name] = saved[name]
    }
  }
}

const box = (text) => textIn(['[data-ocr-word-box]'], text)
const card = (text) => textIn(['.hook-card-text'], text)

for (const [where, make] of [
  ["an OCR'd line on the overlay", box],
  ["a hooked line on the Text Hooker's card", card]
])
  test(`Shift over ${where} opens the pop-up on the word under the pointer`, async () => {
    const page = await overlayWith([make('異議あり成歩堂')])
    try {
      page.point(4 * GLYPH + 5)
      await sleep(80)
      const [shown, ...more] = page.calls('show_popover')
      assert.ok(shown, 'the pop-up opened')
      assert.equal(more.length, 0)
      assert.equal(shown.term, '成歩')
      assert.equal(shown.sentence, '異議あり成歩堂', "the whole line is the card's sentence")
      assert.equal(shown.sentenceWord, 4)
    } finally {
      page.restore()
    }
  })

test('without the lookup key nothing opens on the card', async () => {
  const page = await overlayWith([card('異議あり成歩堂')])
  try {
    page.point(85, { shiftKey: false })
    await sleep(80)
    assert.deepEqual(page.calls('show_popover'), [])
  } finally {
    page.restore()
  }
})

test('Pre-fetch lookups warms a hooked line on the card, once', async () => {
  const line = card('異議あり成歩堂')
  const page = await overlayWith([line], { prefetchScreen: true })
  try {
    page.changed(line)
    await sleep(400)
    assert.deepEqual(
      page.calls('yomitan_warm').map((call) => call.texts),
      [['異議あり成歩堂']]
    )
    // Auto align sets the same line again as it places its glyphs.
    page.changed(line)
    await sleep(400)
    assert.equal(page.calls('yomitan_warm').length, 1)
  } finally {
    page.restore()
  }
})

test("Pre-fetch lookups warms the OCR'd words, not a hidden card's old line or its example", async () => {
  const old = card('前の一行')
  old.hidden = true
  const example = textIn(['.hook-card-text', '[data-no-scan]'], '例の一行')
  const words = box('異議あり')
  const page = await overlayWith([old, example, words], { prefetchScreen: true })
  try {
    page.changed(words)
    await sleep(400)
    assert.deepEqual(
      page.calls('yomitan_warm').map((call) => call.texts),
      [['異議あり']]
    )
  } finally {
    page.restore()
  }
})
