/**
 * DEV-ONLY: the Fushi commands for the browser preview (`preview-setup.ts`), answering as
 * `src-tauri/src/reader/fushi.rs` would.
 *
 *   ?fushi=found       (default) it answers, not connected yet; the app wants its key, and a server
 *                      shows a PIN (any but 000000 connects)
 *   ?fushi=nokey       the app, connected without a key
 *   ?fushi=connected   connected, adding cards to Anki
 *   ?fushi=down        nothing answers
 *   ?fushi=changed     connected before; now a server shows another certificate, or the app another key
 *   ?fushi=review      a server, connected, adding cards to Fushi's own reviews
 *   ?fushi=noanki      connected, with Anki not set up in Fushi (`nocards`: it can't add any)
 *   ?via=server        a Fushi Server rather than the app (`&fushi=unset`: no address entered)
 *
 * Pair with ?window=settings&tab=dictionary&popup=fushi, or ?step=dictionaries&popup=fushi.
 */
import { FUSHI_APP_ADDRESS, type FushiStatus } from '@ui/fushi'

const params = new URLSearchParams(location.search)
const seed = params.get('fushi') ?? 'found'
const cards = ({ review: 'review', noanki: 'unset', nocards: 'off' } as const)[seed] ?? 'anki'
const connected = ['connected', 'changed', 'review', 'noanki', 'nocards'].includes(seed)

const server = params.get('via') === 'server'
const SERVER = 'https://192.168.1.5:38765'
export const PREVIEW_FUSHI = {
  fushiUrl: server && seed !== 'unset' ? SERVER : '',
  fushiVia: server ? ('server' as const) : ('app' as const)
}
const paired = new Set(connected ? [server ? SERVER : FUSHI_APP_ADDRESS] : [])
let changed = seed === 'changed'
let asked = ''

const FINGERPRINT = Array.from({ length: 32 }, (_, i) =>
  ((i * 37 + 20) % 256).toString(16).padStart(2, '0').toUpperCase()
).join(':')

const APP_CLOSED =
  "Couldn't reach the Fushi app. Open it, and turn on Fushi API server in its settings, under Local services."
const KEY_REFUSED = "The Fushi app didn't accept the API key. Connect it again in Settings → Dictionary."

function appStatus(address: string): FushiStatus {
  const reachable = seed !== 'down'
  const known = paired.has(address)
  const connected = reachable && (seed === 'nokey' || (known && !changed))
  return {
    address,
    reachable,
    cards: null,
    name: null,
    paired: known,
    keyNeeded: reachable && !connected,
    connected,
    fingerprint: null,
    certificateChanged: false,
    latencyMs: reachable ? 3 : null,
    error: !reachable ? APP_CLOSED : known && changed ? KEY_REFUSED : null
  }
}

function serverStatus(address: string): FushiStatus {
  const reachable = seed !== 'down'
  return {
    address,
    reachable,
    cards: reachable && paired.has(address) ? cards : null,
    name: reachable ? 'homeserver' : null,
    paired: paired.has(address),
    keyNeeded: false,
    connected: reachable && paired.has(address) && !changed,
    fingerprint: reachable ? FINGERPRINT : null,
    certificateChanged: changed,
    latencyMs: reachable ? 12 : null,
    error: reachable ? null : "Couldn't reach the Fushi server. Check that it's running and the address is right."
  }
}

const later = <T>(value: T, ms: number): Promise<T> => new Promise((resolve) => setTimeout(() => resolve(value), ms))

export const FUSHI_HANDLERS: Record<string, (args: Record<string, unknown> | undefined) => unknown> = {
  fushi_check: (args) => {
    const url = String(args?.url ?? '')
    return args?.via === 'app' ? appStatus(url) : serverStatus(url)
  },
  fushi_app_key: async (args) => {
    await later(null, 400)
    if (args?.key === 'wrong') throw "That isn't the Fushi app's API key."
    const url = String(args?.url ?? '')
    paired.add(url)
    changed = false
    return appStatus(url)
  },
  fushi_pair_start: (args) => {
    asked = String(args?.url ?? '')
    return later(true, 400)
  },
  fushi_pair_confirm: async (args) => {
    if (args?.pin === '000000') throw "That PIN isn't right. Try again with a new one."
    paired.add(asked)
    changed = false
    return serverStatus(asked)
  },
  fushi_forget: (args) => {
    paired.delete(String(args?.url ?? ''))
    return null
  }
}
