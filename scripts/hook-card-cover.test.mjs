/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test. */
/**
 * The Text Hooker's card goes when the reader leaves the game (#481).
 *
 * On Niri the card stayed on screen over the main Kimochi window and over other apps after the
 * reader switched away from the game, while OCR text went:
 *
 *  - another app in front: ui/overlay.js `draw` cleared the OCR text of a Wayland window that is
 *    not drawable and returned before `syncHookCard`, so the card kept its last place and stayed;
 *  - Kimochi's own window in front: the text stays while none of Kimochi's windows covers it
 *    (cover.rs), and the layer overlay reported no text at all, so nothing was ever covered. The
 *    card now counts as text (`hookCardCover`): on Wayland, where Kimochi's window frames are not
 *    known, any of them in front covers it, as the overlay's text did before Kimochi kept it.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { load } from './load.mjs'

const { hookCardCover } = await load('hook-card-cover.ts')

const card = { x: 120, y: 900, width: 1400, height: 90 }
const menu = { x: 1400, y: 760, width: 200, height: 140 }

test('a shown card is text where it is, its open menu with it', () => {
  assert.deepEqual(hookCardCover([card], null, []), [card])
  assert.deepEqual(hookCardCover([card, menu], null, [card]), [card, menu])
})

test('a card hidden behind a Kimochi window keeps reporting where it was, so it is not uncovered at once', () => {
  const shown = hookCardCover([card], null, [])
  assert.deepEqual(hookCardCover([], 'game-behind', shown), [card])
  // And again on the next redraw: it stays covered until the reader leaves Kimochi.
  assert.deepEqual(hookCardCover([], 'game-behind', hookCardCover([], 'game-behind', shown)), [card])
})

test('a card hidden for any other reason has nothing to cover', () => {
  for (const why of [
    'not-hooking',
    'no-line',
    'no-game',
    'no-window',
    'overlay-off',
    'card-off',
    'key-up',
    'game-gone'
  ])
    assert.deepEqual(hookCardCover([], why, [card]), [], why)
})

test('the result is a copy: later changes to the card do not move what was reported', () => {
  const shown = [{ ...card }]
  const reported = hookCardCover(shown, null, [])
  shown[0].x = 0
  assert.equal(reported[0].x, card.x)
})

const overlay = readFileSync(new URL('../ui/overlay.js', import.meta.url), 'utf8')
const body = (name) => {
  const start = overlay.indexOf(`\nfunction ${name}(`)
  assert.ok(start >= 0, `${name} is in ui/overlay.js`)
  return overlay.slice(start, overlay.indexOf('\n}\n', start))
}

test('draw syncs the card before the OCR text of a Wayland window can stop early', () => {
  const draw = body('drawText')
  const portal = draw.indexOf('if (portalWindow &&')
  assert.ok(portal > 0, 'draw has the Wayland window early return')
  // GNOME's branch (it returns first) syncs on its own; past it, the card syncs before the return.
  const gnomeEnd = draw.indexOf('return\n  }', draw.indexOf('if (waylandDisabled)'))
  const sync = draw.indexOf('syncHookCard()', gnomeEnd)
  assert.ok(gnomeEnd > 0 && sync > gnomeEnd && sync < portal, 'syncHookCard runs before the early return')
})

test('the card is reported as text on every desktop, the layer overlay included', () => {
  assert.match(body('textBoxes'), /hook\.cover/)
  assert.match(body('syncHookCard'), /hook\.cover = hookCardCover\(/)
  assert.match(body('syncHookCard'), /publishTextBoxes\(\)/)
})
