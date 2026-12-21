/**
 * Tauri accelerator strings (`CommandOrControl+Shift+8`) as key caps, and key events back into
 * accelerators. Pure functions so `scripts/accelerator.test.mjs` can exercise them.
 *
 * A mouse button is stored as an accelerator of its own (`MouseMiddle`, `MouseBack`,
 * `MouseForward`, always alone); native catches it with an input hook (`mouse_buttons.rs`).
 */

export type KeyPlatform = 'mac' | 'windows' | 'linux'

/** The parts of `PlatformCapabilities` key handling reads; structural so this module stays pure. */
export interface KeyCapabilities {
  os: 'macos' | 'windows' | 'linux'
  keys: { primaryModifier: 'meta' | 'ctrl' }
}

/**
 * Platform for key labels and recording, from the platform capabilities: macOS gets ⌘ ⇧ ⌥ ⌃
 * symbols, Windows Ctrl / Shift / Alt / Win and Linux Ctrl / Shift / Alt / Super words.
 */
export function keyPlatformOf(capabilities: Pick<KeyCapabilities, 'os'>): KeyPlatform {
  return capabilities.os === 'macos' ? 'mac' : capabilities.os === 'windows' ? 'windows' : 'linux'
}

/**
 * True when only the platform's primary modifier is held: ⌘ on macOS (Ctrl does not count), Ctrl
 * elsewhere. App shortcuts such as ⌘1 / Ctrl+1 use it.
 */
export function isPrimaryModifier(
  event: Pick<KeyComboEvent, 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>,
  capabilities: KeyCapabilities
): boolean {
  if (event.altKey || event.shiftKey) return false
  return capabilities.keys.primaryModifier === 'meta'
    ? event.metaKey && !event.ctrlKey
    : event.ctrlKey && !event.metaKey
}

type Modifier = 'control' | 'alt' | 'shift' | 'command' | 'commandOrControl' | 'altGr'

const MODIFIER_TOKENS: Record<string, Modifier> = {
  commandorcontrol: 'commandOrControl',
  cmdorctrl: 'commandOrControl',
  command: 'command',
  cmd: 'command',
  super: 'command',
  meta: 'command',
  control: 'control',
  ctrl: 'control',
  alt: 'alt',
  option: 'alt',
  altgr: 'altGr',
  shift: 'shift'
}

const MODIFIER_LABELS: Record<KeyPlatform, Record<Modifier, string>> = {
  mac: { control: '⌃', alt: '⌥', shift: '⇧', command: '⌘', commandOrControl: '⌘', altGr: '⌥' },
  windows: { control: 'Ctrl', alt: 'Alt', shift: 'Shift', command: 'Win', commandOrControl: 'Ctrl', altGr: 'AltGr' },
  linux: { control: 'Ctrl', alt: 'Alt', shift: 'Shift', command: 'Super', commandOrControl: 'Ctrl', altGr: 'AltGr' }
}

/** Display order: macOS's ⌃⌥⇧⌘; elsewhere Ctrl, Win/Super, Alt, Shift. */
const WORD_ORDER: Modifier[] = ['commandOrControl', 'control', 'command', 'alt', 'altGr', 'shift']
const MODIFIER_ORDER: Record<KeyPlatform, Modifier[]> = {
  mac: ['control', 'alt', 'altGr', 'shift', 'command', 'commandOrControl'],
  windows: WORD_ORDER,
  linux: WORD_ORDER
}

