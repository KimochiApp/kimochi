/**
 * DEV-ONLY: the overlay stage, `/dev/stage.html`. The real overlay modules from ui/ (the text
 * renderer, the controller with its radial menu, read-along outline, hint bar, controls sheet and
 * recent text, the source hover markings, the region editor) drawn over a pretend game, with no
 * Tauri runtime: a fake `native` and the hooks overlay.js would pass, and the reader pop-up preview
 * (reader-popup.html) as the dictionary pop-up. The UI studio shows it frameless; it works opened
 * on its own too, for checking the overlay in a browser.
 *
 * URL parameters (all optional):
 *   ?scene=overlay-words (default) | overlay-hover | region-select | controller-menu |
 *          controller-words | controller-controls | controller-history | hook-card
 *   ?game=dialogue (default) | manga     a visual novel's dialogue box, or vertical speech bubbles
 *   ?windowed=1      the game is a window on a desktop (a Mac game), not the whole screen
 *   ?window=small | bottom  windowed: a smaller window with desktop below it, or one down at the
 *                    bottom of the screen (where Read along's bar goes, ui/read-along-bar.js)
 *   ?bar=off         controller scenes: Read along's bar hidden (Settings → Overlay → Read along bar);
 *                    ?counter=0 without its position, ?barhints=basic|none fewer hints
 *   ?furigana=0      no readings over the kanji (default: drawn, and reported as OCR reports them)
 *   ?fragments=1     OCR reports a box per word (a particle a box), not a box per line
 *   ?filter=0        keep furigana and small text (the overlay's small-text filter off)
 *   ?grouping=1      Group text into regions (the grouped overlay)
 *   ?language=<code> the language being read (ui/languages.ts; default ja): the overlay measures
 *                    and sets the text in its fonts and way, and the game says the language's
 *                    sample sentence (ui/language-samples.ts) unless the studio gives a script
 *   ?typeface=manga  set the text in Manga OCR's typeface
 *   ?highlight=<rrggbb>  the highlight colour over hoverable text (Settings → Overlay → Overlay appearance;
 *                    default: the app's indigo)
 *   ?strength=<0-100> the highlight's opacity (Settings → Overlay → Overlay appearance; default 40)
 *   ?cards=light|dark|blend  the hovered cards' and grouped regions' appearance (default: the pop-up's,
 *                    `theme`, as "Same as Kimochi" does)
 *   ?hover=<x>,<y>   overlay-words: rest the pointer there (page points) so the proximity glow shows
 *   ?paused=1        Pause game: start paused (glow and badge). In any scene, P pauses and
 *                    resumes, as the reader's Pause game shortcut does; Escape or B resumes
 *   ?pause=refuse    Pause game: the game cannot be paused (the badge says why)
 *   ?menupause=1     controller scenes: Pause game, Pause & scan and Pause & read along added
 *                    to the radial menu
 *   ?lookup=1        overlay-words: look up the first word on load (the pop-up open);
 *                    hook-card: look up ?word= (default 天気) in the card
 *   ?hints=1         overlay-words: the hint bar (ui/overlay-hints.js), under the game window
 *                    with ?windowed=1, else along the bottom; ?hints=hover: as with Look up on hover on
 *   ?armed=1         hook-card: Shift held over the card (its bar, size buttons and corner show)
 *   ?theme=light|dark  the pop-up's, the region editor's and the controller's appearance (default:
 *                    the browser's)
 *   ?popup=yomitan (default) | hachidori | tenten | custom-api | owotan   the dictionary in use: Yomitan and
 *                    Hachidori (and OwOtan) pop-ups have buttons the controller can move into, the others not
 *   ?input=pad (default) | keys   controller scenes: opened with a controller or the keyboard
 *   ?auto=1          Auto OCR on: the menu says On and starts on Read along
 *   ?notext=1        controller-menu: nothing scanned yet (Read along is "Scan first")
 *   ?quickshot=1     controller-menu: no source to read, so Scan takes a Quick Shot (Auto OCR is unavailable)
 *   ?unit=character  controller-words: step by character, not by word
 *   ?cursor=free     controller-words: the left stick's free cursor out
 *   ?layer=popup     controller-words: in the pop-up's buttons
 *   ?driver=mouse    controller-words: the mouse took over (outline and hints faded)
 *   ?step=<n>        controller-words: step on n words from the first
 *   ?dictionary=full controller-words, controller-history: Read along as the full-screen dictionary
 *                    (Settings → Overlay → Game Mode), with the stage's pretend Yomitan API (api-dictionary.ts);
 *                    with ?popup=yomitan|hachidori|tenten, the stand-in pop-up placed over the space
 *                    under the text instead, as the app places that engine's own pop-up
 *   ?entry=<n>       dictionary=full: step on n entries (RB) for the lit word
 *   ?anki=idle (default) | duplicate | off   dictionary=full: Add to Anki ready, the card already
 *                    in Anki, or Anki not set up
 *   ?notebook=1      the game says マリエル, who is in the Notebook: marked in the text, her card in
 *                    place of the pop-up (ui/notebook-terms.js), with Shift held over the name,
 *                    in the controller scenes and in hook-card; ?underlines=0 without the underlines
 *                    (Settings → Overlay → Underline Notebook entries)
 *   ?outline=0       ?cards=transparent: no outline over the Notebook entry looked up (Settings → Overlay →
 *                    Outline the word being looked up)
 *   ?read=1          controller-history: open the chosen entry's words
 *   ?menu=1          controller-history: open the chosen entry's menu (Read words, Copy, Read aloud,
 *                    Translate, Delete line; ?signedin=0 without Read aloud and Translate)
 *   ?crop=1          overlay-hover: the saved crop's outline too (default: the window outline only)
 *   ?initial=1       region-select: open with a box drawn, ready to adjust
 *   ?picture=1       region-select: dim the screen and show the window's picture
 *   ?label=<text>    region-select: the confirm button's label (default Save); ?alternate=<text> adds
 *                    the outlined second button
 *   ?accent=blue (default) | green   region-select: the box's colour (green is the Anki crop area)
 *   ?title=<text>    region-select: the box's name in its foot (e.g. OCR crop area), shown when it fits
 *   ?touch=1         region-select: sized for a finger (Gaming Mode)
 *   ?pad=1           region-select: controller mode (Gaming Mode): the bar, and the sticks from a
 *                    browser gamepad or `window.stageSticks(left, right)` move the corners
 *
 * Studio JSON (`studioJson`): `script` (StageScript: the game's lines, bubbles and dictionary) and
 * `history` (the recent-text entries).
 *
 * For agents: `window.__stage` = { scene, send(input), controller, renderer, log, popup }.
 * `send` takes a button (`a`, `b`, `x`, `y`, `lb`, `rb`, `view`, `up`, `down`, `left`, `right`,
 * `ls`, `rs`), `menu` (the menu button), `stick:<x>,<y>` / `rstick:<y>` (a stick held there,
 * `stick:0,0` to let go), or `key:<Key>` (`key:ArrowRight`, `key:Enter`, `key:Escape`, `key:Space`).
 */
