/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test. */
/** Gaming Mode's overlay changes size and zoom as it takes the controller (ui/viewport-settled.ts). */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'

const { viewportSettled } = await load('viewport-settled.ts')
const page = { window: 1920, viewport: 1920 }

test('waits for both the window and the zoom to land', async () => {
  // 4K at 200%: the viewport already measures 1920, but of the old window.
  const view = { outerWidth: 3840, innerWidth: 1920 }
  const steps = [
    () => (view.innerWidth = 3840),
    () => ((view.outerWidth = 1920), (view.innerWidth = 960)),
    () => (view.innerWidth = 1920)
  ]
  let waits = 0
  assert.equal(await viewportSettled(view, page, 400, async () => void steps[waits++]?.()), true)
  assert.equal(waits, 3)
})

test('nothing to wait for where the overlay keeps its size', async () => {
  const never = async () => assert.fail('waited')
  assert.equal(await viewportSettled({ outerWidth: 1280, innerWidth: 1280 }, null, 400, never), true)
  assert.equal(await viewportSettled({ outerWidth: 1920, innerWidth: 1920 }, page, 400, never), true)
})

test('gives up rather than keeping the reader out of the menu', async () => {
  let waited = 0
  const view = { outerWidth: 3840, innerWidth: 1920 }
  assert.equal(await viewportSettled(view, page, 40, async (ms) => void (waited += ms)), false)
  assert.equal(waited, 40)
})
