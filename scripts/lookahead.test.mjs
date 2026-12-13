/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test helpers. */
/**
 * The word-mode lookahead: the following chunks' text, carried after each OCR box so a
 * dictionary lookup can run past a word that cloud OCR split in two (食べ|ました).
 *
 * The renderer tests use the same fake DOM as render-stability.test.mjs. The scanner tests
 * run the *vendored* Yomitan `DOMTextScanner` over the tree the renderer built, with
 * `getComputedStyle` answering from overlay.html's own rules, so a stylesheet change that
 * hides the lookahead from the scanner again (as `opacity: 0; font-size: 0` did) fails here.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { load } from './load.mjs'

function element(tag = 'div') {
  return {
    tag,
    children: [],
    style: {
      setProperty(k, v) {
        this[k] = v
      }
    },
    dataset: {},
    className: '',
    textContent: '',
    listeners: {},
    classList: { add() {} },
    addEventListener(k, f) {
      this.listeners[k] = f
    },
    append(...nodes) {
      for (const n of nodes) {
        n.remove?.()
        this.children.push(n)
        n.parent = this
      }
    },
    insertBefore(n, next) {
      n.remove?.()
      const i = next ? this.children.indexOf(next) : this.children.length
      this.children.splice(i, 0, n)
      n.parent = this
    },
    remove() {
      if (this.parent) {
        this.parent.children.splice(this.parent.children.indexOf(this), 1)
        this.parent = null
      }
    },
    replaceChildren() {
      for (const n of [...this.children]) n.remove()
    },
    querySelector(selector) {
      for (const n of this.children) {
        if (n.className === selector.slice(1)) return n
        const found = n.querySelector?.(selector)
        if (found) return found
      }
      return null
    }
  }
}

let selection = null
globalThis.Node = { ELEMENT_NODE: 1, TEXT_NODE: 3 }
globalThis.window = {
  addEventListener() {},
  removeEventListener() {},
  getSelection: () => selection,
  getComputedStyle: (node) => computedStyle(node)
}
globalThis.document = {
  addEventListener() {},
  removeEventListener() {},
  createElement: element,
  createDocumentFragment: () => element('fragment'),
  createTextNode: (text) => ({ ...element('text'), textContent: text })
}
globalThis.requestAnimationFrame = () => 1

const { TextOverlayRenderer, readingSuccessors, lookaheadTexts, selectionExtension } = await load('render.js')
const { DOMTextScanner } = await import('../extensions/yomitan/js/dom/dom-text-scanner.js')
const { TextSourceGenerator } = await import('../extensions/yomitan/js/dom/text-source-generator.js')
const { TextSourceRange } = await import('../extensions/yomitan/js/dom/text-source-range.js')

// --- the renderer ----------------------------------------------------------------

const chunk = (text, x, y, extras = {}, w = 30, h = 20) => ({
  description: text,
  boundingPoly: {
    vertices: [
      { x, y },
      { x: x + w, y },
      { x: x + w, y: y + h },
      { x, y: y + h }
    ]
  },
  ...extras
})
const info = {
  full_width: 400,
  full_height: 300,
  crop_pixels: [0, 0, 400, 300],
  source_bounds: { x: 0, y: 0, width: 400, height: 300 }
}
const view = (chunks, grouping = { enabled: false, filterSmallText: false }) => ({
  annotations: [chunk('aggregate', 0, 0), ...chunks],
  info,
  origin: { x: 0, y: 0, width: 400, height: 300 },
  grouping,
  opacity: 60,
  scanning: false
})
const lookaheadOf = (host, text) =>
  host.children
    .find((box) => box.querySelector('.ocr-word-current').textContent === text)
    .querySelector('.ocr-lookahead').textContent

// Two lines of horizontal text, delivered out of reading order, as a cloud engine may.
const horizontal = [
  chunk('ている', 40, 40, { groupId: 'p' }),
  chunk('食べ', 0, 0, { groupId: 'p' }),
  chunk('走っ', 0, 40, { groupId: 'p' }),
  chunk('ました', 40, 0, { groupId: 'p' })
]

test('words mode: the lookahead holds the following chunks in reading order, joined with nothing', () => {
  const host = element()
  new TextOverlayRenderer(host).render(view(horizontal))
  assert.equal(lookaheadOf(host, '食べ'), 'ました走っている')
  assert.equal(lookaheadOf(host, 'ました'), '走っている')
  assert.equal(lookaheadOf(host, '走っ'), 'ている')
})

test('words mode: vertical text reads columns right to left, each top to bottom', () => {
  const host = element()
  const tall = { groupId: 'v', orientation: 'vertical', isVertical: true }
  new TextOverlayRenderer(host).render(
    view([
      chunk('語', 60, 40, tall, 20, 30),
      chunk('ました', 100, 40, tall, 20, 30),
      chunk('日本', 60, 0, tall, 20, 30),
      chunk('食べ', 100, 0, tall, 20, 30)
    ])
  )
  assert.equal(lookaheadOf(host, '食べ'), 'ました日本語')
  assert.equal(lookaheadOf(host, '日本'), '語')
})

test('words mode: the last chunk of a paragraph has an empty lookahead', () => {
  const host = element()
  new TextOverlayRenderer(host).render(view(horizontal))
  assert.equal(lookaheadOf(host, 'ている'), '')
})

test('words mode: a lookahead never runs into another paragraph', () => {
  const host = element()
  new TextOverlayRenderer(host).render(
    view([chunk('食べ', 0, 0, { groupId: 'a' }), chunk('ました', 40, 0, { groupId: 'b' })])
  )
  assert.equal(lookaheadOf(host, '食べ'), '')
})

test('words mode: the lookahead stops after ten chunks', () => {
  const chunks = [...'あいうえおかきくけこさし'].map((c, i) => chunk(c, i * 30, 0, { groupId: 'p' }, 25))
  const next = readingSuccessors(
    chunks.map((c, i) => ({
      text: c.description,
      x: i * 30,
      y: 0,
      width: 25,
      height: 20,
      groupId: 'p'
    }))
  )
  const texts = lookaheadTexts(
    chunks.map((c) => ({ text: c.description })),
    next
  )
  assert.equal(texts[0], 'いうえおかきくけこさ')
  assert.equal(texts.at(-1), '')
})

test('groups mode keeps the lookahead empty: a semantic group never extends into another', () => {
  const host = element()
  new TextOverlayRenderer(host).render(view(horizontal, { enabled: true, proximityThreshold: 100 }))
  assert.ok(host.children.length > 0)
  for (const group of host.children) assert.equal(group.querySelector('.ocr-lookahead').textContent, '')
})

test('a retained box has its lookahead updated in place when the following text changes', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view([chunk('食べ', 0, 0, { groupId: 'p' }), chunk('ました', 40, 0, { groupId: 'p' })]))
  const box = host.children[0]
  const ahead = box.querySelector('.ocr-lookahead')
  renderer.render(view([chunk('食べ', 0, 0, { groupId: 'p' }), chunk('ます', 40, 0, { groupId: 'p' })]))
  assert.equal(host.children[0], box)
  assert.equal(box.querySelector('.ocr-lookahead'), ahead)
  assert.equal(ahead.textContent, 'ます')
})

/** The rendered box whose own text is `text`. */
const boxOf = (host, text) => host.children.find((box) => box.querySelector('.ocr-word-current').textContent === text)
/** Stand in for a selection Yomitan made: anchored in the text node of `box`. */
function select(renderer, box, text) {
  selection = text ? { toString: () => text, anchorNode: { nodeType: 1, closest: () => box } } : null
  renderer.updateSelectionHighlight()
}
const marks = (box) => ({
  ext: box.querySelector('.ocr-word-current').dataset.ext,
  extended: 'extended' in box.dataset,
  consumed: 'consumed' in box.dataset
})