import overlayHtml from '@ui/overlay.html?raw'
import '@ui/overlay-text.css'
import '@ui/controller.css'
import '@ui/controller-variants.css'
import '@ui/hook-card.css'
import '@ui/overlay-hints.css'
// The app bundles Figtree for the overlay as fonts/figtree.css (prepare.mjs); here, from the package.
import '@fontsource-variable/figtree/wght.css'
import '@fontsource/zen-kaku-gothic-antique/500.css'
import '@fontsource/zen-kaku-gothic-antique/700.css'
import './stage.css'
import { TextOverlayRenderer } from '@ui/render.js'
import { createController } from '@ui/controller.js'
import { DEFAULT_RADIAL_MENU } from '@ui/radial-items.js'
import { createHookCard } from '@ui/hook-card.js'
import { createOverlayHints } from '@ui/overlay-hints.js'
import { BUTTON } from '@ui/controller-input.js'
import { HoverOverlay } from '@ui/hover.js'
import { RegionSelect } from '@ui/region-select.js'
import { SETTINGS_DEFAULTS } from '@ui/settings'
import { scanGroups } from '@ui/ocr-result'
import type { Annotation } from '@ui/annotations'
import { logSections } from '@ui/log-sections.js'
import { studioJson } from '../studio/bridge'
import { drawGame, gamePicture, type Game, type GameKind } from './game'
import {
  DEFAULT_HISTORY,
  DEFAULT_SCRIPT,
  NOTEBOOK_ENTRY,
  NOTEBOOK_SCRIPT,
  lookupWord,
  plainText,
  type StageScript
} from './script'
import { createNotebookTerms } from '@ui/notebook-terms.js'
import { boxUnits } from '@ui/text-units.js'
import { lineRects } from '@ui/word-nav.js'
import { sampleFor } from '@ui/language-samples'
import { createReadingPause } from '@ui/reading-pause'
import '@ui/game-dictionary.css'
import { apiEntries, apiTokenize } from './api-dictionary'

const params = new URLSearchParams(location.search)
const flag = (name: string): boolean => params.get(name) === '1'

type Stick = { x: number; y: number }
type PadEditor = { sticks: (left: Stick, right: Stick) => void; confirm: () => void; cancel: () => void }

/**
 * The region editor's controller in the stage: a browser gamepad (sticks with y flipped to
 * positive up, A saves, B cancels), and `window.stageSticks` for driving it by hand.
 */
function stagePad(selector: PadEditor): () => void {
  const hooks = window as unknown as { stageSticks?: PadEditor['sticks'] }
  hooks.stageSticks = (left, right) => selector.sticks(left, right)
  let held: boolean[] | null = null
  let frame = requestAnimationFrame(function poll() {
    const pad = [...(navigator.getGamepads?.() ?? [])].find(Boolean)
    if (pad) {
      const axis = (i: number): number => (Math.abs(pad.axes[i] ?? 0) >= 0.25 ? (pad.axes[i] ?? 0) : 0)
      selector.sticks({ x: axis(0), y: -axis(1) }, { x: axis(2), y: -axis(3) })
      const now = pad.buttons.map((button) => button.pressed)
      if (held && now[0] && !held[0]) selector.confirm()
      if (held && now[1] && !held[1]) selector.cancel()
      held = now
    }
    frame = requestAnimationFrame(poll)
  })
  return () => {
    cancelAnimationFrame(frame)
    delete hooks.stageSticks
  }
}
const scene = params.get('scene') ?? 'overlay-words'
const language = params.get('language') ?? 'ja'
const languageSample = language === 'ja' ? null : sampleFor(language)
const script: StageScript = {
  ...DEFAULT_SCRIPT,
  ...(flag('notebook') ? NOTEBOOK_SCRIPT : {}),
  ...(languageSample ? { speaker: '', lines: [languageSample.sentence], words: {} } : {}),
  ...(studioJson<Partial<StageScript>>('script') ?? {})
}
const history = studioJson<unknown[]>('history') ?? DEFAULT_HISTORY
const fullDictionary = params.get('dictionary') === 'full'
const popupType = params.get('popup') ?? (fullDictionary ? 'custom-api' : 'yomitan')
const input = params.get('input') === 'keys' ? 'keys' : 'pad'
const theme =
  params.get('theme') === 'light' || params.get('theme') === 'dark'
    ? (params.get('theme') as 'light' | 'dark')
    : matchMedia('(prefers-color-scheme: dark)').matches
      ? 'dark'
      : 'light'

