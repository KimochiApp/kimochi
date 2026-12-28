/**
 * DEV-ONLY: the Fushi commands for the browser preview (`preview-setup.ts`), answering as
 * `src-tauri/src/reader/fushi.rs` would.
 *
 *   ?fushi=found       (default) it answers, not connected yet; the app approves after a moment,
 *                      and a server shows a PIN (any but 000000 connects)
 *   ?fushi=connected   connected, adding cards to Anki
 *   ?fushi=down        nothing answers
 *   ?fushi=changed     connected before, and now showing another certificate
 *   ?fushi=review      connected, adding cards to Fushi's own reviews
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

function status(address: string): FushiStatus {
  const reachable = seed !== 'down'
  return {
    address,
    reachable,
    cards: reachable && paired.has(address) ? cards : null,
    name: reachable ? 'homeserver' : null,
    paired: paired.has(address),
    connected: reachable && paired.has(address) && !changed,
    fingerprint: reachable ? FINGERPRINT : null,
    certificateChanged: changed,
    latencyMs: reachable ? 12 : null,
    error: reachable ? null : "Couldn't reach the Fushi server. Check that it's running and the address is right."
  }
}

const later = <T>(value: T, ms: number): Promise<T> => new Promise((resolve) => setTimeout(() => resolve(value), ms))

export const FUSHI_HANDLERS: Record<string, (args: Record<string, unknown> | undefined) => unknown> = {
  fushi_check: (args) => status(String(args?.url ?? '')),
  fushi_pair_start: (args) => {
    asked = String(args?.url ?? '')
    return later(asked !== FUSHI_APP_ADDRESS, 400)
  },
  fushi_pair_confirm: async (args) => {
    if (args?.pin === '000000') throw "That PIN isn't right. Try again with a new one."
    if (!args?.pin) await later(null, 4000)
    paired.add(asked)
    changed = false
    return status(asked)
  },
  fushi_forget: (args) => {
    paired.delete(String(args?.url ?? ''))
    return null
  }
}