test('a selection that ran into the lookahead lights only the box it started in and hides the boxes it swallowed', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view(horizontal))
  select(renderer, boxOf(host, '食べ'), '食べました走っ')
  const lit = [...renderer.selectionIndices].map((i) => renderer.words[i].box.text)
  assert.deepEqual(lit, ['食べ'])
  const hidden = [...renderer.consumedIndices].map((i) => renderer.words[i].box.text).sort()
  assert.deepEqual(hidden, ['ました', '走っ'].sort())
  select(renderer, null, null)
})

// --- showing the selected word on one box ---------------------------------------

test("selectionExtension: a selection of exactly the box's text extends nothing and hides nothing", () => {
  const words = [
    { text: '食べ', next: 1 },
    { text: 'ました', next: 2 },
    { text: '走っ', next: -1 }
  ]
  assert.deepEqual(selectionExtension('食べ', 0, words), {
    extension: '',
    consumed: []
  })
})

test('selectionExtension: a selection spanning one or two whole successors shows them and hides them', () => {
  const words = [
    { text: '食べ', next: 1 },
    { text: 'ました', next: 2 },
    { text: '走っ', next: 3 },
    { text: 'ている', next: -1 }
  ]
  assert.deepEqual(selectionExtension('食べました', 0, words), {
    extension: 'ました',
    consumed: [1]
  })
  assert.deepEqual(selectionExtension('食べました走っ', 0, words), {
    extension: 'ました走っ',
    consumed: [1, 2]
  })
})

