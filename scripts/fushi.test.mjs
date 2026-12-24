/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test. */
// A Fushi server as the dictionary: its address, its state in words, and the base URL the lookup
// commands take for it. The native side's tests are in src-tauri/src/reader/fushi.rs.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'

const { fushiAddress, fushiAddressProblem, fushiState, describeFushi, canPair, FUSHI_TONE } = await load('fushi.ts')
const { dictionaryApiUrl, isApiEngine } = await load('settings.ts')

test('a bare host gets https and the Fushi port; a full address keeps its own', () => {
  assert.equal(fushiAddress(' 192.168.1.5 '), 'https://192.168.1.5:38765')
  assert.equal(fushiAddress('nas.local:4000'), 'https://nas.local:4000')
  assert.equal(fushiAddress('nas.local:443'), 'https://nas.local')
  assert.equal(fushiAddress('[::1]'), 'https://[::1]:38765')
  assert.equal(fushiAddress('https://fushi.example.com/'), 'https://fushi.example.com')
  assert.equal(fushiAddress('http://127.0.0.1:38765'), 'http://127.0.0.1:38765')
  assert.equal(fushiAddress(''), '')
})

test('plain http is refused except on this computer', () => {
  assert.match(fushiAddressProblem('http://192.168.1.5:38765'), /https/)
  for (const ok of ['http://127.0.0.1:38765', 'http://localhost:1', 'http://[::1]:1', 'https://192.168.1.5:38765'])
    assert.equal(fushiAddressProblem(ok), null, ok)
  assert.match(fushiAddressProblem('not an address'), /isn’t an address/)
})

test('the connection has one state, and only some are helped by connecting', () => {
  const at = 'https://h:38765'
  const status = (extra) => ({ address: at, reachable: true, name: 'nas', paired: true, connected: false, ...extra })
  assert.equal(fushiState('', null), 'unset')
  assert.equal(fushiState(at, null), 'checking')
  assert.equal(fushiState(at, { ...status({ connected: true }), address: 'https://old:1' }), 'checking')
  assert.equal(fushiState(at, status({ connected: true })), 'connected')
  assert.equal(fushiState(at, status({ reachable: false })), 'unreachable')
  assert.equal(fushiState(at, status({ paired: false })), 'unpaired')
  assert.equal(fushiState(at, status({ certificateChanged: true })), 'changed')
  assert.equal(fushiState(at, status()), 'refused')
  assert.deepEqual(Object.keys(FUSHI_TONE).filter(canPair).sort(), ['changed', 'refused', 'unpaired'])
  assert.equal(describeFushi('connected', status()), 'Connected to “nas”.')
})

test('lookups are addressed to the API engine in use', () => {
  const both = { customApiUrl: ' http://127.0.0.1:5000 ', fushiUrl: 'https://h:38765' }
  assert.equal(dictionaryApiUrl({ ...both, popupType: 'fushi' }), 'fushi+https://h:38765')
  assert.equal(dictionaryApiUrl({ ...both, popupType: 'custom-api' }), 'http://127.0.0.1:5000')
  assert.equal(dictionaryApiUrl({ popupType: 'custom-api', customApiUrl: '' }), 'http://127.0.0.1:19633')
  assert.equal(dictionaryApiUrl(null), 'http://127.0.0.1:19633')
  // Without an address it must not fall back to the Yomitan API's.
  assert.equal(dictionaryApiUrl({ popupType: 'fushi' }), 'fushi+')
  for (const engine of ['builtin', 'yomitan', 'hachidori', 'tenten', 'owotan', undefined])
    assert.ok(!isApiEngine(engine))
})
