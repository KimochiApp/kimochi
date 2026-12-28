/**
 * Lapis cards from the Yomitan API pop-up (#542): every field Lapis's README maps
 * (github.com/donkuri/lapis) is filled, set up by Detect or by a Yomitan settings import, and a
 * dictionary's own marker (`single-glossary-…`) is taken from the lookup's glossary
 * (frontend/texthooker/lib/ankiMarkers.ts). The glossary's HTML is as Yomitan's
 * default-anki-field-templates.handlebars writes it.
 */
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'

const lib = fileURLToPath(new URL('../frontend/texthooker/lib/', import.meta.url))
const mocks = {
  '@tauri-apps/api/core': 'export const invoke = (...args) => globalThis.__ankiLapis(...args);',
  './sentenceAudio': 'export const attachSentenceAudio = () => {};',
  './screenshots': 'export const attachScreenshot = () => {};'
}
const compiled = await build({
  stdin: {
    contents: ['ankiconnect', 'ankiDetect', 'ankiMarkers', 'dictionaryInfo', 'types', 'yomitanImport']
      .map((name) => `export * from './${name}'`)
      .join('\n'),
    resolveDir: lib
  },
  bundle: true,
  write: false,
  format: 'esm',
  platform: 'neutral',
  target: 'es2022',
  plugins: [
    {
      name: 'mocks',
      setup(builder) {
        builder.onResolve({ filter: /.*/ }, (args) =>
          args.path in mocks ? { path: args.path, namespace: 'mock' } : null
        )
        builder.onLoad({ filter: /.*/, namespace: 'mock' }, (args) => ({ contents: mocks[args.path] }))
      }
    }
  ]
})
const anki = await import(`data:text/javascript;base64,${Buffer.from(compiled.outputFiles[0].text).toString('base64')}`)
const { glossaryMarkerValue, markerFromText, singleGlossaryMarker } = anki

// Lapis 1.7.0's fields, in Anki's order.
const LAPIS = [
  'Expression',
  'ExpressionFurigana',
  'ExpressionReading',
  'ExpressionAudio',
  'SelectionText',
  'MainDefinition',
  'DefinitionPicture',
  'Sentence',
  'SentenceFurigana',
  'SentenceAudio',
  'Picture',
  'Glossary',
  'Hint',
  'IsWordAndSentenceCard',
  'IsClickCard',
  'IsSentenceCard',
  'IsAudioCard',
  'PitchPosition',
  'PitchCategories',
  'Frequency',
  'FreqSort',
  'MiscInfo'
]

const open = '<div style="text-align: left;" class="yomitan-glossary"><ol>'
const close = '</ol></div>'
const list = (...items) => open + items.join('') + close
const item = (dictionary, body) =>
  `<li data-dictionary="${dictionary}"><i>(${dictionary})</i> ${body}</li>` +
  `<style>.yomitan-glossary {[data-dictionary="${dictionary}"] {li {color: red;}}}</style>`

const PICTURE = 'yomitan_dictionary_media_1_3f4e.png'
// Structured content has lists, and so `<li>`s, of its own.
const JITENDEX = item(
  'Jitendex.org [2026-12-01]',
  `<ul data-sc-content="glossary"><li>to eat<ol><li>nested</li></ol></li><li>to live on</li></ul><img src="${PICTURE}">`
)
const JMDICT_1 = item('JMdict (English)', '<ul><li>to eat</li></ul>')
const JMDICT_2 = item('JMdict (English)', '<ul><li>to live on (e.g. a salary)</li></ul>')
const DAIJIRIN = item('大辞林 第四版', '食物を口に入れる。')
const GLOSSARY = list(JITENDEX, JMDICT_1, JMDICT_2, DAIJIRIN)
const AUDIO = 'yomitan_audio_食べる_たべる.mp3'

const FIELDS = {
  expression: '食べる',
  reading: 'たべる',
  furigana: '<ruby>食<rt>た</rt></ruby>べる',
  'furigana-plain': '食[た]べる',
  glossary: GLOSSARY,
  dictionary: 'Jitendex.org [2026-12-01]',
  frequencies: '<ul><li>JPDB: 208</li></ul>',
  'frequency-harmonic-rank': '208',
  'pitch-accents': '<ol><li>た＼べる</li></ol>',
  'pitch-accent-positions': '<span>[</span><span>2</span><span>]</span>',
  'pitch-accent-categories': 'nakadaka,kifuku',
  audio: `[sound:${AUDIO}]`,
  // The API is asked about the word alone: these two always come back empty.
  sentence: '',
  'sentence-furigana': ''
}