// The reader pop-up inside reads the studio's state from its parent, which is this page.
try {
  ;(window as unknown as { __kimochiStudio?: unknown }).__kimochiStudio = (
    window.parent as unknown as { __kimochiStudio?: unknown }
  ).__kimochiStudio
} catch {
  // Not in the studio.
}

// The overlay window's own styles, as the app loads them (overlay.html's <style> blocks).
for (const [, css] of overlayHtml.matchAll(/<style>([\s\S]*?)<\/style>/g)) {
  const style = document.createElement('style')
  style.textContent = css
  document.head.append(style)
}

const gameHost = document.querySelector<HTMLElement>('#game')!
const words = document.querySelector<HTMLElement>('#words')!
const hoverHost = document.querySelector<HTMLElement>('#hover')!
const controllerHost = document.querySelector<HTMLElement>('#controller')!
// The controller's Halo look (ui/controller-variants.css) and the full-screen dictionary's light
// tokens (ui/game-dictionary.css) both follow the controller host's theme. The controller sets it
// each time its mode opens (`appearance` below); set it up front too, so the full-screen
// dictionary is themed from the first frame.
controllerHost.dataset.cmTheme = theme

const log: unknown[] = []
function toast(message: string): void {
  const node = document.createElement('div')
  node.className = 'stage-toast'
  node.textContent = message
  document.body.append(node)
  setTimeout(() => (node.style.opacity = '0'), 1400)
  setTimeout(() => node.remove(), 1800)
}

// --------------------------------------------------------------- the game and its text

/** The Notebook's terms (?notebook=1), once the pop-up they open in is set up below. */
let notebook: ReturnType<typeof createNotebookTerms> | null = null
let game: Game = { area: { x: 0, y: 0, width: innerWidth, height: innerHeight }, annotations: [] }
// The Text Hooker shows its line in a card (hook-card scene), and draws nothing from OCR.
let textVisible = scene !== 'hook-card'
const renderer = new TextOverlayRenderer(words, {
  onLookupStart: () => undefined,
  onActivity: () => undefined
})
// The look, as overlay.js applies it from Settings → Overlay → Overlay appearance.
const highlightColor = /^[0-9a-f]{6}$/i.test(params.get('highlight') ?? '')
  ? `#${params.get('highlight')}`
  : SETTINGS_DEFAULTS.overlayStyle.color
renderer.setStyle({
  color: highlightColor,
  opacity: Number(params.get('strength') ?? SETTINGS_DEFAULTS.overlayStyle.opacity),
  theme: ['light', 'dark', 'blend', 'transparent'].includes(params.get('cards') ?? '') ? params.get('cards') : theme
})

/** Blend reads the frame behind each word (surface.rs); the stage has none, so its words say
 *  they sit on its dialogue box. */
const stageSurface =
  params.get('game') === 'manga'
    ? { surface: { top: '#fbfaf7', bottom: '#f3f1ec', ink: 'dark' } }
    : { surface: { top: '#1a2343', bottom: '#20223a', ink: 'light' } }

function grouping(): Record<string, unknown> {
  return {
    ...SETTINGS_DEFAULTS.textOverlayGrouping,
    enabled: flag('grouping'),
    filterSmallText: params.get('filter') !== '0',
    ...(language === 'ja' ? {} : { language })
  }
}

function draw(): void {
  drawText()
  notebook?.refresh(true)
}
function drawText(): void {
  if (!textVisible) return renderer.clear()
  const { area } = game
  const typeface = params.get('typeface') === 'manga' ? { typeface: 'manga' } : {}
  // The renderer's JSDoc types predate `bounds`; this is the view overlay.js passes.
  renderer.render({
    annotations: game.annotations.map((a) => ({ ...a, ...typeface, ...stageSurface })),
    info: {
      full_width: area.width,
      full_height: area.height,
      crop_pixels: [0, 0, area.width, area.height],
      source_bounds: area
    },
    origin: { x: 0, y: 0, width: innerWidth, height: innerHeight },
    bounds: area,
    grouping: grouping(),
    opacity: Number(params.get('opacity') ?? SETTINGS_DEFAULTS.overlayOpacity),
    scanning: false
  } as unknown as Parameters<TextOverlayRenderer['render']>[0])
}

async function layOut(): Promise<void> {
  await document.fonts.ready
  game = drawGame(gameHost, {
    kind: (params.get('game') === 'manga' ? 'manga' : 'dialogue') as GameKind,
    script,
    furigana: params.get('furigana') !== '0',
    windowed: flag('windowed'),
    window: (['small', 'bottom'] as const).find((value) => value === params.get('window')) ?? null,
    fragments: flag('fragments')
  })
  draw()
}

// --------------------------------------------------------------- the dictionary pop-up

const popup = document.createElement('iframe')
popup.className = 'stage-popup'
popup.title = 'Dictionary pop-up'
popup.hidden = true
let popupReady: Promise<void> | null = null
let shown: string | null = null
/** Where the full-screen dictionary has the pop-up go (the controller's `placePopup`), or null. */
let popupTarget: { x: number; y: number; width: number; height: number } | null = null

function popupFrame(): Promise<void> {
  popupReady ??= new Promise((resolve) => {
    const ready = (event: MessageEvent): void => {
      if ((event.data as { type?: string })?.type !== 'kimochi-preview-popover-ready') return
      window.removeEventListener('message', ready)
      resolve()
    }
    window.addEventListener('message', ready)
    popup.src = `./reader-popup.html?popover=message&theme=${theme}`
    document.body.append(popup)
  })
  return popupReady
}

