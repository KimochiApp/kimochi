// The browser pop-up's cards, made from the reader's own Yomitan setup (ui/yomitan-card.ts and
// frontend/texthooker/lib/cardTemplate.ts).
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { cardMarkers, yomitanAudio, yomitanCard } from '../ui/yomitan-card.ts'
import { fillTemplate, wantsScreenshot } from '../frontend/texthooker/lib/cardTemplate.ts'

const profile = () => ({
  anki: {
    enable: true,
    tags: ['yomitan', ''],
    cardFormats: [
      { type: 'kanji', deck: 'Kanji', model: 'Kanji', fields: { Character: { value: '{character}' } } },
      {
        type: 'term',
        deck: 'Mining',
        model: 'Lapis',
        fields: {
          Expression: { value: '{expression}' },
          Main: { value: '{single-glossary-大辞林} ({frequency-harmonic-rank})' },
          Unused: { value: '' }
        }
      }
    ]
  }
})

test('the card is the profile’s term card, every field in the note type’s order', () => {
  const card = yomitanCard(profile())
  assert.equal(card.deck, 'Mining')
  assert.deepEqual(card.modelFields, ['Expression', 'Main', 'Unused'])
  assert.deepEqual(card.tags, ['yomitan'])
  assert.deepEqual(cardMarkers(card), ['expression', 'single-glossary-大辞林', 'frequency-harmonic-rank'])
})

test('without a finished setup there is no card', () => {
  const off = profile()
  off.anki.enable = false
  assert.equal(yomitanCard(off), null)
  const noDeck = profile()
  noDeck.anki.cardFormats[1].deck = ''
  assert.equal(yomitanCard(noDeck), null)
  assert.equal(yomitanCard({}), null)
  assert.deepEqual(cardMarkers(null), [])
})

test('word audio follows Yomitan', () => {
  assert.deepEqual(yomitanAudio({ audio: { enabled: true, autoPlay: true, volume: 50 } }), {
    audio: true,
    autoplay: true,
    volume: 0.5
  })
  assert.equal(yomitanAudio({ audio: { enabled: false, autoPlay: true } }).autoplay, false)
})

test('a field keeps its whole template', () => {
  const markers = { expression: '食べる', reading: 'たべる' }
  assert.equal(fillTemplate('{expression} [{reading}] {unknown}', markers, { sentence: null }), '食べる [たべる] ')
})

test('the word is found in its sentence, which is escaped', () => {
  const context = { sentence: 'A<B 食べたい!', sentenceWord: { start: 4, text: '食べたい' } }
  assert.equal(fillTemplate('{cloze-prefix}<b>{cloze-body}</b>{cloze-suffix}', {}, context), 'A&lt;B <b>食べたい</b>!')
  // Yomitan's own answer has no sentence: the page's wins.
  assert.equal(fillTemplate('{sentence}', { sentence: '' }, context), 'A&lt;B 食べたい!')
  assert.equal(
    fillTemplate('{cloze-prefix}{cloze-body}{cloze-suffix}', {}, { sentence: '食べたい' }),
    '食べたい',
    'a word without its place loses nothing'
  )
})

test('the page and the screenshot', () => {
  const page = { title: 'Ch. 1 & 2', url: 'https://example.com/?a="b"' }
  assert.equal(fillTemplate('{document-title}', {}, { sentence: null, page }), 'Ch. 1 &amp; 2')
  assert.match(
    fillTemplate('{url}', {}, { sentence: null, page }),
    /^<a href="https:\/\/example\.com\/\?a=&quot;b&quot;">/
  )
  assert.equal(fillTemplate('{screenshot}', {}, { sentence: null }), '')
  assert.ok(wantsScreenshot('{screenshot}'))
  assert.ok(!wantsScreenshot('{expression}'))
})
