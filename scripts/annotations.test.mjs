import { test } from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'

const {
  filterSmallTextAnnotations,
  buildFilteredText,
  groupTextAnnotations,
  visibleAnnotations,
  getBoundingBox,
  FILTER_LEVELS,
  filterLevelOf
} = await load('annotations.ts')

/** A box from its edges, in OCR pixel space, the way the endpoint reports it. */
const at = (description, x, y, width, height) => ({
  description,
  boundingPoly: {
    vertices: [
      { x, y },
      { x: x + width, y },
      { x: x + width, y: y + height },
      { x, y: y + height }
    ]
  }
})

test('bounding box tolerates the omitted-zero vertices the endpoint sends', () => {
  const box = getBoundingBox({ description: 'あ', boundingPoly: { vertices: [{}, { x: 30, y: 40 }] } })
  assert.deepEqual([box.minX, box.minY, box.maxX, box.maxY], [0, 0, 30, 40])
})

test('bounding boxes enclose unordered polygons, negative coordinates and degenerate edges', () => {
  const bounds = (vertices) => getBoundingBox({ description: 'あ', boundingPoly: { vertices } })
  assert.deepEqual(bounds([{ x: 25.5, y: -8 }, { x: -4, y: 7.5 }, { x: 2, y: -20 }, { x: -3 }]), {
    minX: -4,
    minY: -20,
    maxX: 25.5,
    maxY: 7.5,
    width: 29.5,
    height: 27.5,
    centerX: 10.75,
    centerY: -6.25
  })
  assert.deepEqual(bounds([{ x: -2, y: 3 }]), {
    minX: -2,
    minY: 3,
    maxX: -2,
    maxY: 3,
    width: 0,
    height: 0,
    centerX: -2,
    centerY: 3
  })
  // Invalid geometry stays invalid for the caller's filter; it must not become a box at zero.
  const empty = bounds([])
  assert.equal(empty.minX, Infinity)
  assert.equal(empty.maxY, -Infinity)
  assert.equal(empty.width, -Infinity)
  assert.ok(Number.isNaN(empty.centerX))
  const invalid = bounds([
    { x: NaN, y: 1 },
    { x: 5, y: 2 }
  ])
  assert.ok(Number.isNaN(invalid.minX) && Number.isNaN(invalid.maxX))
  assert.equal(invalid.height, 1)
  const zeros = bounds([
    { x: 0, y: -0 },
    { x: -0, y: 0 }
  ])
  assert.equal(zeros.minX, -0)
  assert.equal(zeros.maxY, 0)
})

test('bounding boxes do not depend on polygon vertex count or mutate the input', () => {
  const vertices = Array.from({ length: 150_000 }, (_, i) => Object.freeze({ x: i - 50_000, y: i % 11 }))
  Object.freeze(vertices)
  const box = getBoundingBox({ description: 'あ', boundingPoly: { vertices } })
  assert.deepEqual(box, {
    minX: -50_000,
    minY: 0,
    maxX: 99_999,
    maxY: 10,
    width: 149_999,
    height: 10,
    centerX: 24_999.5,
    centerY: 5
  })
})

test('furigana, thin artifacts and crammed noise are dropped; long words survive', () => {
  // The long word is the regression the per-character median fixes: with a
  // whole-word median, a page of long words raises the bar so far that shorter
  // real words get filtered out as "crammed".
  const long = at('日本語を勉強しています', 0, 0, 440, 40) //  40 px per character
  const cat = at('猫', 0, 100, 40, 40) //  40 px per character
  const book = at('本', 60, 100, 40, 40) //  40 px per character
  const noise = at('｜｜｜｜', 200, 100, 12, 40) //   3 px per character -> noise
  const furigana = at('ほん', 60, 80, 36, 18) //  half height -> furigana

  const kept = filterSmallTextAnnotations([long, cat, book, noise, furigana], 0.75)
  assert.deepEqual(
    kept.map((a) => a.description),
    ['日本語を勉強しています', '猫', '本']
  )
})

