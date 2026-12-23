/**
 * Hachidori's local port cannot be bound this session (loopback.rs, `hachidori_origin`): another
 * program holds it, or Windows reserved it at boot. Its dictionaries live in that port's origin,
 * so Hachidori does not start. This says why, and offers to move it to a new port
 * (`hachidori_origin_move`), which restarts Kimochi; Hachidori then downloads its dictionaries
 * again in its setup.
 */
import { useState, type ReactNode } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Button, Callout, ConfirmDialog } from '@kit'
import { nativeError } from '../../bridge/tauri'
import type { HachidoriOrigin } from '../../bridge/hachidoriOrigin'

export function HachidoriPortNotice({ origin }: { origin: HachidoriOrigin }): ReactNode {
  const [confirming, setConfirming] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  if (origin.session !== 'unavailable') return null
  const move = (): void => {
    setBusy(true)
    setError(null)
    invoke('hachidori_origin_move').catch((caught) => {
      setBusy(false)
      setConfirming(false)
      setError(`Couldn’t move Hachidori: ${nativeError(caught).message}`)
    })
  }
  return (
    <>
      <Callout tone="warn" className="hachidori-port-notice">
        <span>
          Hachidori can’t start. {origin.reason ?? 'Its local port can’t be used'}. Restart the computer or, if that
          doesn’t help, move Hachidori to a new port.
        </span>
        <div>
          <Button size="sm" onClick={() => setConfirming(true)} disabled={busy}>
            Move to a new port…
          </Button>
        </div>
      </Callout>
      {error && <Callout tone="danger">{error}</Callout>}
      <ConfirmDialog
        open={confirming}
        onOpenChange={(next) => {
          if (!busy) setConfirming(next)
        }}
        title="Move Hachidori to a new port?"
        description="Its dictionaries don’t move with it: run its setup again to download them. Its settings are kept. Kimochi restarts."
        confirmLabel="Move and restart"
        busy={busy}
        onConfirm={move}
      />
    </>
  )
}
