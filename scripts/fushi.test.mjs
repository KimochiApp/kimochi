/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test. */
// A Fushi server as the dictionary: its address and its state in words. The native side's tests are in src-tauri/src/reader/fushi.rs.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { load } from './load.mjs'

const {
  FUSHI_APP_ADDRESS,
  FUSHI_TONE,
  canPair,
  describeFushi,
  fushiAddress,
  fushiAddressProblem,
  fushiCardProblem,
  fushiState
} = await load('fushi.ts')

test('a bare host gets https and the Fushi port; a full address keeps its own', () => {
  assert.equal(fushiAddress(' 192.168.1.5 '), 'https://192.168.1.5:38765')
  assert.equal(fushiAddress('nas.local:4000'), 'https://nas.local:4000')
  assert.equal(fushiAddress('nas.local:443'), 'https://nas.local')
  assert.equal(fushiAddress('[::1]'), 'https://[::1]:38765')
  assert.equal(fushiAddress('https://fushi.example.com/'), 'https://fushi.example.com')
  assert.equal(fushiAddress('http://127.0.0.1:38765'), 'http://127.0.0.1:38765')
  assert.equal(fushiAddress(''), '')
})

test("the app's API on this computer is plain http, by its port", () => {
  assert.equal(fushiAddress('127.0.0.1:19633'), FUSHI_APP_ADDRESS)
  assert.equal(fushiAddress('localhost:19633/'), 'http://localhost:19633')
  assert.equal(fushiAddress('192.168.1.5:19633'), 'https://192.168.1.5:19633')
  assert.equal(fushiAddressProblem(FUSHI_APP_ADDRESS), null)
})

test('the app is named, its key asked for, and a server that adds no cards says so', () => {
  assert.match(describeFushi('unpaired', { kind: 'app', keyNeeded: true }), /Fushi app.*API key/)
  assert.doesNotMatch(describeFushi('unpaired', { kind: 'app', keyNeeded: false }), /API key/)
  assert.match(describeFushi('connected', { kind: 'app' }), /adds Anki cards/)
  assert.match(fushiCardProblem('connected', { cards: 'unset' }), /isn’t set up/)
  assert.match(fushiCardProblem('connected', { cards: 'off' }), /can’t add Anki cards/)
  for (const cards of ['ready', null]) assert.equal(fushiCardProblem('connected', { cards }), null)
  assert.equal(fushiCardProblem('unreachable', { cards: 'off' }), null)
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