/** Show the pop-up for a lookup of `text` (and on), beside `rect` as Yomitan places it. */
async function showPopup(
  text: string,
  rect: { left: number; top: number; right: number; bottom: number }
): Promise<void> {
  const { term, word } = lookupWord(script, text)
  log.push({ check: 'stage-lookup', text, term })
  const width = 380
  const height = 230
  // Beside a vertical word (left of it where there is room), else under or over it.
  const vertical = rect.bottom - rect.top > (rect.right - rect.left) * 1.5
  let left: number
  let top: number
  if (vertical) {
    left = rect.left - 8 - width >= 0 ? rect.left - 8 - width : Math.min(innerWidth - width - 8, rect.right + 8)
    top = Math.max(8, Math.min(innerHeight - height - 8, rect.top))
  } else {
    const below = rect.bottom + 8 + height <= innerHeight
    left = Math.max(8, Math.min(innerWidth - width - 8, rect.left))
    top = below ? rect.bottom + 8 : Math.max(8, rect.top - height - 8)
  }
  Object.assign(
    popup.style,
    popupTarget
      ? {
          left: `${popupTarget.x}px`,
          top: `${popupTarget.y}px`,
          width: `${popupTarget.width}px`,
          height: `${popupTarget.height}px`
        }
      : { left: `${left}px`, top: `${top}px`, width: '', height: '' }
  )
  await popupFrame()
  popup.hidden = false
  if (shown === term) return
  shown = term
  popup.contentWindow?.postMessage(
    {
      type: 'kimochi-preview-popover',
      theme,
      payload: {
        kind: 'loaded',
        term,
        fresh: true,
        entries: [
          {
            expression: term,
            reading: word?.reading ?? '',
            glossary: `<div style="text-align: left;"><ol><li>${word?.meaning ?? 'No entry in the stage’s dictionary (studio JSON: script.words).'}</li></ol></div>`,
            dictionary: 'JMdict (English)',
            tags: ''
          }
        ],
        audioMedia: [],
        dictionaryMedia: [],
        sentence: text,
        audioAutoplay: false,
        audioVolume: 0.9,
        ankiConfig: null,
        baseUrl: 'http://127.0.0.1:19633'
      }
    },
    location.origin
  )
}

/** A Notebook card, as native places and shows it (`show_popover`, kind `notebook`). */
async function showNotebookCard(args: {
  anchor: { x: number; y: number; height: number }
  width: number
  height: number
  notebookEntry: unknown
}): Promise<void> {
  const { anchor } = args
  // reader-popup.html insets the card for its shadow.
  const inset = 16
  const width = args.width + inset * 2
  const height = args.height + inset * 2
  const below = anchor.y + anchor.height + height <= innerHeight
  Object.assign(popup.style, {
    left: `${Math.max(0, Math.min(innerWidth - width, anchor.x - inset))}px`,
    top: `${below ? anchor.y + anchor.height - inset + 8 : Math.max(0, anchor.y - height + inset - 6)}px`,
    width: `${width}px`,
    height: `${height}px`,
    // The page's own scheme, or the browser backs the frame with a solid ground.
    colorScheme: theme
  })
  await popupFrame()
  // Put away while the frame loaded (native's lookup generation).
  if (!notebook?.active) return
  popup.hidden = false
  shown = null
  const payload = { kind: 'notebook', entry: args.notebookEntry, sentence: null }
  popup.contentWindow?.postMessage({ type: 'kimochi-preview-popover', theme, payload }, location.origin)
}

if (flag('notebook')) {
  const on = new Map<string, (event: { payload: unknown }) => void>()
  const answers: Record<string, (payload: { id?: string }) => void> = {
    'notebook:terms-request': () =>
      on.get('notebook:terms')?.({
        payload: { patterns: [{ entryId: NOTEBOOK_ENTRY.id, text: NOTEBOOK_ENTRY.displayName, priority: 1 }] }
      }),
    'notebook:card-request': ({ id }) =>
      on.get('notebook:card')?.({ payload: { id, card: { entry: NOTEBOOK_ENTRY, width: 320, height: 326 } } }),
    'popover:control': (payload) =>
      popup.contentWindow?.postMessage({ type: 'kimochi-preview-popover-control', payload }, location.origin)
  }
  notebook = createNotebookTerms({
    layer: document.querySelector<HTMLElement>('#notebook-marks')!,
    units: () => [...boxUnits(words), ...cardUnits()],
    stamp: () => [game],
    charRects: (element: HTMLElement) =>
      renderer.mode === 'words' && words.contains(element) ? renderer.charRects(element) : null,
    covered: () => false,
    words: () => undefined,
    origin: () => ({ x: 0, y: 0 }),
    lookup: () => null,
    shown: () => undefined,
    quietEngine: () => hidePopup(),
    replaces: () => false,
    invoke: async (command: string, args: object) =>
      command === 'show_popover'
        ? showNotebookCard(args as Parameters<typeof showNotebookCard>[0])
        : (hidePopup(), undefined),
    emit: async (event: string, payload?: unknown) => answers[event]?.((payload ?? {}) as { id?: string }),
    listen: async (event: string, handler: (event: { payload: unknown }) => void) => void on.set(event, handler),
    log: (record: object) => void log.push(record)
  })
  notebook.setColor(highlightColor)
  notebook.setUnderlines(params.get('underlines') !== '0')
}

/** The Text Hooker card's rows (hook-card scene), as overlay.js `hookCardUnits` reads them. */
function cardUnits(): object[] {
  const text = document.querySelector<HTMLElement>('.hook-card .hook-card-text')
  if (!text) return []
  return [...text.querySelectorAll('.hook-card-row')].flatMap((row) => {
    const node = row.firstChild
    if (node?.nodeType !== Node.TEXT_NODE) return []
    const { x, y, width, height } = row.getBoundingClientRect()
    const own = { sentence: text.textContent, vertical: false, box: { x, y, width, height } }
    return [{ element: text.closest('.hook-card'), node, text: node.textContent ?? '', ...own }]
  })
}

