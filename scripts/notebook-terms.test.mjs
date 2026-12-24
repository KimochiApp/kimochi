/**
 * The Notebook's terms on the overlay (#496, ui/notebook-match.ts, ui/notebook-terms.js): where they
 * are found, that each is one stop however the dictionary split it, and that its card takes the
 * place of the dictionary's pop-up without a late answer bringing it back.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { load } from './load.mjs'

const { findMatches, orderPatterns, standsAlone } = await load('notebook-match.ts')
const { findTerms, applyTerms, createNotebookTerms } = await load('notebook-terms.js')
const { WordCursor, characterUnits, segmentAcross, segmentText } = await load('word-nav.js')
const { sentenceTokens, sentenceLines } = await load('game-dictionary.js')
const { isApiEngine } = await load('settings.ts')

const patterns = (...texts) => orderPatterns(texts.map((text) => ({ entryId: `id-${text}`, text, priority: 1 })))
const found = (text, spaces, ...texts) =>
  findMatches(patterns(...texts), text, standsAlone(spaces)).map((m) => text.slice(m.start, m.end))
const line = (text, x = 0, extra = {}) => ({
  text,
  vertical: false,
  box: { x, y: 0, width: text.length * 20, height: 20 },
  ...extra
})
const tokens = (text, ...lengths) => {
  let at = 0
  return lengths.map((length) => {
    const start = at
    at += length
    return { start, end: at, text: text.slice(start, at), word: true }
  })
}
const stops = (units) => new WordCursor(units).words.map((word) => word.text + (word.notebook ? '*' : ''))

test('the longest term at a place wins, and terms never overlap', () => {
  assert.deepEqual(found('神宮寺レンと神宮寺', false, '神宮寺', '神宮寺レン'), ['神宮寺レン', '神宮寺'])
})

test('two entries with one name: the higher priority has it', () => {
  const ordered = orderPatterns([
    { entryId: 'alias', text: '光', priority: 1 },
    { entryId: 'name', text: '光', priority: 5 }
  ])
  assert.deepEqual(ordered, [{ entryId: 'name', text: '光', priority: 5 }])
})

test('Japanese: a term inside a longer word is not it', () => {
  assert.deepEqual(found('観光で光と会う', false, '光'), ['光'])
  assert.equal(findMatches(patterns('光'), '観光で光と会う', standsAlone(false))[0].start, 3)
  assert.deepEqual(found('レナードとレナ', false, 'レナ'), ['レナ'])
  // Kanji names run into titles, particles and other kanji: more than one stands on its own.
  assert.deepEqual(found('神宮寺先輩', false, '神宮寺'), ['神宮寺'])
  assert.deepEqual(found('マリエが', false, 'マリエ'), ['マリエ'])
})

test('a longer term that is part of a word gives way to a shorter one that is not', () => {
  assert.deepEqual(found('山田レナード', false, '山田レナ', '山田'), ['山田'])
})

test('a language with spaces: whole words only', () => {
  assert.deepEqual(found('Ann met Annual Ann.', true, 'Ann'), ['Ann', 'Ann'])
  assert.deepEqual(found('Élodie and Lodi', true, 'lodie'), [])
})

test('a term OCR split across boxes is found, but not across boxes apart', () => {
  const joined = [line('神宮'), line('寺です', 40)]
  assert.deepEqual(
    findTerms(joined, patterns('神宮寺')).map(({ unit, start, end }) => [unit, start, end]),
    [[0, 0, 3]]
  )
  // A kanji in the next box over is only a neighbour where the two touch.
  assert.equal(findTerms([line('光'), line('景色', 20)], patterns('光')).length, 0)
  assert.equal(findTerms([line('光'), line('景色', 200)], patterns('光')).length, 1)
})

test('spaced words in boxes of their own: a two-word term spans them', () => {
  const words = { spaces: true }
  const units = [line('Mary'), line('Ann', 100), line('ran', 180)]
  const terms = findTerms(units, patterns('Mary Ann'), words)
  assert.deepEqual(
    terms.map(({ unit, start, end, text }) => [unit, start, end, text]),
    [[0, 0, 7, 'Mary Ann']]
  )
})

test('a term the dictionary split is one stop, and what it leaves of a word is one too', () => {
  const text = 'マリエルは海へ'
  const units = [{ ...line(text), tokens: tokens(text, 2, 4, 1) }]
  // マリ|エルは海|へ
  assert.deepEqual(stops(applyTerms(units, findTerms(units, patterns('マリエル')))), ['マリエル*', 'は海', 'へ'])
})

test('a term no dictionary has is a stop, by word and by character', async () => {
  const units = [line('ヴォルグと行く')]
  const terms = (list) => applyTerms(list, findTerms(list, patterns('ヴォルグ')))
  const segmented = await segmentAcross(units, (text) => segmentText(text, null))
  assert.equal(stops(terms(segmented))[0], 'ヴォルグ*')
  assert.deepEqual(stops(terms(characterUnits(segmented))), ['ヴォルグ*', 'と', '行', 'く'])
})

test('a term across two boxes takes the start of the next one', () => {
  const units = [
    { ...line('神宮'), tokens: tokens('神宮', 2) },
    { ...line('寺です', 40), tokens: tokens('寺です', 1, 2) }
  ]
  assert.deepEqual(stops(applyTerms(units, findTerms(units, patterns('神宮寺')))), ['神宮寺*', 'です'])
})

test('nothing in the Notebook: the units are left alone', () => {
  const units = [{ ...line('海'), tokens: tokens('海', 1) }]
  assert.equal(applyTerms(units, findTerms(units, [])), units)
})

test("the dictionary's match never grows over a term", () => {
  const text = '海マリエ'
  const units = [{ ...line(text), tokens: tokens(text, 1, 3) }]
  const cursor = new WordCursor(applyTerms(units, findTerms(units, patterns('マリエ'))))
  cursor.fit(4)
  assert.equal(cursor.current.text, '海')
  assert.equal(cursor.room(), 1)
})

test('the full-screen dictionary keeps a term whole and marks it', () => {
  const text = 'マリエと海'
  const units = applyTerms(
    [{ ...line(text), tokens: tokens(text, 2, 1, 1, 1) }],
    [{ unit: 0, start: 0, end: 3, text: 'マリエ', entryId: 'm' }]
  )
  const list = sentenceTokens(units).tokens
  assert.deepEqual([list[0].notebook, list[0].end - list[0].start], ['m', 3])
  const { lines } = sentenceLines(units)
  assert.equal(lines.flat().find((piece) => piece.text === 'マリエ').notebook, true)
})

test('the marks take the highlight colour, and fall back to the default for anything else', () => {
  const style = new Map()
  const layer = { style: { setProperty: (k, v) => style.set(k, v), removeProperty: (k) => style.delete(k) } }
  const client = createNotebookTerms({ layer, emit: async () => {}, listen: async () => {}, log() {} })
  client.setColor('#ffb224')
  assert.equal(style.get('--ocr-hl-rgb'), '255, 178, 36')
  client.setColor('nope')
  assert.equal(style.has('--ocr-hl-rgb'), false)
})

test('underlines off: only the line goes, by an attribute the stylesheet hides it with', () => {
  const attributes = new Set()
  const layer = { toggleAttribute: (name, on) => void (on ? attributes.add(name) : attributes.delete(name)) }
  const client = createNotebookTerms({ layer, emit: async () => {}, listen: async () => {}, log() {} })
  client.setUnderlines(false)
  assert.ok(attributes.has('data-no-underline'))
  client.setUnderlines(true)
  assert.equal(attributes.size, 0)
  const css = readFileSync(new URL('../ui/overlay-text.css', import.meta.url), 'utf8')
  assert.match(css, /#notebook-marks\[data-no-underline\] \.notebook-mark::after \{\s*display: none;/)
})

test('a term has no outline of its own, lit or not: the match outline setting has it', () => {
  const css = readFileSync(new URL('../ui/overlay-text.css', import.meta.url), 'utf8')
  const rules = [...css.matchAll(/([^{}]*\.notebook-mark[^{}]*)\{([^}]*)\}/g)]
  assert.ok(rules.length)
  for (const [, , body] of rules) assert.doesNotMatch(body, /outline|border:/)
})

// --- the card -----------------------------------------------------------------------------------

function terms(t, { replaces = false } = {}) {
  const saved = globalThis.window
  globalThis.window = { getSelection: () => null }
  t.after(() => (globalThis.window = saved))
  const listeners = new Map()
  const calls = []
  const client = createNotebookTerms({
    layer: {},
    units: () => [],
    stamp: () => [],
    charRects: () => null,
    covered: () => false,
    words: () => undefined,
    origin: () => ({ x: 100, y: 50 }),
    lookup: () => null,
    shown: (up) => calls.push(['shown', up]),
    quietEngine: () => calls.push(['quiet']),
    replaces: () => replaces,
    invoke: async (command, args) => void calls.push([command, args]),
    emit: async (event, payload) => void calls.push([event, payload]),
    listen: async (event, handler) => void listeners.set(event, handler),
    log: () => {}
  })
  const send = (event, payload) => listeners.get(event)({ payload })
  const answer = (card = { entry: { id: 'm' }, width: 320, height: 200 }) => {
    const [, request] = calls.findLast(([name]) => name === 'notebook:card-request')
    send('notebook:card', { id: request.id, card })
  }
  return { client, calls, send, answer, names: () => calls.map(([name]) => name) }
}
const term = { entryId: 'm', text: 'マリエ', rect: { left: 10, top: 20, width: 60, height: 20 }, sentence: 'マリエ。' }

test("a term's card opens beside it on the desktop, in place of the dictionary's pop-up", async (t) => {
  const { client, calls, answer } = terms(t)
  const opened = client.lookUp(term)
  assert.ok(calls.some(([name]) => name === 'quiet'))
  answer()
  assert.equal(await opened, true)
  const [, args] = calls.find(([name]) => name === 'show_popover')
  assert.equal(args.kind, 'notebook')
  assert.deepEqual(args.anchor, { x: 110, y: 70, width: 60, height: 20 })
  assert.equal(client.active.entryId, 'm')
})

test('dismissed before the Log answers, the card does not open', async (t) => {
  const { client, names, answer } = terms(t)
  const opened = client.lookUp(term)
  client.dismiss()
  answer()
  assert.equal(await opened, false)
  assert.ok(!names().includes('show_popover'))
  assert.equal(client.active, null)
})

test('an entry deleted meanwhile leaves nothing open', async (t) => {
  const { client, answer } = terms(t)
  const opened = client.lookUp(term)
  answer(null)
  assert.equal(await opened, false)
  assert.equal(client.active, null)
})

test('a card is asked for once, until the Notebook changes', async (t) => {
  const { client, send, answer, names } = terms(t)
  const requests = () => names().filter((name) => name === 'notebook:card-request').length
  const first = client.lookUp(term)
  answer()
  await first
  await client.lookUp(term)
  assert.equal(requests(), 1)
  send('notebook:terms', { patterns: [] })
  const again = client.lookUp(term)
  assert.equal(requests(), 2)
  answer()
  await again
})

test('closed by a click elsewhere, the card is over; a nested pop-up closing is not that', async (t) => {
  const { client, send, answer } = terms(t)
  const opened = client.lookUp(term)
  answer()
  await opened
  send('popover:hide', { level: 1 })
  assert.ok(client.active)
  send('popover:hide', { level: 0 })
  assert.equal(client.active, null)
})

test('on to an ordinary word: closed, unless the next pop-up takes its window', async (t) => {
  for (const replaces of [false, true]) {
    const { client, names, answer } = terms(t, { replaces })
    const opened = client.lookUp(term)
    answer()
    await opened
    client.leave()
    assert.equal(client.active, null)
    assert.equal(names().includes('hide_popover'), !replaces)
  }
})

test('the controller scrolls the card and presses its button; there are no entries to step', async (t) => {
  const { client, calls, answer } = terms(t)
  assert.equal(client.control({ focus: 'enter' }), false)
  const opened = client.lookUp(term)
  answer()
  await opened
  assert.equal(client.control({ focus: 'enter' }), true)
  assert.equal(client.control({ step: 1 }), false)
  client.control({ scroll: 40 })
  assert.deepEqual(
    calls.filter(([name]) => name === 'popover:control').map(([, payload]) => payload),
    [
      { scroll: undefined, focus: 'enter' },
      { scroll: 40, focus: undefined }
    ]
  )
})

// --- the overlay's own wiring (ui/overlay.js) -----------------------------------------------------

test('the underline setting is on by default, and the overlay follows it as it changes', () => {
  const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')
  const overlay = read('../ui/overlay.js')
  assert.match(overlay, /setUnderlines\(native\.getSetting\('overlayNotebookUnderlines'\) !== false\)/)
  assert.match(overlay, /if \([^)]*key === 'overlayNotebookUnderlines'[^)]*\) \{\s*applyOverlayStyle\(\)/)
  assert.match(read('../src-tauri/src/settings.rs'), /"overlayNotebookUnderlines": true/)
})

test('the full-screen dictionary follows the underline setting', () => {
  const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')
  assert.match(
    read('../ui/overlay.js'),
    /notebookUnderlines: \(\) => native\.getSetting\('overlayNotebookUnderlines'\) !== false/
  )
  assert.match(
    read('../ui/controller.js'),
    /toggleAttribute\?\.\('data-no-notebook-underline', context\.notebookUnderlines\?\.\(\) === false\)/
  )
  assert.match(
    read('../ui/game-dictionary.css'),
    /\[data-no-notebook-underline\] \.gd-notebook \{\s*text-decoration: none;/
  )
})

test('the controller can step into the card, whatever the dictionary', () => {
  const overlay = readFileSync(new URL('../ui/overlay.js', import.meta.url), 'utf8')
  const source = /\n {2}popupFocusable: (\(\) => \{[\s\S]*?\n {2}\}),\n/.exec(overlay)?.[1]
  assert.ok(source, 'overlay.js says whose pop-up the controller can step into')
  const focusable = ({ active = null, hosted = false, popupType = 'builtin', engine = null }) =>
    new Function('notebook', 'extensionHosted', 'extensionHost', 'setting', 'isApiEngine', `return (${source})()`)(
      { active },
      hosted,
      () => engine,
      () => ({ popupType }),
      isApiEngine
    )
  for (const engine of [{}, { popupType: 'custom-api' }, { hosted: true }])
    assert.equal(focusable({ ...engine, active: {} }), true)
  // The dictionary's own pop-up, on its own or opened from inside the card: that engine's answer.
  for (const active of [null, { nested: true }]) {
    assert.equal(focusable({ active }), true)
    assert.equal(focusable({ active, popupType: 'custom-api' }), false)
    assert.equal(focusable({ active, popupType: 'fushi' }), false)
    assert.equal(focusable({ active, hosted: true }), false)
    assert.equal(focusable({ active, hosted: true, engine: { popupFocusable: () => true } }), true)
  }
})
