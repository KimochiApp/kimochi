/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS shared by the overlay and Settings. */
/**
 * Every command a reader can bind: its name, the group Settings → Shortcuts & Controls lists it
 * under, and a short line on what it does. One binding each (`hotkeys.<hotkey>`: keys and a
 * controller button or combination), whether it is set from the list or from the radial menu's
 * editor, which shows the same binding for the items it holds (ui/radial-items.js).
 *
 * Native registers and dispatches them (`HOTKEY_ACTIONS` in src-tauri/src/actions.rs) and keeps
 * its own copy of the names for the system's shortcut lists; the names here are the ones shown.
 */

/** The groups, in the order the page lists them. */
export const COMMAND_GROUPS = [
  { id: 'scan', title: 'Scan' },
  { id: 'read', title: 'Read' },
  { id: 'pause', title: 'Pause' },
  { id: 'open', title: 'Open' }
]

/**
 * Every bindable command, in the order the page lists them within each group.
 *
 * @type {readonly {hotkey: string, label: string, group: 'scan'|'read'|'pause'|'open', description: string}[]}
 */
export const COMMANDS = [
  { hotkey: 'triggerScan', label: 'Scan', group: 'scan', description: 'Read the text on the source.' },
  { hotkey: 'quickShot', label: 'Quick Shot', group: 'scan', description: 'Draw an area anywhere and read it.' },
  {
    hotkey: 'menuScan',
    label: 'Scan & read along',
    group: 'scan',
    description: 'Scan, then step through the new text.'
  },
  { hotkey: 'menuAutoOcr', label: 'Auto OCR', group: 'scan', description: 'Turn automatic scanning on or off.' },
  {
    hotkey: 'menuReadAlong',
    label: 'Read along',
    group: 'read',
    description: 'Step through the text word by word.'
  },
  { hotkey: 'menuRecentText', label: 'Recent text', group: 'read', description: 'Read lines from earlier again.' },
  { hotkey: 'menuTextHooker', label: 'Text Hooker', group: 'read', description: 'The hooked text and its card.' },
  {
    hotkey: 'menuPause',
    label: 'Pause game',
    group: 'pause',
    description: 'Pause the game in front, or resume it.'
  },
  { hotkey: 'menuPauseScan', label: 'Pause & scan', group: 'pause', description: 'Pause the game, then scan it.' },
  {
    hotkey: 'menuPauseReadAlong',
    label: 'Pause & read along',
    group: 'pause',
    description: 'Pause the game, then read along.'
  },
  { hotkey: 'openControllerMenu', label: 'Radial menu', group: 'open', description: 'Open the radial menu.' },
  { hotkey: 'menuKimochi', label: 'Kimochi', group: 'open', description: "Open Kimochi's window." },
  {
    hotkey: 'menuSettings',
    label: 'Settings',
    group: 'open',
    description: 'Open Settings, at OCR with an OCR source.'
  }
]

/** A command by its hotkey name, or undefined. */
export function command(hotkey) {
  return COMMANDS.find((entry) => entry.hotkey === hotkey)
}

/** A group's commands, in order. */
export function commandsIn(group) {
  return COMMANDS.filter((entry) => entry.group === group)
}

/** A command's name for a hotkey, falling back to `fallback` (native's) or the hotkey itself. */
export function commandLabel(hotkey, fallback) {
  return command(hotkey)?.label ?? fallback ?? hotkey
}

export default { COMMAND_GROUPS, COMMANDS, command, commandsIn, commandLabel }
