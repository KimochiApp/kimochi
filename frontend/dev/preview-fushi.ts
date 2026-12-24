/**
 * DEV-ONLY: the Fushi server commands for the browser preview (`preview-setup.ts`), answering as
 * `src-tauri/src/reader/fushi.rs` would.
 *
 *   ?fushi=found       (default) a server answers, not connected yet; any PIN but 000000 connects
 *   ?fushi=connected   connected to it
 *   ?fushi=down        nothing answers
 *   ?fushi=changed     connected before, and now showing another certificate
 *   ?fushi=unset       no address entered
 *
 * Pair with ?window=settings&tab=dictionary&popup=fushi, or ?step=dictionaries&popup=fushi.
 */
import type { FushiStatus } from '@ui/fushi'

const seed = new URLSearchParams(location.search).get('fushi') ?? 'found'
let paired = seed === 'connected' || seed === 'changed'
let changed = seed === 'changed'

export const PREVIEW_FUSHI_URL = seed === 'unset' ? '' : 'https://192.168.1.5:38765'

function status(address: string): FushiStatus {
  const reachable = seed !== 'down'
  return {
    address,
    reachable,
    name: reachable ? 'homeserver' : null,
    paired,
    connected: reachable && paired && !changed,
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
    return status(PREVIEW_FUSHI_URL)
  },
  fushi_forget: () => {
    paired = false
    return null
  }
}
