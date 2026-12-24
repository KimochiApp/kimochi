import test from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'

const { createRecentTextActions, logLine } = await load('recent-text-actions.js')

const LINE = { session: 's1', id: 7, uid: 'u7', text: '猫です。 ', ts: 70 }
const ENTRY = { id: 'u7', text: '猫です。', line: LINE }

/** The overlay's side, with a Log that answers each `reader:request` as `answer` says. */
function harness({ cloud = true, japanese = true, settings = {}, answer = () => ({ value: null }) } = {}) {
  const invoked = []
  const requests = []
  const spoken = []
  const listeners = new Set()
  const actions = createRecentTextActions({
    invoke: async (command, args) => {
      invoked.push([command, args])
      if (command === 'cloud_translate') return 'It is a cat.'
      if (command === 'deepl_translate') return 'It is a cat (DeepL).'
    },
    emit: async (event, payload) => {
      assert.equal(event, 'reader:request')
      requests.push(payload)
      const reply = answer(payload)
      if (reply) queueMicrotask(() => listeners.forEach((fn) => fn({ payload: { id: payload.id, ...reply } })))
    },
    listen: async (event, fn) => {
      assert.equal(event, 'reader:response')
      listeners.add(fn)
      return () => listeners.delete(fn)
    },
    cloudAccess: () => cloud,
    japanese: () => japanese,
    logSettings: () => settings,
    speak: async (text) => void spoken.push(text)
  })
  return { actions, invoked, requests, spoken, listeners }
}

test('only a line of the Log can be changed there; an older scan-history entry cannot', () => {
  assert.equal(logLine(ENTRY), LINE)
  assert.equal(logLine({ id: 'scan-1', text: '猫' }), null)
  assert.equal(logLine({ id: 'x', text: '猫', line: { session: 's1', id: null } }), null)
})

test('what a line offers follows the account, the language and the translation settings', () => {
  assert.deepEqual(harness().actions.can(ENTRY), { copy: true, speak: true, translate: true, remove: true })
  assert.deepEqual(harness({ cloud: false }).actions.can({ id: 'scan', text: '猫' }), {
    copy: true,
    speak: false,
    translate: false,
    remove: false
  })
  assert.equal(harness({ japanese: false }).actions.can(ENTRY).speak, false, 'the voices are Japanese')
  assert.equal(harness({ cloud: false, settings: { deeplApiKey: 'k' } }).actions.can(ENTRY).translate, true)
  assert.equal(harness({ settings: { translationProvider: 'deepl' } }).actions.can(ENTRY).translate, false)
})

test('Copy goes through native, and Read aloud speaks the line', async () => {
  const h = harness()
  await h.actions.copy('猫です。')
  await h.actions.speak('猫です。')
  assert.deepEqual(h.invoked, [['clipboard_write', { text: '猫です。' }]])
  assert.deepEqual(h.spoken, ['猫です。'])
})

test('Translate asks the provider the Log would, then keeps it on the Log line with the Log’s checks', async () => {
  const h = harness()
  assert.equal(await h.actions.translate(ENTRY), 'It is a cat.')
  assert.deepEqual(h.invoked, [['cloud_translate', { text: '猫です。' }]])
  assert.equal(h.requests.length, 1)
  const [request] = h.requests
  assert.match(request.id, /^overlay-/, 'a one-shot request: the Log does not take the overlay for a panel window')
  assert.deepEqual(
    { module: request.module, method: request.method, args: request.args, sessionId: request.sessionId },
    {
      module: 'store',
      method: 'setLineTranslation',
      args: [7, 'It is a cat.', true, { sessionId: 's1', uid: 'u7', text: '猫です。 ', ts: 70 }],
      sessionId: 's1'
    }
  )
  assert.equal(h.listeners.size, 0, 'the answer is waited for once')

  const deepl = harness({ cloud: false, settings: { deeplApiKey: ' key ' } })
  assert.equal(await deepl.actions.translate({ id: 'scan', text: '猫' }), 'It is a cat (DeepL).')
  assert.deepEqual(deepl.invoked, [['deepl_translate', { text: '猫', apiKey: 'key' }]])
  assert.deepEqual(deepl.requests, [], 'nothing to keep for a line that is not in the Log')
})

test('Translate shows the English even when the Log cannot keep it', async () => {
  const h = harness({ answer: () => ({ error: 'Error: Session changed; please retry in the current session' }) })
  assert.equal(await h.actions.translate(ENTRY), 'It is a cat.')
})

test('Delete line asks the Log to delete that line, and says why when it refuses', async () => {
  const h = harness()
  await h.actions.remove(ENTRY)
  assert.deepEqual(
    h.requests.map(({ method, args, sessionId }) => [method, args, sessionId]),
    [['deleteLine', [7], 's1']]
  )
  const refused = harness({ answer: () => ({ error: 'Error: Session changed; please retry in the current session' }) })
  await assert.rejects(refused.actions.remove(ENTRY), {
    message: 'Session changed; please retry in the current session'
  })
  await assert.rejects(harness().actions.remove({ id: 'scan', text: '猫' }), /not in the Log/)
})

test('a Log that never answers is given up on', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const h = harness({ answer: () => null })
  const removing = h.actions.remove(ENTRY)
  await new Promise((resolve) => setImmediate(resolve))
  t.mock.timers.tick(5000)
  await assert.rejects(removing, /did not answer/)
  assert.equal(h.listeners.size, 0)
})
