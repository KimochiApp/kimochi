import { useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { isGamingMode, useCapabilities } from '../bridge/capabilities'

/** Keep native's record of the focused Gaming Mode control window current (gamescope.rs). */
export function useGamingControls(label: string): void {
  const gaming = isGamingMode(useCapabilities())

  useEffect(() => {
    if (!gaming) return
    const renew = (): void => {
      if (!document.hasFocus() || document.visibilityState === 'hidden') return
      void invoke('panel_controller_input', { label }).catch((error: unknown) => {
        console.warn('Gaming Mode controls input heartbeat failed', error)
      })
    }
    renew()
    const timer = window.setInterval(renew, 500)
    return () => window.clearInterval(timer)
  }, [gaming, label])
}
