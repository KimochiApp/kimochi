import { test } from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'

const { agentScriptsAction, agentScriptsLine, agentScriptsTitle, normalizeAgentScripts } =
  await load('agent-scripts.ts')

const NOW = Date.parse('2026-12-28T12:00:00Z')
const base = {
  state: 'current',
  stage: null,
  message: null,
  commit: 'a'.repeat(40),
  date: '2026-11-30T12:00:00Z',
  scripts: 555,
  bundled: true,
  latest: null,
  receivedBytes: null,
  checkedAt: NOW - 4 * 60_000,
  automatic: true
}
const latest = { commit: 'b'.repeat(40), date: '2026-12-25T12:00:00Z' }
const line = (patch, auto = true) => agentScriptsLine({ ...base, ...patch }, auto, NOW, 'en-US')

test('a native payload is read, and anything else refused', () => {
  assert.deepEqual(normalizeAgentScripts({ ...base, extra: 1 }), base)
  assert.deepEqual(normalizeAgentScripts({ ...base, state: 'available', latest }).latest, latest)
  assert.equal(normalizeAgentScripts({ ...base, latest: { commit: 1 } }).latest, null)
  assert.equal(normalizeAgentScripts({ ...base, state: 'ready' }), null)
  assert.equal(normalizeAgentScripts({ state: 'current' }), null)
  assert.equal(normalizeAgentScripts(null), null)
})

test('the row says which scripts are in use and what the last check found', () => {
  assert.equal(agentScriptsTitle(base, 'en-US'), 'Scripts from Nov 30, 2026')
  assert.equal(line({}), "You're up to date · checked 4 minutes ago")
  assert.equal(line({ state: 'available', latest }), 'Scripts from Dec 25, 2026 are available.')
  assert.equal(line({ state: 'updating', receivedBytes: null }), 'Updating…')
  assert.equal(
    line({ state: 'failed', stage: 'update', latest, message: 'no network' }),
    'Could not update, so nothing changed: no network'
  )
  assert.equal(line({ state: 'failed', stage: 'check' }), 'Could not check for updates.')
  assert.equal(line({ state: 'idle' }), 'Kimochi checks for updates shortly after it starts.')
  assert.equal(line({ state: 'idle' }, false), 'Not checked for updates yet.')
})

test('one button: the next step, and none while one runs', () => {
  const action = (patch) => agentScriptsAction({ ...base, ...patch })
  assert.equal(action({}).action, 'check')
  assert.equal(action({ state: 'available', latest }).action, 'update')
  assert.deepEqual(action({ state: 'failed', stage: 'update', latest }), { action: 'update', label: 'Retry' })
  assert.equal(action({ state: 'failed', stage: 'check' }).action, 'check')
  assert.equal(action({ state: 'checking' }), null)
  assert.equal(action({ state: 'updating', latest }), null)
})
