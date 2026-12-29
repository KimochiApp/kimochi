/**
 * Fushi's native side: whether it answers and accepts this computer (`fushi_check`), and pairing
 * with it. The token stays native. See `ui/fushi.ts` for the model.
 */
import { useCallback, useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { FushiStatus } from '@ui/fushi'
import { nativeError } from './tauri'

export const fushiCheck = (url: string): Promise<FushiStatus> => invoke<FushiStatus>('fushi_check', { url })
/** Asks Fushi to connect: whether it shows a PIN to finish with, or is approved there. */
export const fushiPairStart = (url: string): Promise<boolean> => invoke<boolean>('fushi_pair_start', { url })
/** Finishes with the PIN, or empty to wait for the approval. */
export const fushiPairConfirm = (pin: string): Promise<FushiStatus> =>
  invoke<FushiStatus>('fushi_pair_confirm', { pin })
export const fushiForget = (url: string): Promise<void> => invoke<void>('fushi_forget', { url })

/** An address the check refused (`invalid: …`), as an answer rather than a thrown error. */
const refused = (address: string, error: unknown): FushiStatus => ({
  address,
  reachable: false,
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
