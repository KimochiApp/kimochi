/**
 * Settings → Shortcuts & Controls: every command (ui/commands.js) by group, with its keys and
 * controller buttons; how words are looked up; the radial menu, whose items set the same bindings;
 * and the controller.
 */
import type { ReactNode } from 'react'
import { SettingsPage } from '@kit'
import { ShortcutsSections } from './ShortcutsSections'
import { GamepadSections } from './GamepadSections'
import { RadialMenuSection } from './RadialMenuSection'

export function ControlsTab(): ReactNode {
  return (
    <SettingsPage title="Shortcuts & Controls" description="Keys and controller buttons for every command.">
      <ShortcutsSections />
      <RadialMenuSection />
      <GamepadSections />
    </SettingsPage>
  )
}