/** The fields of the card the pop-up adds for 食べる, with `mappings`; media stored as `stored`. */
async function cardFields(mappings, stored = (name) => name) {
  let added = null
  globalThis.__ankiLapis = async (command, args) => {
    if (command === 'anki_store_media_file') return stored(args.filename)
    assert.equal(command, 'anki_add_note')
    // As native does: the open session's name in the fields that ask for it.
    added = { ...args.fields, ...Object.fromEntries(args.sessionFields.map((f) => [f, 'Steins;Gate'])) }
    return 1
  }
  await anki.sendCardForTerm({
    ankiUrl: 'http://127.0.0.1:8765',
    deck: 'Mining',
    model: 'Lapis',
    modelFields: LAPIS,
    mappings,
    tags: [],
    yomitan: {
      fields: FIELDS,
      audioMedia: [{ ankiFilename: AUDIO, contentBase64: 'AAAA' }],
      dictionaryMedia: [{ ankiFilename: PICTURE, contentBase64: 'BBBB' }]
    },
    sentence: '寿司を食べる。',
    sentenceWord: { start: 3, text: '食べる' },
    popupSelectionText: 'to eat'
  })
  return added
}

const EXPECTED = {
  Expression: '食べる',
  ExpressionFurigana: '食[た]べる',
  ExpressionReading: 'たべる',
  ExpressionAudio: `[sound:${AUDIO}]`,
  SelectionText: 'to eat',
  MainDefinition: list(JITENDEX),
  DefinitionPicture: '',
  Sentence: '寿司を<b>食べる</b>。',
  SentenceFurigana: '',
  SentenceAudio: '',
  Picture: '',
  Glossary: GLOSSARY,
  Hint: '',
  IsWordAndSentenceCard: '',
  IsClickCard: '',
  IsSentenceCard: '',
  IsAudioCard: '',
  PitchPosition: FIELDS['pitch-accent-positions'],
  PitchCategories: 'nakadaka,kifuku',
  Frequency: FIELDS.frequencies,
  FreqSort: '208',
  MiscInfo: 'Steins;Gate'
}

test("Detect's Lapis setup fills every field Lapis's README maps", async () => {
  assert.deepEqual(await cardFields(anki.familyMappings('lapis', LAPIS)), EXPECTED)
})

/** A Yomitan settings export with one Lapis card format. */
const yomitanExport = (fields) =>
  JSON.stringify({
    options: {
      profiles: [
        {
          name: 'Default',
          options: {
            anki: {
              tags: [],
              cardFormats: [
                {
                  name: 'Lapis',
                  type: 'term',
                  deck: 'Mining',
                  model: 'Lapis',
                  fields: Object.fromEntries(Object.entries(fields).map(([k, value]) => [k, { value }]))
                }
              ]
            }
          }
        }
      ]
    }
  })
const imported = (fields) =>
  anki.extractConfigFromCardFormat(anki.findTermCardFormats(yomitanExport(fields))[0]).fieldMappings

test("a Yomitan import of Lapis's README mappings makes the same card", async () => {
  const mappings = imported({
    Expression: '{expression}',
    ExpressionFurigana: '{furigana-plain}',
    ExpressionReading: '{reading}',
    ExpressionAudio: '{audio}',
    SelectionText: '{popup-selection-text}',
    MainDefinition: '{single-glossary-jitendexorg-2026-12-01}',
    Sentence: '{cloze-prefix}<b>{cloze-body}</b>{cloze-suffix}',
    SentenceFurigana: '',
    Glossary: '{glossary}',
    PitchPosition: '{pitch-accent-positions}',
    PitchCategories: '{pitch-accent-categories}',
    Frequency: '{frequencies}',
    FreqSort: '{frequency-harmonic-rank}',
    MiscInfo: '{document-title}'
  })
  assert.deepEqual(await cardFields(mappings), EXPECTED)
})

test("Yomitan's own default for Sentence, {sentence}, gets the line read", async () => {
  const fields = await cardFields(imported({ Sentence: '{sentence}' }))
  assert.equal(fields.Sentence, '寿司を<b>食べる</b>。')
})

test('a picture in the main definition is named as it was stored', async () => {
  const fields = await cardFields(anki.familyMappings('lapis', LAPIS), (name) => `stored_${name}`)
  assert.ok(fields.MainDefinition.includes(`<img src="stored_${PICTURE}">`))
})

test('a marker saved as text, before it was known or with braces, is still filled', async () => {
  const literal = (ankiField, text) => ({ ankiField, mappingType: 'literal', literal: text })
  const fields = await cardFields([
    literal('ExpressionFurigana', '{furigana-plain}'),
    literal('MainDefinition', 'single-glossary-jmdict-english'),
    literal('Hint', 'the {reading} of it'),
    literal('IsClickCard', 'x'),
    literal('MiscInfo', '{{session-name}}'),
    literal('NotInTheNoteType', '{session-name}')
  ])
  assert.equal(fields.ExpressionFurigana, '食[た]べる')
  assert.equal(fields.MainDefinition, list(JMDICT_1, JMDICT_2))
  assert.equal(fields.Hint, 'the {reading} of it', 'other text stays as typed')
  assert.equal(fields.IsClickCard, 'x')
  assert.equal(fields.MiscInfo, 'Steins;Gate', "written as in card enhancement's tags")
  assert.ok(!('NotInTheNoteType' in fields))
})