test('furigana is dropped too where it is in more boxes than the text it is over', () => {
  // A menu with a reading over each word: five boxes of furigana, three lines of text.
  const text = [
    at('01 配達の達人2', 0, 20, 360, 40),
    at('02 無駄なく出航', 0, 90, 360, 40),
    at('03 出席番号', 0, 160, 260, 40)
  ]
  const furigana = [
    at('はいたつ', 160, 0, 80, 18),
    at('たつじん', 280, 0, 80, 18),
    at('しゅっこう', 240, 70, 90, 18),
    at('しゅっせき', 80, 140, 90, 18),
    at('ばんごう', 180, 140, 70, 18)
  ]
  assert.deepEqual(filterSmallTextAnnotations([...furigana, ...text], 0.75), text)
  const vertical = (a) => ({
    ...a,
    isVertical: true,
    // Turned a quarter: a column's readings are to its right.
    boundingPoly: { vertices: a.boundingPoly.vertices.map(({ x, y }) => ({ x: -y, y: x })) }
  })
  assert.deepEqual(filterSmallTextAnnotations([...furigana, ...text].map(vertical), 0.75), text.map(vertical))
})

test('small text under a long title is no furigana and stays', () => {
  const title = at('魔法学校と蒸気の都', 0, 0, 770, 70)
  const menu = [
    at('はじめから', 300, 80, 200, 40),
    at('つづきから', 300, 130, 200, 40),
    at('せってい', 300, 180, 160, 40)
  ]
  assert.deepEqual(filterSmallTextAnnotations([title, ...menu], 0.75), [title, ...menu])
})

test('a single annotation is never filtered away', () => {
  const only = [at('猫', 0, 0, 8, 8)]
  assert.deepEqual(filterSmallTextAnnotations(only, 0.75), only)
})

test('reading order adds newlines between lines and a space across wide gaps', () => {
  const full = at('一二三四', 0, 0, 240, 140)
  const one = at('一', 0, 0, 40, 40)
  const two = at('二', 50, 0, 40, 40)
  const far = at('三', 200, 0, 40, 40) // gap of 110 px > 1.5x median height
  const nextLine = at('四', 0, 100, 40, 40)

  assert.equal(buildFilteredText([full, one, two, far, nextLine], false, 0.75), '一二 三\n四')
})

test('history text is built from the filtered annotations, not the raw ones', () => {
  const full = at('猫ほん', 0, 0, 100, 60)
  const cat = at('猫', 0, 0, 40, 40)
  const other = at('本', 50, 0, 40, 40)
  const furigana = at('ほん', 100, 0, 36, 16)

  assert.equal(buildFilteredText([full, cat, other, furigana], true, 0.75), '猫本')
  assert.equal(buildFilteredText([full, cat, other, furigana], false, 0.75), '猫本ほん')
})

test('empty input and an all-filtered capture produce no text', () => {
  assert.equal(buildFilteredText([], true, 0.75), '')
  const full = at('.', 0, 0, 4, 4)
  const tiny = at('.', 0, 0, 1, 1)
  assert.equal(buildFilteredText([full, tiny, tiny], true, 10), '')
})

test('proximity clustering merges neighbours and separates distant text', () => {
  const near = at('日', 0, 0, 40, 40)
  const alsoNear = at('本', 60, 0, 40, 40) // 20 px gap
  const far = at('猫', 1000, 0, 40, 40) // 900 px gap

  const groups = groupTextAnnotations([near, alsoNear, far], 100)
  assert.equal(groups.length, 2)
  const texts = groups.map((g) => g.text).sort()
  assert.deepEqual(texts, ['日本', '猫'].sort())

  const merged = groups.find((g) => g.text === '日本')
  assert.deepEqual([merged.boundingBox.minX, merged.boundingBox.maxX, merged.boundingBox.height], [0, 100, 40])
})

test('grouped text uses a full-width space for word gaps and a newline for new lines', () => {
  const left = at('日', 0, 0, 40, 40)
  const right = at('語', 120, 0, 40, 40) // 80 px gap > 1.5 x 40 px character
  assert.equal(groupTextAnnotations([left, right], 200)[0].text, '日　語')

  const below = at('語', 0, 100, 40, 40)
  assert.equal(groupTextAnnotations([left, below], 200)[0].text, '日\n語')
})

// What the overlay draws in grouped mode: the engine's result as normalizeOcrResult leaves it
// (an engine's own groups become blocks there), the visible annotations, then the clustering.
const { normalizeOcrResult } = await load('ocr-result.ts')
const drawnGroups = (raw, engine) =>
  groupTextAnnotations(
    visibleAnnotations(normalizeOcrResult(raw, engine).textAnnotations, { enabled: true, filterSmallText: true }),
    100
  )
