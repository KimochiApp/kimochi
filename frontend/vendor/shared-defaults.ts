/**
 * ADAPTED from `src/shared/defaults.ts` in the Electron app.
 * Deltas: only Scan, Quick Shot, the controller menu and the menu's items (unbound by default) remain
 * bindable (the radial menu reaches the rest), and gamepad bindings are chords (`gamepadButtons`). Must match `default_hotkeys` and
 * `merged_hotkeys` in `src-tauri/src/settings.rs`, which is what the app actually loads.
 */
import { HotkeysSettings, HotkeyOverrides } from './shared-types'
import { COMMANDS } from '@ui/commands.js'

/** Shift+F8/F9 on Windows and Linux (Ctrl makes visual novels skip text, #16); ⌘⇧8/⌘⇧Space on macOS. */
const MAC = typeof navigator !== 'undefined' && /Mac/.test(navigator.platform)

export const DEFAULT_HOTKEYS: HotkeysSettings = {
  triggerScan: {
    name: 'Scan',
    accelerator: MAC ? 'CommandOrControl+Shift+8' : 'Shift+F8',
    description: 'Read the text on the source.',
    enabled: true,
    gamepadButtons: []
  },
  // Shift+F7, or ⌘⇧9 on macOS (⌘⇧3 to ⌘⇧6 are its screenshots): beside Scan.
  quickShot: {
    name: 'Quick Shot',
    accelerator: MAC ? 'CommandOrControl+Shift+9' : 'Shift+F7',
    description: 'Draw an area anywhere and read it.',
    enabled: true,
    gamepadButtons: []
  },
  openControllerMenu: {
    name: 'Radial menu',
    accelerator: MAC ? 'CommandOrControl+Shift+Space' : 'Shift+F9',
    description: 'Open the radial menu.',
    enabled: true,
    // LS + RS: both stick clicks, which few games use together. A placeholder until the native
    // hotkeys load: on a Steam Deck the native default is the R4 back grip (settings.rs).
    gamepadButtons: [10, 11]
  },
  // The controller menu's items, each run without the menu by its own keys or buttons: unbound.
  ...Object.fromEntries(
    COMMANDS.filter((entry) => entry.hotkey.startsWith('menu')).map((entry) => [
      entry.hotkey,
      { name: entry.label, accelerator: '', description: entry.description, enabled: true, gamepadButtons: [] }
    ])
  )
}

/** A binding's chord: `gamepadButtons` when present (even null), else the legacy single button. */
export function gamepadChord(binding: { gamepadButtons?: number[] | null; gamepadButton?: number }): number[] {
  const buttons =
    binding.gamepadButtons !== undefined
      ? (binding.gamepadButtons ?? [])
      : binding.gamepadButton !== undefined
        ? [binding.gamepadButton]
        : []
  return [...new Set(buttons)].sort((a, b) => a - b)
}

// Merge default hotkeys with custom overrides. Unknown override keys are ignored, which retires
// the bindings of actions that are no longer bindable.
export function mergeHotkeysWithOverrides(overrides: HotkeyOverrides = {}): HotkeysSettings {
  const merged: HotkeysSettings = {}

  for (const [key, defaultHotkey] of Object.entries(DEFAULT_HOTKEYS)) {
    const override = overrides[key]
    const hasChord =
      override !== undefined && (override.gamepadButtons !== undefined || override.gamepadButton !== undefined)
    merged[key] = {
      ...defaultHotkey,
      ...(override && {
        accelerator: override.accelerator ?? defaultHotkey.accelerator,
        enabled: override.enabled ?? defaultHotkey.enabled,
        gamepadButtons: hasChord ? gamepadChord(override) : defaultHotkey.gamepadButtons
      })
    }
  }

  return merged
}
