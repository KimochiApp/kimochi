/** Readings in the paragraphs an engine reads (ui/readings.ts). */
import test from 'node:test'
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'
import { load } from './load.mjs'

const { withoutReadings } = await load('readings.ts')

/** The scan's one way to an engine, with the settings it reads, in one bundle. */
async function loadScan() {
  const { outputFiles } = await build({
    stdin: {
      contents: "export { recognize } from './ocr.js'; export { loadSettings } from './native.js'",
      resolveDir: fileURLToPath(new URL('../ui', import.meta.url))
    },
    bundle: true,
    write: false,
    format: 'esm',
    platform: 'neutral'
  })
  return import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString('base64')}`)
}

/** A paragraph as an engine supplies it, from its lines: [text, left, top, right, bottom]. */
const paragraph = (lines, over = {}) => ({
  id: lines[0][0],
  text: lines.map(([text]) => text).join('\n'),
  bbox: [1, 2, 3, 4].map((side) => Math[side < 3 ? 'min' : 'max'](...lines.map((line) => line[side]))),
  orientation: 'horizontal',
  linePolygons: lines.map(([, l, t, r, b]) => [
    [l, t],
    [r, t],
    [r, b],
    [l, b]
  ]),
  lineSegments: lines.map(([text, ...bbox]) => [{ text, bbox }]),
  ...over
})
const textsOf = (groups) => withoutReadings(groups).map((group) => group.text)

// What Google Lens answered for pictures of a menu, a dialogue box and a title screen drawn with
// readings over the kanji: each reading a line of its own, before the line it is over.
const LENS = {
  menu: [
    [
      ['の', 140, 1, 159, 12],
      ['そそ', 231, 0, 267, 13],
      ['011 飲んで注いで', 49, 15, 333, 50]
    ],
    [['012 バームクーヘンを切り分けて', 49, 71, 568, 119]],
    [
      ['めいてん', 133, 140, 200, 155],
      ['013 名店をたずねて', 50, 154, 368, 191]
    ],
    [
      ['はいたつ たつじん', 134, 211, 302, 225],
      ['015 配達の達人2', 48, 228, 328, 260]
    ],
    [
      ['しゅっこう', 268, 282, 340, 296],
      ['016 ムダなく出航', 50, 296, 340, 331]
    ],
    [
      ['しゅっせきばんごう', 136, 352, 266, 367],
      ['017 出席番号', 49, 368, 267, 401]
    ]
  ],
  talk: [
    [
      ['てい', 305, 225, 340, 236],
      ['げんかん', 376, 224, 441, 238],
      ['アリンストン邸の玄関のベルを', 106, 239, 576, 273]
    ],
    [['鳴らしてみよう。はい、わかった!', 105, 301, 632, 346]]
  ],
  title: [
    [
      ['まほうがっこう', 60, 11, 292, 28],
      ['じょうき', 377, 12, 489, 28],
      ['みやこ', 563, 14, 620, 27],
      ['魔法学校と蒸気の都', 47, 27, 620, 91]
    ],
    [['はじめから', 50, 153, 178, 178]],
    [['つづきから', 47, 207, 177, 232]],
    [['せってい', 48, 266, 152, 287]]
  ]
}

test('the lines of readings Google Lens puts in a paragraph are dropped', () => {
  const read = (name) => textsOf(LENS[name].map((lines) => paragraph(lines)))
  assert.deepEqual(read('menu'), [
    '011 飲んで注いで',
    '012 バームクーヘンを切り分けて',
    '013 名店をたずねて',
    '015 配達の達人2',
    '016 ムダなく出航',
    '017 出席番号'
  ])
  assert.deepEqual(read('talk'), ['アリンストン邸の玄関のベルを', '鳴らしてみよう。はい、わかった!'])
  assert.deepEqual(read('title'), ['魔法学校と蒸気の都', 'はじめから', 'つづきから', 'せってい'])
})

test('what is left of a paragraph is its own: box, line places and words', () => {
  const [group] = withoutReadings([paragraph(LENS.menu[3], { surface: { ink: 'light' } })])
  assert.deepEqual(group.bbox, [48, 228, 328, 260])
  assert.equal(group.linePolygons.length, 1)
  assert.deepEqual(group.lineSegments, [[{ text: '015 配達の達人2', bbox: [48, 228, 328, 260] }]])
  assert.deepEqual(group.surface, { ink: 'light' })
})

test('a paragraph of nothing but the readings of another goes', () => {
  assert.deepEqual(
    textsOf([paragraph([['うんが', 60, 10, 120, 24]]), paragraph([['運河レストラン', 58, 26, 300, 60]])]),
    ['運河レストラン']
  )
})

test('readings to the right of a column are dropped', () => {
  const vertical = { orientation: 'vertical' }
  assert.deepEqual(
    textsOf([
      paragraph(
        [
          ['まほう', 92, 10, 106, 70],
          ['魔法の剣', 50, 8, 90, 180]
        ],
        vertical
      )
    ]),
    ['魔法の剣']
  )
})

test('kana that is no reading stays: a speaker, a line of the same size, text further off or below', () => {
  const kept = [
    // A name over what is said, smaller than it, but not as small as readings are.
    [
      ['マリエ', 60, 10, 130, 34],
      ['今日はいい天気ですね', 58, 40, 420, 74]
    ],
    [
      ['はい', 60, 10, 130, 44],
      ['今日はいい天気ですね', 58, 46, 420, 80]
    ],
    [
      ['つづく', 60, 10, 110, 24],
      ['今日はいい天気ですね', 58, 46, 420, 80]
    ],
    [
      ['今日はいい天気ですね', 58, 10, 420, 44],
      ['つづく', 60, 46, 110, 60]
    ]
  ]
  for (const lines of kept) assert.deepEqual(textsOf([paragraph(lines)]), [lines.map(([text]) => text).join('\n')])
})

test('a paragraph whose lines are not placed, one for one, is left as it is', () => {
  const groups = [
    { id: 'a', text: 'よみ\n読み', bbox: null, orientation: 'horizontal' },
    {
      ...paragraph([
        ['よみ', 10, 0, 40, 12],
        ['読み', 10, 14, 80, 48]
      ]),
      linePolygons: []
    }
  ]
  assert.deepEqual(withoutReadings(groups), groups)
})

test('a scan leaves readings out as the small-text setting and the language say', async () => {
  const settings = {}
  globalThis.__TAURI__ = {
    core: {
      invoke: async (command) =>
        command === 'settings_all'
          ? settings
          : command === 'ocr_frame'
            ? { id: 7, ocr: { groups: [paragraph(LENS.menu[3])], engine: 'googlelens', geometry: true } }
            : null
    },
    event: { listen: async () => () => {} }
  }
  try {
    const { recognize, loadSettings } = await loadScan()
    const scanned = async (stored, language) => {
      Object.assign(settings, { textOverlayGrouping: stored, language })
      await loadSettings()
      return recognize({ id: 7 }, { ocrMode: 'googlelens' })
    }
    const on = await scanned({ filterSmallText: true }, 'ja')
    assert.equal(on.fullText, '015 配達の達人2')
    assert.deepEqual(
      on.textAnnotations.map((a) => a.description),
      ['015 配達の達人2', '015 配達の達人2']
    )
    assert.equal((await scanned(undefined, 'ja')).fullText, '015 配達の達人2', 'on unless turned off')
    const whole = 'はいたつ たつじん\n015 配達の達人2'
    assert.equal((await scanned({ filterSmallText: false }, 'ja')).fullText, whole)
    assert.equal((await scanned({ filterSmallText: true }, 'en')).fullText, whole)
  } finally {
    delete globalThis.__TAURI__
  }
})