test('selectionExtension: a selection ending inside a successor shows the part it took but leaves that box', () => {
  const words = [
    { text: '食べ', next: 1 },
    { text: 'ました', next: 2 },
    { text: '走っ', next: -1 }
  ]
  assert.deepEqual(selectionExtension('食べまし', 0, words), {
    extension: 'まし',
    consumed: []
  })
  assert.deepEqual(selectionExtension('食べました走', 0, words), {
    extension: 'ました走',
    consumed: [1]
  })
})

test('selectionExtension: follows reading order, not array order', () => {
  // Array order ました, 食べ: the successor chain is what matters.
  const words = [
    { text: 'ました', next: -1 },
    { text: '食べ', next: 0 }
  ]
  assert.deepEqual(selectionExtension('食べました', 1, words), {
    extension: 'ました',
    consumed: [0]
  })
})

test("selectionExtension: does nothing for a selection that does not start with the box's text, or no box", () => {
  const words = [
    { text: '食べ', next: 1 },
    { text: 'ました', next: -1 }
  ]
  const none = { extension: '', consumed: [] }
  assert.deepEqual(selectionExtension('ました', 0, words), none)
  assert.deepEqual(selectionExtension('', 0, words), none)
  assert.deepEqual(selectionExtension('食べました', -1, words), none)
  assert.deepEqual(selectionExtension('食べました', 5, words), none)
})

test('the box a selection starts in carries the extension and the swallowed boxes are marked hidden, until it clears', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view(horizontal))
  const stem = boxOf(host, '食べ')
  const ending = boxOf(host, 'ました')
  const after = boxOf(host, '走っ')

  select(renderer, stem, '食べました')
  assert.deepEqual(marks(stem), { ext: 'ました', extended: true, consumed: false })
  assert.deepEqual(marks(ending), { ext: undefined, extended: false, consumed: true })
  assert.deepEqual(marks(after), { ext: undefined, extended: false, consumed: false })
  // The stem is lit, and stays where it was read: hovering neither scales nor moves it, and its
  // text keeps its place from the start. The hidden box is not lit.
  renderer.updateProximity()
  assert.equal(stem.dataset.lit, '', 'the stem is lit')
  assert.ok(!stem.style.transform, 'a lit box is not scaled')
  assert.equal(stem.querySelector('.ocr-word-current').style.textAlign, 'left')
  assert.equal(ending.dataset.lit, undefined, 'the hidden box is not lit')
  // Text nodes are untouched: Yomitan's Range lives in them.
  assert.equal(stem.querySelector('.ocr-word-current').textContent, '食べ')
  assert.equal(stem.querySelector('.ocr-lookahead').textContent, 'ました走っている')

  select(renderer, null, null)
  const clear = { ext: undefined, extended: false, consumed: false }
  assert.deepEqual(marks(stem), clear)
  assert.deepEqual(marks(ending), clear)
  assert.equal(renderer.selectionIndices.size, 0)
  assert.equal(renderer.consumedIndices.size, 0)
  assert.equal(renderer.extension, null)
  renderer.updateProximity()
  assert.ok(!stem.style.transform)
})

test('a selection ending inside a successor leaves that box visible', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view(horizontal))
  select(renderer, boxOf(host, '食べ'), '食べまし')
  assert.deepEqual(marks(boxOf(host, '食べ')), { ext: 'まし', extended: true, consumed: false })
  assert.deepEqual(marks(boxOf(host, 'ました')), { ext: undefined, extended: false, consumed: false })
  select(renderer, null, null)
})

test("a selection anchored outside any box, or not starting with its box's text, marks nothing", () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view(horizontal))
  select(renderer, null, '食べました')
  assert.equal(renderer.extension, null)
  assert.equal(renderer.selectionIndices.size, 0)
  select(renderer, boxOf(host, 'ました'), '食べました')
  assert.equal(renderer.extension, null)
  assert.equal(renderer.selectionIndices.size, 0)
  select(renderer, null, null)
})

