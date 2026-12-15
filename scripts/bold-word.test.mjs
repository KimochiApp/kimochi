// Card enhancement's bold word (frontend/texthooker/lib/boldWord.ts): the looked-up occurrence,
// bold in the card's sentence, and nothing else.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { transform } from 'esbuild'
import { readFile } from 'node:fs/promises'
const { code } = await transform(
  await readFile(new URL('../frontend/texthooker/lib/boldWord.ts', import.meta.url), 'utf8'),
  { loader: 'ts', format: 'esm' }
)
const { boldWord } = await import('data:text/javascript;base64,' + Buffer.from(code).toString('base64'))

test('the looked-up occurrence is bold, not the other matches', () => {
  assert.equal(boldWord('猫と猫が遊ぶ', { start: 2, text: '猫' }), '猫と<b>猫</b>が遊ぶ')
  assert.equal(boldWord('猫と猫が遊ぶ', { start: 0, text: '猫' }), '<b>猫</b>と猫が遊ぶ')
})

test('an inflected form is bold as it is written', () => {
  assert.equal(
    boldWord('昨日ケーキを食べました。', { start: 6, text: '食べました' }),
    '昨日ケーキを<b>食べました</b>。'
  )
})

test('characters outside the BMP count as JavaScript counts them', () => {
  assert.equal(boldWord('𠮟られた', { start: 0, text: '𠮟られた' }), '<b>𠮟られた</b>')
  assert.equal(boldWord('私は𠮟られた', { start: 2, text: '𠮟られた' }), '私は<b>𠮟られた</b>')
})

test('a sentence that already has bold text is left as it is', () => {
  assert.equal(boldWord('猫と<b>猫</b>が遊ぶ', { start: 2, text: '猫' }), '猫と<b>猫</b>が遊ぶ')
  assert.equal(boldWord('<strong>猫</strong>が遊ぶ', { start: 8, text: '猫' }), '<strong>猫</strong>が遊ぶ')
  assert.equal(boldWord('<B class="x">猫</B>', { start: 0, text: '<' }), '<B class="x">猫</B>')
})

test('no word, or not that word there: unchanged', () => {
  assert.equal(boldWord('猫が遊ぶ', null), '猫が遊ぶ')
  assert.equal(boldWord('猫が遊ぶ', undefined), '猫が遊ぶ')
  assert.equal(boldWord('猫が遊ぶ', { start: 1, text: '猫' }), '猫が遊ぶ')
  assert.equal(boldWord('猫が遊ぶ', { start: 9, text: '猫' }), '猫が遊ぶ')
  assert.equal(boldWord('猫が遊ぶ', { start: -1, text: '猫' }), '猫が遊ぶ')
  assert.equal(boldWord('猫が遊ぶ', { start: 0, text: '' }), '猫が遊ぶ')
})
