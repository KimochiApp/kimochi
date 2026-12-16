/* eslint @typescript-eslint/explicit-function-return-type: "off" */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { installLinuxScanInput } from '../host/linux-scan-input.js'
import { load } from './load.mjs'

const { isRealPointer } = await load('real-pointer.js')

/** A window that runs its listeners in the order they were added, as a browser does. */
function fixture(pointerEvents) {
  const listeners = []
  class Event {
    constructor(type, init) {
      Object.assign(this, init, { type, isTrusted: false })
    }
    stopImmediatePropagation() {
      this.stopped = true
    }
  }
  const dispatchEvent = (event) => {
    event.target = target
    for (const [type, listener] of [...listeners]) {
      if (event.stopped) return
      if (type === event.type) listener(event)
    }
  }
  const target = { dispatchEvent, closest: () => null }
  const win = {
    __KIMOCHI_PLATFORM__: { os: 'linux' },
    __kimochiExtensionHost: { descriptor: { pointerEvents } },
    PointerEvent: Event,
    MouseEvent: Event,
    document: { activeElement: target, elementFromPoint: () => target, hasFocus: () => false },
    addEventListener: (type, listener) => listeners.push([type, listener]),
    __TAURI__: { event: { listen: async () => () => {} } }
  }
  const make = (type, x) =>
    new Event(type, { pointerType: 'mouse', isPrimary: true, clientX: x, clientY: 20, shiftKey: false })
  return {
    win,
    /** A move from the browser itself. */
    real: (type, x) => dispatchEvent(Object.assign(make(type, x), { isTrusted: true })),
    /** One the overlay makes up for the dictionary engine. */
    synthetic: (type, x) => dispatchEvent(make(type, x))
  }
}

// Niri and others: nothing reports Shift, so every real move is replaced by a copy with Shift held.
for (const [type, pointerEvents] of [
  ['pointermove', ['pointermove']],
  ['pointermove', ['mousemove']],
  ['mousemove', ['mousemove']]
])
  for (const scanInputFirst of [false, true])
    test(`a real ${type} reaches the overlay (engine: ${pointerEvents}) with the scan input ${scanInputFirst ? 'before' : 'after'} it`, async () => {
      const f = fixture(pointerEvents)
      const seen = []
      const overlay = () =>
        f.win.addEventListener(type, (event) => {
          if (isRealPointer(event)) seen.push(event.clientX)
        })
      if (!scanInputFirst) overlay()
      await installLinuxScanInput(f.win, { passive: true, hover: true })
      if (scanInputFirst) overlay()
      f.real(type, 10)
      assert.deepEqual([...new Set(seen)], [10], 'the hover card follows the pointer')
      f.synthetic(type, 50)
      assert.deepEqual([...new Set(seen)], [10], 'a made-up move never counts as the pointer')
    })