function hidePopup(): void {
  popup.hidden = true
  delete popup.dataset.focused
}

// A lookup as Yomitan's scanner reads it: a Shift-mousedown on the overlay's text (render.js).
words.addEventListener('mousedown', (event) => {
  if (!event.shiftKey) return
  const caret = document.caretRangeFromPoint(event.clientX, event.clientY)
  const node = caret?.startContainer
  if (!caret || !node?.textContent) return
  const range = document.createRange()
  range.setStart(node, caret.startOffset)
  range.setEnd(node, node.textContent.length)
  const rect =
    (event.target as HTMLElement).closest('.ocr-word, .ocr-group')?.getBoundingClientRect() ??
    range.getBoundingClientRect()
  void showPopup(range.toString(), rect)
})
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') hidePopup()
})

// --------------------------------------------------------------- the controller

type Listener = (event: { payload: unknown }) => void
const listeners = new Map<string, Listener>()
const native = {
  listen: async (name: string, handler: Listener) => {
    listeners.set(name, handler)
    return () => listeners.delete(name)
  },
  controllerNav: async () => ({}),
  hotkeysLoad: async () => ({ openControllerMenu: { gamepadButtons: [BUTTON.ls, BUTTON.rs] } })
}
let autoOcr = flag('auto')

type ControllerContext = Parameters<typeof createController>[0]
const controller = createController({
  host: controllerHost,
  appearance: () => theme,
  highlightColor: () => highlightColor,
  notebookUnderlines: () => params.get('underlines') !== '0',
  words,
  native,
  status: () => {
    const { area } = game
    return {
      gamescope: false,
      hasText: !flag('notext') && game.annotations.length > 0,
      autoOcr,
      autoAvailable: !flag('quickshot'),
      manualPause,
      textVisible,
      origin: { x: 0, y: 0 },
      area,
      scanId: 1,
      center: { x: area.x + area.width / 2, y: area.y + area.height / 2 }
    }
  },
  panelInputHandoff: false,
  barSettings: () => ({
    shown: params.get('bar') !== 'off',
    counter: params.get('counter') !== '0',
    hints: params.get('barhints') ?? 'all'
  }),
  menuItems: () =>
    flag('menupause') ? [...DEFAULT_RADIAL_MENU, 'pause', 'pause-scan', 'pause-read-along'] : undefined,
  run: async (id: string) => {
    if (id === 'auto') {
      autoOcr = !autoOcr
      return toast(`Auto OCR ${autoOcr ? 'on' : 'off'}`)
    }
    if (id === 'pause') return setManualPause(!manualPause)
    if (id === 'pause-scan' || id === 'pause-read-along') {
      readingPause.asked(manualPause)
      await pauseAndWait()
      await controller.runItem(id === 'pause-scan' ? 'scan' : 'dictionary')
      return readingPause.ran(controller.mode !== 'idle')
    }
    if (id === 'quick-shot') return toast('Quick Shot: draw an area to read')
    toast(id === 'controls' ? 'Opens Kimochi (the main window)' : 'Opens Settings → OCR')
  },
  history: async () => history,
  // Recent text's line menu (ui/recent-text-actions.js in the app): pretend, with a toast for each.
  lineActions: {
    can: () => ({
      copy: true,
      speak: params.get('signedin') !== '0',
      translate: params.get('signedin') !== '0',
      remove: true
    }),
    copy: async (text: string) => toast(`Copied: ${text}`),
    speak: async (text: string) => {
      await pause(600)
      toast(`Reading aloud: ${text}`)
    },
    translate: async () => {
      await pause(600)
      return 'Would you like to take a walk to the sea together?'
    },
    showTranslation: async () => {},
    remove: async () => {
      await pause(200)
    }
  },
  scan: async () => {
    toast('Scanned (the stage’s text)')
    return true
  },
  popupControl: (control: { focus?: string; step?: number; scroll?: number }) => {
    if (notebook?.active) return notebook.control(control as Parameters<typeof notebook.control>[0])
    if (control.focus === 'enter') {
      if (popup.hidden) return false
      popup.dataset.focused = ''
      return true
    }
    if (control.focus === 'exit') {
      delete popup.dataset.focused
      return true
    }
    if (control.focus === 'press') toast('Pressed the pop-up’s chosen button')
    if (control.focus === 'audio') toast('Plays the word’s audio')
    return !popup.hidden
  },
  notebook: notebook ?? undefined,
  popupFocusable: () =>
    Boolean(notebook?.active) || popupType === 'yomitan' || popupType === 'owotan' || popupType === 'hachidori',
  redraw: () => draw(),
  dictionary: () => null,
  popupType: () => (popupType === 'yomitan' ? 'builtin' : popupType),
  buttons: () => SETTINGS_DEFAULTS.controllerButtons,
  lookupRange: async (range: Range) => {
    // Placed by where the lookup starts: the range runs on past the word, into the boxes after.
    await showPopup(range.toString(), range.getClientRects()[0] ?? range.getBoundingClientRect())
    return true
  },
  lookupTerm: async (text: string, x: number, y: number) => {
    await showPopup(text, { left: x, right: x, top: y - 12, bottom: y + 12 })
  },
  apiParse: async (text: string) => (fullDictionary ? apiTokenize(script, text) : null),
  fullDictionary: {
    enabled: () => fullDictionary,
    lookup: async (term: string) => {
      await pause(120)
      return apiEntries(script, term)
    },
    anki: () =>
      params.get('anki') === 'off'
        ? null
        : {
            exists: async () => (params.get('anki') === 'duplicate' ? 7 : null),
            add: async () => {
              await pause(400)
              toast('Added to Anki (the stage’s pretend deck)')
              return { noteId: 8, duplicate: false }
            },
            open: async () => toast('Opens the card in Anki')
          },
    play: () => toast('Plays the word’s audio')
  },
  matchedRange: () => null,
  charRects: (element: HTMLElement) => (renderer.mode === 'words' ? renderer.charRects(element) : null),
  quietText: (quiet: boolean) => renderer.setQuiet(quiet),
  setText: (visible: boolean) => {
    textVisible = visible
    draw()
  },
  nearText: (x: number, y: number) =>
    [...words.children].some((element) => {
      const r = element.getBoundingClientRect()
      return x >= r.left - 32 && x <= r.right + 32 && y >= r.top - 32 && y <= r.bottom + 32
    }),
  dismiss: () => {
    notebook?.dismiss()
    hidePopup()
  },
  placePopup: (rect: typeof popupTarget) => {
    popupTarget = rect
    log.push({ check: 'stage-place-popup', rect })
  },
  popupShowing: () => !popup.hidden,
  // As the overlay: the drawn scan's sections as the Log shows them.
  sections: () =>
    logSections(scanGroups(game.annotations as unknown as Annotation[], SETTINGS_DEFAULTS.textOverlayGrouping)),
  log: (record: unknown) => void log.push(record),
  modeChanged: () => undefined,
  // As the overlay: leaving the reading that Pause & scan / Pause & read along opened resumes.
  left: () => {
    if (readingPause.left() && manualPause) setManualPause(false)
  }
} as unknown as ControllerContext)
window.addEventListener('mousemove', (event) => {
  renderer.setPointer(event.clientX, event.clientY)
  controller.pointer(event.clientX, event.clientY)
  if (controller.drivesLookups) return
  notebook?.hover({ x: event.clientX, y: event.clientY })
  notebook?.scan(event.clientX, event.clientY, event.shiftKey)
})
// The open Notebook card's term, outlined on Transparent text as overlay.js `syncMatchOutline` does.
if (notebook && params.get('cards') === 'transparent' && params.get('outline') !== '0')
  setInterval(() => {
    const range = notebook?.range
    const vertical = Boolean(range?.startContainer.parentElement?.closest('.ocr-vertical'))
    // Plain rectangles: `lineRects` copies them, and a DOMRect's sides are not its own properties.
    const rects = [...(range?.getClientRects() ?? [])].map(({ left, top, width, height }) => ({
      left,
      top,
      width,
      height
    }))
    controller.outlineMatch(rects.length ? lineRects(rects, vertical) : null, vertical)
  }, 100)
