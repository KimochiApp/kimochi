import type { ComponentType } from 'react'
import { ControllerVisual } from './visuals/ControllerVisual'
import { DictionariesVisual } from './visuals/DictionariesVisual'
import { DictionaryVisual } from './visuals/DictionaryVisual'
import { EnginesVisual } from './visuals/EnginesVisual'
import { InputsVisual } from './visuals/InputsVisual'
import { LogVisual } from './visuals/LogVisual'
import { MiniModeVisual } from './visuals/MiniModeVisual'
import { NotebookVisual } from './visuals/NotebookVisual'
import { OverlayStyleVisual } from './visuals/OverlayStyleVisual'
import { OverlayVisual } from './visuals/OverlayVisual'
import { SessionsVisual } from './visuals/SessionsVisual'
import { StatsVisual } from './visuals/StatsVisual'
import { SyncVisual } from './visuals/SyncVisual'
import { TextHookerVisual } from './visuals/TextHookerVisual'

export interface Feature {
  /** Stable key (also usable as an anchor). */
  id: string
  /** The feature's name, shown as the card's title. */
  title: string
  body: string
  /** A self-contained drawing in src/components/home/visuals/, rendered in a <VisualFrame>. */
  Visual: ComponentType
  /** The docs page that explains it (a path on docs.kimochiapp.com, see src/lib/docs.js). */
  docs?: string
  /**
   * A chip beside the title: `cloud` marks a Kimochi Cloud (paid) feature in the accent; `deck` is
   * a quiet grey chip for a feature made for Steam Deck.
   */
  tag?: 'cloud' | 'deck'
  /** A link on this site instead of the docs link, e.g. to the plans. */
  link?: { to: string; label: string }
  /** A page on this site that goes further, shown after the docs link. */
  more?: { to: string; label: string }
}

/**
 * The home page feature grid, in order. Adding a feature = one entry here plus one visual
 * component. Keep bodies to two or three sentences; the grid is two columns from md up, so an
 * even count reads best.
 */
export const features: Feature[] = [
  {
    id: 'engines',
    title: 'Fast OCR',
    body: "Pick the OCR engine that suits what you're reading: quick on-device models like Screen AI and PaddleOCR, the ones built into Windows and macOS, or Google Lens online. Kimochi offers the ones that read your language; for Japanese there's also MeikiOCR, Manga OCR for manga, and tiny VOCR6 for visual novels.",
    Visual: EnginesVisual,
    docs: '/reading/ocr-engines/'
  },
  {
    id: 'overlay',
    title: 'Cross Platform Overlay',
    body: 'With the overlay on, you can hover the words directly in your game, a video, manga or anything else on screen — and Auto OCR stays on across sources and restarts. Pause the game on demand (Pause & scan) or automatically while you look a word up (experimental), and choose whether Kimochi stays pinned over full-screen games.',
    Visual: OverlayVisual,
    docs: '/reading/overlay/'
  },
  {
    id: 'dictionary',
    title: 'Look up and save',
    body: 'Point at a word in the overlay or the Log while holding Shift, another key, or a mouse button — or turn on Look up on hover (on Wayland too) and skip the key. Mine to Anki (or Manatan SRS) with game-only sentence audio on macOS, Windows and Linux, auto-cropped high-res screenshots, and bolded words.',
    Visual: DictionaryVisual,
    docs: '/lookups/looking-up/'
  },
  {
    id: 'dictionaries',
    title: 'Dictionary extensions',
    body: 'Use a built-in copy of Yomitan, experimental OwOtan (faster dictionary store on Windows and macOS), or point Kimochi at your own Yomitan through the Yomitan API. Hachidori is built in too, for Japanese and (experimentally) about twenty other languages, and so is 10ten for Japanese.',
    Visual: DictionariesVisual,
    docs: '/lookups/dictionaries/'
  },
  {
    id: 'text-hooker',
    title: 'Text hooking + OCR together',
    body: "Pick a game's window, set its Text mode to Hook, and Kimochi reads live dialogue straight from the game — while OCR other text still reads menus, names and HUD elements around it. Uses LunaHook, community or custom Agent scripts (including emulated console games), and works on Windows, Linux/Steam Deck (Proton, Wine, gamescope, ARM64 Box64/FEX) and macOS.",
    Visual: TextHookerVisual,
    docs: '/reading/text-hooker/',
    more: { to: '/linux-steam-deck-text-hooker', label: 'Text hooking on Linux and Steam Deck' }
  },
  {
    id: 'log',
    title: 'Log',
    body: 'Every line Kimochi reads goes into the Log. Scroll back, edit lines, add notes, select multiple lines at once, or pick up tomorrow where you left off. It does the job of a texthooker page.',
    Visual: LogVisual,
    docs: '/log/the-log/'
  },
  {
    id: 'stats',
    title: 'Stats and reading history',
    body: "The Stats tab shows how much you've read: a heatmap with your streak, Day view and custom date ranges, reading speed and the kanji you've met most. Export your history for exSTATic, CSV or JSON, or connect external trackers through the opt-in local stats API and CLI.",
    Visual: StatsVisual,
    docs: '/log/stats/'
  },
  {
    id: 'sessions',
    title: 'Sessions',
    body: 'Keep a separate log for every game, visual novel or manga, each with its own lines and reading stats. Kimochi can switch sessions by window name.',
    Visual: SessionsVisual,
    docs: '/log/sessions/'
  },
  {
    id: 'notebook',
    title: 'Notebook',
    body: 'I built this one for myself, especially! Select some text from the log to add characters, places or terms to a shared notebook. Link images and notes, too. Kimochi then highlights them in the Log, so you can click one when you forget who someone is.',
    Visual: NotebookVisual,
    docs: '/log/notebook/'
  },
  {
    id: 'texthookers',
    title: 'Any source',
    body: 'Use Clipboard or WebSocket right over a game window for the full overlay card and OCR of other text, or pick Text only for a plain Log. And take a Quick Shot anywhere on screen at any time without switching sources.',
    Visual: InputsVisual,
    docs: '/reading/texthookers/'
  },
  {
    id: 'controller',
    title: 'Gaming Mode',
    body: "Kimochi runs beside your game in Gaming Mode — with the Deck's controls or an external Bluetooth or USB controller when docked. Press R4 to open its menu, scan or open hooked text directly, step through words with the D-pad, and hit B to return to the game. Customize up to 8 radial actions (including Pause and Quick Shot), shortcuts and colours; on Windows, DualSense pads work directly too.",
    Visual: ControllerVisual,
    docs: '/controller/gaming-mode/',
    tag: 'deck'
  },
  {
    id: 'overlay-style',
    title: 'Fully customizable overlay',
    body: 'Make the overlay look the way you like. Pick the highlight colour and how strongly it shows, make the hover cards light, dark, blended with the game or fully transparent, and fade the dictionary so the game shows through it. A live preview shows each change as you make it.',
    Visual: OverlayStyleVisual,
    docs: '/reading/overlay/#overlay-appearance'
  },
  {
    id: 'mini-mode',
    title: 'Mini mode',
    body: 'Shrink Kimochi down to its controls, in a slim window that sits beside your game, video or manga.',
    Visual: MiniModeVisual,
    docs: '/reading/mini-mode/'
  },
  {
    id: 'cloud-sync',
    title: 'Sync across computers',
    body: 'With Kimochi Cloud, your sessions, Notebook and preferences stay in step between your computers.',
    Visual: SyncVisual,
    tag: 'cloud',
    link: { to: '/#cloud', label: 'See Kimochi Cloud plans' }
  }
]