/** A result shaped like livetext.rs's and google_lens.rs's: a group per line or paragraph. */
const grouped = (engine, prefix, lines) => {
  const groups = lines.map(([text, x1, y1, x2, y2], i) => ({
    id: `${engine}-${prefix}-${i}`,
    text,
    bbox: [x1, y1, x2, y2],
    orientation: 'horizontal',
    linePolygons: [
      [
        [x1, y1],
        [x2, y1],
        [x2, y2],
        [x1, y2]
      ]
    ]
  }))
  return {
    engine,
    fullText: lines.map(([text]) => text).join('\n'),
    groups,
    textAnnotations: lines.map(([text, x1, y1, x2, y2], i) => ({
      ...at(text, x1, y1, x2 - x1, y2 - y1),
      granularity: 'line',
      groupId: groups[i].id
    }))
  }
}
const dialogue = [
  ['今日はいい天気ですね。', 100, 600, 520, 640],
  ['一緒に海まで散歩しませんか？', 100, 660, 640, 700],
  ['ええ、行きましょう。', 100, 720, 480, 760]
]

test('grouped mode makes one region of a dialogue box read by Live Text or Google Lens', () => {
  for (const [engine, prefix] of [
    ['livetext', 'line'],
    ['googlelens', 'paragraph']
  ]) {
    const groups = drawnGroups(grouped(engine, prefix, dialogue), engine)
    assert.equal(groups.length, 1, engine)
    assert.equal(groups[0].text, dialogue.map(([text]) => text).join('\n'), engine)
  }
  // Overlapping boxes too, which are the plainest case of all.
  const overlapping = [
    ['今日は', 100, 600, 300, 650],
    ['いい天気', 100, 640, 340, 690]
  ]
  assert.equal(drawnGroups(grouped('livetext', 'line', overlapping), 'livetext').length, 1)
  // Text far apart is still two regions.
  const apart = [dialogue[0], ['メニュー', 1500, 80, 1640, 120]]
  assert.equal(drawnGroups(grouped('googlelens', 'paragraph', apart), 'googlelens').length, 2)
})

test("Manga OCR's speech bubbles stay their own regions, however close", () => {
  const bubbles = grouped('mangaocr', 'bubble', [
    ['あ', 0, 0, 40, 200],
    ['い', 50, 0, 90, 200]
  ])
  bubbles.groups.forEach((g) => (g.orientation = 'vertical'))
  assert.equal(drawnGroups(bubbles, 'mangaocr').length, 2)
})

test('tight kerning on one line stays a single run', () => {
  const a = at('日', 0, 0, 40, 40)
  const b = at('本', 42, 0, 40, 40) // 2 px gap, well under the word-boundary threshold
  assert.equal(groupTextAnnotations([a, b], 100)[0].text, '日本')
})

test('a card over side-by-side columns reads each column through before the next', () => {
  // Three headlines a 40 px gutter apart, close enough to cluster into one card, each wrapping a
  // word over its line break (デジ|タル, 確|保, 関|東).
  const columns = [
    ['ニュースおはよう日本デジ', 'タル性暴力防ぐ'],
    ['ニュースおはよう日本介護の担い手確', '保へ負担減と定着どう支援'],
    ['ニュースおはよう首都圏（関', '東甲信越）']
  ]
  const lines = columns.flatMap((column, c) =>
    column.map((text, row) => at(text, c * 370, row * 40, row === 0 ? 330 : 200, 30))
  )
  // Shuffled the way an engine might report them: row by row.
  const groups = groupTextAnnotations(
    [0, 2, 4, 1, 3, 5].map((i) => lines[i]),
    100
  )
  assert.equal(groups.length, 1)
  assert.deepEqual(
    groups[0].annotations.map((a) => a.description),
    columns.flat()
  )
  assert.equal(groups[0].text, columns.flat().join('\n'))
})

