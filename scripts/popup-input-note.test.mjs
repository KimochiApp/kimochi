/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test. */
/**
 * #392: whether the reader's real wheels and presses reach a dictionary pop-up on Linux. The
 * pop-up records the first of each now and then; native records the presses it saw start on the
 * card. A press there with no record here never arrived.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'

const { dueInputNote, popupInputNotes, EVERY_MS } = await load('popup-input-note.js')

/** A window that keeps its listeners, so a test can fire events at them. */
function fakeWindow() {
  const listeners = new Map()
  return {
    addEventListener: (type, listener) => listeners.set(type, [...(listeners.get(type) ?? []), listener]),
    fire: (event) => (listeners.get(event.type) ?? []).forEach((listener) => listener(event)),
    count: (type) => (listeners.get(type) ?? []).length
  }
}

test('one record of each kind per interval, real events only', () => {
  const last = new Map()
  assert.equal(dueInputNote(last, { type: 'wheel', isTrusted: false }, 0), false)
  assert.equal(dueInputNote(last, { type: 'wheel', isTrusted: true }, 0), true)
  assert.equal(dueInputNote(last, { type: 'wheel', isTrusted: true }, EVERY_MS - 1), false)
  assert.equal(dueInputNote(last, { type: 'pointerdown', isTrusted: true }, 10), true, 'each kind on its own')
  assert.equal(dueInputNote(last, { type: 'wheel', isTrusted: true }, EVERY_MS), true)
})

test('a window is watched once, on Linux only, and reports what the window adds', () => {
  const reports = []
  let now = 0
  const notes = popupInputNotes({
    report: (value) => reports.push(value),
    extra: (event) => (event.offPopup ? null : { engine: 'tenten' }),
    os: 'linux',
    now: () => now
  })
  const win = fakeWindow()
  notes.watchWindow(win)
  notes.watchWindow(win)
  assert.equal(win.count('wheel'), 1)
  assert.equal(win.count('pointerdown'), 1)
  // Off the pop-up: not recorded, and not counted against the interval either.
  win.fire({ type: 'pointerdown', isTrusted: true, button: 0, offPopup: true })
  win.fire({ type: 'pointerdown', isTrusted: false, button: 0 })
  win.fire({ type: 'pointerdown', isTrusted: true, button: 0 })
  win.fire({ type: 'wheel', isTrusted: true })
  now = 5
  win.fire({ type: 'wheel', isTrusted: true })
  assert.deepEqual(reports, [
    { check: 'popup-host-input', kind: 'pointerdown', button: 0, engine: 'tenten' },
    { check: 'popup-host-input', kind: 'wheel', button: null, engine: 'tenten' }
  ])

  const elsewhere = popupInputNotes({ report: () => assert.fail('not on macOS'), os: 'macos' })
  const mac = fakeWindow()
  elsewhere.watchWindow(mac)
  assert.equal(mac.count('wheel'), 0)
})

test('a frame of another origin is skipped quietly', () => {
  const notes = popupInputNotes({ report: () => {}, os: 'linux' })
  const crossOrigin = {
    addEventListener: () => {
      throw new Error('SecurityError')
    }
  }
  assert.doesNotThrow(() => notes.watchWindow(crossOrigin))
  assert.doesNotThrow(() => notes.watchWindow(null))
})
