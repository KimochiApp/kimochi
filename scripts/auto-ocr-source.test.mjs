/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test. */
/**
 * Auto OCR with no source (#427): the switch stays on when the source closes, so the loop has to
 * stop by itself then, and start again with the next source chosen.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import vm from 'node:vm'

const source = await readFile(new URL('../ui/overlay.js', import.meta.url), 'utf8')

test('closing the source stops the loop and choosing another starts it, with Auto OCR left on', () => {
  // The block of the view handler that takes in a source, as it is written there.
  const start = source.indexOf('const hadSource = ')
  const end = source.indexOf('syncAutoScanner()', start) + 'syncAutoScanner()'.length
  assert.ok(start > 0 && end > start)
  const calls = []
  const context = vm.createContext({
    state: { viewSource: { sourceId: 'window:1' } },
    selection: { sourceId: null },
    selectionVersion: 0,
    cachedSelection: null,
    syncAutoScanner: () => calls.push(Boolean(context.state.viewSource))
  })
  vm.runInContext(`function take(view) { ${source.slice(start, end)} }`, context)
  context.take({ source: null })
  context.take({ source: null })
  context.take({ source: { sourceId: 'window:2' } })
  context.take({ source: { sourceId: 'window:3' } })
  assert.deepEqual(calls, [false, true])
})

test('letting go of a source leaves Auto OCR as the reader set it', async () => {
  const rust = await readFile(new URL('../src-tauri/src/sources.rs', import.meta.url), 'utf8')
  const clear = rust.slice(rust.indexOf('pub fn clear('), rust.indexOf('fn gone_for_good('))
  assert.ok(clear.includes('lastSelectedSource'))
  assert.ok(!/auto_ocr\s*=/.test(clear))
})