test('which text is a marker', () => {
  assert.equal(markerFromText('furigana-plain'), 'furigana-plain')
  assert.equal(markerFromText(' {main-definition} '), 'main-definition')
  assert.equal(markerFromText('{single-glossary-大辞林-第四版}'), 'single-glossary-大辞林-第四版')
  for (const text of ['', 'x', '{}', '{document-title}', 'single-glossary-', '{reading}{expression}', '{{reading}}'])
    assert.equal(markerFromText(text), null, text)
})

const value = (marker, glossary = GLOSSARY, dictionary = FIELDS.dictionary) =>
  glossaryMarkerValue(marker, { glossary, dictionary })

test("a dictionary's marker is named as Yomitan names it", () => {
  assert.equal(singleGlossaryMarker('Jitendex.org [2026-12-01]'), 'single-glossary-jitendexorg-2026-12-01')
  assert.equal(singleGlossaryMarker('JMdict (English)'), 'single-glossary-jmdict-english')
  assert.equal(singleGlossaryMarker('大辞林\u3000第四版'), 'single-glossary-大辞林-第四版')
})

test("a dictionary's marker gives all of its definitions and no other's", () => {
  assert.equal(value('single-glossary-jitendexorg-2026-12-01'), list(JITENDEX))
  assert.equal(value('single-glossary-jmdict-english'), list(JMDICT_1, JMDICT_2))
  assert.equal(value('single-glossary-大辞林-第四版'), list(DAIJIRIN))
  assert.equal(value('single-glossary-大辞泉'), '', 'a dictionary without the word')
  assert.equal(value('single-glossary-jmdict'), '', 'part of a name is not the name')
  const escaped = item('A &amp; B', 'x')
  assert.equal(value(singleGlossaryMarker('A & B'), list(escaped, DAIJIRIN)), list(escaped))
})

test('a dictionary updated since it was mapped is still found, and an exact name wins', () => {
  assert.equal(value('single-glossary-jitendexorg-2025-01-31'), list(JITENDEX))
  const older = item('Jitendex.org [2025-01-31]', 'old')
  assert.equal(value('single-glossary-jitendexorg-2025-01-31', list(JITENDEX, older)), list(older))
})

test("the variants of a dictionary's marker give its definitions", () => {
  for (const variant of ['brief', 'no-dictionary', 'plain', 'plain-no-dictionary'])
    assert.equal(value(`single-glossary-jitendexorg-2025-01-31-${variant}`), list(JITENDEX), variant)
})

test('the main definition is the first dictionary with the word; glossary-first one definition', () => {
  const glossary = list(JMDICT_1, JMDICT_2, DAIJIRIN)
  assert.equal(value('main-definition', glossary), list(JMDICT_1, JMDICT_2))
  assert.equal(value('glossary-first', glossary), list(JMDICT_1))
  assert.equal(value('glossary', glossary), null, 'not one of these: Yomitan fills it')
  assert.equal(value('main-definition', ''), '')
})

test('a glossary that is not a list by dictionary is used whole, for its own dictionary only', () => {
  for (const plain of ['<div class="yomitan-glossary"><i>(JMdict)</i> to eat</div>', list('<li>to eat</li>')]) {
    assert.equal(value('main-definition', plain, 'JMdict'), plain)
    assert.equal(value('single-glossary-jmdict', plain, 'JMdict'), plain)
    assert.equal(value('single-glossary-jitendexorg', plain, 'JMdict'), '')
  }
})

test('the dictionaries offered as markers are the enabled ones that have definitions', () => {
  const entry = (title, enabled, total) => ({ title, counts: { terms: { total } }, options: { enabled } })
  assert.deepEqual(
    anki.definitionDictionaries([
      entry('Jitendex', true, 9),
      entry('Off', false, 9),
      entry('JPDB', true, 0),
      { title: 'Not in the profile', counts: { terms: { total: 9 } }, options: null }
    ]),
    ['Jitendex']
  )
  assert.deepEqual(anki.definitionDictionaries(null), [])
})

test("native asks the Yomitan API for exactly the pop-up's markers, and none a dictionary adds", async () => {
  const rust = await readFile(new URL('../src-tauri/src/reader/yomitan.rs', import.meta.url), 'utf8')
  const asked = [.../const ANKI_MARKERS: &\[&str\] = &\[([\s\S]*?)\];/.exec(rust)[1].matchAll(/"([^"]+)"/g)]
  assert.deepEqual(
    asked.map((m) => m[1]),
    anki.YOMITAN_MARKERS
  )
})