test('vertical boxes extend the same way, from their top', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  const tall = { groupId: 'v', orientation: 'vertical', isVertical: true }
  renderer.render(
    view([
      chunk('語', 60, 40, tall, 20, 30),
      chunk('ました', 100, 40, tall, 20, 30),
      chunk('日本', 60, 0, tall, 20, 30),
      chunk('食べ', 100, 0, tall, 20, 30)
    ])
  )
  const stem = boxOf(host, '食べ')
  select(renderer, stem, '食べました')
  assert.deepEqual(marks(stem), { ext: 'ました', extended: true, consumed: false })
  assert.deepEqual(marks(boxOf(host, 'ました')), { ext: undefined, extended: false, consumed: true })
  assert.deepEqual(marks(boxOf(host, '日本')), { ext: undefined, extended: false, consumed: false })
  renderer.updateProximity()
  assert.ok(!stem.style.transform, 'a lit box is not scaled')
  assert.equal(stem.style['--ocr-height'], '30px')
  select(renderer, null, null)
})

test('the marks follow retained boxes through a re-render and clear afterwards', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(
    view([
      chunk('食べ', 0, 0, { groupId: 'p' }),
      chunk('ました', 40, 0, { groupId: 'p' }),
      chunk('HP12', 200, 0, { groupId: 'hud' })
    ])
  )
  const stem = boxOf(host, '食べ')
  const ending = boxOf(host, 'ました')
  select(renderer, stem, '食べました')
  renderer.render(
    view([
      chunk('食べ', 0, 0, { groupId: 'p' }),
      chunk('ました', 40, 0, { groupId: 'p' }),
      chunk('HP11', 200, 0, { groupId: 'hud' })
    ])
  )
  assert.equal(boxOf(host, '食べ'), stem)
  assert.deepEqual(marks(stem), { ext: 'ました', extended: true, consumed: false })
  assert.deepEqual(marks(ending), { ext: undefined, extended: false, consumed: true })
  assert.deepEqual(renderer.extension, { index: 0, text: 'ました' })
  // The box it started in is gone: nothing is left extended or hidden.
  renderer.render(view([chunk('ました', 40, 0, { groupId: 'p' }), chunk('HP11', 200, 0, { groupId: 'hud' })]))
  assert.equal(renderer.extension, null)
  assert.deepEqual(marks(ending), { ext: undefined, extended: false, consumed: false })
  select(renderer, null, null)
})

test('group mode never extends or hides: its lookahead is empty', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view(horizontal, { enabled: true, proximityThreshold: 100 }))
  selection = {
    toString: () => '食べました',
    anchorNode: { nodeType: 1, closest: () => host.children[0] }
  }
  renderer.updateSelectionHighlight()
  selection = null
  assert.equal(renderer.extension, null)
  assert.equal(renderer.consumedIndices.size, 0)
})

// --- the vendored scanner over the rendered tree -----------------------------------

// The overlay's rules: its page, and the text's stylesheet (ui/overlay-text.css) the page links.
const overlayHtml =
  readFileSync(new URL('../ui/overlay.html', import.meta.url), 'utf8') +
  readFileSync(new URL('../ui/overlay-text.css', import.meta.url), 'utf8')

/** Declarations of the rule with exactly this selector, e.g. `.ocr-lookahead { ... }`. */
function ruleFor(selector, css = overlayHtml) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const match = css.match(new RegExp(`^\\s*${escaped}\\s*\\{([^}]*)\\}`, 'm'))
  const declarations = {}
  for (const part of (match?.[1] ?? '').split(';')) {
    const at = part.indexOf(':')
    if (at < 0) continue
    const name = part
      .slice(0, at)
      .trim()
      .replace(/-([a-z])/g, (_, c) => c.toUpperCase())
    declarations[name] = part.slice(at + 1).trim()
  }
  return declarations
}
/** Declarations of a single-class rule, e.g. `.ocr-lookahead { ... }`. */
const rule = (className, css) => ruleFor(`.${className}`, css)
/** The hovered box's text is shown by this rule (overlay-text.css), not by an inline style. */
const LIT_TEXT = ruleFor('.ocr-word[data-lit] .ocr-word-text')

