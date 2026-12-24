import type { OcrGroup } from './ocr-result.js'
/**
 * The settings schema, shared by the overlay and the React panels.
 *
 * Keys and defaults are those of the Electron app's electron-store schema
 * (src/main/settings.ts, plus the keys that are only ever written through
 * useSetting: overlayOpacity, liveOverlayEnabled, textOverlayGrouping,
 * serverSettings, yomitanSettings). Defaults live here, in one place, so the
 * overlay and the panels cannot drift apart — import this rather than
 * re-declaring a default anywhere else.
 *
 * Transport is deliberately not in this file: native owns the store, and each
 * window reaches it through its own client.
 */

import { DEFAULT_AUTO_OCR_SETTINGS, migrateAutoScanSettings, type AutoScanSettings } from './autoscan.js'
import { DEFAULT_GROUPING, type GroupingSettings } from './annotations.js'
import { DEFAULT_LANGUAGE, LANGUAGE_CODES, languageOf } from './languages.js'
import { HACHIDORI_READS } from './hachidori-languages.js'

export type ServerMode = 'cloud' | 'local'
/** Backends available to both manual and automatic scanning. */
export const OCR_MODE_KEYS = [
  'googlelens',
  'cloud',
  'meikiocr',
  'mangaocr',
  'ppocr',
  'screenai',
  'vocr',
  'livetext',
  'oneocr'
] as const
export type OcrMode = (typeof OCR_MODE_KEYS)[number]
/** Window appearance. `system` follows the OS light/dark setting. */
export const APPEARANCES = ['system', 'light', 'dark'] as const
export type Appearance = (typeof APPEARANCES)[number]

/**
 * How the overlay's text cards look (the card a hovered word turns into, and the grouped
 * overlay's regions): `app` takes Kimochi's own appearance, `light` and `dark` are fixed,
 * `blend` takes the colours of the source behind each word or region, and `transparent` draws
 * nothing at all (no highlight, no card, no text, even with the lookup key held): the words are
 * still there to point at, so only the dictionary pop-up ever shows.
 */
export type OverlayCardAppearance = 'app' | 'light' | 'dark' | 'blend' | 'transparent'

/** Every `OverlayCardAppearance`, in the order Settings and Gaming Mode offer them. */
export const OVERLAY_CARD_APPEARANCES: readonly OverlayCardAppearance[] = [
  'app',
  'light',
  'dark',
  'blend',
  'transparent'
]

/** An appearance as the overlay draws it: Kimochi's own resolved to light or dark. */
export type ResolvedCardAppearance = Exclude<OverlayCardAppearance, 'app'>

const isCardAppearance = (value: unknown): value is OverlayCardAppearance =>
  (OVERLAY_CARD_APPEARANCES as readonly unknown[]).includes(value)

/** Settings → Overlay → Overlay appearance (ui/overlay-text.css draws it). */
export interface OverlayStyleSettings {
  /** The highlight over text that can be hovered: its tint and outline, as `#rrggbb`. */
  color: string
  /** The cards' appearance; see `OverlayCardAppearance`. */
  appearance: OverlayCardAppearance
  /** How opaque the highlight is, 0–100; see `highlightStrength`. */
  opacity: number
  /**
   * The Text Hooker's card over the game (ui/hook-card.css), on its own: Settings → Text Hooker →
   * Card style, and Settings → Overlay → Text Hooker card. Before it existed the card followed
   * `appearance`, so a stored style without it reads as that (`overlayStyleOf`) and nothing
   * changes for anyone; it is written alongside the rest from then on, and the two are separate.
   * Not in the Rust store's default (settings.rs), which is deep-merged under what is stored and
   * would otherwise put `app` in its place.
   */
  hookAppearance: OverlayCardAppearance
}

/** The highlight colours Settings offers; any `#rrggbb` is accepted. The first is the default. */
export const OVERLAY_HIGHLIGHT_PRESETS: readonly { value: string; label: string }[] = [
  { value: '#3e63dd', label: 'Indigo' },
  { value: '#0090ff', label: 'Blue' },
  { value: '#12a594', label: 'Teal' },
  { value: '#30a46c', label: 'Green' },
  { value: '#ffb224', label: 'Amber' },
  { value: '#e5484d', label: 'Red' },
  { value: '#e93d82', label: 'Pink' },
  { value: '#8e4ec6', label: 'Violet' }
]

/**
 * The radial menu's base: the colour its ring is drawn in, behind the icons, and how opaque, 10–100
 * (100 solid; 70, the default, about the ring as it always was). Settings → Overlay → Radial menu.
 */
export interface RadialMenuBase {
  color: string
  opacity: number
}

/**
 * The base colours Settings offers: dark ones, each a ground for one of the accents; any `#rrggbb`
 * is accepted. The first is the default.
 */
export const RADIAL_BASE_PRESETS: readonly { value: string; label: string }[] = [
  { value: '#111113', label: 'Charcoal' },
  { value: '#000000', label: 'Black' },
  { value: '#121a36', label: 'Navy' },
  { value: '#0b2624', label: 'Deep teal' },
  { value: '#10271a', label: 'Forest' },
  { value: '#2e1a0c', label: 'Umber' },
  { value: '#2a2410', label: 'Olive' },
  { value: '#241631', label: 'Plum' }
]

export const DEFAULT_RADIAL_BASE: RadialMenuBase = { color: RADIAL_BASE_PRESETS[0].value, opacity: 70 }

export const DEFAULT_OVERLAY_STYLE: OverlayStyleSettings = {
  color: OVERLAY_HIGHLIGHT_PRESETS[0].value,
  appearance: 'app',
  opacity: 40,
  hookAppearance: 'app'
}

/**
 * The highlight's opacity setting as a multiple of the default look (overlay-text.css scales its
 * tint and outline by it): 40, the default, is 1; 100 is two and a half times as strong.
 */
export function highlightStrength(opacity: number): number {
  return Math.round((Math.min(100, Math.max(0, opacity)) / DEFAULT_OVERLAY_STYLE.opacity) * 1000) / 1000
}

/** A stored `dictionaryPopupOpacity` made whole: a whole percent, 10 to 100, else the default, 100 (solid). */
export function popupOpacityOf(stored: unknown): number {
  return typeof stored === 'number' && Number.isFinite(stored) ? Math.min(100, Math.max(10, Math.round(stored))) : 100
}

const HEX_COLOR = /^#[0-9a-f]{6}$/i

/** A stored `radialMenuBase` made whole: a known colour and a whole percent from 10 to 100. */
export function radialMenuBaseOf(stored: unknown): RadialMenuBase {
  const raw = stored && typeof stored === 'object' && !Array.isArray(stored) ? (stored as Partial<RadialMenuBase>) : {}
  return {
    color:
      typeof raw.color === 'string' && HEX_COLOR.test(raw.color) ? raw.color.toLowerCase() : DEFAULT_RADIAL_BASE.color,
    opacity:
      typeof raw.opacity === 'number' && Number.isFinite(raw.opacity)
        ? Math.min(100, Math.max(10, Math.round(raw.opacity)))
        : DEFAULT_RADIAL_BASE.opacity
  }
}