const KEY_LABELS: Record<string, { mac: string; other: string }> = {
  up: { mac: '↑', other: '↑' },
  arrowup: { mac: '↑', other: '↑' },
  down: { mac: '↓', other: '↓' },
  arrowdown: { mac: '↓', other: '↓' },
  left: { mac: '←', other: '←' },
  arrowleft: { mac: '←', other: '←' },
  right: { mac: '→', other: '→' },
  arrowright: { mac: '→', other: '→' },
  space: { mac: 'Space', other: 'Space' },
  enter: { mac: '↩', other: 'Enter' },
  return: { mac: '↩', other: 'Enter' },
  tab: { mac: '⇥', other: 'Tab' },
  backspace: { mac: '⌫', other: 'Backspace' },
  delete: { mac: '⌦', other: 'Del' },
  escape: { mac: 'Esc', other: 'Esc' },
  esc: { mac: 'Esc', other: 'Esc' },
  insert: { mac: 'Ins', other: 'Ins' },
  home: { mac: 'Home', other: 'Home' },
  end: { mac: 'End', other: 'End' },
  pageup: { mac: 'PgUp', other: 'PgUp' },
  pagedown: { mac: 'PgDn', other: 'PgDn' },
  pause: { mac: 'Pause', other: 'Pause' },
  scrolllock: { mac: 'ScrLk', other: 'ScrLk' },
  plus: { mac: '+', other: '+' },
  // Recorded only where the compositor decides which keys it takes (`keys.anyKey`).
  numpadsubtract: { mac: 'Num −', other: 'Num −' },
  numpadmultiply: { mac: 'Num ×', other: 'Num ×' },
  numpaddivide: { mac: 'Num ÷', other: 'Num ÷' },
  numpaddecimal: { mac: 'Num .', other: 'Num .' },
  numpadenter: { mac: 'Num Enter', other: 'Num Enter' },
  printscreen: { mac: 'PrtSc', other: 'PrtSc' },
  contextmenu: { mac: 'Menu', other: 'Menu' },
  numlock: { mac: 'NumLk', other: 'NumLk' },
  mediaplaypause: { mac: 'Play/Pause', other: 'Play/Pause' },
  mediaplay: { mac: 'Play', other: 'Play' },
  mediapause: { mac: 'Media Pause', other: 'Media Pause' },
  mediastop: { mac: 'Stop', other: 'Stop' },
  mediatracknext: { mac: 'Next Track', other: 'Next Track' },
  mediatrackprevious: { mac: 'Previous Track', other: 'Previous Track' },
  mediarecord: { mac: 'Record', other: 'Record' },
  mediarewind: { mac: 'Rewind', other: 'Rewind' },
  mediafastforward: { mac: 'Fast Forward', other: 'Fast Forward' },
  audiovolumemute: { mac: 'Mute', other: 'Mute' },
  audiovolumedown: { mac: 'Volume Down', other: 'Volume Down' },
  audiovolumeup: { mac: 'Volume Up', other: 'Volume Up' },
  browserhome: { mac: 'Browser Home', other: 'Browser Home' },
  browserback: { mac: 'Browser Back', other: 'Browser Back' },
  browserforward: { mac: 'Browser Forward', other: 'Browser Forward' },
  browserrefresh: { mac: 'Refresh', other: 'Refresh' },
  browserstop: { mac: 'Browser Stop', other: 'Browser Stop' },
  browsersearch: { mac: 'Search', other: 'Search' },
  browserfavorites: { mac: 'Favorites', other: 'Favorites' },
  launchmail: { mac: 'Mail', other: 'Mail' },
  eject: { mac: 'Eject', other: 'Eject' },
  mousemiddle: { mac: 'Middle Click', other: 'Middle Click' },
  mouseback: { mac: 'Mouse Back', other: 'Mouse Back' },
  mouseforward: { mac: 'Mouse Forward', other: 'Mouse Forward' }
}

/** Split an accelerator into tokens; an empty token (from `++` or a trailing `+`) is the plus key. */
function tokens(accelerator: string): string[] {
  const parts = accelerator.split('+').map((part) => part.trim())
  const out: string[] = []
  for (let i = 0; i < parts.length; i++) {
    if (parts[i] !== '') out.push(parts[i])
    else if (i > 0 && parts[i - 1] !== '') {
      out.push('Plus')
      i++ // `A++` splits as ['A', '', ''] — one plus key.
    }
  }
  return out
}

function keyLabel(token: string, platform: KeyPlatform): string {
  const lower = token.toLowerCase()
  const known = KEY_LABELS[lower]
  if (known) return known[platform === 'mac' ? 'mac' : 'other']
  const letter = /^key([a-z])$/i.exec(token)
  if (letter) return letter[1].toUpperCase()
  const digit = /^(?:digit|num|numpad)(\d)$/i.exec(token)
  if (digit) return digit[1]
  if (/^f\d{1,2}$/i.test(token)) return token.toUpperCase()
  if (token.length === 1) return token.toUpperCase()
  return token
}

/** The key caps for an accelerator, modifiers first, e.g. ['⇧', '⌘', '8'] on macOS. */
export function acceleratorCaps(accelerator: string, platform: KeyPlatform): string[] {
  const modifiers = new Set<Modifier>()
  const keys: string[] = []
  for (const token of tokens(accelerator)) {
    const modifier = MODIFIER_TOKENS[token.toLowerCase()]
    if (modifier) modifiers.add(modifier)
    else keys.push(keyLabel(token, platform))
  }
  const labels = MODIFIER_ORDER[platform]
    .filter((modifier) => modifiers.has(modifier))
    .map((modifier) => MODIFIER_LABELS[platform][modifier])
  return [...new Set(labels), ...keys]
}

/** A readable one-line form (`⇧⌘8` on macOS, `Ctrl+Shift+8` elsewhere) for text and labels. */
export function formatAccelerator(accelerator: string, platform: KeyPlatform): string {
  return acceleratorCaps(accelerator, platform).join(platform === 'mac' ? '' : '+')
}

export interface KeyComboEvent {
  key: string
  code: string
  metaKey: boolean
  ctrlKey: boolean
  altKey: boolean
  shiftKey: boolean
}