words.addEventListener('mousemove', () => controller.mouseActivity())
words.addEventListener('click', () => controller.mouseUsed())

const BUTTONS: Record<string, number> = {
  a: BUTTON.south,
  b: BUTTON.east,
  x: BUTTON.west,
  y: BUTTON.north,
  lb: BUTTON.lb,
  rb: BUTTON.rb,
  lt: BUTTON.lt,
  rt: BUTTON.rt,
  view: BUTTON.view,
  start: BUTTON.start,
  ls: BUTTON.ls,
  rs: BUTTON.rs,
  up: BUTTON.up,
  down: BUTTON.down,
  left: BUTTON.left,
  right: BUTTON.right
}
let stick = { x: 0, y: 0 }
let rstick = { x: 0, y: 0 }

/** One input, as native would report it (see the `__stage` notes above). */
async function send(command: string): Promise<void> {
  const nav = (payload: Record<string, unknown>): void =>
    listeners.get('controller-nav')?.({ payload: { pressed: [], released: [], held: [], stick, rstick, ...payload } })
  if (command === 'menu') return void (await controller.toggle(input))
  if (command.startsWith('key:')) {
    const key = command.slice(4)
    listeners.get('controller-key')?.({ payload: { type: 'keydown', key } })
    return
  }
  if (command.startsWith('stick:')) {
    const [x, y] = command.slice(6).split(',').map(Number)
    stick = { x, y }
    return nav({})
  }
  if (command.startsWith('rstick:')) {
    rstick = { x: 0, y: Number(command.slice(7)) }
    return nav({})
  }
  const button = BUTTONS[command]
  if (button === undefined) throw new Error(`stage: unknown input ${command}`)
  nav({ pressed: [button], held: [button] })
  nav({ released: [button] })
}

const pause = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms))

/** Open read-along on the stage's text, the way the menu's Read along does. */
async function readAlong(): Promise<void> {
  const wasAuto = autoOcr
  autoOcr = true // the menu starts on Read along, so A opens it
  await controller.toggle(input)
  autoOcr = wasAuto
  await send(input === 'keys' ? 'key:Enter' : 'a')
  await pause(250)
}

/**
 * Pause game (ui/overlay.js `setManualPause`, `showPauseBadge`, `showPauseGlow`; styled by
 * overlay-hints.css): the same elements, placed the same way over the game (its window with
 * ?windowed=1, else the whole stage), going through the same states. P stands in for the reader's
 * Pause game shortcut (pressed again, Escape or B resumes; on the stage the B key stands in for
 * the controller's B while no menu is open), as do the radial menu's Pause items (?menupause=1).
 * Native's part is pretended: the game "pauses" after PRETEND_PAUSE_MS, or with ?pause=refuse it
 * cannot be paused and the badge says why.
 */
const PRETEND_PAUSE_MS = 350
let manualPause = false
const readingPause = createReadingPause()
let pauseTimer = 0
let pauseBadgeTimer = 0
let pauseWaiters: ((paused: boolean) => void)[] = []
const pauseBadge = Object.assign(document.createElement('div'), { className: 'pause-badge', hidden: true })
document.body.append(pauseBadge)
const pauseGlow = Object.assign(document.createElement('div'), { className: 'pause-glow', hidden: true })
// Behind the overlay's layers as in the app, but over the stage's pretend game.
gameHost.after(pauseGlow)
const pauseArea = (): { x: number; y: number; width: number; height: number } | null =>
  flag('windowed') ? game.area : null
