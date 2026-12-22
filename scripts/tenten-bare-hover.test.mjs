/* eslint @typescript-eslint/explicit-function-return-type: "off" */
// 10ten on Niri (and KDE or Hyprland with no Shift source): its pop-up closed as the pointer
// reached it. 10ten still waited for Shift, so the pop-up its key opened was a ghost the pointer
// passes through, and every move came with Shift held (host/linux-scan-input.js), so it never
// became solid: the pointer fell through onto the overlay and 10ten closed the pop-up there.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { installLinuxScanInput } from '../host/linux-scan-input.js'
import { load } from './load.mjs'

const { hoverHoldsShift } = await load('scan-input.ts')

/** A window that runs its listeners in the order they were added, as a browser does. */
function fixture() {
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
    __kimochiExtensionHost: { descriptor: { id: 'tenten', pointerEvents: ['pointermove'] } },
    PointerEvent: Event,
    MouseEvent: Event,
    document: { activeElement: target, elementFromPoint: () => target, hasFocus: () => false },
    addEventListener: (type, listener) => listeners.push([type, listener]),
    __TAURI__: { event: { listen: async () => () => {} } }
  }
  const real = (x) =>
    dispatchEvent(
      Object.assign(
        new Event('pointermove', { pointerType: 'mouse', isPrimary: true, clientX: x, clientY: 20, shiftKey: false }),
        { isTrusted: true }
      )
    )
  return { win, real }
}

/** What 10ten hears of one real move, with the overlay's rule for this session. */
async function tentenHears(session) {
  const f = fixture()
  await installLinuxScanInput(f.win, { passive: true, hover: () => hoverHoldsShift(session) })
  const heard = []
  f.win.addEventListener('pointermove', (event) => heard.push(event.shiftKey))
  f.real(10)
  return heard
}

test('10ten hovering by itself hears the real move, without Shift', async () => {
  assert.deepEqual(await tentenHears({ lookupOnHover: true, tentenBare: true }), [false])
})

test('the other engines still look up on hover with Shift held where nothing reports it', async () => {
  assert.deepEqual(await tentenHears({ lookupOnHover: true, tentenBare: false }), [true])
  assert.equal(hoverHoldsShift({ lookupOnHover: false, tentenBare: false }), false)
})

test('the overlay asks the rule live, and tells 10ten it hovers on real moves', () => {
  const overlay = readFileSync(new URL('../ui/overlay.js', import.meta.url), 'utf8')
  assert.match(overlay, /installLinuxScanInput\(window, \{ passive: true, hover: hoverHoldsShiftNow \}\)/)
  assert.match(overlay, /hoverHoldsShift\(\{ lookupOnHover, tentenBare: tentenBareHover\(\) \}\)/)
  // Niri has no native pointer feed, whose samples were the only other place 10ten was told.
  const real = overlay.indexOf(
    'if (!isRealPointer(event)) return void notebookTakesReplay(event)\n    lastRealPointer = performance.now()'
  )
  assert.ok(real >= 0, 'the overlay listens for real moves')
  assert.match(overlay.slice(real, real + 400), /syncTentenBareHover\(\)/)
})