/** What a browser would compute for the properties `DOMTextScanner` reads. */
const INHERITED = ['fontSize', 'color', 'userSelect', 'webkitUserSelect', 'visibility', 'whiteSpace']
const ROOT = {
  display: 'block',
  position: 'static',
  opacity: '1',
  visibility: 'visible',
  fontSize: '16px',
  color: 'rgb(0, 0, 0)',
  userSelect: 'auto',
  webkitUserSelect: 'auto',
  whiteSpace: 'normal'
}
function normalise(name, value) {
  if (name === 'fontSize' && /^0(\.0*)?$/.test(value)) return '0px'
  if ((name === 'color' || name === 'webkitTextFillColor') && value === 'transparent') return 'rgba(0, 0, 0, 0)'
  return value
}
function computedStyle(node, rules = node.rules) {
  const parent = node.parentNode?.nodeType === 1 ? computedStyle(node.parentNode) : ROOT
  const style = { display: 'inline', position: 'static', opacity: '1' }
  for (const name of INHERITED) style[name] = parent[name]
  for (const className of node.className.split(/\s+/).filter(Boolean))
    for (const [name, value] of Object.entries(
      rules?.[className] ??
        (className === 'ocr-lookbehind' ? { ...rule('ocr-lookahead'), ...rule(className) } : rule(className))
    ))
      style[name] = normalise(name, value)
  if (node.className === 'ocr-word-text' && node.parentNode?.lit)
    for (const [name, value] of Object.entries(LIT_TEXT)) style[name] = normalise(name, value)
  for (const [name, value] of Object.entries(node.inline))
    if (typeof value === 'string' && value) style[name] = normalise(name, value)
  if (style.userSelect !== 'auto') style.webkitUserSelect = style.userSelect
  // A flex item is blockified: the word box is `inline-flex`, so `.ocr-word-text` is a block.
  if (/flex/.test(parent.display) && parent !== ROOT && style.display.startsWith('inline')) style.display = 'block'
  return style
}

/** Turn the renderer's fake elements into the minimal DOM `DOMTextScanner` walks. */
function toDom(fake, parentNode = null, rules) {
  if (fake.tag === 'text') return textNode(fake.textContent, parentNode)
  const node = {
    nodeType: 1,
    nodeName: fake.tag === 'fragment' ? 'DIV' : fake.tag.toUpperCase(),
    className: fake.className,
    inline: fake.style,
    // Hovered (`data-lit`, set by `updateProximity`): the rule showing its text applies.
    lit: fake.dataset?.lit === '',
    rules,
    parentNode,
    nextSibling: null,
    previousSibling: null,
    childNodes: []
  }
  const children = fake.children.length
    ? fake.children.map((child) => toDom(child, node, rules))
    : fake.textContent
      ? [textNode(fake.textContent, node)]
      : []
  link(node, children)
  return node
}
function textNode(value, parentNode) {
  return {
    nodeType: 3,
    nodeName: '#text',
    nodeValue: value,
    parentNode,
    nextSibling: null,
    previousSibling: null,
    childNodes: []
  }
}
function link(node, children) {
  node.childNodes = children
  node.firstChild = children[0] ?? null
  node.lastChild = children.at(-1) ?? null
  children.forEach((child, i) => {
    child.parentNode = node
    child.previousSibling = children[i - 1] ?? null
    child.nextSibling = children[i + 1] ?? null
  })
}
const find = (node, className) => {
  if (node.className === className) return node
  for (const child of node.childNodes) {
    const found = find(child, className)
    if (found) return found
  }
  return null
}

/** The rendered overlay for two split words, hovering the first. */
function hovered(rules) {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view([chunk('食べ', 0, 0, { groupId: 'p' }), chunk('ました', 40, 0, { groupId: 'p' })]))
  renderer.setPointer(10, 10)
  renderer.updateProximity()
  const root = toDom(
    {
      ...element('div'),
      className: 'words',
      style: { position: 'absolute' },
      children: host.children
    },
    null,
    rules
  )
  const first = root.childNodes[0]
  return {
    root,
    current: find(first, 'ocr-word-current'),
    lookahead: find(first, 'ocr-lookahead')
  }
}

test('the lookahead rule is one the scanner can see: visible, inline-level, in normal flow', () => {
  const { lookahead } = hovered()
  const style = computedStyle(lookahead)
  assert.equal(DOMTextScanner.isStyleVisible(style), true, JSON.stringify(style))
  assert.equal(style.position, 'static')
  assert.equal(DOMTextScanner.doesCSSDisplayChangeLayout(style.display), false)
  assert.deepEqual(DOMTextScanner.getElementSeekInfo(lookahead), {
    enterable: true,
    newlines: 0
  })
  // Hidden from the reader by geometry, not by any property the scanner reads.
  assert.match(rule('ocr-lookahead').transform ?? '', /scale\(0\)/)
})

