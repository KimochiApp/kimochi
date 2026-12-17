import type { ReactNode } from 'react'
import { SettingsRow, Switch } from '@kit'
import { isGamingMode, useCapabilities } from '../../bridge/capabilities'
import { useSetting } from '../../bridge/useSetting'

/**
 * Look up on hover (`overlayHoverLookup`): resting the pointer on a word on the overlay looks it
 * up with no key held. Lookups only: the words keep letting clicks through to the game unless the
 * lookup key is held, so nothing here takes the mouse from it. Native decides when the pointer
 * rests rather than passes by (`state::HoverIntent`); the pop-up closes once the pointer leaves
 * the line, the pop-up and the gap between them (ui/overlay.js `checkPopupLeave`). On Linux
 * Wayland, offered interactively where a Shift/pointer feed exists (`shiftGate`: KDE Plasma,
 * GNOME Shell with extension, Hyprland), shown locked on where hover is the automatic fallback
 * (`lookupOnHover`: KDE without Legacy X11 App Support, niri, Hyprland before first Shift when Kimochi could not bind Shift itself), and
 * hidden elsewhere and in Gaming Mode. On Settings → Shortcuts & Controls and Settings → Overlay.
 */
export function HoverLookupRow(): ReactNode {
  const capabilities = useCapabilities()
  const [hover, setHover] = useSetting<boolean>('overlayHoverLookup', false)
  // Gaming Mode has no pointer to rest; the controller reads words there.
  if (isGamingMode(capabilities)) return null
  const wayland = capabilities.os === 'linux' && capabilities.session?.backend === 'wayland'
  const forced = wayland && capabilities.overlay.lookupOnHover === true
  if (wayland && !forced && capabilities.overlay.shiftGate !== true) return null
  return (
    <SettingsRow
      label="Look up on hover"
      controlId="overlay-hover-lookup"
      disabled={forced}
      description={
        forced
          ? 'Always on here: this desktop doesn’t report Shift to the overlay, so hovering a word looks it up without a key.'
          : 'Rest the pointer on a word to look it up, no key needed.'
      }
    >
      <Switch
        id="overlay-hover-lookup"
        checked={forced || hover}
        disabled={forced}
        onCheckedChange={(checked) => void setHover(checked)}
      />
    </SettingsRow>
  )
}