const key = (text: string): string => `<kbd class="overlay-hint-key">${text}</kbd>`
/** The app's resume hint, with P as the Pause game shortcut and a controller connected. */
const RESUME_HINT = `Game paused · ${key('Esc')}, ${key('P')} or ${key('B')} to resume`
function showPauseBadge(html: string | null, tone = 'info', forMs = 0): void {
  clearTimeout(pauseBadgeTimer)
  if (!html) {
    pauseBadge.hidden = true
    return
  }
  const area = pauseArea()
  pauseBadge.innerHTML = html
  pauseBadge.dataset.tone = tone
  pauseBadge.style.left = area ? `${area.x + area.width / 2}px` : '50%'
  pauseBadge.style.top = `${Math.max(0, area?.y ?? 0) + 12}px`
  pauseBadge.hidden = false
  if (forMs > 0) pauseBadgeTimer = window.setTimeout(() => (pauseBadge.hidden = true), forMs)
}
function showPauseGlow(on: boolean): void {
  const area = pauseArea()
  Object.assign(
    pauseGlow.style,
    area
      ? { left: `${area.x}px`, top: `${area.y}px`, width: `${area.width}px`, height: `${area.height}px` }
      : { left: '0', top: '0', width: '100vw', height: '100vh' }
  )
  pauseGlow.hidden = !on
}
function settlePause(paused: boolean): void {
  const waiters = pauseWaiters
  pauseWaiters = []
  for (const resolve of waiters) resolve(paused)
}
function setManualPause(on: boolean, instant = false): void {
  if (on === manualPause) return
  manualPause = on
  clearTimeout(pauseTimer)
  if (!on) {
    readingPause.ended()
    showPauseGlow(false)
    settlePause(false)
    showPauseBadge('Resumed', 'info', 1200)
    return
  }
  const paused = (): void => {
    if (params.get('pause') === 'refuse') {
      manualPause = false
      settlePause(false)
      showPauseBadge("Can't pause this game: no game pause backend on this system", 'warn', 4000)
      return
    }
    showPauseBadge(RESUME_HINT, 'paused')
    showPauseGlow(true)
    settlePause(true)
  }
  if (instant) return paused()
  showPauseBadge('Pausing…')
  pauseTimer = window.setTimeout(paused, PRETEND_PAUSE_MS)
}
/** Pause, resolving once paused (true) or refused (false); at once when already paused. */
function pauseAndWait(): Promise<boolean> {
  if (manualPause && !pauseBadge.hidden && pauseBadge.dataset.tone === 'paused') return Promise.resolve(true)
  const settled = new Promise<boolean>((resolve) => pauseWaiters.push(resolve))
  setManualPause(true)
  return settled
}
document.addEventListener('keydown', (event) => {
  if (event.repeat || event.metaKey || event.ctrlKey || event.altKey) return
  if (event.key === 'p' || event.key === 'P') setManualPause(!manualPause)
  // B: the controller's B, which resumes only while nothing of Kimochi's has the controller.
  else if ((event.key === 'b' || event.key === 'B') && manualPause && controller.mode === 'idle') setManualPause(false)
  else if (event.key === 'Escape' && manualPause) setManualPause(false)
})

// --------------------------------------------------------------- scenes

async function play(): Promise<void> {
  switch (scene) {
    case 'overlay-words': {
      const at = params.get('hover')?.split(',').map(Number)
      if (at?.length === 2) renderer.setPointer(at[0], at[1])
      if (flag('hints') || params.get('hints') === 'hover') {
        const hints = createOverlayHints(document.body, { onDismiss: () => undefined })
        hints.sync(true, true, 'shift', params.get('hints') === 'hover')
        hints.place(flag('windowed') ? game.area : null)
      }
      if (flag('lookup')) {
        const first = words.querySelector<HTMLElement>('.ocr-word, .ocr-group')
        const text = first?.textContent ?? ''
        if (first) await showPopup(text, first.getBoundingClientRect())
      }
      return
    }
    case 'overlay-hover': {
      const { area } = game
      new HoverOverlay(hoverHost).update({
        visible: true,
        showWindowOutline: true,
        showCropRegion: flag('crop'),
        windowImage: null,
        bounds: area,
        crop: {
          x: area.width * 0.05,
          y: area.height * 0.62,
          width: area.width * 0.9,
          height: area.height * 0.34,
          reference_width: area.width,
          reference_height: area.height
        },
        origin: { x: 0, y: 0 }
      })
      return
    }
    case 'region-select': {
      const { area } = game
      const initial = flag('initial')
        ? {
            x: Math.round(area.x + area.width * 0.05),
            y: Math.round(area.y + area.height * 0.62),
            width: Math.round(area.width * 0.9),
            height: Math.round(area.height * 0.34)
          }
        : null
      const picture = flag('picture') ? area : null
      // Started again after each commit or cancel, so the editor stays on screen.
      for (;;) {
        const selector = new RegionSelect({
          container: document.body,
          confirmLabel: params.get('label') ?? 'Save',
          alternateLabel: params.get('alternate'),
          theme,
          area: flag('windowed') ? area : null,
          initial,
          picture,
          accent: params.get('accent') === 'green' ? 'green' : 'blue',
          title: params.get('title'),
          touch: flag('touch'),
          pad: flag('pad') ? { confirm: 'A', cancel: 'B' } : null
        } as unknown as ConstructorParameters<typeof RegionSelect>[0])
        const running = selector.start()
        const stopPad = flag('pad') ? stagePad(selector) : null
        if (picture) void selector.setPicture(gamePicture(params.get('game') === 'manga' ? 'manga' : 'dialogue'))
        const result = (await running.catch(() => null)) as { local: { width: number; height: number } } | null
        stopPad?.()
        log.push({ check: 'stage-region', result })
        selector.destroy()
        if (result) toast(`Region ${Math.round(result.local.width)} × ${Math.round(result.local.height)}`)
        await pause(400)
      }
    }
    case 'controller-menu':
      await pause(100)
      return void (await controller.toggle(input))
    case 'controller-words':
    case 'controller-controls': {
      await readAlong()
      const steps = Number(params.get('step') ?? 0)
      // Along the text: down a column of vertical text, right along a line.
      const along = params.get('game') === 'manga' ? 'down' : 'right'
      for (let i = 0; i < steps; i++)
        await send(
          fullDictionary
            ? input === 'keys'
              ? 'key:ArrowRight'
              : 'right'
            : input === 'keys'
              ? `key:Arrow${along === 'down' ? 'Down' : 'Right'}`
              : along
        )
      if (fullDictionary) {
        await pause(200)
        for (let i = 0; i < Number(params.get('entry') ?? 0); i++) await send('rb')
      }
      if (params.get('unit') === 'character') await send(input === 'keys' ? 'key:Space' : 'y')
      if (params.get('cursor') === 'free') {
        await send('stick:0.7,0.2')
        await pause(220)
        await send('stick:0,0')
      }
      if (params.get('layer') === 'popup') {
        await pause(150)
        await send('a')
      }
      if (params.get('driver') === 'mouse') {
        const r = words.firstElementChild?.getBoundingClientRect()
        if (r) {
          controller.pointer(r.left - 200, r.top - 200)
          controller.pointer(r.left + 10, r.top + 10)
        }
      }
      if (scene === 'controller-controls') {
        // Put away so the sheet can be read; in the app the pop-up is its own window, and may
        // still be up over it.
        hidePopup()
        await send('view')
      }
      return
    }
    case 'controller-history':
      await controller.recentText()
      // A opens the line's menu; Read words is its first item.
      if (flag('menu') || flag('read')) {
        await pause(100)
        await send('a')
      }
      if (flag('read')) {
        await pause(100)
        await send('a')
      }
      return
    case 'hook-card':
      return void (await hookCard())
    default:
      toast(`Unknown scene: ${scene}`)
  }
}