test('seeking forward from the end of the hovered word continues into the lookahead', () => {
  const { current } = hovered()
  const text = current.childNodes[0]
  assert.equal(text.nodeValue, '食べ')
  const fromEnd = new DOMTextScanner(text, text.nodeValue.length, false, true).seek(3)
  assert.equal(fromEnd.content, 'ました')
  // A lookup the way Yomitan runs it: from the hovered character, layout-aware, scan length 16.
  const lookup = new DOMTextScanner(text, 0, false, true).seek(16)
  assert.equal(lookup.content, '食べました')
})

test('showing the selected word on the hovered box changes nothing the scanner reads', () => {
  // The extension is drawn by `.ocr-word-current[data-ext]::after`, so the only change the
  // DOM sees is an attribute and the sizes that rule sets; apply those sizes here too.
  const shown = {
    'ocr-word-current': {
      ...rule('ocr-word-current'),
      width: 'auto',
      minWidth: '30px'
    }
  }
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view([chunk('食べ', 0, 0, { groupId: 'p' }), chunk('ました', 40, 0, { groupId: 'p' })]))
  renderer.setPointer(10, 10)
  renderer.updateProximity()
  select(renderer, host.children[0], '食べました')
  assert.equal(marks(host.children[0]).ext, 'ました')
  const root = toDom(
    { ...element('div'), className: 'words', style: { position: 'absolute' }, children: host.children },
    null,
    shown
  )
  const current = find(root.childNodes[0], 'ocr-word-current')
  // One text node, the box's own text: the extension is not in the tree at all.
  assert.equal(current.childNodes.length, 1)
  assert.equal(current.childNodes[0].nodeValue, '食べ')
  const texts = []
  ;(function walk(node) {
    if (node.nodeType === 3) texts.push(node.nodeValue)
    for (const child of node.childNodes) walk(child)
  })(root.childNodes[0])
  assert.deepEqual(texts, ['食べ', 'ました'])
  assert.equal(DOMTextScanner.isStyleVisible(computedStyle(current)), true)
  assert.equal(new DOMTextScanner(current.childNodes[0], 0, false, true).seek(16).content, '食べました')
  select(renderer, null, null)
})

test('regression: the old zero-size, zero-opacity lookahead stopped every lookup at the chunk edge', () => {
  const old = {
    'ocr-lookahead': { fontSize: '0px', lineHeight: '0', opacity: '0' }
  }
  const { lookahead, current } = hovered(old)
  assert.deepEqual(DOMTextScanner.getElementSeekInfo(lookahead), {
    enterable: false,
    newlines: 0
  })
  assert.equal(new DOMTextScanner(current.childNodes[0], 0, false, true).seek(16).content, '食べ')
  // And absolutely positioned text, the Electron overlay's approach, would end the match too.
  const absolute = { 'ocr-lookahead': { position: 'absolute' } }
  assert.equal(DOMTextScanner.getElementSeekInfo(hovered(absolute).lookahead).newlines, 2)
})

test('a block drawn line by line is still one flow: a lookup runs on from one line into the next', () => {
  // A bubble read as one text over two columns (Manga OCR, Google Lens): word mode places each
  // line over its own, as a zero-size inline block (`.ocr-word .ocr-run`), never out of flow.
  const inWord = overlayHtml.match(/\.ocr-word \.ocr-run \{([^}]*)\}/)[1]
  const rules = {
    'ocr-run': { ...rule('ocr-run'), ...rule('ocr-run', `.ocr-run {${inWord}}`) }
  }
  assert.equal(rules['ocr-run'].position, 'relative')
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  const column = (x) => [
    [x, 0],
    [x + 20, 0],
    [x + 20, 80],
    [x, 80]
  ]
  renderer.render(
    view([
      chunk(
        '吾輩は猫である',
        10,
        0,
        {
          groupId: 'bubble',
          granularity: 'block',
          orientation: 'vertical',
          isVertical: true,
          linePolygons: [column(10), column(40)]
        },
        50,
        80
      )
    ])
  )
  const root = toDom(
    { ...element('div'), className: 'words', style: { position: 'absolute' }, children: host.children },
    null,
    rules
  )
  const runs = []
  ;(function walk(node) {
    if (node.className === 'ocr-run') runs.push(node)
    for (const child of node.childNodes) walk(child)
  })(root)
  // Right column first; the text shared out by length, 4 and 3.
  assert.deepEqual(
    runs.map((run) => run.childNodes[0].nodeValue),
    ['吾輩は猫', 'である']
  )
  for (const run of runs) assert.deepEqual(DOMTextScanner.getElementSeekInfo(run), { enterable: true, newlines: 0 })
  const first = runs[0].childNodes[0]
  assert.equal(new DOMTextScanner(first, 3, false, true).seek(4).content, '猫である')
})

