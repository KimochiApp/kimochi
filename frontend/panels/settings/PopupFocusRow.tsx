/**
 * Settings → Overlay → "Stop pop-up scrolling from advancing the game" (`popupTakesFocus`, Windows):
 * a game that reads the mouse itself (raw input, DirectInput) hears the wheel and clicks on a
 * dictionary pop-up for as long as it is in front, so the pop-up takes focus while the pointer is
 * on it. Opt-in, because some games react to losing focus.
 */
import type { ReactNode } from 'react'
import { SettingsRow, Switch } from '@kit'
import { useCapabilities } from '../../bridge/capabilities'
import { useSetting } from '../../bridge/useSetting'

export function PopupFocusRow(): ReactNode {
  const { os } = useCapabilities()
  const [enabled, setEnabled] = useSetting<boolean>('popupTakesFocus', false)
  if (os !== 'windows') return null
  return (
    <SettingsRow
      label="Stop pop-up scrolling from advancing the game"
      controlId="popup-takes-focus"
      description="For games that still advance when you scroll or click in a dictionary pop-up. The pop-up takes focus while the pointer is on it, so some games may pause, mute or minimize."
    >
      <Switch id="popup-takes-focus" checked={enabled} onCheckedChange={(checked) => void setEnabled(checked)} />
    </SettingsRow>
  )
}
