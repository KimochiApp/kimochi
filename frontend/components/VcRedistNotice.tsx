/**
 * Windows: part of Kimochi cannot run because the PC lacks a Microsoft Visual C++ Redistributable
 * (src-tauri/src/vc_runtime.rs). Says what that stops, names the one to install (a 32-bit game needs
 * x86, whatever Windows is) with Microsoft's download, and looks again once it is installed.
 */
import { useState, type ReactNode } from 'react'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import type { VcRedist } from '@ui/capabilities'
import { Callout } from '@kit'
import './vc-redist-notice.css'

export function VcRedistNotice({
  missing,
  onRecheck,
  id,
  className,
  children
}: {
  missing: VcRedist[]
  /** Looks for it again; resolves to whether it is still missing. Left out where only a restart helps. */
  onRecheck?: () => Promise<boolean>
  id?: string
  className?: string
  /** What does not work without it. */
  children: ReactNode
}): ReactNode {
  const [state, setState] = useState<'idle' | 'checking' | 'missing'>('idle')
  const recheck = (): void => {
    if (!onRecheck) return
    setState('checking')
    onRecheck().then(
      (still) => setState(still ? 'missing' : 'idle'),
      () => setState('missing')
    )
  }
  const link = 'k-link vc-redist-link'
  return (
    <Callout tone="warn" id={id} className={className}>
      <span>
        {children} Install the Microsoft Visual C++ Redistributable ({missing.map(({ arch }) => arch).join(' and ')})
        {onRecheck ? '.' : ', then restart Kimochi.'}
      </span>
      <span className="vc-redist-actions">
        {missing.map((redist) => (
          <button
            key={redist.arch}
            type="button"
            className={link}
            title={redist.url}
            onClick={() => void openUrl(redist.url).catch(() => undefined)}
          >
            Download {redist.arch}
          </button>
        ))}
        {onRecheck && (
          <button type="button" className={link} disabled={state === 'checking'} onClick={recheck}>
            {state === 'checking' ? 'Checking…' : 'Check again'}
          </button>
        )}
      </span>
      {state === 'missing' && <span role="status">Still not found. Finish the installer, then check again.</span>}
    </Callout>
  )
}
