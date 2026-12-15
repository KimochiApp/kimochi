import { test } from 'node:test'
import assert from 'node:assert/strict'
import { transform } from 'esbuild'
import { readFile } from 'node:fs/promises'
const { code } = await transform(await readFile(new URL('../ui/scan-text.ts', import.meta.url), 'utf8'), {
  loader: 'ts',
  format: 'esm'
})
const { wordAtStart, wordInSentence } = await import(
  'data:text/javascript;base64,' + Buffer.from(code).toString('base64')
)

// The shape of the Yomitan API's /tokenize answer: chunks of groups, each group's first entry the
// anchor Yomitan matched, with the inflected spans it matched in its headwords' sources.
const parse = (...entries) => [{ content: entries.map((entry) => [entry]) }]

test('the word at the start of the window, widened to its inflected form', () => {
  const chunks = parse({ text: '書き', headwords: [[{ sources: [{ originalText: '書き込み' }] }]] }, { text: 'を' })
  assert.equal(wordAtStart(chunks, '書き込みを見た'), '書き込み')
})

test('a widened span that is not literally in the text is not used', () => {
  const chunks = parse({ text: '覚え', headwords: [[{ sources: [{ originalText: '覚える' }] }]] })
  assert.equal(wordAtStart(chunks, '覚えろ'), '覚え')
})

test('no word when the first anchor is not at the start', () => {
  assert.equal(wordAtStart(parse({ text: '猫' }), '「猫」'), null)
})

test('nothing parsed, nothing found', () => {
  assert.equal(wordAtStart([], '猫'), null)
  assert.equal(wordAtStart(null, '猫'), null)
})

test('the word is found where it was looked up, not at its first match', () => {
  // 猫 twice: the second one was hovered, with "猫と" before it on the page.
  assert.equal(wordInSentence('猫と猫が遊ぶ', '猫', '猫と'), 2)
  assert.equal(wordInSentence('猫と猫が遊ぶ', '猫', ''), 0)
})

test('an inflected word is found as it appears in the sentence', () => {
  assert.equal(wordInSentence('昨日ケーキを食べました。', '食べました', '昨日ケーキを'), 6)
})

test('the page may show more or less than the sentence: the text right before the word decides', () => {
  // The block had ruby readings or other lines before it; only the end of `before` matches.
  assert.equal(wordInSentence('また世界を救えなかった…', '救えなかった', 'またせかい世界を'), 5)
  // A trimmed sentence: the page had a leading space.
  assert.equal(wordInSentence('本を読む。本を買う。', '本', '  本を読む。'), 5)
})

test('no place when the word is not in the sentence', () => {
  assert.equal(wordInSentence('猫が遊ぶ', '犬', ''), null)
  assert.equal(wordInSentence(null, '猫', ''), null)
  assert.equal(wordInSentence('猫', '', ''), null)
})