/**
 * What the ring's host carries for its base (controller-variants.css): `--cm-base-rgb` ("r g b"),
 * `--cm-base-alpha` (0.1–1) and the tone of what is drawn on it,
 * dark text and icons on a light base.
 */
export function radialBaseVars(stored: unknown): { rgb: string; alpha: string; tone: 'light' | 'dark' } {
  const base = radialMenuBaseOf(stored)
  return {
    rgb: [1, 3, 5].map((at) => parseInt(base.color.slice(at, at + 2), 16)).join(' '),
    alpha: String(base.opacity / 100),
    tone: isLightColor(base.color) ? 'light' : 'dark'
  }
}

/** Whether `#rrggbb` is a light colour, which dark text reads on (its relative luminance). */
export function isLightColor(hex: string): boolean {
  if (!HEX_COLOR.test(hex)) return false
  const [r, g, b] = [1, 3, 5].map((at) => {
    const c = parseInt(hex.slice(at, at + 2), 16) / 255
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.4
}

/**
 * The radial menu's colour, `#rrggbb`: the one chosen for it (`radialMenuColor`), else the
 * overlay's highlight colour, which it followed before it had its own.
 */
export function radialMenuColorOf(stored: unknown, overlayStyle: unknown): string {
  return typeof stored === 'string' && HEX_COLOR.test(stored)
    ? stored.toLowerCase()
    : overlayStyleOf(overlayStyle).color
}

/** `#rrggbb` as "r, g, b" for an `rgba(var(--x), a)` colour, or null for anything else. */
export function hexToRgbTriplet(color: unknown): string | null {
  if (typeof color !== 'string' || !HEX_COLOR.test(color)) return null
  return [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16)).join(', ')
}

/** A stored overlay style made whole: an unknown colour or appearance falls back to the default. */
export function overlayStyleOf(stored: unknown): OverlayStyleSettings {
  const raw =
    stored && typeof stored === 'object' && !Array.isArray(stored) ? (stored as Partial<OverlayStyleSettings>) : {}
  const color =
    typeof raw.color === 'string' && HEX_COLOR.test(raw.color) ? raw.color.toLowerCase() : DEFAULT_OVERLAY_STYLE.color
  const appearance = isCardAppearance(raw.appearance) ? raw.appearance : DEFAULT_OVERLAY_STYLE.appearance
  const opacity =
    typeof raw.opacity === 'number' && Number.isFinite(raw.opacity)
      ? Math.min(100, Math.max(0, Math.round(raw.opacity)))
      : DEFAULT_OVERLAY_STYLE.opacity
  // Not stored yet: the card looks as it did when it followed the overlay's cards.
  const hookAppearance = isCardAppearance(raw.hookAppearance)
    ? raw.hookAppearance
    : raw.hookAppearance === undefined && appearance !== 'transparent'
      ? appearance
      : DEFAULT_OVERLAY_STYLE.hookAppearance
  return { color, appearance, opacity, hookAppearance }
}

/**
 * Which appearance the overlay's cards take, from its own setting and Kimochi's (`system` is
 * the OS's, which the caller reads as `systemDark`).
 */
export function resolveOverlayCardAppearance(
  style: Pick<OverlayStyleSettings, 'appearance'>,
  appearance: Appearance,
  systemDark: boolean
): ResolvedCardAppearance {
  if (style.appearance !== 'app' && isCardAppearance(style.appearance)) return style.appearance
  if (appearance === 'light' || appearance === 'dark') return appearance
  return systemDark ? 'dark' : 'light'
}

/**
 * Whether the Text Hooker's card is drawn Transparent, which keeps Auto align on whatever its
 * setting: nothing of the card shows, so only Auto align can put its text over the game's, where
 * the reader points to look a word up (and the hidden card has no bar or corner to place it by).
 */
export function hookCardLocksAutoAlign(style: unknown): boolean {
  return overlayStyleOf(style).hookAppearance === 'transparent'
}

/**
 * Whether clicks on the overlay's words (`words`) or the Text Hooker's card (`card`) go through to
 * the game whatever `overlayClickThrough` says: drawn Transparent, they can't be seen, so taking
 * the click would swallow it with nothing to show for it. The lookup key still looks them up.
 */
export function clickThroughLocked(style: unknown, surface: 'words' | 'card'): boolean {
  const look = overlayStyleOf(style)
  return (surface === 'words' ? look.appearance : look.hookAppearance) === 'transparent'
}

/** `resolveOverlayCardAppearance` for the Text Hooker's card, from its own setting (`hookAppearance`). */
export function resolveHookCardAppearance(
  style: unknown,
  appearance: Appearance,
  systemDark: boolean
): ResolvedCardAppearance {
  return resolveOverlayCardAppearance({ appearance: overlayStyleOf(style).hookAppearance }, appearance, systemDark)
}
/** Interface scale: type, spacing and controls move together. Transcript text has its own size. */
/**
 * How `yomitanSettings.popupType` is stored. `'builtin'` (Yomitan) and `'custom-api'` predate the
 * other engines and keep their spelling, so no stored setting needs migrating.
 */
export type PopupType = 'builtin' | 'custom-api' | 'fushi' | 'hachidori' | 'tenten' | 'owotan'

/** The dictionary engine by name, as everything but the stored setting speaks of it. */
export type DictionaryEngine = 'yomitan' | 'hachidori' | 'tenten' | 'custom-api' | 'fushi' | 'owotan'

/**
 * Whether Kimochi itself looks words up and draws the pop-up, over an API: the browser's Yomitan
 * (`custom-api`) or a Fushi server. Such an engine installs no host and downloads nothing. Takes a
 * stored `popupType` or an engine; the two are spelled alike.
 */
export function isApiEngine(popupType: unknown): popupType is 'custom-api' | 'fushi' {
  return popupType === 'custom-api' || popupType === 'fushi'
}

/** Where the Yomitan API's helper serves it unless the user set another address. */
export const DEFAULT_YOMITAN_API_URL = 'http://127.0.0.1:19633'

/**
 * The base URL the lookup commands (`yomitan_tokenize`, `show_popover`, …) take for the API engine
 * in use. A Fushi server's is marked `fushi+` and names no credentials: native adds those, for the
 * server this computer is paired with (`src-tauri/src/reader/fushi.rs`).
 */
export function dictionaryApiUrl(
  yomitanSettings: { popupType?: unknown; customApiUrl?: unknown; fushiUrl?: unknown } | null | undefined
): string {
  const text = (value: unknown): string => (typeof value === 'string' ? value.trim() : '')
  if (yomitanSettings?.popupType === 'fushi') return `fushi+${text(yomitanSettings.fushiUrl)}`
  return text(yomitanSettings?.customApiUrl) || DEFAULT_YOMITAN_API_URL
}

/**
 * The engines Kimochi's Yomitan host runs (host/yomitan/): Yomitan, and OwOtan, a fork of Yomitan
 * that keeps its pages, messages and pop-up and swaps its dictionary storage for hoshidicts. Each is
 * served at the app origin root from its own download, one at a time, with its own
 * `chrome.storage` file. Hachidori and 10ten run on the generic host (host/ext/) instead.
 */
export type YomitanHostedEngine = 'yomitan' | 'owotan'
export const isYomitanHosted = (engine: unknown): engine is YomitanHostedEngine =>
  engine === 'yomitan' || engine === 'owotan'

export type InterfaceScale = 'small' | 'medium' | 'large' | 'xlarge'
export const INTERFACE_SCALES: Record<InterfaceScale, { label: string; factor: number }> = {
  small: { label: 'Small', factor: 0.92 },
  medium: { label: 'Medium', factor: 1 },
  large: { label: 'Large', factor: 1.1 },
  xlarge: { label: 'Extra large', factor: 1.22 }
}

/**
 * The buttons of the overlay's controller menu and word mode, as standard (W3C) button indices;
 * `null` leaves an action unbound. The D-pad and sticks are fixed: they are how the menu and the
 * word cursor are steered, not commands. Mirrors `DEFAULT_BUTTONS` in controller-input.js.
 */
export interface ControllerButtons {
  /** Choose the menu item; on a word, move into the dictionary pop-up; there, press its button. */
  confirm: number | null
  /** Close the menu, leave the pop-up for the text, or leave word mode for the game. */
  back: number | null
  /** Step by word or by character. */
  toggleUnit: number | null
  /** Play the word's audio from the pop-up. */
  playAudio: number | null
  /** Jump to the previous or next definition in the dictionary popup. */
  previousDefinition: number | null
  nextDefinition: number | null
  /** Show every control while reading. */
  showControls: number | null
}

export const DEFAULT_CONTROLLER_BUTTONS: ControllerButtons = {
  confirm: 0,
  back: 1,
  toggleUnit: 3,
  playAudio: 2,
  previousDefinition: 4,
  nextDefinition: 5,
  showControls: 8
}

/**
 * Stored controller buttons over the defaults: an action added since they were saved keeps its
 * default, and a retired one (`backAlt`, the second Back that Y used to be) is dropped.
 */
export function effectiveControllerButtons(stored: object | null | undefined): ControllerButtons {
  const buttons = { ...DEFAULT_CONTROLLER_BUTTONS }
  for (const key of Object.keys(DEFAULT_CONTROLLER_BUTTONS) as (keyof ControllerButtons)[]) {
    const value = (stored as Record<string, unknown> | null | undefined)?.[key]
    if (value === null || typeof value === 'number') buttons[key] = value
  }
  return buttons
}

/** The other actions bound to the same button as `key`: both would fire on one press. */
export function sharedButtonActions(
  buttons: ControllerButtons,
  key: keyof ControllerButtons
): (keyof ControllerButtons)[] {
  const button = buttons[key]
  if (button === null) return []
  return (Object.keys(buttons) as (keyof ControllerButtons)[]).filter(
    (other) => other !== key && buttons[other] === button
  )
}

export interface ScanHistoryEntry {
  groups?: OcrGroup[]
  engine?: string
  id: string
  text: string
  timestamp: number
}

/**
 * How Read along shows the dictionary (Settings → Overlay → Game Mode): `popup`, an outline on the game's
 * text and the dictionary's own pop-up beside it; `fullscreen`, the scan across the top of a
 * dimmed screen and the lit word's dictionary below it (ui/game-dictionary.js). Every engine can
 * be full screen: the Yomitan API's entries are drawn by Kimochi, and every other engine's own
 * pop-up (built-in Yomitan, Hachidori, 10ten) is placed to fill the space below the text.
 */
export type GameDictionaryView = 'popup' | 'fullscreen'

export interface GameModeSettings {
  dictionaryView: GameDictionaryView
}

export const DEFAULT_GAME_MODE_SETTINGS: GameModeSettings = { dictionaryView: 'popup' }

/**
 * Read along's control bar (Settings → Overlay → Read along bar, ui/read-along-bar.js): whether it
 * shows, the position counter ("9 / 13"), and which shortcut hints: every one, the basics
 * (stepping, looking up, going back), or none.
 */
export type ReadAlongBarHints = 'all' | 'basic' | 'none'

export interface ReadAlongBarSettings {
  shown: boolean
  counter: boolean
  hints: ReadAlongBarHints
}

/** The same as `READ_ALONG_BAR_DEFAULTS` in ui/read-along-bar.js. */
export const DEFAULT_READ_ALONG_BAR: ReadAlongBarSettings = { shown: true, counter: true, hints: 'all' }

/**
 * Whether Read along opens the full-screen dictionary: Settings → Overlay → Game Mode says so, whichever
 * engine is in use (it once also needed the Yomitan API; a caller still passing the engine as a
 * second argument from plain JS is unaffected).
 */
export function fullscreenDictionary(gameMode: unknown): boolean {
  return (gameMode as Partial<GameModeSettings> | null)?.dictionaryView === 'fullscreen'
}

/**
 * What fills the full-screen dictionary's lower half: `entries`, Kimochi's own drawing of the
 * entries of the Yomitan API or a Fushi server; `popup`, the engine's own pop-up (built-in Yomitan, Hachidori, 10ten),
 * placed over that space.
 */
export function fullscreenDictionarySource(popupType: unknown): 'entries' | 'popup' {
  return isApiEngine(popupType) ? 'entries' : 'popup'
}

export interface Settings {
  /** The language being learned and read: a code from `ui/languages.ts`. Japanese unless chosen. */
  language: string
  overlayOpacity: number
  liveOverlayEnabled: boolean
  /** Rest the pointer on an overlay word to look it up, no key held (native `state::HoverIntent`). */
  overlayHoverLookup: boolean
  /** Suspend the game while a lookup, the controller menu or the region editor is up (native `game_pause`). */
  pauseGameWhileReading: boolean
  /** Keep the mouse cursor visible in the selected game, which may hide it (native `game_cursor`, Windows). */
  showGameCursor: boolean
  /** The dictionary pop-up takes focus from the game while the pointer is on it (Windows, native mouse guard). */
  popupTakesFocus: boolean
  textOverlayGrouping: GroupingSettings
  /** How the overlay's highlights and cards look; see `OverlayStyleSettings`. */
  overlayStyle: OverlayStyleSettings
  /** How opaque every engine's dictionary pop-up is drawn, 10 to 100; see `popupOpacityOf`. */
  dictionaryPopupOpacity: number
  /**
   * The radial menu's colour, `#rrggbb` (Settings → Overlay → Radial menu), or null until one is
   * chosen: the ring then keeps the highlight colour it always had (`radialMenuColorOf`).
   */
  radialMenuColor: string | null
  /** The radial menu's base colour and opacity; see `RadialMenuBase`. */
  radialMenuBase: RadialMenuBase
  autoOCRSettings: AutoScanSettings
  autoScanSettings: {
    enabled: boolean
    scanDelay: number
    gamepadButton?: number
  }
  texthookerSettings: {
    copyToClipboard: boolean
    /** Copy each line the Log takes in from the Text Hooker (after its filter and dedupe). */
    copyHookedLines: boolean
    sendToWebSocket: boolean
    webSocketUrl: string
  }
  audioSettings: { voiceId: string; model?: string }
  serverSettings: { mode: ServerMode }
  gamepadSettings: {
    enabled: boolean
    preferredGamepadIndex?: number
    lookupButton?: number | null
  }
  controllerButtons: ControllerButtons
  gameModeSettings: GameModeSettings
  readAlongBar: ReadAlongBarSettings
  yomitanSettings: {
    /** Which dictionary engine; see `DICTIONARY_ENGINES`. `'builtin'` is Yomitan. */
    popupType: PopupType
    customApiUrl: string
    /** The Fushi server's address (`ui/fushi.ts`); empty until one is set. */
    fushiUrl: string
  }
  ocrMode: OcrMode
  scannedTextHistory: ScanHistoryEntry[]
  scannedTextFontSize: number
  appearance: Appearance
  interfaceScale: InterfaceScale
  /** Every sound effect; see sounds.ts. */
  soundEffects: boolean
  /** Under `soundEffects`: sounds when a scan starts, adds lines or fails. */
  soundEffectsScans: boolean
  /** Under `soundEffects`: the click of buttons, switches and menus, and the sidebar's whoosh. */
  soundEffectsClicks: boolean
  /** Under `soundEffects`: the volume of every sound effect, 0–1. */
  soundEffectsVolume: number
  /** Recording system audio for the cards' sentence audio (src-tauri/src/sentence_audio). This
      computer's: never synced. */
  sentenceAudio: SentenceAudioSettings
  /** Card enhancement's tags, on every new card whichever dictionary made it
      (src-tauri/src/card_tags.rs). */
  cardTags: CardTagsSettings
  /** Card enhancement's screenshot: each scan's source, kept for the Log and new cards
      (src-tauri/src/screenshots.rs). */
  cardScreenshot: CardScreenshotSettings
  /** Card enhancement's bold word: the word a card was mined from, bold (`<b>`) in its sentence,
      for cards Kimochi's own pop-up adds (frontend/texthooker/lib/boldWord.ts). */
  cardBoldWord: boolean
  /** The screenshot viewer draws what OCR read (the boxes, and the crop area faded around). */
  screenshotAnnotations: boolean
  /** The local stats API (Settings → Stats; src-tauri/src/stats_api.rs). This computer's: never
      synced, and its key never leaves it. */
  statsApi: StatsApiSettings
}

export interface StatsApiSettings {
  enabled: boolean
  /** 1024 to 65535. */
  port: number
  /** Listen on every network interface, not only this computer. */
  lan: boolean
  /** Empty: no key. Otherwise every request needs `Authorization: Bearer <key>`. */
  apiKey: string
}

/** How large and how finely a screenshot is saved (`Quality` in src-tauri/src/screenshots.rs). */
export type ScreenshotQuality = 'low' | 'standard' | 'high' | 'higher' | 'highest'

export interface CardScreenshotSettings {
  /** Give new cards the screenshot of the scan their sentence was read in. */
  enabled: boolean
  /** The note field the picture goes in. */
  field: string
  /** Screenshots kept on disk, 0 to 500; 0 disables saving. */
  kept: number
  /** Cut black letterbox and pillarbox bars from a card's screenshot (src-tauri/src/letterbox.rs). */
  cropBars: boolean
  quality: ScreenshotQuality
}

export interface CardTagsSettings {
  enabled: boolean
  /** Comma-separated; `{{session-name}}` is the open session's name. */
  tags: string
}

export interface SentenceAudioSettings {
  /** Prefer clean voice clips from a hooked Windows game. */
  voiceHook: boolean
  /** Keep the last `seconds` of what the computer plays, give each Log line the clip of its
      voice, and new cards their line's audio. */
  enabled: boolean
  /** 10 to 120. */
  seconds: number
  /** The note field the audio goes in (a field mapped to (sentence audio) wins for the
      Yomitan API pop-up). */
  field: string
  /** The note field the mined word's own audio goes in; empty: none. (A field mapped to (word
      audio) wins for the Yomitan API pop-up.) */
  wordField: string
  /** Line clips kept on disk, 0 to 100; 0 disables saving. */
  clips: number
  /** Move the clip's start and end, in milliseconds (negative: earlier). */
  startOffsetMs: number
  endOffsetMs: number
  /** Cut a clip placed by timing down to the voice in it. */
  trim: boolean
}

export const DEFAULT_VOICE_ID = 'j210dv0vWm7fCknyQpbA'
export const SERVER_URLS: Record<ServerMode, string> = {
  local: 'http://localhost:3000',
  cloud: 'https://kimochiapp.com'
}
export const MAX_HISTORY_ENTRIES = 50

export const SETTINGS_DEFAULTS: Settings = {
  language: DEFAULT_LANGUAGE,
  overlayOpacity: 80,
  liveOverlayEnabled: false,
  overlayHoverLookup: false,
  pauseGameWhileReading: false,
  showGameCursor: false,
  popupTakesFocus: false,
  textOverlayGrouping: DEFAULT_GROUPING,
  overlayStyle: DEFAULT_OVERLAY_STYLE,
  dictionaryPopupOpacity: 100,
  radialMenuColor: null,
  radialMenuBase: DEFAULT_RADIAL_BASE,
  autoOCRSettings: DEFAULT_AUTO_OCR_SETTINGS,
  autoScanSettings: { enabled: false, scanDelay: 500 },
  texthookerSettings: {
    copyToClipboard: false,
    copyHookedLines: false,
    sendToWebSocket: false,
    webSocketUrl: 'ws://localhost:6677'
  },
  audioSettings: { voiceId: DEFAULT_VOICE_ID },
  serverSettings: { mode: 'cloud' },
  gamepadSettings: { enabled: true, preferredGamepadIndex: undefined },
  controllerButtons: DEFAULT_CONTROLLER_BUTTONS,
  gameModeSettings: DEFAULT_GAME_MODE_SETTINGS,
  readAlongBar: DEFAULT_READ_ALONG_BAR,
  yomitanSettings: { popupType: 'builtin', customApiUrl: '', fushiUrl: '' },
  ocrMode: 'googlelens',
  scannedTextHistory: [],
  scannedTextFontSize: 14,
  appearance: 'system',
  interfaceScale: 'medium',
  soundEffects: true,
  soundEffectsScans: true,
  soundEffectsClicks: true,
  soundEffectsVolume: 0.5,
  sentenceAudio: {
    voiceHook: true,
    enabled: false,
    seconds: 30,
    field: 'SentenceAudio',
    wordField: '',
    clips: 15,
    startOffsetMs: 0,
    endOffsetMs: 0,
    trim: true
  },
  cardTags: { enabled: true, tags: 'kimochi, {{session-name}}' },
  cardScreenshot: { enabled: true, field: 'Picture', kept: 50, cropBars: true, quality: 'high' },
  cardBoldWord: true,
  screenshotAnnotations: true,
  statsApi: { enabled: false, port: 4649, lan: false, apiKey: '' }
}

/**
 * What an OCR engine is, for Settings → OCR's engine chooser, the sidebar picker and the
 * overlay. Adding an engine is adding an entry here (and its capability in `ui/capabilities.ts`):
 * the chooser lists every key, in this order, and draws the rest from these fields.
 */
export interface OcrModeInfo {
  /** The picker label, which says where it runs ("Local (MeikiOCR)"). */
  label: string
  /** The engine's own name, as the chooser's list and detail heading show it. */
  name: string
  /** One short line under the name in the chooser's list. */
  tagline: string
  /** Whether results carry positions, so the overlay can draw over the game. */
  geometry: boolean
  /** Where it runs: on this computer, or a service across the network (the chooser's icon). */
  runs: 'local' | 'online'
  /** What it is and what it is good for: the chooser's detail paragraph. */
  description: string
  /** Two to four short reasons to pick it. */
  strengths: string[]
  /** What it needs to run, when there is something to say: an OS version, a server of your own. */
  requirements?: string
}

/** Capabilities and descriptions shared by Settings and the overlay. */
export const OCR_MODES: Record<OcrMode, OcrModeInfo> = {
  googlelens: {
    label: 'Google Lens',
    name: 'Google Lens',
    tagline: 'Online, sent to Google',
    geometry: true,
    runs: 'online',
    description: 'The most accurate for games and manga, and free. Sends each capture to Google.',
    strengths: ['Accurate on busy backgrounds', 'Reads vertical and horizontal text'],
    requirements: 'Needs an internet connection.'
  },
  cloud: {
    label: 'Cloud OCR',
    name: 'Cloud OCR',
    tagline: 'Online, via the Kimochi server',
    geometry: true,
    runs: 'online',
    description: 'Sends each capture to the Kimochi server, which uses Google Cloud Vision.',
    strengths: ['Accurate on busy backgrounds', 'Exact word positions'],
    requirements: 'Needs internet and Kimochi Cloud (free trial in Settings → Account).'
  },
  meikiocr: {
    label: 'Local (MeikiOCR)',
    name: 'MeikiOCR',
    tagline: 'For game text',
    geometry: true,
    runs: 'local',
    description: 'The best offline pick for Japanese games.',
    strengths: ['Scans in a fraction of a second', 'Reads horizontal and vertical text'],
    requirements: 'A one-time model download.'
  },
  mangaocr: {
    label: 'Local (Manga OCR)',
    name: 'Manga OCR',
    tagline: 'For manga',
    geometry: true,
    runs: 'local',
    description: 'The best offline pick for manga. Slower for games.',
    strengths: ['Reads vertical and hand-lettered text', 'Reads text over busy artwork'],
    requirements: 'Fastest with a GPU.'
  },
  ppocr: {
    label: 'Local (PaddleOCR)',
    name: 'PaddleOCR',
    tagline: 'Fast and accurate',
    geometry: true,
    runs: 'local',
    description: 'A good offline pick for game dialogue and menus.',
    strengths: ['Fast on a graphics card', 'Reads horizontal and vertical text'],
    requirements: 'A one-time download of about 30 MB.'
  },
  screenai: {
    label: 'Local (Screen AI)',
    name: 'Screen AI',
    tagline: "Chrome's built-in OCR",
    geometry: true,
    runs: 'local',
    description: 'Fast and very accurate on game text.',
    strengths: ['Reads horizontal and vertical text', 'Nothing you scan is sent anywhere'],
    requirements: "Uses Chrome's copy, or downloads it from Google once (about 80 MB)."
  },
  vocr: {
    label: 'Local (VOCR6)',
    name: 'VOCR6',
    tagline: 'Fastest, for VN dialogue boxes',
    geometry: true,
    runs: 'local',
    description: 'Very fast on visual-novel dialogue. Not for manga or busy screens.',
    strengths: ['Scans in about a hundredth of a second', 'Reads dialogue and speaker names'],
    requirements: 'A one-time download of 3.6 MB. Horizontal text only.'
  },
  livetext: {
    label: 'Local (Apple Live Text)',
    name: 'Apple Live Text',
    tagline: 'Built into macOS',
    geometry: true,
    runs: 'local',
    description: 'A good all-round offline choice on a Mac.',
    strengths: ['Fast, with nothing to download', 'Reads horizontal and vertical text'],
    requirements: 'Requires macOS 13 or later.'
  },
  oneocr: {
    label: 'Local (OneOCR)',
    name: 'OneOCR',
    tagline: 'Via Snipping Tool',
    geometry: true,
    runs: 'local',
    description: 'A good all-round offline choice on Windows.',
    strengths: ['Exact word positions', 'Built into Windows 11’s Snipping Tool'],
    requirements: 'Windows only. On Windows 11, install or update Microsoft Snipping Tool.'
  }
}

/**
 * The description of an OCR engine, by key. A key this build does not know (an engine from a
 * newer build, a scan saved by one) gets a plain stand-in named after the key, so nothing that
 * draws an engine's name or icon can fail on it.
 */
export function ocrModeInfo(mode: string): OcrModeInfo {
  return (
    (OCR_MODES as Record<string, OcrModeInfo | undefined>)[mode] ?? {
      label: mode,
      name: mode,
      tagline: '',
      geometry: false,
      runs: 'local',
      description: '',
      strengths: []
    }
  )
}

/**
 * What a dictionary engine is, for Settings → Dictionary's chooser, the dictionary panel and
 * onboarding. The chooser lists every key, in this order. See DICTIONARY_ENGINES.md §1.
 */
export interface DictionaryEngineInfo {
  name: string
  /** One short line under the name in the chooser's list. */
  tagline: string
  description: string
  strengths: string[]
  /** What it needs, and anything about how it runs inside Kimochi worth knowing up front. */
  requirements: string
  /** The engine's licence (an SPDX id), or where it comes from when it is Kimochi's own. */
  licence: string
  /** The project's home, linked from the chooser. */
  upstream: string
  /** The link's text when it is not the engine's own project ("Upstream" otherwise). */
  upstreamLabel?: string
  /** The bundled release, or null for the Yomitan API and Fushi (Kimochi's own pop-up). */
  version: string | null
  runs: 'local' | 'online'
  /** The engine's own options page, relative to its origin; null when it has none. */
  optionsPage: string | null
  /** The languages it can look up (codes from `ui/languages.ts`); absent for every language. */
  languages?: readonly string[]
  /** Newer and less proven in Kimochi: listed last and marked "Experimental". */
  experimental?: boolean
  /**
   * The operating systems (`__KIMOCHI_PLATFORM__.os`) whose webview cannot run it; absent where it
   * runs everywhere. Such an engine is offered disabled there and Yomitan stands in for it, as for
   * a language it cannot read. Native has the same list (`extensions::runs_here`).
   */
  notOn?: readonly string[]
}

export const DICTIONARY_ENGINES: Record<DictionaryEngine, DictionaryEngineInfo> = {
  yomitan: {
    // Not "Built-in": it is downloaded when chosen, and "Built-in" beside "Not downloaded" read as
    // a contradiction. The Yomitan API is the browser's Yomitan, so the two stay distinct.
    name: 'Yomitan',
    tagline: 'Runs inside Kimochi',
    description: 'Separate from the Yomitan in your browser.',
    strengths: ['Imports Yomitan dictionaries and settings', 'Word audio and Anki mining'],
    requirements: 'A download of about 15 MB. Needs at least one dictionary.',
    licence: 'GPL-3.0-or-later',
    upstream: 'https://github.com/yomidevs/yomitan',
    version: '26.11.25.0',
    runs: 'local',
    optionsPage: 'settings.html'
  },
  hachidori: {
    name: 'Hachidori',
    tagline: 'Fast, with native dictionary indexes',
    description: 'Imports Yomitan dictionaries and MDict.',
    strengths: ['Quick, even with large dictionaries', 'Recommended dictionaries on first run', 'Anki mining'],
    requirements: 'A download of about 7 MB. Needs at least one dictionary.',
    licence: 'GPL-3.0-or-later',
    upstream: 'https://github.com/bee-san/hachidori',
    version: '0.5.2',
    runs: 'local',
    optionsPage: 'settings.html',
    // The languages its pinned release has packs for (ui/hachidori-languages.ts reads them from
    // the release); Kimochi turns on its "Multiple languages" switch and picks the language's
    // profile for anything but Japanese.
    languages: HACHIDORI_READS
  },
  tenten: {
    name: '10ten',
    tagline: 'Lightweight, works straight away',
    description: '10ten Japanese Reader, with a bundled word dictionary.',
    strengths: ['Nothing to import', 'Kanji and name lookups'],
    requirements: 'A download of about 18 MB, then its full dictionaries. No Anki mining.',
    licence: 'GPL-3.0-or-later',
    upstream: 'https://github.com/birchill/10ten-ja-reader',
    version: '1.29.0',
    runs: 'local',
    optionsPage: 'options.html',
    languages: ['ja']
  },
  'custom-api': {
    name: 'Yomitan API',
    tagline: 'The Yomitan in your browser',
    description: 'Uses your browser’s dictionaries and settings.',
    strengths: [
      'Nothing to import again',
      'Shift-hover lookups in the Log and overlay',
      'Anki card builder in Kimochi'
    ],
    requirements: 'Needs Yomitan’s API turned on, and a small helper.',
    licence: 'Part of Kimochi',
    upstream: 'https://github.com/yomidevs/yomitan-api',
    upstreamLabel: 'Yomitan API',
    version: null,
    // The browser's Yomitan on this computer (an address on another computer still works).
    runs: 'local',
    optionsPage: null
  },
  // The experimental ones come last in every list (the chooser and onboarding list in this order).
  fushi: {
    name: 'Fushi',
    tagline: 'Your own Fushi server',
    description: 'Looks words up on a Fushi server, or a computer sharing its Fushi library.',
    strengths: [
      'One set of dictionaries for all your devices',
      'Shift-hover lookups in the Log and overlay',
      'Anki card builder in Kimochi'
    ],
    requirements: 'Needs Fushi running on this or another computer. No word audio.',
    licence: 'GPL-3.0',
    upstream: 'https://github.com/hajisensai/Fushi',
    version: null,
    runs: 'online',
    optionsPage: null,
    experimental: true
  },
  owotan: {
    name: 'OwOtan',
    tagline: 'Yomitan with a faster dictionary store',
    description: 'A fork of Yomitan with the same pop-up and settings.',
    strengths: ['Faster imports and lookups, less disk space', 'Word audio and Anki mining'],
    requirements: 'A download of about 16 MB. Needs its own dictionaries.',
    licence: 'GPL-3.0-or-later',
    upstream: 'https://github.com/AuroraWright/owotan',
    version: '20261109.9',
    runs: 'local',
    optionsPage: 'settings.html',
    experimental: true,
    // OwOtan keeps its dictionaries in the origin private file system through sync access
    // handles, even to import them; WebKitGTK has no backend for those (Linux, the Steam Deck).
    notOn: ['linux']
  }
}

/** What the "Experimental" badge says when pointed at. */
export const EXPERIMENTAL_HINT = 'Experimental: may have rough edges.'

const ENGINE_OF: Record<PopupType, DictionaryEngine> = {
  builtin: 'yomitan',
  'custom-api': 'custom-api',
  fushi: 'fushi',
  hachidori: 'hachidori',
  tenten: 'tenten',
  owotan: 'owotan'
}

/** The engine a stored `popupType` names. Anything unrecognised is Yomitan, the default. */
export function dictionaryEngineOf(popupType: unknown): DictionaryEngine {
  return typeof popupType === 'string' && Object.hasOwn(ENGINE_OF, popupType)
    ? ENGINE_OF[popupType as PopupType]
    : 'yomitan'
}
/** The contract's name for `dictionaryEngineOf` (DICTIONARY_ENGINES.md §1). */
export const dictionaryEngine = dictionaryEngineOf

/**
 * This computer's operating system as native names it (`linux`, `macos`, `windows`), or null
 * outside the app (a browser preview, where every engine is offered).
 */
function currentOs(): string | null {
  const os = (globalThis as { __KIMOCHI_PLATFORM__?: { os?: unknown } }).__KIMOCHI_PLATFORM__?.os
  return typeof os === 'string' ? os : null
}

const OS_NAMES: Record<string, string> = { linux: 'Linux', macos: 'macOS', windows: 'Windows' }

/** Whether a dictionary engine runs on `os` (this computer's by default). */
export function dictionaryEngineRunsOn(engine: DictionaryEngine, os: string | null = currentOs()): boolean {
  return !os || !DICTIONARY_ENGINES[engine].notOn?.includes(os)
}

/**
 * Whether a dictionary engine can look words up in `language` (a code; unknown reads as Japanese)
 * on this computer: an engine that does not run here (`notOn`) reads none.
 */
export function dictionaryEngineReads(
  engine: DictionaryEngine,
  language: unknown,
  os: string | null = currentOs()
): boolean {
  if (!dictionaryEngineRunsOn(engine, os)) return false
  const languages = DICTIONARY_ENGINES[engine].languages
  return !languages || languages.includes(languageOf(language).code)
}

/**
 * The engine lookups use for the stored choice and the language being learned. The choice is a
 * per-computer setting and the language is per account, so an engine that cannot read the
 * language (10ten: Japanese only; Hachidori: the languages it has packs for) is not rewritten: it
 * stands for Yomitan while the language is another, and comes back with one it reads. Native
 * resolves the same way (`extensions::selected_engine`).
 */
export function effectiveDictionaryEngine(
  engine: DictionaryEngine,
  language: unknown,
  os: string | null = currentOs()
): DictionaryEngine {
  return dictionaryEngineReads(engine, language, os) ? engine : 'yomitan'
}

/** The languages an engine reads, by name, when it reads one or two ("Japanese"); else null. */
function fewLanguages(engine: DictionaryEngine): string | null {
  const languages = DICTIONARY_ENGINES[engine].languages ?? []
  return languages.length > 0 && languages.length <= 2
    ? languages.map((code) => languageOf(code).name).join(' and ')
    : null
}

/**
 * Why an engine cannot be chosen for `language`, or null: "OwOtan doesn’t run on Linux yet." for
 * one this computer cannot run, "10ten reads Japanese only." for an engine with one or two
 * languages, "Hachidori doesn’t read Cantonese." for one with many.
 */
export function dictionaryEngineLanguageReason(
  engine: DictionaryEngine,
  language: unknown,
  os: string | null = currentOs()
): string | null {
  if (dictionaryEngineReads(engine, language, os)) return null
  const name = DICTIONARY_ENGINES[engine].name
  if (!dictionaryEngineRunsOn(engine, os)) return `${name} doesn’t run on ${OS_NAMES[os ?? ''] ?? os} yet.`
  const few = fewLanguages(engine)
  return few ? `${name} reads ${few} only.` : `${name} doesn’t read ${languageOf(language).name}.`
}

/** The same, as a row's short hint: "Japanese only", "No Cantonese", "Not on Linux". Null when it reads it. */
export function dictionaryEngineLanguageHint(
  engine: DictionaryEngine,
  language: unknown,
  os: string | null = currentOs()
): string | null {
  if (dictionaryEngineReads(engine, language, os)) return null
  if (!dictionaryEngineRunsOn(engine, os)) return `Not on ${OS_NAMES[os ?? ''] ?? os}`
  const few = fewLanguages(engine)
  return few ? `${few} only` : `No ${languageOf(language).name}`
}

/** How an engine is stored in `yomitanSettings.popupType`. */
export function popupTypeOf(engine: DictionaryEngine): PopupType {
  return engine === 'yomitan' ? 'builtin' : engine
}

/**
 * The engine whose host scripts a window needs. The Yomitan API engine (Kimochi's own pop-up over
 * the browser's Yomitan) needs none: it splits words and looks them up through the browser's
 * Yomitan over its API, and the overlay installs its lookup hook without any extension
 * (`startApiEngine` in ui/overlay.js). So it downloads nothing, and switching to or from it
 * reloads the reader windows as any other switch does. A Fushi server is the same.
 */
export function hostEngineOf(engine: DictionaryEngine): HostEngine {
  return isApiEngine(engine) ? NO_ENGINE : engine
}

/**
 * The document-start mirror of the engine (`localStorage` on the app origin), which the injected
 * host scripts read synchronously before any extension script runs. See DICTIONARY_ENGINES.md §2.
 * It holds `hostEngineOf(engine)`, never `'custom-api'` or `'fushi'`: `'none'` for those, which
 * install no host.
 */
export const DICTIONARY_ENGINE_KEY = 'kimochi.dictionaryEngine'

/**
 * The engine as the injected scripts resolve it: the mirror, else the value native put in the
 * window prelude, else Yomitan. Either may hold a stored spelling (`'builtin'`) or an engine name.
 */
export function resolveDictionaryEngine(
  mirrored: string | null | undefined,
  injected: string | null | undefined
): DictionaryEngine {
  const value = mirrored ?? injected ?? 'yomitan'
  return value === 'yomitan' ? 'yomitan' : dictionaryEngineOf(value)
}

/**
 * The host a document installs: an engine, or `'none'` when the selected engine is not downloaded
 * (nothing is bundled, so there is no fallback). Native publishes it in the window prelude and the
 * overlay mirrors it (DICTIONARY_ENGINES.md §2); neither the Yomitan shims nor the generic host
 * install for `'none'`.
 */
export type HostEngine = 'yomitan' | 'hachidori' | 'tenten' | 'owotan' | 'none'
export const NO_ENGINE = 'none' as const

/** What lookups say while no engine is downloaded. */
export const NO_ENGINE_MESSAGE = 'No dictionary is set up yet. Choose and download one in Settings → Dictionary.'

/** `resolveDictionaryEngine`, keeping `'none'` instead of reading it as Yomitan. */
export function resolveHostEngine(
  mirrored: string | null | undefined,
  injected: string | null | undefined
): HostEngine {
  const value = mirrored ?? injected
  if (value === NO_ENGINE) return NO_ENGINE
  return hostEngineOf(resolveDictionaryEngine(value, null))
}

/**
 * Where the main window was when it switched dictionary engines, kept in its `sessionStorage`
 * across the reload `dictionary_engine_apply` gives it (DICTIONARY_ENGINES.md §2). Per window,
 * survives a reload, never a relaunch. The reloaded window opens straight onto this page (no Log
 * first) and Settings → Dictionary says which engine is now in use.
 */
export const ENGINE_SWITCH_KEY = 'kimochi.engineSwitch'
/**
 * A record older than this is not this reload's: a switch whose reload never came (the command
 * failed, the window was closed) must not reopen Settings on some later, unrelated reload.
 */
export const ENGINE_SWITCH_TTL_MS = 30_000

export interface EngineSwitchRecord {
  /** The engine just chosen, for "Now using …". */
  engine: DictionaryEngine
  /** The main window's view to reopen: Settings for a switch made there, else the Log, Notebook or
   * Anki or Stats tab the sidebar's dictionary picker was used from. */
  view: 'settings' | 'source' | 'log' | 'notebook' | 'anki' | 'stats'
  /** The Settings page (`settingsActiveTab`), so the first frame is that page, not the default. */
  tab: string
  /** Where Back from Settings returns to. */
  back: 'source' | 'log' | 'notebook' | 'anki' | 'stats'
  /** The Settings page's scroll offset, in CSS pixels. */
  scrollTop: number
  /** `Date.now()` when the switch was made. */
  at: number
}

export function encodeEngineSwitch(record: EngineSwitchRecord): string {
  return JSON.stringify(record)
}

/** The record if `raw` is a well-formed one from the last `ENGINE_SWITCH_TTL_MS`, else null. */
export function decodeEngineSwitch(raw: string | null | undefined, now: number): EngineSwitchRecord | null {
  if (!raw) return null
  let value: unknown
  try {
    value = JSON.parse(raw)
  } catch {
    return null
  }
  if (!value || typeof value !== 'object') return null
  const record = value as Record<string, unknown>
  const { engine, view, tab, back, scrollTop, at } = record
  if (typeof engine !== 'string' || !Object.hasOwn(DICTIONARY_ENGINES, engine)) return null
  if (
    view !== 'settings' &&
    view !== 'source' &&
    view !== 'log' &&
    view !== 'notebook' &&
    view !== 'anki' &&
    view !== 'stats'
  )
    return null
  if (typeof tab !== 'string' || !tab) return null
  if (typeof at !== 'number' || !Number.isFinite(at)) return null
  // A clock that stepped back a little still counts; a record from the future does not.
  if (now - at > ENGINE_SWITCH_TTL_MS || at - now > 5_000) return null
  return {
    engine: engine as DictionaryEngine,
    view,
    tab,
    back: back === 'source' || back === 'notebook' || back === 'anki' || back === 'stats' ? back : 'log',
    scrollTop: typeof scrollTop === 'number' && Number.isFinite(scrollTop) && scrollTop > 0 ? scrollTop : 0,
    at
  }
}

/**
 * Merge a stored value over its default.
 *
 * Objects are merged one level deep so a settings file written by an older
 * build — or by a panel that only knew about some of the fields — still yields
 * a complete value instead of undefined properties reaching the render path.
 */
/**
 * The values a closed-set setting can take. Anything else stored there (an engine a newer build
 * added, a hand edit, a typo through `kimochi settings set`) reads as the default: code indexes
 * tables by these values, and an unknown one used to take a whole window down (0.8.1 rendered a
 * gray main window over `ocrMode: "screenai"`, written by 0.9.0).
 */
const CHOICES: { [K in keyof Settings]?: readonly Settings[K][] } = {
  language: LANGUAGE_CODES,
  ocrMode: OCR_MODE_KEYS,
  appearance: APPEARANCES,
  interfaceScale: Object.keys(INTERFACE_SCALES) as InterfaceScale[]
}

const isPlainObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

/** Same kind of value as `fallback`; `null` always passes, since several settings use it for "none". */
function sameKind(fallback: unknown, stored: unknown): boolean {
  if (stored === null || fallback === null || fallback === undefined) return true
  if (Array.isArray(fallback)) return Array.isArray(stored)
  if (isPlainObject(fallback)) return isPlainObject(stored)
  if (typeof fallback === 'number') return typeof stored === 'number' && Number.isFinite(stored)
  return typeof stored === typeof fallback
}

/** Settings values that were not usable and read as their default, once per key and field. */
const rejected = new Set<string>()
function reject(where: string, stored: unknown): void {
  if (rejected.has(where)) return
  rejected.add(where)
  let shown: string
  try {
    shown = JSON.stringify(stored)?.slice(0, 80) ?? String(stored)
  } catch {
    shown = String(stored)
  }
  console.warn(`[settings] ${where} = ${shown} isn't usable here; using the default.`)
}

/** A stored value as this build can use it: the special migrations, then `sanitized`. */
export function withDefaults<K extends keyof Settings>(key: K, stored: unknown): Settings[K] {
  try {
    return migrated(key, stored)
  } catch (error) {
    // A migration that throws on a value it did not expect is the same as a value it cannot use.
    reject(String(key), stored)
    console.warn(`[settings] reading ${String(key)} failed:`, error)
    return SETTINGS_DEFAULTS[key]
  }
}

function migrated<K extends keyof Settings>(key: K, stored: unknown): Settings[K] {
  if (key === 'ocrMode' && stored === 'local') return 'meikiocr' as Settings[K]
  // OwOCR (the WebSocket OCR mode) was removed: a stored choice falls back to the default engine.
  if (key === 'ocrMode' && stored === 'websocket') return SETTINGS_DEFAULTS.ocrMode as Settings[K]
  // Automatic OCR is the one key whose stored shape changed meaning rather than
  // only gaining fields, so it gets a real migration instead of a shallow merge.
  if (key === 'autoOCRSettings') return migrateAutoScanSettings(stored) as Settings[K]
  // A colour or appearance this build does not know reads as the default, not as a broken look.
  if (key === 'overlayStyle') return overlayStyleOf(stored) as Settings[K]
  if (key === 'dictionaryPopupOpacity') return popupOpacityOf(stored) as Settings[K]
  if (key === 'radialMenuBase') return radialMenuBaseOf(stored) as Settings[K]
  if (key === 'radialMenuColor')
    return (typeof stored === 'string' && HEX_COLOR.test(stored) ? stored.toLowerCase() : null) as Settings[K]
  if (key === 'yomitanSettings') {
    // A popupType written by a newer build (an engine this one does not ship) reads as Yomitan
    // rather than leaving every window guessing.
    const merged =
      stored && typeof stored === 'object' && !Array.isArray(stored)
        ? { ...SETTINGS_DEFAULTS.yomitanSettings, ...(stored as object) }
        : SETTINGS_DEFAULTS.yomitanSettings
    return {
      ...merged,
      popupType: popupTypeOf(dictionaryEngineOf(merged.popupType))
    } as Settings[K]
  }
  const fallback = SETTINGS_DEFAULTS[key]
  if (stored === undefined || stored === null) return fallback
  const choices = CHOICES[key] as readonly unknown[] | undefined
  if (choices && !choices.includes(stored)) {
    reject(String(key), stored)
    return fallback
  }
  if (!sameKind(fallback, stored)) {
    reject(String(key), stored)
    return fallback
  }
  if (isPlainObject(fallback) && isPlainObject(stored)) {
    // One level deep, field by field: a field of the wrong kind reads as its default, the rest
    // of the object is kept.
    const merged: Record<string, unknown> = { ...fallback, ...stored }
    for (const [field, value] of Object.entries(fallback)) {
      if (field in stored && !sameKind(value, stored[field])) {
        reject(`${String(key)}.${field}`, stored[field])
        merged[field] = value
      }
    }
    return merged as Settings[K]
  }
  return stored as Settings[K]
}

/**
 * Is OCR text actually going to be drawn?
 *
 * Two flags gate it. `liveOverlayEnabled` is the persisted preference for
 * drawing text over the source at all; `textOverlayVisible` is the session
 * show/hide. Both must be on, so this predicate — not either flag alone — is
 * what a control reflecting "is the overlay on" has to read. The renderer and
 * the remote control both call it, which is what keeps a toggle from showing one
 * state while the render gate holds another.
 */
export function isOverlayTextVisible(liveOverlayEnabled: boolean, textOverlayVisible: boolean): boolean {
  return liveOverlayEnabled && textOverlayVisible
}

/**
 * What a single "overlay on/off" control should do next.
 *
 * Turning it on has to satisfy both gates, because the persisted one defaults to
 * off: without that, a fresh install shows a switch that flips a flag while the
 * text stays invisible, and the user has to discover a second switch in Settings
 * to make it mean anything. Turning it off touches only the session flag, so the
 * persisted preference the Settings panel shows is not silently rewritten every
 * time someone hides the text for a moment.
 */
export function nextOverlayToggle(current: { liveOverlayEnabled: boolean; textOverlayVisible: boolean }): {
  liveOverlayEnabled: boolean
  textOverlayVisible: boolean
} {
  return isOverlayTextVisible(current.liveOverlayEnabled, current.textOverlayVisible)
    ? { liveOverlayEnabled: current.liveOverlayEnabled, textOverlayVisible: false }
    : { liveOverlayEnabled: true, textOverlayVisible: true }
}

/** Newest first, capped, so the history cannot grow without bound. */
export function pushHistory(history: ScanHistoryEntry[], entry: ScanHistoryEntry): ScanHistoryEntry[] {
  return [entry, ...history].slice(0, MAX_HISTORY_ENTRIES)
}

/** What switching the overlay's text on or off owes the reader. */
export type OverlayTextChange = 'idle' | 'scan' | 'scan-pending'

/**
 * Decide whether switching the overlay's text on should also scan.
 *
 * Two inputs decide whether text is drawn — a persisted preference and a session flag
 * — and they arrive on two channels, a settings change and a view broadcast. Both feed
 * this, and it compares the *combined* answer with the last one, so flipping one input
 * cannot look like two transitions and start two scans.
 *
 * Switching on scans, because otherwise it switches on to nothing: the overlay draws
 * the last scan, and if there was not one, or it belonged to a source that has since
 * changed, the reader gets an empty screen and has to ask for a scan by hand.
 *
 *  - `was === null` is startup. Nobody switched anything on, so nothing is owed.
 *  - switching *off* never scans.
 *  - a scan already running satisfies the transition: it will render into the overlay
 *    that was just switched on. `scan-pending` says so rather than silently doing
 *    nothing.
 */
export function overlayTextChange(was: boolean | null, shown: boolean, busy: boolean): OverlayTextChange {
  if (was !== false || !shown) return 'idle'
  return busy ? 'scan-pending' : 'scan'
}

/** Whether this system offers text hooking; eligibility is determined per game. */
export function textHookingSupported(os: string | undefined): boolean {
  return os === 'windows' || os === 'linux' || os === 'macos'
}

/**
 * The Log's input as this system can use it. Settings are an account's, so a Text Hooker input
 * chosen on another PC falls back to OCR on unsupported systems, while the stored choice stays
 * for the systems that can hook. An unknown system takes the stored one.
 */
export function usableInputSource<T extends string>(stored: T, os: string | undefined): T | 'ocr' {
  return stored === 'hook' && os !== undefined && !textHookingSupported(os) ? 'ocr' : stored
}
