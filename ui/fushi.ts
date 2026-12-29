/**
 * Connecting to Fushi, as the UI sees it: the app on this computer or a Fushi Server, the address
 * the reader types for a server, native's answers (`fushi_check`, `fushi_pair_confirm`;
 * COMMANDS.md → Fushi server) and what to say about them. Settings → Dictionary and onboarding
 * share it.
 */
import type { FushiVia } from './settings.js'

/** The port Fushi listens on unless told otherwise. */
export const FUSHI_PORT = 38765

/** The Fushi app on this computer. `APP` in src-tauri/src/reader/fushi.rs. */
export const FUSHI_APP_ADDRESS = `https://127.0.0.1:${FUSHI_PORT}`

/** Which Fushi looks words up: the app, unless a server's address was entered before there was a choice. */
export const fushiVia = (settings: { fushiUrl?: string; fushiVia?: FushiVia }): FushiVia =>
  settings.fushiVia ?? (settings.fushiUrl ? 'server' : 'app')

/** Setting up a server of one's own. */
export const FUSHI_SERVER_GUIDE = 'https://github.com/hajisensai/Fushi/blob/main/packages/fushi_server/README.md'

/** `FushiStatus` in `src-tauri/src/reader/fushi.rs`. */
export interface FushiStatus {
  address: string
  reachable: boolean
  /** Where it adds cards: Anki, its own reviews, nowhere until it is set up (`unset`) or at all (`off`). Null: it doesn't say. */
  cards: 'anki' | 'review' | 'unset' | 'off' | null
  name: string | null
  paired: boolean
  connected: boolean
  fingerprint: string | null
  certificateChanged: boolean
  latencyMs: number | null
  error: string | null
}

/**
 * What the reader typed as a full address: `192.168.1.5` is `https://192.168.1.5:38765`, while one
 * with a scheme keeps its own port (a server behind a proxy is at `https://…`, without one).
 * Written as native writes it, so the two compare equal.
 */
export function fushiAddress(typed: string): string {
  const text = typed.trim()
  if (!text) return ''
  const full = text.includes('://') ? text : `https://${text}`
  try {
    const url = new URL(full)
    if (full !== text && !url.port && !/:443\/*$/.test(text)) url.port = String(FUSHI_PORT)
    return url.href.replace(/\/+$/, '')
  } catch {
    return text
  }
}

/** Why native would refuse an address, beyond what any API address is refused for; or null. */
export function fushiAddressProblem(address: string): string | null {
  let url: URL
  try {
    url = new URL(address)
  } catch {
    return 'That isn’t an address. Try one like 192.168.1.5.'
  }
  const local = url.hostname === 'localhost' || url.hostname === '[::1]' || url.hostname.startsWith('127.')
  return url.protocol === 'http:' && !local
    ? 'Use the server’s https:// address. Plain http:// only works on this computer.'
    : null
}

export type FushiState =
  /** No address yet. */
  | 'unset'
  | 'checking'
  | 'unreachable'
  /** It answers, and this computer has no token for it. */
  | 'unpaired'
  /** It answers and refused this computer's token, or failed. */
  | 'refused'
  /** It shows a different certificate from the one paired with. */
  | 'changed'
  | 'connected'

export function fushiState(address: string, status: FushiStatus | null): FushiState {
  if (!address) return 'unset'
  if (!status || status.address !== address) return 'checking'
  if (status.connected) return 'connected'
  if (!status.reachable) return 'unreachable'
  if (status.certificateChanged) return 'changed'
  return status.paired ? 'refused' : 'unpaired'
}

export const FUSHI_TONE: Record<FushiState, 'ok' | 'warn' | 'danger' | 'neutral'> = {
  unset: 'neutral',
  checking: 'neutral',
  unreachable: 'warn',
  unpaired: 'warn',
  refused: 'danger',
  changed: 'danger',
  connected: 'ok'
}

const APP_CLOSED =
  'Open the Fushi app. In its settings, under Fushi Interconnect, turn on “Enable interconnect”, then “Enable sync server” in Host service.'

export function describeFushi(state: FushiState, status: FushiStatus | null, via: FushiVia): string {
  const app = via === 'app'
  const name = app ? 'the Fushi app' : status?.name ? `“${status.name}”` : 'the Fushi server'
  switch (state) {
    case 'unset':
      return 'Enter your server’s address first.'
    case 'checking':
      return 'Checking…'
    case 'unreachable':
      return app ? APP_CLOSED : (status?.error ?? 'The Fushi server didn’t answer.')
    case 'unpaired':
      return `Found ${name}. Connect to look words up with it.`
    case 'refused':
      return status?.error ?? 'Fushi refused this computer. Connect again.'
    case 'changed':
      return app
        ? 'Fushi’s certificate has changed since you connected. Only connect again if you reinstalled or reset Fushi.'
        : 'This server’s certificate has changed since you connected. Only connect again if you reinstalled or moved it.'
    case 'connected':
      if (status?.cards === 'review')
        return `Connected to ${name}. Cards go to Fushi’s own reviews: to use Anki, change “Mining target” in Fushi.`
      return status?.cards === 'anki'
        ? `Connected to ${name}. Cards go to Anki, as set up in Fushi.`
        : `Connected to ${name}.`
  }
}

/** Why a connected Fushi adds no cards, and what to do there; or null when it does, or doesn't say. */
export function fushiCardProblem(state: FushiState, status: FushiStatus | null, via: FushiVia): string | null {
  if (state !== 'connected') return null
  if (status?.cards === 'unset')
    return via === 'app'
      ? 'Fushi can’t add cards yet. Open Anki, then choose a deck and note type in Fushi’s Anki settings.'
      : 'This server can’t add cards yet. Set Anki up on its web page, under Anki.'
  if (status?.cards === 'off') return 'This server can’t add cards: it came without its Anki part.'
  return null
}

/** Shown where a Fushi Server is chosen while card enhancement (Settings → Anki) is on: the server
    adds cards to its own Anki, out of Kimochi's reach until they sync. */
export const FUSHI_SERVER_UNENHANCED = 'Kimochi can’t add sentence audio, screenshots or tags to a server’s cards.'

/** Whether connecting (again) is what helps. */
export const canPair = (state: FushiState): boolean =>
  state === 'unpaired' || state === 'refused' || state === 'changed'