// --- engines that call every line a paragraph ----------------------------------------
//
// Live Text, OneOCR and Google Lens report each line as a block with its own group, so a
// paragraph's lines are separate paragraphs to the renderer; a word wrapped at a line's end
// (デジ|タル) carries on into the next line's block when the two are clearly one paragraph.

/** One engine line: a block of its own, as normalizeOcrResult leaves Live Text's lines. */
let lineId = 0
const line = (text, x, y, w, h = 30, extras = {}) =>
  chunk(text, x, y, { groupId: `line-${lineId++}`, granularity: 'block', ...extras }, w, h)
const column = (text, x, y, h, w = 30, extras = {}) =>
  line(text, x, y, w, h, { orientation: 'vertical', isVertical: true, ...extras })
/** Each line's lookahead, rendered in word mode. */
function lookaheads(lines) {
  const host = element()
  new TextOverlayRenderer(host).render(view(lines))
  return lines.map((l) => lookaheadOf(host, l.description))
}

test("line blocks: a wrapped paragraph's line reads on into the next line", () => {
  assert.deepEqual(lookaheads([line('ニュースおはよう日本デジ', 0, 0, 330), line('タル性暴力防ぐ', 0, 40, 200)]), [
    'タル性暴力防ぐ',
    ''
  ])
})

test('mining from the second row of a centered subtitle includes the first row', () => {
  const first = 'やっぱりみんなシンガポールで'
  const second = '思い浮かべるのは'
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  const subtitle = [line(first, 16, 96, 384), line(second, 98, 130, 220)]
  renderer.render(view([subtitle[1], subtitle[0]]))
  renderer.setPointer(110, 140)
  renderer.updateProximity()
  const box = host.children[0]
  assert.equal(box.renderSentence, first + second)
  const root = toDom(host)
  const text = find(root.childNodes[0], 'ocr-word-current').firstChild
  for (const layoutAware of [true, false]) {
    const range = {
      startContainer: text,
      startOffset: 0,
      endContainer: text,
      endOffset: 0,
      setStart(node, offset) {
        Object.assign(this, { startContainer: node, startOffset: offset })
      },
      setEnd(node, offset) {
        Object.assign(this, { endContainer: node, endOffset: offset })
      },
      cloneRange() {
        return { ...this }
      }
    }
    const source = TextSourceRange.create(range)
    source.setEndOffset('思い浮かべる'.length, false, layoutAware)
    assert.deepEqual(
      new TextSourceGenerator().extractSentence(source, layoutAware, 50, true, new Map(), new Map(), new Map()),
      { text: first + second, offset: first.length }
    )
  }

  // With the first row gone, an unchanged OCR box must lose its old sentence context.
  renderer.render(view([subtitle[1]]))
  assert.equal(host.children[0], box)
  assert.equal(box.renderSentence, second)
  assert.equal(box.querySelector('.ocr-lookbehind').textContent, '')
})

test('line blocks: vertical columns read on right to left', () => {
  assert.deepEqual(lookaheads([column('館へ行かない', 100, 0, 200), column('今日は一緒に図書', 140, 0, 260)]), [
    '',
    '館へ行かない'
  ])
})

test('line blocks: side-by-side headlines each read on into their own second line only', () => {
  const columns = [
    ['ニュースおはよう日本デジ', 'タル性暴力防ぐ'],
    ['ニュースおはよう日本介護の担い手確', '保へ負担減と定着どう支援'],
    ['ニュースおはよう首都圏（関', '東甲信越）']
  ]
  const lines = columns.flatMap((pair, c) =>
    pair.map((text, row) => line(text, c * 370, row * 40, row === 0 ? 330 : 200))
  )
  // Reported row by row, as an engine might.
  const ahead = lookaheads([0, 2, 4, 1, 3, 5].map((i) => lines[i]))
  assert.deepEqual(ahead, ['タル性暴力防ぐ', '保へ負担減と定着どう支援', '東甲信越）', '', '', ''])
})

