import { test } from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'
let created = 0
function element(tag = 'div') {
  created++
  const e = {
    tag,
    children: [],
    get parentNode() {
      return this.parent
    },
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
    addEventListener(k, f, options) {
      this.listeners[k] = f
      options?.signal?.addEventListener('abort', () => {
        delete this.listeners[k]
      })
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
  return e
}
globalThis.window = {
  addEventListener() {},
  removeEventListener() {},
  getSelection() {
    return null
  }
}
globalThis.document = {
  addEventListener() {},
  removeEventListener() {},
  createElement: element,
  createDocumentFragment: () => element('fragment'),
  createTextNode: (text) => ({ ...element('text'), textContent: text })
}
globalThis.requestAnimationFrame = () => 1
const { TextOverlayRenderer, continuations } = await load('render.js')
const { normalizeOcrResult } = await load('ocr-result.ts')
const word = (text, x) => ({
  description: text,
  boundingPoly: {
    vertices: [
      { x, y: 0 },
      { x: x + 30, y: 0 },
      { x: x + 30, y: 20 },
      { x, y: 20 }
    ]
  }
})
const info = {
  full_width: 300,
  full_height: 100,
  crop_pixels: [0, 0, 300, 100],
  source_bounds: { x: 0, y: 0, width: 300, height: 100 }
}
const view = (words, extras = {}) => ({
  annotations: [word('aggregate', 0), ...words],
  info,
  origin: { x: 0, y: 0, width: 300, height: 100 },
  grouping: { enabled: false, filterSmallText: false },
  opacity: 60,
  scanning: false,
  ...extras
})

test('OneOCR line renders one contiguous lookup target and font size in both overlay modes', () => {
  const result = normalizeOcrResult(
    {
      groups: [
        {
          id: 'oneocr-line-0',
          text: '日本語を勉強しています。',
          bbox: [10, 10, 280, 44],
          orientation: 'horizontal',
          linePolygons: [
            [
              [10, 10],
              [280, 10],
              [280, 44],
              [10, 44]
            ]
          ]
        }
      ],
      textAnnotations: [word('日', 10), word('本', 65), word('語', 95)]
    },
    'oneocr'
  )
  for (const enabled of [false, true]) {
    const host = element()
    const renderer = new TextOverlayRenderer(host)
    renderer.render(view([], { annotations: result.textAnnotations, grouping: { enabled, filterSmallText: false } }))
    assert.equal(host.children.length, 1)
    const texts = []
    const sizes = new Set()
    const visit = (node, inheritedSize) => {
      const size = node.style?.fontSize || inheritedSize
      if (node.textContent && node.className !== 'ocr-lookahead') {
        texts.push(node.textContent)
        sizes.add(size)
      }
      for (const child of node.children ?? []) visit(child, size)
    }
    visit(host.children[0])
    assert.ok(texts.includes('日本語を勉強しています。'))
    assert.equal(sizes.size, 1, 'a line must not size its characters independently')
    renderer.destroy()
  }
})

test('unchanged text and scanning toggles do not replace nodes or allocate new words', () => {
  const host = element(),
    r = new TextOverlayRenderer(host)
  r.render(view([word('猫', 0), word('犬', 60)]))
  const nodes = [...host.children],
    before = created
  r.render(view([word('猫', 0), word('犬', 60)], { scanning: true, info: { ...info, total_ms: 999 } }))
  assert.deepEqual(host.children, nodes)
  assert.equal(created, before)
  assert.ok(host.children.every((n) => n.className === 'ocr-word'))
})
test('changing a HUD word preserves the dialogue node, hover and lookup state', () => {
  const host = element(),
    r = new TextOverlayRenderer(host)
  r.render(view([word('猫', 0), word('HP12', 60)]))
  const stable = host.children[0],
    oldHud = host.children[1],
    text = stable.querySelector('.ocr-word-current')
  r.lastLookupIndex = 0
  r.selectionIndices.add(0)
  const change = r.render(view([word('猫', 0), word('HP11', 60)]))
  assert.equal(host.children[0], stable)
  assert.equal(stable.querySelector('.ocr-word-current'), text)
  assert.notEqual(host.children[1], oldHud)
  assert.equal(r.lastLookupIndex, 0)
  assert.ok(r.selectionIndices.has(0))
  assert.deepEqual(change, { created: 1, retained: 1, removed: 1 })
})
test('removing a preceding word preserves the remaining node and reindexes its interactions', () => {
  const host = element(),
    r = new TextOverlayRenderer(host)
  r.render(view([word('HP12', 0), word('猫', 60)]))
  const stable = host.children[1]
  r.lastLookupIndex = 1
  r.selectionIndices.add(1)
  r.render(view([word('猫', 60)]))
  assert.equal(host.children[0], stable)
  assert.equal(stable.ocrIndex, 0)
  assert.equal(r.lastLookupIndex, 0)
  assert.ok(r.selectionIndices.has(0))
  r.clear()
  assert.equal(host.children.length, 0)
  r.render(view([word('猫', 60)]))
  assert.notEqual(host.children[0], stable)
})
test('a box fades in once: after that, being moved never replays it, and a render does not cut it short', () => {
  const host = element(),
    r = new TextOverlayRenderer(host)
  const faded = (box) => host.listeners.animationend({ currentTarget: host, target: box, animationName: 'ocr-appear' })
  r.render(view([word('猫', 60), word('犬', 120)]))
  const [cat, dog] = host.children
  // Drawn again straight away (Auto OCR redraws several times a second): still fading in, so the
  // fade runs on rather than stopping (`[data-settled]` would end it, overlay-text.css).
  r.render(view([word('猫', 60), word('犬', 120)]))
  assert.ok(!('settled' in cat.dataset) && !('settled' in dog.dataset))
  // Its fade done, a box is settled.
  faded(cat)
  faded(dog)
  assert.ok('settled' in cat.dataset && 'settled' in dog.dataset)
  // A box comes in ahead of them (an icon read as text) and goes again: they move, and stay settled.
  r.render(view([word('i', 0), word('猫', 60), word('犬', 120)]))
  const icon = host.children[0]
  assert.deepEqual(host.children, [icon, cat, dog])
  assert.ok(!('settled' in icon.dataset), 'the new box fades in')
  r.render(view([word('猫', 60), word('犬', 120)]))
  assert.deepEqual(host.children, [cat, dog])
  assert.ok('settled' in cat.dataset && 'settled' in dog.dataset)
  // Another animation ending inside the box says nothing about its own.
  r.render(view([word('i', 0), word('猫', 60), word('犬', 120)]))
  host.listeners.animationend({
    currentTarget: host,
    target: host.children[0].children[0],
    animationName: 'ocr-appear'
  })
  assert.ok(!('settled' in host.children[0].dataset))
  r.clear()
})
test('moving the selected source updates actual word placement rather than caching stale coordinates', () => {
  const host = element(),
    r = new TextOverlayRenderer(host)
  r.render(view([word('猫', 0)]))
  const old = host.children[0]
  r.render(view([word('猫', 0)], { bounds: { x: 100, y: 0, width: 300, height: 100 } }))
  assert.notEqual(host.children[0], old)
  assert.equal(host.children[0].style.left, '100px')
})
test('grouped text also survives a scan status toggle', () => {
  const host = element(),
    r = new TextOverlayRenderer(host)
  const v = view([word('猫', 0)], {
    grouping: { enabled: true, filterSmallText: false, proximityThreshold: 20 }
  })
  r.render(v)
  const stable = host.children[0]
  r.render({ ...v, scanning: true })
  assert.equal(host.children[0], stable)
  assert.equal(stable.className, 'ocr-group')
})

test('small OCR box jitter preserves text nodes but cannot accumulate into a drifting anchor', () => {
  const host = element(),
    r = new TextOverlayRenderer(host)
  r.render(view([word('猫', 10)]))
  const stable = host.children[0]
  r.render(view([word('猫', 11)]))
  assert.equal(host.children[0], stable)
  r.render(view([word('猫', 12)]))
  assert.equal(host.children[0], stable)
  assert.equal(r.words[0].box.x, 10, 'proximity and hit geometry retain the same anchor')
  r.render(view([word('猫', 13)]))
  assert.notEqual(host.children[0], stable)
})
test('even a one-point actual source movement bypasses OCR jitter tolerance', () => {
  const host = element(),
    r = new TextOverlayRenderer(host)
  r.render(view([word('猫', 10)]))
  const stable = host.children[0]
  r.render(view([word('猫', 10)], { bounds: { x: 1, y: 0, width: 300, height: 100 } }))
  assert.notEqual(host.children[0], stable)
  assert.equal(host.children[0].style.left, '11px')
})

test('vertical words retain direction through geometry mapping and light like any other', () => {
  const host = element(),
    renderer = new TextOverlayRenderer(host)
  renderer.render(view([{ ...word('縦書き', 20), isVertical: true, orientation: 'vertical', groupId: 'v' }]))
  assert.match(host.children[0].className, /ocr-vertical/)
  renderer.setPointer(25, 10)
  renderer.updateProximity()
  // Hovered: the card (`data-lit`, overlay-text.css), and nothing inline that moves the text.
  assert.equal(host.children[0].dataset.lit, '')
  assert.equal(host.children[0].style.borderBottom, undefined)
  assert.equal(host.children[0].style.borderRight, undefined)
  renderer.setPointer(500, 500)
  renderer.updateProximity()
  assert.equal(host.children[0].dataset.lit, undefined)
  renderer.destroy()
})

test('grouped overlay never merges separately identified bubbles or extends lookup across them', () => {
  const host = element(),
    renderer = new TextOverlayRenderer(host)
  renderer.render(
    view(
      [
        { ...word('泡一', 10), groupId: 'a', granularity: 'block', bubble: true, isVertical: true },
        { ...word('泡二', 42), groupId: 'b', granularity: 'block', bubble: true, isVertical: true }
      ],
      { grouping: { enabled: true, filterSmallText: true, proximityThreshold: 1000 } }
    )
  )
  assert.equal(host.children.length, 2)
  assert.match(host.children[0].className, /ocr-vertical/)
  assert.equal(host.children[0].querySelector('.ocr-lookahead').textContent, '')
  renderer.destroy()
})

test('grouped overlay merges nearby blocks that are not bubbles (Live Text lines, Google Lens paragraphs)', () => {
  const host = element(),
    renderer = new TextOverlayRenderer(host)
  renderer.render(
    view(
      [
        { ...word('一行目', 10), groupId: 'livetext-line-0', granularity: 'block' },
        { ...word('二行目', 42), groupId: 'livetext-line-1', granularity: 'block' }
      ],
      { grouping: { enabled: true, filterSmallText: true, proximityThreshold: 1000 } }
    )
  )
  assert.equal(host.children.length, 1)
  renderer.destroy()
})

test('a grouped region rests as a highlight and lights as its card only when hovered, as a word box does', () => {
  globalThis.cancelAnimationFrame ??= () => {}
  const host = element(),
    renderer = new TextOverlayRenderer(host)
  renderer.render(
    view([word('一行目', 10), word('二行目', 42)], {
      grouping: { enabled: true, filterSmallText: false, proximityThreshold: 1000 }
    })
  )
  assert.equal(host.children.length, 1)
  const [region] = renderer.regions
  assert.equal(region.element, host.children[0])
  renderer.setPointer(-5000, -5000)
  renderer.flushPointer()
  assert.equal('lit' in region.element.dataset, false)
  renderer.setPointer(region.centerX, region.centerY)
  renderer.flushPointer()
  assert.equal(region.element.dataset.lit, '')
  renderer.setPointer(region.box.x + region.box.width + 400, region.centerY)
  renderer.flushPointer()
  assert.equal('lit' in region.element.dataset, false)
  renderer.destroy()
})

test('a word box carries what it sits on, for Blend cards to fill with', () => {
  const host = element(),
    renderer = new TextOverlayRenderer(host)
  const surface = { top: '#1a2343', bottom: '#20223a', ink: 'light' }
  renderer.render(view([{ ...word('猫', 10), surface }, word('犬', 60)]))
  const [cat, dog] = host.children
  assert.equal(cat.dataset.surface, 'light')
  assert.equal(cat.style['--ocr-surface-top'], '#1a2343')
  assert.equal(cat.style['--ocr-surface-bottom'], '#20223a')
  assert.equal('surface' in dog.dataset, false)
  renderer.destroy()
})

test("a grouped region combines its boxes' readings for Blend: top from the top box, bottom from the bottom one", () => {
  const host = element(),
    renderer = new TextOverlayRenderer(host)
  const line = (text, y, surface) => ({
    description: text,
    surface,
    boundingPoly: {
      vertices: [
        { x: 10, y },
        { x: 200, y },
        { x: 200, y: y + 20 },
        { x: 10, y: y + 20 }
      ]
    }
  })
  renderer.render(
    view(
      [
        line('一行目', 0, { top: '#101830', bottom: '#141c34', ink: 'light' }),
        line('二行目', 26, { top: '#141c34', bottom: '#182038', ink: 'light' }),
        line('三行目', 52, { top: '#182038', bottom: '#1c243c', ink: 'dark' })
      ],
      { grouping: { enabled: true, filterSmallText: false, proximityThreshold: 1000 } }
    )
  )
  assert.equal(host.children.length, 1)
  const [region] = host.children
  assert.equal(region.dataset.surface, 'light')
  assert.equal(region.style['--ocr-surface-top'], '#101830')
  assert.equal(region.style['--ocr-surface-bottom'], '#1c243c')
  renderer.destroy()
})

test("a group's lines are one inline flow, so a lookup's sentence and words run on from line to line", () => {
  // An absolutely positioned run ends Yomitan's scan: each line (or piece of one) was a sentence
  // of its own on the card, and a word wrapped onto the next line could not be found.
  const host = element(),
    renderer = new TextOverlayRenderer(host)
  renderer.render(
    view([word('ダッシュで', 10), word('走り回って', 42)], {
      grouping: { enabled: true, filterSmallText: false, proximityThreshold: 1000 }
    })
  )
  const body = host.children[0].querySelector('.ocr-runs')
  assert.ok(body.style.width && body.style.height, "the flow is laid in the card's padding box")
  const runs = body.children.filter((child) => child.className === 'ocr-run')
  assert.ok(runs.length >= 2)
  for (const run of runs) {
    assert.equal(run.style.width, undefined, 'a run is a zero-size inline block, not a sized absolute box')
    assert.equal(run.style.height, undefined)
    assert.ok(run.style.left && run.style.top && run.style.fontSize)
  }
  renderer.destroy()
})

test('continuations preserve input order on ties and include tall noncandidate blockers', () => {
  const block = (x, y) => ({ x, y, width: 8, height: 20, granularity: 'block' })
  const boxes = [block(20, 0), block(36, 26), block(4, 26)]
  assert.deepEqual(continuations(boxes), [1, -1, -1])
  const blocker = { ...block(20, -100), height: 130, bubble: true }
  assert.deepEqual(continuations([...boxes, blocker]), [-1, -1, -1, -1])
  const vertical = boxes.map((b) => ({
    ...b,
    orientation: 'vertical',
    x: -b.y - b.height,
    y: b.x,
    width: b.height,
    height: b.width
  }))
  assert.deepEqual(continuations(vertical), [1, -1, -1])
})

test('delegated interaction follows a moved word and ignores enters on its glyphs', (t) => {
  const host = element()
  let activity = 0,
    lookups = 0,
    escapes = 0
  const r = new TextOverlayRenderer(host, { onActivity: () => activity++, onLookupStart: () => lookups++ })
  const before = [globalThis.KeyboardEvent, globalThis.MouseEvent, document.dispatchEvent]
  t.after(() => {
    ;[globalThis.KeyboardEvent, globalThis.MouseEvent, document.dispatchEvent] = before
  })
  globalThis.KeyboardEvent = globalThis.MouseEvent = class {
    constructor(type, options) {
      this.type = type
      Object.assign(this, options)
    }
  }
  document.dispatchEvent = (e) => {
    assert.equal(e.key, 'Escape')
    escapes++
  }
  r.render(view([word('犬', 0), word('猫', 60)]))
  const cat = host.children[1]
  r.render(view([word('猫', 60)]))
  assert.equal(host.children[0], cat)
  const glyph = r.words[0].current
  glyph.closest = () => cat
  cat.dispatchEvent = (e) => {
    assert.equal(e.type, 'mousedown')
    assert.equal(e.clientX, 62)
  }
  host.listeners.mouseenter({ target: glyph })
  assert.equal(escapes, 0)
  host.listeners.mouseenter({ target: cat })
  host.listeners.mousemove({ target: glyph })
  const click = { target: glyph, clientX: 62, clientY: 10, preventDefault() {}, stopPropagation() {} }
  host.listeners.click(click)
  assert.equal(r.lastLookupIndex, 0)
  host.listeners.click(click)
  assert.equal(r.lastLookupIndex, null)
  assert.equal(activity, 4)
  assert.equal(lookups, 1)
  assert.equal(escapes, 2)
  r.destroy()
  assert.deepEqual(host.listeners, {})
})

test('equal words keep their exact nodes when the two nudge windows overlap', () => {
  const host = element()
  const renderer = new TextOverlayRenderer(host)
  renderer.render(view([word('同', 10), word('同', 12)]))
  const [left, right] = host.children
  renderer.render(view([word('同', 12), word('同', 10)]))
  assert.equal(host.children[0], right)
  assert.equal(host.children[1], left)
  renderer.destroy()
})

test('plain words can share a detached style template without sharing text or interaction state', (t) => {
  let clones = 0
  function clonable(tag) {
    const node = element(tag)
    Object.defineProperties(node, {
      firstElementChild: { get: () => node.children[0] },
      lastElementChild: { get: () => node.children.at(-1) }
    })
    node.cloneNode = (deep) => {
      if (tag === 'div') clones++
      const copy = clonable(tag)
      copy.className = node.className
      copy.textContent = node.textContent
      Object.assign(copy.style, node.style)
      Object.assign(copy.dataset, node.dataset)
      if (deep) for (const child of node.children) copy.append(child.cloneNode(true))
      return copy
    }
    return node
  }
  t.mock.method(document, 'createElement', clonable)
  const renderer = new TextOverlayRenderer(element())
  renderer.render(view([word('猫', 0), word('犬', 60), word('鳥', 120)]))
  assert.equal(clones, 2)
  const [cat, dog, bird] = renderer.words
  assert.equal(dog.element.style.left, '60px')
  assert.equal(dog.current.textContent, '犬')
  assert.equal(dog.lookahead.textContent, '鳥')
  assert.equal(bird.lookahead.textContent, '')
  assert.equal(cat.current.textContent, '猫')
  assert.equal(dog.element.ocrIndex, 1)
  assert.notEqual(cat.element.renderKey, dog.element.renderKey)
  renderer.setPointer(65, 10)
  renderer.flushPointer()
  assert.ok('lit' in dog.element.dataset)
  assert.ok(!('lit' in cat.element.dataset))
  renderer.destroy()
})

test('cached hit targets follow selection growth and restore consumed words on clear', (t) => {
  const renderer = new TextOverlayRenderer(element())
  const origin = { x: 10, y: 0 }
  renderer.render(view([word('日', 0), word('本', 60)]))
  const normal = renderer.hitRects(origin)
  assert.equal(normal.length, 2)
  const previous = globalThis.getComputedStyle
  t.after(() => {
    globalThis.getComputedStyle = previous
  })
  globalThis.getComputedStyle = () => ({ opacity: '1', visibility: 'visible', display: 'flex' })
  renderer.words[0].element.getBoundingClientRect = () => ({ x: 0, y: 0, width: 90, height: 20 })
  renderer.extension = { index: 0, text: '本' }
  renderer.consumedIndices.add(1)
  renderer.applySelectionMarks()
  assert.deepEqual(renderer.cachedHitRects(origin), [{ ...normal[0], width: 90 }])
  renderer.extension = null
  renderer.consumedIndices.clear()
  renderer.applySelectionMarks()
  assert.deepEqual(renderer.cachedHitRects(origin), normal)
  renderer.destroy()
})
