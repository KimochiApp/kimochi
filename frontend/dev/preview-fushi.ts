/**
 * DEV-ONLY: the Fushi server commands for the browser preview (`preview-setup.ts`), answering as
 * `src-tauri/src/reader/fushi.rs` would.
 *
 *   ?fushi=found       (default) a server answers, not connected yet; any PIN but 000000 connects
 *   ?fushi=connected   connected to it
 *   ?fushi=down        nothing answers
 *   ?fushi=changed     connected before, and now showing another certificate
 *   ?fushi=nocards     connected to a server that can't add Anki cards (`noanki`: not set up on it yet)
 *   ?fushi=app         the Fushi app's API answers, without a key (`appkey`: with one; any but "wrong")
 *   ?fushi=unset       no address entered
 *
 * Pair with ?window=settings&tab=dictionary&popup=fushi, or ?step=dictionaries&popup=fushi.
 */
import { FUSHI_APP_ADDRESS, type FushiStatus } from '@ui/fushi'

const seed = new URLSearchParams(location.search).get('fushi') ?? 'found'
let paired = ['connected', 'changed', 'nocards', 'noanki'].includes(seed)
let changed = seed === 'changed'

const appSeed = seed === 'app' || seed === 'appkey'
export const PREVIEW_FUSHI_URL = seed === 'unset' ? '' : appSeed ? FUSHI_APP_ADDRESS : 'https://192.168.1.5:38765'
/** The address connected to: a token is good for one. */
let pairedWith = PREVIEW_FUSHI_URL

function status(address: string): FushiStatus {
  const reachable = seed !== 'down'
  const app = address === FUSHI_APP_ADDRESS
  const mine = paired && pairedWith === address
  if (app)
    return {
      address,
      reachable,
      kind: reachable ? 'app' : null,
      keyNeeded: seed === 'appkey' && !mine,
      cards: null,
      name: null,
      paired: mine,
      connected: reachable && mine,
      fingerprint: null,
      certificateChanged: false,
      latencyMs: reachable ? 3 : null,
      error: reachable ? null : "The Fushi app didn't answer. Open it and turn on Fushi API server in its settings."
    }
  return {
    address,
    reachable,
    kind: reachable ? 'server' : null,
    keyNeeded: false,
    cards: seed === 'nocards' ? 'off' : seed === 'noanki' ? 'unset' : 'ready',
    name: reachable ? 'homeserver' : null,
    paired: mine,
    connected: reachable && mine && !changed,
    fingerprint: reachable
      ? Array.from({ length: 32 }, (_, i) => ((i * 37 + 20) % 256).toString(16).padStart(2, '0').toUpperCase()).join(
          ':'
        )
      : null,
    certificateChanged: changed,
    latencyMs: reachable ? 12 : null,
    error: reachable ? null : "Couldn't reach the Fushi server. Check that it's running and the address is right."
  }
}

export const FUSHI_HANDLERS: Record<string, (args: Record<string, unknown> | undefined) => unknown> = {
  fushi_check: (args) => status(String(args?.url ?? '')),
  fushi_pair_start: () => new Promise((resolve) => setTimeout(() => resolve(null), 400)),
  fushi_pair_confirm: (args) => {
    if (args?.pin === '000000') throw "That PIN isn't right. Ask for a new one and try again."
    paired = true
    changed = false
    pairedWith = PREVIEW_FUSHI_URL
    return status(PREVIEW_FUSHI_URL)
  },
  fushi_connect_app: (args) => {
    if (args?.key === 'wrong') throw "That isn't the Fushi app's API key."
    paired = true
    pairedWith = String(args?.url ?? '')
    return status(pairedWith)
  },
  fushi_forget: () => {
    paired = false
    return null
  }
}