/**
 * The Text Hooker's card (ui/hook-card.js) over the dialogue, where Auto align puts it: over the
 * game's own text, at its size, broken where the game breaks it.
 */
async function hookCard(): Promise<void> {
  const lines = [...gameHost.querySelectorAll<HTMLElement>('.game-line')]
  if (!lines.length) return toast('hook-card needs ?game=dialogue')
  // The text's own extent (a line element is as wide as the dialogue box).
  const rects = lines.map((line) => {
    const range = document.createRange()
    range.selectNodeContents(line)
    return range.getBoundingClientRect()
  })
  const fontPx = parseFloat(getComputedStyle(lines[0]).fontSize)
  const lineHeight = 1.5
  const left = Math.min(...rects.map((r) => r.left))
  const right = Math.max(...rects.map((r) => r.right))
  // Each row's text centred where the game's is.
  const top = rects[0].top + rects[0].height / 2 - (fontPx * lineHeight) / 2
  const none = (): void => undefined
  const card = createHookCard(document.body, {
    onMoved: none,
    onDrag: none,
    onTextSize: none,
    onOpacity: none,
    onSettings: none
  })
  const cards = params.get('cards')
  const look = cards === 'light' || cards === 'dark' || cards === 'blend' || cards === 'transparent' ? cards : theme
  card.show({
    text: script.lines.map(plainText).join('\n'),
    x: left,
    y: top,
    width: right - left + fontPx * 0.6,
    height: lines.length * fontPx * lineHeight,
    fontPx,
    lineHeight,
    lines: lines.length,
    theme: look,
    surface: look === 'blend' ? stageSurface.surface : undefined,
    opacity: 1
  })
  notebook?.refresh(true)
  if (flag('armed')) card.pointer(left + 4, top + 4, false, true)
  if (flag('lookup')) {
    const word = params.get('word') ?? '天気'
    // The card's rows, one text node each (hook-card.js `setText`): a word may run on into the next.
    const nodes = [...card.element.querySelectorAll('.hook-card-text .hook-card-row')]
      .map((row) => row.firstChild)
      .filter((node): node is Text => node?.nodeType === Node.TEXT_NODE)
    const whole = nodes.map((node) => node.data).join('')
    const at = whole.indexOf(word)
    if (at < 0) return toast(`No ${word} in the card`)
    /** The text node and offset at character `index` of the rows' text. */
    const point = (index: number, end: boolean): [Text, number] => {
      for (const node of nodes) {
        if (index < node.length || (end && index === node.length)) return [node, index]
        index -= node.length
      }
      return [nodes[nodes.length - 1], nodes[nodes.length - 1].length]
    }
    const range = document.createRange()
    range.setStart(...point(at, false))
    range.setEnd(...point(at + word.length, true))
    getSelection()?.removeAllRanges()
    getSelection()?.addRange(range)
    await showPopup(whole.slice(at), range.getClientRects()[0] ?? range.getBoundingClientRect())
  }
}

Object.assign(window, { __stage: { scene, send, controller, renderer, log, popup, game: () => game } })

await layOut()
let resizing: ReturnType<typeof setTimeout> | null = null
// A new size is a new scan: the text is laid out again, and a scene that the controller or the
// region editor is part way through starts over from the top.
addEventListener('resize', () => {
  if (resizing) clearTimeout(resizing)
  resizing = setTimeout(() => (scene === 'overlay-words' ? void layOut() : location.reload()), 200)
})
await play()
// Once the game is laid out, so the glow and the badge are placed over it.
if (params.get('paused') === '1') setManualPause(true, true)