test('line blocks: lines that are not one paragraph stay apart', () => {
  const none = ['', '']
  // Further apart than about a line: a list, not a paragraph.
  assert.deepEqual(lookaheads([line('装備品を確認して', 0, 0, 240), line('ください', 0, 75, 120)]), none)
  // A different size: a heading over its text, or furigana over a line.
  assert.deepEqual(lookaheads([line('第三章失われた', 0, 0, 400, 60), line('記憶', 0, 70, 60)]), none)
  // Neither aligned at the start nor centred on the same axis.
  assert.deepEqual(lookaheads([line('それぞれの決意を', 0, 0, 240), line('胸に', 100, 40, 60)]), none)
  // Running past the line above: a speaker's name over their dialogue, a longer menu entry.
  assert.deepEqual(lookaheads([line('ルッカ', 0, 0, 90), line('もう完成したよ。広場へ', 0, 40, 330)]), none)
  // A different direction.
  assert.deepEqual(lookaheads([line('横書きの行で', 0, 0, 180), column('縦', 10, 40, 30)]), none)
  // Speech bubbles (Manga OCR) are passages of their own, however close.
  assert.deepEqual(
    lookaheads([
      column('吹き出し', 140, 0, 120, 30, { bubble: true }),
      column('ふたつめ', 100, 0, 120, 30, { bubble: true })
    ]),
    none
  )
  // A line in between is the next one, not the one past it.
  assert.deepEqual(lookaheads([line('吾輩は猫で', 0, 0, 150), line('ある', 0, 80, 60), line('名前は', 0, 40, 90)]), [
    '名前はある',
    '',
    'ある'
  ])
})

test('line blocks: a paragraph of several boxes keeps its own end', () => {
  // Cloud-style words of one paragraph, and a line block under them: only blocks carry on.
  assert.deepEqual(
    lookaheads([
      chunk('食べ', 0, 0, { groupId: 'p' }),
      chunk('ました', 40, 0, { groupId: 'p' }),
      line('走っている', 0, 30, 70, 20)
    ]),
    ['ました', '', '']
  )
})

test('line blocks: the vendored scanner reads a wrapped word whole from its first half', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view([line('おはよう日本デジ', 0, 0, 240), line('タル性暴力防ぐ', 0, 40, 200)]))
  renderer.setPointer(200, 10)
  renderer.updateProximity()
  const root = toDom({
    ...element('div'),
    className: 'words',
    style: { position: 'absolute' },
    children: host.children
  })
  const text = find(root.childNodes[0], 'ocr-word-current').childNodes[0]
  assert.equal(text.nodeValue, 'おはよう日本デジ')
  assert.equal(new DOMTextScanner(text, 6, false, true).seek(4).content, 'デジタル')
  // The second line's own text ends its lookups: nothing runs back or on from it.
  const second = find(root.childNodes[1], 'ocr-word-current').childNodes[0]
  assert.equal(new DOMTextScanner(second, 5, false, true).seek(16).content, '防ぐ')
})

test('line blocks: in Spanish, a word a line broke with a hyphen reads whole, the hyphen drawn but not read', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render({
    ...view([line('No sabía que esta-', 0, 0, 240), line('ba aquí.', 0, 40, 110)]),
    grouping: { enabled: false, filterSmallText: false, language: 'es' }
  })
  const root = toDom({
    ...element('div'),
    className: 'words',
    style: { position: 'absolute' },
    children: host.children
  })
  const current = root.childNodes
    .map((box) => find(box, 'ocr-word-current'))
    .find((node) => node?.childNodes[0]?.nodeValue?.startsWith('No'))
  const text = current.childNodes[0]
  assert.equal(text.nodeValue, 'No sabía que esta')
  // The hyphen is still drawn, by a pseudo-element (overlay-text.css), never as text.
  const hyphen = find(current, 'ocr-hyphen')
  assert.equal(hyphen.childNodes.length, 0)
  assert.match(overlayHtml, /\.ocr-hyphen::after \{\s*content: attr\(data-hyphen\);/)
  assert.equal(new DOMTextScanner(text, 13, false, true).seek(6).content, 'estaba')
  // Without the language set (Japanese), the line is as it was.
  const plain = element()
  new TextOverlayRenderer(plain).render(view([line('No sabía que esta-', 0, 0, 240), line('ba aquí.', 0, 40, 110)]))
  assert.equal(lookaheadOf(plain, 'No sabía que esta-'), 'ba aquí.')
})
