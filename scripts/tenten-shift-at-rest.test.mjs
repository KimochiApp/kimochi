// KDE Plasma with Legacy X11 App Support on (and Hyprland with its Shift binds): pressing Shift
// with the pointer resting on a word lit its card but opened no 10ten pop-up; Shift and a small
// move did. Two things stood in the way:
//  - the move that adds Shift arrives as the card lights, while the word's text is still at
//    opacity 0 (overlay-text.css fades it in), and 10ten looks nothing up in text it cannot see;
//  - once the pointer had left the overlay's surface, the surface's stale "outside" put the word
//    under a resting pointer out every 100 ms, since click-through words never take an enter.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { textShown, whenShown } from '../ui/shown-text.js'

/** Frames run by hand, one `tick()` at a time. */
function frames() {
  const queue = []
  return {
    frame: (callback) => queue.push(callback),
    tick: () => queue.splice(0).forEach((callback) => callback()),
    pending: () => queue.length
  }
}

/** A word whose text shows (opacity above 0) from frame `at` on. */
function word(at) {
  let frame = 0
  return { next: () => frame++, checkVisibility: ({ checkOpacity }) => !checkOpacity || frame >= at }
}

test('the move is sent again on the first frame the text shows, once', () => {
  const f = frames()
  const target = word(2)
  const sent = []
  whenShown(
    () => target,
    (shown) => sent.push(shown),
    { frame: f.frame }
  )
  f.tick()
  target.next()
  assert.deepEqual(sent, [])
  f.tick()
  target.next()
  f.tick()
  assert.deepEqual(sent, [target])
  assert.equal(f.pending(), 0)
})

test('it asks for the element under the point each frame (a lit card can draw its word afresh)', () => {
  const f = frames()
  const old = { checkVisibility: () => false }
  const fresh = { checkVisibility: () => true }
  let current = old
  const sent = []
  whenShown(
    () => current,
    (shown) => sent.push(shown),
    { frame: f.frame }
  )
  f.tick()
  current = fresh
  f.tick()
  assert.deepEqual(sent, [fresh])
})

test('nothing is sent once the pointer moved or Shift was let go, or after its frames', () => {
  const f = frames()
  let wanted = true
  const sent = []
  whenShown(
    () => word(5),
    () => sent.push(1),
    { frame: f.frame, wanted: () => wanted }
  )
  f.tick()
  wanted = false
  f.tick()
  assert.equal(f.pending(), 0)
  whenShown(
    () => ({ checkVisibility: () => false }),
    () => sent.push(2),
    { frame: f.frame, frames: 3 }
  )
  for (let i = 0; i < 5; i++) f.tick()
  assert.deepEqual(sent, [])
  assert.equal(f.pending(), 0)
})

test('text counts as shown only with its opacity', () => {
  assert.equal(textShown(word(1)), false)
  assert.equal(textShown({}), true, 'where nobody can tell, it is not held back')
})

test('the overlay resends the at-rest Shift move once the text shows, and keeps the feed pointer', () => {
  const overlay = readFileSync(new URL('../ui/overlay.js', import.meta.url), 'utf8')
  const prime = overlay.indexOf('if (prime && !textShown(target)) {')
  assert.ok(prime >= 0, 'the Shift move added at rest is checked against see-through text')
  const resend = overlay.slice(prime, prime + 1200)
  assert.match(resend, /whenShown\(\s*\(\) => deepElementFromPoint\(document, local\.x, local\.y\)/)
  assert.match(resend, /wanted: \(\) => still\(\) && gateOpen/)
  // While Shift is held the compositor's feed decides where the pointer is, not the surface edges.
  assert.match(
    overlay,
    /if \(layerPointerExit\.outside\(\) && !waylandFeedHover\(\) && !waylandFeedGate\(\)\) renderer\.clearPointer\(\)/
  )
  assert.match(overlay, /function waylandFeedGate\(\) \{\n {2}return waylandLayer && shiftGated && gateOpen\n\}/)
})