test('a vertical card over passages stacked one above the other reads each passage through', () => {
  const vertical = (description, x, y, width, height) => ({ ...at(description, x, y, width, height), isVertical: true })
  // Two vertical passages a 40 px gap apart, each two columns read right to left, with a word
  // broken over each column break (図書|館, アルバ|イト).
  const top = [vertical('今日は一緒に図書', 140, 0, 30, 300), vertical('館へ行かない', 100, 0, 30, 220)]
  const bottom = [vertical('明日はアルバ', 140, 340, 30, 220), vertical('イトがある', 100, 340, 30, 180)]
  const stacked = groupTextAnnotations([...bottom, ...top], 100)
  assert.equal(stacked.length, 1)
  assert.deepEqual(stacked[0].annotations, [...top, ...bottom])
  assert.equal(stacked[0].text, '今日は一緒に図書\n館へ行かない\n明日はアルバ\nイトがある')

  // One passage, and passages side by side, read right to left column by column as before.
  const single = groupTextAnnotations([top[1], top[0]], 100)[0]
  assert.deepEqual(single.annotations, top)
  assert.equal(single.text, '今日は一緒に図書\n館へ行かない')
  const left = [vertical('明日はアルバ', 40, 0, 30, 220), vertical('イトがある', 0, 0, 30, 180)]
  const sideBySide = groupTextAnnotations([...left, ...top], 100)
  assert.equal(sideBySide.length, 1)
  assert.deepEqual(sideBySide[0].annotations, [...top, ...left])
})

test('a single column keeps its row order, by line or by word', () => {
  const japanese = [at('今日は一緒に図書館へ', 0, 0, 300, 30), at('行かない？', 0, 40, 150, 30)]
  const japaneseGroup = groupTextAnnotations([japanese[1], japanese[0]], 100)[0]
  assert.deepEqual(japaneseGroup.annotations, japanese)
  assert.equal(japaneseGroup.text, '今日は一緒に図書館へ\n行かない？')

  // A box per word (fragments), the breaks between them lined up on both lines: still one column.
  const words = [
    at('今日は', 0, 0, 60, 20),
    at('雨', 70, 0, 20, 20),
    at('また', 0, 30, 40, 20),
    at('明日', 50, 30, 40, 20)
  ]
  const wordGroup = groupTextAnnotations([...words].reverse(), 100)[0]
  assert.deepEqual(wordGroup.annotations, words)
  assert.equal(wordGroup.text, '今日は雨\nまた明日')

  // A menu's narrow column of counts is a table, read row by row.
  const menu = [
    at('ポーション', 0, 0, 150, 30),
    at('×3', 200, 0, 60, 30),
    at('エーテル', 0, 40, 120, 30),
    at('×12', 200, 40, 75, 30)
  ]
  const menuGroup = groupTextAnnotations(menu, 100)[0]
  assert.deepEqual(menuGroup.annotations, menu)
  assert.equal(menuGroup.text, 'ポーション　×3\nエーテル　×12')
})

test('visibleAnnotations drops the full-text block and honours the filter switch', () => {
  const full = at('猫ほん', 0, 0, 100, 60)
  const cat = at('猫', 0, 0, 40, 40)
  const other = at('本', 50, 0, 40, 40)
  const furigana = at('ほん', 100, 0, 36, 16)
  const grouping = { enabled: false, proximityThreshold: 100, filterSmallTextThreshold: 0.75 }

  assert.deepEqual(
    visibleAnnotations([full, cat, other, furigana], { ...grouping, filterSmallText: true }).map((a) => a.description),
    ['猫', '本']
  )
  assert.deepEqual(
    visibleAnnotations([full, cat, other, furigana], { ...grouping, filterSmallText: false }).map((a) => a.description),
    ['猫', '本', 'ほん']
  )
})

test('the filter strengths run from gentle to strict, and a stored threshold shows on its nearest', () => {
  const thresholds = FILTER_LEVELS.map((level) => level.threshold)
  assert.deepEqual(
    [...thresholds].sort((a, b) => a - b),
    thresholds,
    'stronger steps remove more'
  )
  assert.equal(FILTER_LEVELS[filterLevelOf(0.75)].label, 'Balanced', 'the default is Balanced')
  // Values the old 50–95% slider could save land on a step.
  assert.equal(filterLevelOf(0.5), 0)
  assert.equal(filterLevelOf(0.7), 2)
  assert.equal(filterLevelOf(0.87), 3)
  assert.equal(filterLevelOf(0.95), 4)
  assert.equal(filterLevelOf(2), 4)
})