const PUNCTUATION_CODES: Record<string, string> = {
  Minus: '-',
  Equal: '=',
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Semicolon: ';',
  Quote: "'",
  Comma: ',',
  Period: '.',
  Slash: '/',
  Backquote: '`'
}

const NAMED_CODES: Record<string, string> = {
  Space: 'Space',
  Enter: 'Enter',
  NumpadEnter: 'Enter',
  Tab: 'Tab',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
  Home: 'Home',
  End: 'End',
  PageUp: 'PageUp',
  PageDown: 'PageDown',
  Insert: 'Insert',
  Pause: 'Pause',
  ScrollLock: 'ScrollLock',
  NumpadAdd: 'Plus',
  ...PUNCTUATION_CODES
}

/**
 * Where the compositor decides (`keys.anyKey`): the keypad's other keys as themselves (elsewhere
 * its Enter is Enter), and keys most keyboards have that the stricter rules leave out.
 */
const ANY_KEY_CODES: Record<string, string> = {
  NumpadSubtract: 'NumpadSubtract',
  NumpadMultiply: 'NumpadMultiply',
  NumpadDivide: 'NumpadDivide',
  NumpadDecimal: 'NumpadDecimal',
  NumpadEnter: 'NumpadEnter',
  PrintScreen: 'PrintScreen',
  ContextMenu: 'ContextMenu',
  NumLock: 'NumLock'
}

/**
 * Keys named by their `KeyboardEvent.key` where the compositor decides: what the key types under
 * the user's layout, so a media Pause key (XF86AudioPause, `MediaPause`) is told from Pause
 * whatever its physical code. Native names each one's keysym (`xx_hotkey.rs` `keysym`).
 */
const ANY_KEY_NAMES = new Set([
  'Pause',
  'ScrollLock',
  'Insert',
  'PrintScreen',
  'ContextMenu',
  'NumLock',
  'Help',
  'MediaPlayPause',
  'MediaPlay',
  'MediaPause',
  'MediaStop',
  'MediaTrackNext',
  'MediaTrackPrevious',
  'MediaRecord',
  'MediaRewind',
  'MediaFastForward',
  'AudioVolumeMute',
  'AudioVolumeDown',
  'AudioVolumeUp',
  'BrowserHome',
  'BrowserBack',
  'BrowserForward',
  'BrowserRefresh',
  'BrowserStop',
  'BrowserSearch',
  'BrowserFavorites',
  'LaunchMail',
  'Eject'
])

const MODIFIER_KEYS = new Set(['Meta', 'Control', 'Alt', 'Shift', 'AltGraph', 'OS', 'Hyper', 'Super', 'CapsLock', 'Fn'])

/** True while only modifiers are held (keep recording and wait for the actual key). */
export function isModifierOnly(event: Pick<KeyComboEvent, 'key'>): boolean {
  return MODIFIER_KEYS.has(event.key)
}

/** The accelerator key token for a physical key, or null when it cannot be a shortcut key. */
function keyToken(event: KeyComboEvent, anyKey: boolean): string | null {
  const { code, key } = event
  const letter = /^Key([A-Z])$/.exec(code)
  if (letter) return letter[1]
  const digit = /^Digit(\d)$/.exec(code)
  if (digit) return digit[1]
  const numpad = /^Numpad(\d)$/.exec(code)
  if (numpad) return `Num${numpad[1]}`
  if (/^F([1-9]|1\d|2[0-4])$/.test(code)) return code
  if (anyKey && ANY_KEY_CODES[code]) return ANY_KEY_CODES[code]
  if (NAMED_CODES[code]) return NAMED_CODES[code]
  // A key whose physical code says nothing (a media key's is often missing), by what it types
  // under the user's layout: a media Pause key is `MediaPause`. The physical code wins where it
  // has one, so Ctrl+Pause (which types Break, `Cancel`) stays Pause.
  if (anyKey && (ANY_KEY_NAMES.has(key) || /^F([1-9]|[12]\d|3[0-5])$/.test(key))) return key
  // No usable code (synthetic events): fall back to the key value.
  if (/^[a-z]$/i.test(key)) return key.toUpperCase()
  if (/^\d$/.test(key)) return key
  if (/^F([1-9]|1\d|2[0-4])$/.test(key)) return key
  return null
}

/**
 * Keys that type nothing and that apps and games rarely use, so they can be a shortcut on their
 * own (or with Shift): the function keys, Insert, Pause and Scroll Lock. Games often leave these
 * free, and a chord with Ctrl makes many visual novels skip text while Ctrl is held.
 */
function standsAlone(key: string): boolean {
  return /^F\d+$/.test(key) || key === 'Insert' || key === 'Pause' || key === 'ScrollLock'
}

