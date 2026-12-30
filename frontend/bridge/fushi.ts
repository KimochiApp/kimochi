/**
 * Fushi's native side: whether it answers and accepts this computer (`fushi_check`), the app's API
 * key, and pairing with a server. The key and token stay native. See `ui/fushi.ts` for the model.
 */
import { useCallback, useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { FushiStatus } from '@ui/fushi'
import type { FushiVia } from '@ui/settings'
import { nativeError } from './tauri'

export const fushiCheck = (via: FushiVia, url: string): Promise<FushiStatus> =>
  invoke<FushiStatus>('fushi_check', { via, url })
/** Uses the app with its API key, kept once the app accepts it. */
export const fushiAppKey = (url: string, key: string): Promise<FushiStatus> =>
  invoke<FushiStatus>('fushi_app_key', { url, key })
/** Asks a server to connect: whether it shows a PIN to finish with, or is approved there. */
export const fushiPairStart = (url: string): Promise<boolean> => invoke<boolean>('fushi_pair_start', { url })
/** Finishes with the PIN, or empty to wait for the approval. */
export const fushiPairConfirm = (pin: string): Promise<FushiStatus> =>
  invoke<FushiStatus>('fushi_pair_confirm', { pin })
export const fushiForget = (via: FushiVia, url: string): Promise<void> => invoke<void>('fushi_forget', { via, url })

/** An address the check refused (`invalid: …`), as an answer rather than a thrown error. */
const refused = (address: string, error: unknown): FushiStatus => ({
  address,
  reachable: false,
  cards: null,
  name: null,
  paired: false,
  keyNeeded: false,
  connected: false,
  fingerprint: null,
  certificateChanged: false,
  latencyMs: null,
  error: nativeError(error).message
})

/** How often Fushi is asked while its settings are on screen. */
const CHECK_EVERY_MS = 5000

/** Its status, kept fresh while `active`; null until the first answer. */
export function useFushiStatus(
  via: FushiVia,
  address: string,
  active: boolean
): { status: FushiStatus | null; refresh: () => Promise<void> } {
  const [status, setStatus] = useState<FushiStatus | null>(null)
  // The newest check is the one that counts: the address may change while one is under way.
  const newest = useRef(0)
  const refresh = useCallback(async (): Promise<void> => {
    if (!address) return
    const mine = ++newest.current
    const next = await fushiCheck(via, address).catch((error: unknown) => refused(address, error))
    if (mine === newest.current) setStatus(next)
  }, [via, address])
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
