/**
 * Settings → Shortcuts & Controls, first half: every command (ui/commands.js) in its group, with
 * its keys and controller buttons, then how words are looked up.
 */
import type { ReactNode } from 'react'
import { Badge, Callout, SettingsRow, SettingsSection } from '@kit'
import { useHotkeys } from '../../bridge/useHotkeys'
import { useSetting } from '../../bridge/useSetting'
import { clickThroughLocked } from '@ui/settings'
import { showSettingsTab } from './showSettingsTab'
import type { HotkeyName } from '../../bridge/types'
import { formatAccelerator, isMouseAccelerator, keyPlatformOf } from './accelerator'
import { useCapabilities } from '../../bridge/capabilities'
import { HotkeyRow } from './HotkeyRow'
import { NiriShortcutsSection } from './NiriShortcutsSection'
import { HoverLookupRow } from './HoverLookupRow'
import { LookupButtonRow } from './GamepadSections'
import { COMMAND_GROUPS, commandLabel, commandsIn } from '@ui/commands.js'
import type { GamepadSettings } from '../../vendor/shared-types'
import { LookupKeyRecorder } from './LookupKeyRecorder'
import {
  effectiveLookupKey,
  isLookupButton,
  lookupKeyWord,
  lookupModifier,
  type LookupButtonSupport
} from '@ui/lookup-key'

/** Where the lookup key's click goes, when it is a mouse button (`keys.lookupButtons`). */
const BUTTON_NOTES: Partial<Record<LookupButtonSupport, ReactNode>> = {
  needsAccessibility: (
    <>
      Its click also reaches the game. Allow Accessibility in{' '}
      <button type="button" className="k-link" onClick={() => showSettingsTab('sources')}>
        Sources
      </button>{' '}
      to keep clicks on the overlay&rsquo;s text from the game.
    </>
  ),
  passthrough: 'On Linux its click also reaches the game, so pick a button the game doesn’t use.'
}

/**
 * The key held to look up through the overlay (`overlayLookupKey`): a modifier, or a mouse button
 * (middle, back, forward; #204) where native can read one (`keys.lookupButtons`). With
 * click-through on, words let clicks through to the game until it is held (native's lookup gate,
 * main.rs); off, they take the mouse anyway and the key does nothing, so the row fades and points
 * at the switch. On Wayland only KDE Plasma's source reads every modifier (Hyprland relays Shift
 * alone), so elsewhere there is no row.
 */
function LookupKeyRow(): ReactNode {
  const capabilities = useCapabilities()
  const mac = capabilities.os === 'macos'
  const support = capabilities.keys.lookupButtons ?? 'unsupported'
  const [stored, setKey] = useSetting<string>('overlayLookupKey', 'shift')
  const [storedClickThrough] = useSetting<boolean>('overlayClickThrough', true)
  const [overlayStyle] = useSetting<unknown>('overlayStyle', null)
  // Text drawn Transparent always lets clicks through (`clickThroughLocked`).
  const clickThrough = storedClickThrough !== false || clickThroughLocked(overlayStyle, 'words')
  const [hover] = useSetting<boolean>('overlayHoverLookup', false)
  const [hotkeys] = useHotkeys()
  // Wayland: only where the pointer poll reads every modifier (KDE Plasma, through XWayland).
  if (
    capabilities.os === 'linux' &&
    capabilities.session?.backend === 'wayland' &&
    capabilities.overlay.shiftSource !== 'xwayland'
  )
    return null
  const key = effectiveLookupKey(stored, support)
  const button = isLookupButton(key)
  // A shortcut on the same button does not fire while it is the lookup key (native reads the
  // lookup key first).
  const shared = button
    ? Object.values(hotkeys)
        .filter((hotkey) => hotkey.enabled !== false && hotkey.accelerator?.toLowerCase() === key.toLowerCase())
        .map((hotkey) => hotkey.name)
    : []
  const note = button ? BUTTON_NOTES[support] : undefined
  return (
    <>
      <SettingsRow
        label="Lookup key"
        disabled={!clickThrough}
        badge={shared.length > 0 ? <Badge tone="warn">Same as {shared.join(', ')}</Badge> : undefined}
        description={
          clickThrough ? (
            hover ? (
              'Hold to click text on the overlay, or to look a word up at once.'
            ) : (
              `Hold to look up words on the overlay. A key${support === 'unsupported' ? '' : ' or a mouse button'}.`
            )
          ) : (
            <>
              Not needed while{' '}
              <button type="button" className="k-link" onClick={() => showSettingsTab('overlay')}>
                Click through text to the game
              </button>{' '}
              is off.
            </>
          )
        }
      >
        <LookupKeyRecorder
          value={key}
          onChange={(next) => void setKey(next)}
          mac={mac}
          support={support}
          disabled={!clickThrough}
        />
      </SettingsRow>
      {clickThrough && shared.length > 0 && (
        <div className="settings-note">
          <Callout tone="warn">
            {shared.join(', ')} {shared.length === 1 ? 'is' : 'are'} set to the same button and won&rsquo;t run while
            it&rsquo;s the lookup key.
          </Callout>
        </div>
      )}
      {clickThrough && note && (
        <div className="settings-note">
          <Callout tone="neutral">{note}</Callout>
        </div>
      )}
      {clickThrough && lookupModifier(key) !== 'shift' && (
        <div className="settings-note">
          <Callout tone="warn">
            Your dictionary looks words up with Shift by default. Set its lookup key to {lookupKeyWord(key, mac)} as
            well, in its own settings.
          </Callout>
        </div>
      )}
    </>
  )
}

export function ShortcutsSections(): ReactNode {
  const [hotkeys, , hotkeyFailures] = useHotkeys()
  const capabilities = useCapabilities()
  const keyPlatform = keyPlatformOf(capabilities)
  const [gamepad] = useSetting<GamepadSettings>('gamepadSettings', { enabled: true })

  return (
    <>
      {capabilities.os === 'linux' && capabilities.input.globalShortcutRemediation && (
        <Callout tone="warn" className="settings-page-callout">
          {capabilities.input.globalShortcutRemediation}
        </Callout>
      )}
      {hotkeyFailures.length > 0 && (
        <Callout tone="danger" className="settings-page-callout">
          {hotkeyFailures.length === 1 ? 'This shortcut' : 'These shortcuts'} could not be registered, usually because
          another application already owns the combination:{' '}
          {hotkeyFailures
            .map((failure) => {
              const name = commandLabel(failure.name, failure.name)
              // A mouse button fails for its own reason (no hook here, or no Accessibility).
              return isMouseAccelerator(failure.accelerator ?? '')
                ? `${name} (${formatAccelerator(failure.accelerator, keyPlatform)}: ${failure.error})`
                : `${name} (${formatAccelerator(failure.accelerator, keyPlatform)})`
            })
            .join(', ')}
        </Callout>
      )}
      {/* Every command, by what it does; each works anywhere, in the radial menu or not. */}
      {COMMAND_GROUPS.map((group) => {
        const names = commandsIn(group.id)
          .map((entry) => entry.hotkey as HotkeyName)
          .filter((name) => hotkeys[name])
        if (names.length === 0) return null
        return (
          <SettingsSection key={group.id} title={group.title}>
            {names.map((name) => (
              <HotkeyRow key={name} name={name} />
            ))}
          </SettingsSection>
        )
      })}
      <SettingsSection title="Look up">
        <LookupKeyRow />
        <HoverLookupRow />
        <LookupButtonRow disabled={!gamepad.enabled} />
      </SettingsSection>
      <NiriShortcutsSection />
    </>
  )
}