/** How a key press is recorded. */
export interface RecordOptions {
  /**
   * The compositor decides which keys it takes (`keys.anyKey`, xx-hotkey-v1 on Wayland): any key
   * Kimochi can name is recorded, with or without modifiers, and one the compositor refuses shows
   * its reason in Settings. Elsewhere only keys every backend can bind (`standsAlone`).
   */
  anyKey?: boolean
}

/**
 * The Tauri accelerator for a key press, or null when it is not a usable global shortcut: the key
 * must stand alone (`standsAlone`), or come with Command / Control / Alt (Shift alone would
 * swallow typing), unless the compositor decides (`anyKey`). ⌘ on macOS and Ctrl elsewhere become
 * `CommandOrControl`.
 */
export function acceleratorFromEvent(
  event: KeyComboEvent,
  platform: KeyPlatform,
  { anyKey = false }: RecordOptions = {}
): string | null {
  if (isModifierOnly(event)) return null
  const key = keyToken(event, anyKey)
  if (!key) return null
  // global-hotkey's macOS backend has no native key code for either key,
  // even with modifiers. Do not record a shortcut it cannot register.
  if (platform === 'mac' && (key === 'Pause' || key === 'ScrollLock')) return null
  const parts: string[] = []
  if (platform === 'mac') {
    if (event.metaKey) parts.push('CommandOrControl')
    if (event.ctrlKey) parts.push('Control')
  } else {
    if (event.ctrlKey) parts.push('CommandOrControl')
    if (event.metaKey) parts.push('Super')
  }
  if (event.altKey) parts.push('Alt')
  const hasModifier = parts.length > 0
  if (event.shiftKey) parts.push('Shift')
  if (!hasModifier && !anyKey && !standsAlone(key)) return null
  return [...parts, key].join('+')
}

/** `MouseEvent.button` for the buttons that can be a shortcut. Never left (0) or right (2). */
const MOUSE_BUTTONS: Record<number, string> = { 1: 'MouseMiddle', 3: 'MouseBack', 4: 'MouseForward' }

/** Whether an accelerator names a mouse button rather than a key. */
export function isMouseAccelerator(accelerator: string): boolean {
  const lower = accelerator.trim().toLowerCase()
  return Object.values(MOUSE_BUTTONS).some((name) => name.toLowerCase() === lower)
}

/**
 * The accelerator for a mouse button press (`MouseEvent.button`), or null for left, right and
 * anything else. Modifiers are ignored: a mouse button is always a shortcut on its own.
 */
export function mouseButtonAccelerator(button: number): string | null {
  return MOUSE_BUTTONS[button] ?? null
}

/** Caps for the modifiers currently held, shown live while recording. */
export function heldModifierCaps(event: Omit<KeyComboEvent, 'key' | 'code'>, platform: KeyPlatform): string[] {
  const parts: string[] = []
  if (platform === 'mac') {
    if (event.metaKey) parts.push('CommandOrControl')
    if (event.ctrlKey) parts.push('Control')
  } else {
    if (event.ctrlKey) parts.push('CommandOrControl')
    if (event.metaKey) parts.push('Super')
  }
  if (event.altKey) parts.push('Alt')
  if (event.shiftKey) parts.push('Shift')
  return parts.length ? acceleratorCaps(parts.join('+'), platform) : []
}

/** What `refusalNote` reads of a shortcut that isn't bound (`globalShortcutReport.failed`). */
export interface ShortcutRefusal {
  name: string
  accelerator?: string | null
  compositor?: boolean
  reason?: 'denied' | 'revoked' | 'unnamed'
  message?: string
}

/**
 * Why the compositor refused `accelerator` for the shortcut `name`, as a sentence for Settings to
 * show beside it, or null when it didn't (or refused another key since changed). `desktop` names
 * the compositor ("niri", "Hyprland"); its own message is shown as it gave it.
 */
export function refusalNote(
  failed: readonly ShortcutRefusal[] | null | undefined,
  name: string,
  accelerator: string,
  platform: KeyPlatform,
  desktop?: string | null
): string | null {
  const refusal = failed?.find((f) => f.compositor && f.name === name && f.accelerator === accelerator)
  if (!refusal || !accelerator) return null
  const keys = formatAccelerator(accelerator, platform)
  // A compositor's own name keeps its case ("niri"); only the fallback starts a sentence capitalised.
  const who = desktop?.trim() || 'your desktop'
  const Who = desktop?.trim() || 'Your desktop'
  const message = (refusal.message ?? '').trim().replace(/[.!]$/, '')
  const said = message ? `: ${message}.` : '.'
  switch (refusal.reason) {
    case 'unnamed':
      return `Kimochi can't pass ${keys} to ${who}. Choose another key.`
    case 'revoked':
      return `${Who} took ${keys} back${said} Choose another key.`
    default:
      return `${Who} didn't allow ${keys}${said} Choose another key.`
  }
}
