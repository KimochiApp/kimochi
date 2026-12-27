/**
 * The Fushi server's native side: whether it answers and accepts this computer (`fushi_check`),
 * and pairing with it by a PIN, or using the Fushi app's API. The token stays native. See `ui/fushi.ts` for the model.
 */
import { useCallback, useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { FushiStatus } from '@ui/fushi'
import { nativeError } from './tauri'

export const fushiCheck = (url: string): Promise<FushiStatus> => invoke<FushiStatus>('fushi_check', { url })
/** Has the server show a PIN. */
export const fushiPairStart = (url: string): Promise<void> => invoke<void>('fushi_pair_start', { url })
export const fushiPairConfirm = (pin: string): Promise<FushiStatus> =>
  invoke<FushiStatus>('fushi_pair_confirm', { pin })
/** Uses the Fushi app's own API, with its API key (empty for none). */
export const fushiConnectApp = (url: string, key: string): Promise<FushiStatus> =>
  invoke<FushiStatus>('fushi_connect_app', { url, key })
export const fushiForget = (): Promise<void> => invoke<void>('fushi_forget')

/** An address the check refused (`invalid: …`), as an answer rather than a thrown error. */
const refused = (address: string, error: unknown): FushiStatus => ({
  address,
  reachable: false,
  kind: null,
  keyNeeded: false,
  cards: null,
  name: null,
  paired: false,
  connected: false,
  fingerprint: null,
  certificateChanged: false,
  latencyMs: null,
  error: nativeError(error).message
})

/** How often the server is asked while its settings are on screen. */
const CHECK_EVERY_MS = 5000

/** The server's status, kept fresh while `active`; null until the first answer. */
export function useFushiStatus(
  address: string,
  active: boolean
): { status: FushiStatus | null; refresh: () => Promise<void> } {
  const [status, setStatus] = useState<FushiStatus | null>(null)
  // The newest check is the one that counts: the address may change while one is under way.
  const newest = useRef(0)
  const refresh = useCallback(async (): Promise<void> => {
    if (!address) return
    const mine = ++newest.current
    const next = await fushiCheck(address).catch((error: unknown) => refused(address, error))
    if (mine === newest.current) setStatus(next)
  }, [address])
  useEffect(() => {
    if (!active || !address) return
    let timer: ReturnType<typeof setTimeout>
    let live = true
    const loop = async (): Promise<void> => {
      await refresh()
      if (live) timer = setTimeout(() => void loop(), CHECK_EVERY_MS)
    }
    void loop()
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [active, address, refresh])
  return { status, refresh }
}
