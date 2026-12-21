/**
 * One command's row (`hotkeys[name]`): its name and what it does (ui/commands.js), its keys, its
 * controller button or combination, and whether it is on. Settings → Shortcuts & Controls lists
 * every command; the radial menu's editor sets the same bindings for the items it holds.
 */
import { useCallback, type ReactNode } from 'react'
import { Badge, Callout, SettingsRow, Switch } from '@kit'
import { useHotkeys } from '../../bridge/useHotkeys'
import type { HotkeyName } from '../../bridge/types'
import { GamepadButtonCapture } from '../../components/GamepadButtonCapture'
import { gamepadChord } from '../../vendor/shared-defaults'
import { ShortcutRecorder } from './ShortcutRecorder'
import { keyPlatformOf, refusalNote } from './accelerator'
import { useCapabilities } from '../../bridge/capabilities'
import { command } from '@ui/commands.js'
import { hotkeyConflicts } from '@ui/radial-items.js'

export function HotkeyRow({ name }: { name: HotkeyName }): ReactNode {
  const [hotkeys, setHotkeys] = useHotkeys()
  const capabilities = useCapabilities()
  const update = useCallback(
    (field: 'accelerator' | 'enabled' | 'gamepadButtons', value: string | boolean | number[]): void => {
      const binding = { ...hotkeys[name], [field]: value as never }
      // A chord supersedes the legacy single button, so never store both.
      if (field === 'gamepadButtons') delete binding.gamepadButton
      void setHotkeys(name, binding)
    },
    [hotkeys, name, setHotkeys]
  )
  const def = hotkeys[name]
  if (!def) return null
  const label = command(name)?.label ?? def.name ?? name
  const description = command(name)?.description ?? def.description
  // Another command on the same keys or buttons: one press would run both.
  const conflicts = hotkeyConflicts(hotkeys, name)
  const clashes = [...new Set([...conflicts.keys, ...conflicts.buttons])]
  // The compositor refused this key (xx-hotkey-v1): it stays shown, with the compositor's reason.
  const refused =
    def.enabled === false
      ? null
      : refusalNote(
          capabilities.input.globalShortcutReport?.failed,
          name,
          def.accelerator || '',
          keyPlatformOf(capabilities),
          capabilities.session?.compositor
        )
  return (
    <>
      <SettingsRow
        className="shortcut-row"
        label={label}
        description={description}
        controlId={`hotkey-${name}`}
        badge={clashes.length > 0 ? <Badge tone="warn">Same as {clashes.join(', ')}</Badge> : undefined}
      >
        <ShortcutRecorder
          label={label}
          value={def.accelerator || ''}
          onChange={(accelerator) => update('accelerator', accelerator)}
          refused={refused}
        />
        <GamepadButtonCapture
          chord
          value={gamepadChord(def)}
          onChange={(buttons) => update('gamepadButtons', buttons)}
          size="1"
        />
        <Switch
          id={`hotkey-${name}`}
          aria-label={`Enable ${label}`}
          checked={def.enabled === true}
          onCheckedChange={(checked) => update('enabled', checked)}
        />
      </SettingsRow>
      {refused && (
        <div className="settings-note">
          <Callout tone="danger">{refused}</Callout>
        </div>
      )}
    </>
  )
}
