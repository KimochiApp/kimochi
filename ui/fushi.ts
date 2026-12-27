/**
 * Connecting to a Fushi server, as the UI sees it: the address the reader types, native's answers
 * (`fushi_check`, `fushi_pair_confirm`; COMMANDS.md → Fushi server) and what to say about them.
 * Settings → Dictionary and onboarding share it.
 */

/** The port a Fushi server listens on unless told otherwise. */
export const FUSHI_PORT = 38765

/** The Fushi app's own API on this computer, as its browser extension reaches it. */
export const FUSHI_APP_ADDRESS = 'http://127.0.0.1:19633'

/** Setting up a server of one's own. */
export const FUSHI_SERVER_GUIDE = 'https://github.com/hajisensai/Fushi/blob/main/packages/fushi_server/README.md'

/** `FushiStatus` in `src-tauri/src/reader/fushi.rs`. */
export interface FushiStatus {
  address: string
  reachable: boolean
  /** A server (paired with by PIN), or the Fushi app's own API (an API key, if it has one). */
  kind: 'server' | 'app' | null
  /** The app's API wants a key before it answers. */
  keyNeeded: boolean
  /** Whether a connected server adds Anki cards: once set up there (`unset`), or not at all (`off`). Null: it doesn't say. */
  cards: 'ready' | 'unset' | 'off' | null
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
 * with a scheme keeps its own port (a server behind a proxy is at `https://…`, without one). The
 * app's API is plain HTTP, so its port on this computer is too.
 * Written as native writes it, so the two compare equal.
 */
export function fushiAddress(typed: string): string {
  const text = typed.trim()
  if (!text) return ''
  const app = /^(localhost|127\.0\.0\.1|\[::1\]):19633\/*$/i.test(text)
  const full = text.includes('://') ? text : `${app ? 'http' : 'https'}://${text}`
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

export function describeFushi(state: FushiState, status: FushiStatus | null): string {
  const app = status?.kind === 'app'
  const name = app ? 'the Fushi app' : status?.name ? `“${status.name}”` : 'the Fushi server'
  switch (state) {
    case 'unset':
      return 'Enter your server’s address first.'
    case 'checking':
      return 'Checking…'
    case 'unreachable':
      return status?.error ?? 'The Fushi server didn’t answer.'
    case 'unpaired':
      return app && status?.keyNeeded
        ? `Found ${name}. Connect with its API key to look words up with it.`
        : `Found ${name}. Connect to look words up with it.`
    case 'refused':
      return status?.error ?? 'Fushi refused this computer. Connect again.'
    case 'changed':
      return 'This server’s certificate has changed since you connected. Only connect again if you reinstalled or moved it.'
    case 'connected':
      return app ? `Connected to ${name}. It adds Anki cards with its own settings.` : `Connected to ${name}.`
  }
}

/** Why a connected server adds no Anki cards, and what to do on it; or null when it does, or doesn't say. */
export function fushiCardProblem(state: FushiState, status: FushiStatus | null): string | null {
  if (state !== 'connected') return null
  if (status?.cards === 'unset')
    return 'This Fushi server can’t add Anki cards yet: Anki isn’t set up on it. Set it up on the server’s web page, under Anki.'
  if (status?.cards === 'off') return 'This Fushi server can’t add Anki cards: it came without its Anki part.'
  return null
}

/** Whether connecting (again) is what helps. */
export const canPair = (state: FushiState): boolean =>
  state === 'unpaired' || state === 'refused' || state === 'changed'
