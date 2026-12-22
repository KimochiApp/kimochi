/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/**
 * Controller mode: the radial menu, and stepping through the last scan word by word with the
 * dictionary popup following along.
 *
 * Opening it takes the game's focus away (native activates Kimochi, remembering which app was
 * in front) so the stick and buttons stop reaching the game, and every way out gives it back.
 * The overlay still never needs the keyboard itself: native reports controller input and the
 * arrow keys, Return and Escape as events for as long as the mode is open.
 *
 * Modes:  idle ── menu button ──▶ menu ── Read along ──▶ words
 *           ▲                       │                     │
 *           └──── B / Escape / an action / menu button ◀──┘
 *
 * With the Text Hooker as the source the menu also has Text Hooker (`card`): the hooked text and
 * the card's settings (ui/controller-card.js), whose Move and resize (`place`) moves the card's top-left with
 * the left stick and its size with the right; A or B keeps it, as every change in the panel is kept.
 *
 * With Settings → Overlay → Game Mode's full-screen dictionary on, Read along opens `dictionary` instead of
 * `words`: the scan across the top of a dimmed screen and the lit word's dictionary below it
 * (ui/game-dictionary.js). With the Yomitan API that is Kimochi's own drawing of its entries; with
 * any other engine it is the engine's own pop-up, looked up on the lit word and placed over the
 * space below the text (`placePopup`), and driven as in `words` (step, scroll, its buttons).
 *
 * Reading (words) steps by word or, with Y, by character; the left stick moves a free cursor that
 * looks up whatever character it rests on, and the D-pad snaps back to stepping from there. A on
 * the word moves into the pop-up (`layer`): the D-pad then moves between its buttons, A presses
 * one, B comes back to the text. View shows every control. In Gaming Mode the system cursor (a
 * trackpad Steam Input maps to the mouse) is the free cursor too, drawn by Gamescope alone
 * (`followMouse`).
 */
import { BUTTON, ControllerInput, buttonName } from './controller-input.js'
import { padGlyphHtml } from './pad-layout.js'
import { RadialMenu, ICONS } from './radial-menu.js'
import { effectiveRadialMenu, radialItemsFor } from './radial-items.js'
import {
  WordCursor,
  characterUnits,
  dominantVertical,
  readingUnits,
  segmentAcross,
  runsOnInto,
  nodePosition,
  lineRects,
  offsetInNodes,
  segmentText,
  SCAN_LENGTH
} from './word-nav.js'
import { ControllerHistory } from './controller-history.js'
import { ControllerCard, nextLook, stepValue, CARD_LOOKS, hookSummary, threadChoices } from './controller-card.js'
import { stickTravel } from './region-select.js'
import { GameDictionary } from './game-dictionary.js'
import { sectionText } from './log-sections.js'
import { barHints, placeBar, readAlongBarSettings } from './read-along-bar.js'

/** How long the full-screen dictionary waits for an engine's pop-up before saying there is no entry. */
const POPUP_WAIT_MS = 1500
/** How long a lookup may take before the hint bar says it is still looking. */
const LOOKING_UP_MS = 350
/** How far up or down scrolls the engine's pop-up in the full-screen dictionary, in points. */
const POPUP_SCROLL_STEP = 120
/** Lets the menu's exit animation start before the chosen action changes the screen. */
const ACTION_DELAY_MS = 120
/**
 * Right-stick popup scrolling, in points per second: a light push creeps, a full push races.
 * Native reports the stick from its 0.25 deadzone outwards; the speed rises with the square of
 * how far past it the stick is, so the slow end has room for fine control.
 */
const SCROLL_MIN = 70
const SCROLL_MAX = 2400
const SCROLL_DEADZONE = 0.25

/**
 * The free cursor's speed, in points per second, for a left stick `magnitude` out of 1: a light
 * push creeps across a character, a full push crosses the screen in about a second. Native
 * reports the stick from its 0.25 radial deadzone outwards.
 */
const POINTER_MIN = 140
const POINTER_MAX = 1500

/**
 * Gaming Mode: how far the system cursor must move, after Read along opens or the stick last moved
 * the free cursor, before it is the free cursor (#326). Gamescope can move it a little on its own
 * as the overlay takes the input, which is not the reader reaching for the trackpad.
 */
export const MOUSE_FOLLOW = 4
/**
 * How long Gamescope shows a still cursor (SteamOS starts it with `--hide-cursor-delay 3000`). The
 * free cursor is drawn in its place from then on, so a cursor resting on a word stays in sight.
 */
export const MOUSE_IDLE_MS = 3000

export function pointerSpeed(magnitude) {
  if (magnitude < SCROLL_DEADZONE) return 0
  const t = Math.min(1, (magnitude - SCROLL_DEADZONE) / (1 - SCROLL_DEADZONE))
  return POINTER_MIN + (POINTER_MAX - POINTER_MIN) * t * t
}
/** How long the free cursor rests on a character before it is looked up, so a glide is not a flood. */
const POINTER_DWELL_MS = 70
/** How far from a character the free cursor may be and still be on it. */
const POINTER_REACH = 14

/**
 * The character the free cursor is on: the one whose rectangles (one list per character) come
 * nearest (x, y), if that is within `reach` points; -1 when none is.
 */
export function characterAt(targets, x, y, reach) {
  let best = -1
  let nearest = Infinity
  targets.forEach((rects, index) => {
    for (const rect of rects) {
      const dx = Math.max(rect.left - x, 0, x - (rect.left + rect.width))
      const dy = Math.max(rect.top - y, 0, y - (rect.top + rect.height))
      const distance = Math.hypot(dx, dy)
      if (distance < nearest) {
        nearest = distance
        best = index
      }
    }
  })
  return nearest <= reach ? best : -1
}

export function scrollSpeed(y) {
  const t = Math.min(1, Math.max(0, (Math.abs(y) - SCROLL_DEADZONE) / (1 - SCROLL_DEADZONE)))
  if (Math.abs(y) < SCROLL_DEADZONE) return 0
  return Math.sign(y) * (SCROLL_MIN + (SCROLL_MAX - SCROLL_MIN) * t * t)
}

/**
 * @param {object} context
 * @param {HTMLElement} context.host where the menu and the word cursor are drawn
 * @param {HTMLElement} context.words the text overlay's container, whose boxes hold the scan's text
 * @param {typeof import('./native.js')} context.native
 * @param {() => {hasText: boolean, autoOcr: boolean, autoAvailable: boolean, textVisible: boolean, center: {x: number, y: number}|null, area: {x: number, y: number, width: number, height: number}|null, origin: {x: number, y: number}|null, fullscreen?: boolean}} context.status
 * @param {(id: 'auto'|'pause'|'pause-scan'|'pause-read-along'|'controls'|'ocr-settings') => void} context.run carries out a menu action
 * @param {() => Promise<boolean>} context.scan scan the source, resolving once its text is applied;
 *   true when the text drawn is current even if no new scan was applied (automatic OCR caught up)
 * @param {(control: {scroll?: number, step?: number, focus?: string}) => boolean} context.popupControl scroll
 *   the open popup by `scroll` points, jump `step` definitions through it, or move the focus over
 *   its buttons (`focus`: 'enter', 'exit', 'refocus', a direction, 'press' or 'audio'; see
 *   ui/popup-focus.js), answering whether the focus request did anything
 * @param {() => boolean} [context.popupFocusable] whether the engine's popup has buttons the
 *   controller can focus (Yomitan, Hachidori; not 10ten or the Yomitan API pop-up)
 * @param {() => unknown} [context.barSettings] Read along's bar as Settings → Overlay → Read along bar
 *   has it (`readAlongBar`, ui/read-along-bar.js); status's `fullscreen` keeps it inside the source
 * @param {() => void} context.redraw redraw the text overlay (it is held visible in word mode)
 * @param {object} [context.card] the Text Hooker card (ui/overlay.js): `state()` →
 *   `{shown, autoAlign, opacity, fontPx, look, box}`, `opacities`, and the setters `setShown`,
 *   `setAutoAlign`, `textSize(step)`, `setOpacity`, `setLook`, `steer(box)` → box, `release(commit)`
 * @param {() => ((action: string, params: object) => Promise<any>)|null} context.dictionary Yomitan's backend API, once ready
 * @param {() => object} context.buttons the command buttons from settings (`controllerButtons`)
 * @param {() => unknown} [context.menuItems] the reader's menu (`controllerMenuItems`, ui/radial-items.js)
 * @param {() => string} context.popupType `yomitanSettings.popupType`: only `custom-api` (the Yomitan
 *   API pop-up) is told apart; `builtin` (Yomitan), `hachidori` and `tenten` all look up by range
 * @param {(range: Range) => Promise<boolean>} context.lookupRange open the dictionary engine's popup
 *   on a range (Yomitan's frontend, or the extension host's `lookupRange`)
 * @param {(term: string, x: number, y: number, sentence: string) => Promise<number|null|void>} context.lookupTerm open the
 *   Yomitan API pop-up on the word that starts `term`; resolves to that word's length, null when none was found
 * @param {(text: string) => Promise<unknown>} context.apiParse the Yomitan API's `/tokenize` (its parse results)
 * @param {() => ({startContainer: Node, startOffset: number, endContainer: Node, endOffset: number}|null)} [context.matchedRange]
 *   the text the open popup's lookup matched, where an extension engine marks it
 * @param {() => void} context.dismiss close whichever popup is open
 * @param {(element: HTMLElement) => ({x: number, y: number, width: number, height: number, line: number}|null)[]|null} context.charRects
 *   where each character of a word-mode box is on the source, by code unit; null in grouped mode
 * @param {(quiet: boolean) => void} context.quietText hold the text overlay's boxes unlit
 * @param {(x: number, y: number) => boolean} context.nearText whether a point is on or close to scanned text
 * @param {() => {element: HTMLElement, node: Text, text: string, vertical: boolean, box: object}[]} [context.extraUnits]
 *   text to read along that is not in the scan's boxes (the Text Hooker's card), as `readUnits` has it
 * @param {(record: object) => void} context.log
 * @param {(mode: 'idle' | 'menu' | 'words' | 'dictionary' | 'history') => void} [context.modeChanged] the menu opened, word
 *   mode started, or controller mode ended; automatic OCR stands still while it is anything but idle
 * @param {() => void} [context.left] the reader left controller mode on purpose (Back, Escape, the
 *   menu button, a mode's own shortcut again), not for another mode or because another app took the focus
 * @param {(label: string, reason: string) => void} [context.unavailable] an item's own shortcut was
 *   pressed while it cannot run (Scan with the Text Hooker): the host says why
 * @param {() => boolean} [context.padOnly] only the controller drives controller mode: keys are
 *   ignored and the hints name pad buttons (Gaming Mode)
 * @param {() => Promise<object[]>} context.history read durable recent text without publishing it
 * @param {object} [context.fullDictionary] Read along as the full-screen dictionary instead of the
 *   outline and pop-up, while `enabled()` (Settings → Overlay → Game Mode says so); `source()` says what
 *   fills it (`entries` or `popup`, ui/settings.ts `fullscreenDictionarySource`); `lookup`, `anki`
 *   and `play` serve ui/game-dictionary.js's Yomitan API entries
 * @param {(rect: {x: number, y: number, width: number, height: number}|null) => void} [context.placePopup]
 *   where the engine's pop-up must go (overlay points) instead of beside the word it looks up, for
 *   the full-screen dictionary with an engine pop-up; null puts it back to the engine's own placing
 * @param {() => boolean} [context.popupShowing] whether the engine's pop-up is showing now
 * @param {() => boolean} [context.menuTakesScreen] whether the radial menu takes the mouse over the
 *   whole overlay while it is open, rather than only over its ring
 * @param {() => (string[]|null)} [context.sections] the drawn scan's sections as the Log shows them
 *   (ui/log-sections.js `logSections`), for the full-screen dictionary; null when there are none
 */
export function createController(context) {
  const { host, native } = context
  let mode = 'idle'
  /**
   * The last few hundred things controller mode did (commands, modes, navigation), newest last, in
   * memory only: `window.__kimochiControllerTrace` for reading through a devtools inspector.
   */
  const trace = []
  globalThis.__kimochiControllerTrace = trace
  function note(what, detail) {
    trace.push({ at: Math.round(performance.now()), what, mode, ...detail })
    if (trace.length > 400) trace.splice(0, trace.length - 400)
  }
  function setMode(next) {
    if (next === mode) return
    note('mode', { next })
    mouseAnchor = lastPointer
    if (next !== 'idle') applyAppearance()
    mode = next
    context.modeChanged?.(next)
  }
  /**
   * Kimochi's appearance for the controller's surfaces (controller-variants.css): the app's
   * Light or Dark, or the system's when it follows the system. Read each time controller mode
   * opens, so a change in Settings shows the next time.
   */
  /** `#rrggbb` as "r, g, b", for an `rgba(var(--x), a)` colour; null for anything else. */
  function hexTriplet(hex) {
    return typeof hex === 'string' && /^#[0-9a-f]{6}$/i.test(hex)
      ? [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16)).join(', ')
      : null
  }
  function applyAppearance() {
    const appearance = context.appearance?.()
    const theme =
      appearance === 'light' || appearance === 'dark'
        ? appearance
        : globalThis.matchMedia?.('(prefers-color-scheme: light)').matches
          ? 'light'
          : 'dark'
    if (host.dataset) host.dataset.cmTheme = theme
    // The radial menu in its colour (Settings → Overlay → Radial menu; the highlight's until chosen).
    const ring = hexTriplet(context.ringColor?.())
    if (ring) host.style?.setProperty?.('--cm-ring-rgb', ring)
    else host.style?.removeProperty?.('--cm-ring-rgb')
    // The word outline in the highlight's colour (Settings → Overlay → Overlay appearance), so the
    // selected word reads as the highlight under it, stronger (controller-variants.css `.cm-word`).
    const highlight = hexTriplet(context.highlightColor?.())
    if (highlight) host.style?.setProperty?.('--cm-hl-rgb', highlight)
    else host.style?.removeProperty?.('--cm-hl-rgb')
    // And its base: the ring's colour behind the icons, how opaque, and the tone drawn on it.
    // (`ringBase`: ui/settings.ts `radialBaseVars`, worked out by the host page.)
    const base = context.ringBase?.()
    if (base) {
      host.style?.setProperty?.('--cm-base-rgb', base.rgb)
      host.style?.setProperty?.('--cm-base-alpha', base.alpha)
    }
    if (host.dataset) host.dataset.cmRingTone = base?.tone ?? 'dark'
  }
  /** How the mode was opened, so the hints name the right buttons. */
  let input = 'pad'
  /** The cursor the outline shows: the word cursor, or the character one (by character, or the free cursor). */
  let cursor = null
  let wordCursor = null
  let charCursor = null
  /** What the D-pad steps by; kept across scans and readings for the session. */
  let unit = 'word'
  /** Where A, B and the D-pad act: the text, or the buttons of the dictionary pop-up. */
  let layer = 'text'
  /** The free cursor: where it is (overlay points), the stick driving it, the frame loop moving it. */
  const pointer = {
    active: false,
    x: 0,
    y: 0,
    stick: { x: 0, y: 0 },
    frame: null,
    at: 0,
    element: null,
    targets: null,
    char: -1,
    dwell: null,
    /** Gaming Mode: the system cursor is the free cursor now (`followMouse`). */
    mouse: false,
    /** Draws ours once the system cursor has rested long enough for Gamescope to hide it. */
    idle: null
  }
  /** The full list of controls (View), while it is open. */
  let sheet = null
  let highlight = null
  let hud = null
  /**
   * Who is reading in word mode: the controller, with the outline and its popup, or the mouse,
   * hovering and clicking the text as usual. Either takes over from the other just by being
   * used, so neither can lock the other out.
   */
  let driver = 'controller'
  /** Where the pointer was when the controller took over, so a nudge is not taken as a takeover. */
  let pointerAnchor = null
  /** How far the pointer must move, near the text, before the mouse takes over. */
  const MOUSE_TAKEOVER = 24
  let lastPointer = null
  /** Gaming Mode: where the system cursor was when it last stopped being the free cursor. */
  let mouseAnchor = null
  let historical = false
  const history = new ControllerHistory(host, {
    onRead: () => void readHistory(),
    onBack: () => void backToHistory(),
    onClose: () => void close()
  })
  /** Right-stick scrolling: the stick's lean, and the frame loop applying it. */
  let scrollLean = 0
  let scrollFrame = null
  let scrollAt = 0
  /** Bumped on every exit, so a segmentation that finishes late cannot reopen word mode. */
  let generation = 0

  /** Read along's full-screen look (mode `dictionary`), when the overlay offers it. */
  const fullView = context.fullDictionary
    ? new GameDictionary(host, {
        lookup: (term, options) => context.fullDictionary.lookup(term, options),
        anki: () => context.fullDictionary.anki(),
        play: (item) => context.fullDictionary.play(item),
        glyph: (action) => glyphOf(action),
        input: () => input,
        onClose: () => void (historical ? backToHistory() : close()),
        log: (record) => context.log(record),
        lookupInPopup: (range, rect, request) => popupLookup(range, rect, request),
        popupFocusable: () => Boolean(context.popupFocusable?.())
      })
    : null

  /** The full-screen dictionary is showing the engine's own pop-up, not the Yomitan API's entries. */
  const enginePopup = () => mode === 'dictionary' && fullView?.source === 'popup'

  const menu = new RadialMenu(host, {
    onChoose: (id) => void choose(id),
    onClose: () => void close(),
    wholeScreen: () => Boolean(context.menuTakesScreen?.())
  })
  const controls = new ControllerInput((command) => {
    if (command.type !== 'aim' && command.type !== 'scroll' && command.type !== 'rstick') note('command', command)
    void handle(command)
  })

  // The menu's own button combination closes it again, so it has to be known here.
  void native.hotkeysLoad?.().then((hotkeys) => {
    const binding = hotkeys?.openControllerMenu
    const chord = binding?.gamepadButtons ?? (Number.isInteger(binding?.gamepadButton) ? [binding.gamepadButton] : [])
    controls.setMenuChord(chord)
  })

  void native.listen('controller-nav', ({ payload }) => {
    if (payload?.pressed?.length || payload?.released?.length)
      note('nav-event', { pressed: payload.pressed, released: payload.released })
    if (mode === 'idle') return
    if (payload?.pressed?.length) input = 'pad'
    controls.nav(payload)
  })
  // Native ended navigation because another app came to the front: its keys are already
  // given back, so just leave controller mode quietly.
  void native.listen('controller-nav-cancel', ({ payload } = {}) => {
    note('nav-cancel')
    context.log({ check: 'controller-cancelled', reason: payload?.reason ?? 'focus-elsewhere' })
    void end()
  })
  /** A menu key (`controller-key` payload), from native or the overlay's own key events. */
  function takeKey(payload) {
    if (mode === 'idle' || context.padOnly?.()) return
    if (payload?.type === 'keydown') input = 'keys'
    controls.key(payload)
  }
  void native.listen('controller-key', ({ payload }) => takeKey(payload))

  async function setNav(active) {
    note('nav', { active })
    try {
      await native.controllerNav(active)
    } catch (error) {
      context.log({
        check: 'controller-nav-failed',
        active,
        error: String(error?.message ?? error)
      })
    }
  }

  /**
   * Every action the menu can show, as it stands now, keyed by id; the reader's menu
   * (`controllerMenuItems`, ui/radial-items.js) picks which and in what order.
   */
  function menuCatalog(status) {
    // With the Text Hooker as the source the text comes from the game: nothing to scan, and no
    // Auto OCR to turn on or off. Read along reads the hooked line.
    const hooked = Boolean(status.hooked)
    return {
      scan: { id: 'scan', label: 'Scan', icon: ICONS.scan, enabled: !hooked, unavailable: 'Not with the Text Hooker' },
      dictionary: {
        id: 'dictionary',
        label: 'Read along',
        icon: ICONS.dictionary,
        enabled: status.hasText,
        lit: status.hasText,
        unavailable: hooked ? 'No line yet' : 'Scan first'
      },
      auto: {
        id: 'auto',
        label: 'Auto OCR',
        icon: ICONS.auto,
        enabled: !hooked && status.autoAvailable,
        detail: hooked ? undefined : status.autoOcr ? 'On' : 'Off',
        unavailable: hooked ? 'Not with the Text Hooker' : 'Not in Quick Shot'
      },
      card: {
        id: 'card',
        label: 'Text Hooker',
        icon: ICONS.card,
        enabled: hooked && Boolean(context.card),
        detail: hooked && context.card && !context.card.state().shown ? 'Card hidden' : undefined,
        unavailable: 'Only with the Text Hooker'
      },
      history: {
        id: 'history',
        label: 'Recent text',
        icon: ICONS.history,
        enabled: typeof context.history === 'function',
        unavailable: 'Open recent text in Kimochi'
      },
      controls: { id: 'controls', label: 'Kimochi', icon: ICONS.app, enabled: true },
      'ocr-settings': {
        id: 'ocr-settings',
        label: hooked ? 'App settings' : 'OCR settings',
        icon: ICONS.settings,
        enabled: true
      },
      pause: {
        id: 'pause',
        label: 'Pause game',
        icon: ICONS.pause,
        // Whatever the source: a hooked game can be paused as well as one being scanned.
        enabled: true,
        lit: Boolean(status.manualPause),
        detail: status.manualPause ? 'On' : 'Off'
      },
      // With the Text Hooker there is nothing to scan: both pause and read along the hooked line
      // (the host runs Read along for either), once there is one. Pause & scan is not in the
      // hooker's menu (ui/radial-items.js), so only its shortcut gets here.
      'pause-scan': {
        id: 'pause-scan',
        label: 'Pause & scan',
        icon: ICONS.pauseScan,
        enabled: !hooked || status.hasText,
        unavailable: 'No line yet'
      },
      'pause-read-along': {
        id: 'pause-read-along',
        label: 'Pause & read along',
        icon: ICONS.pauseReadAlong,
        enabled: !hooked || status.hasText,
        unavailable: 'No line yet'
      },
      // Quick Shot draws over the whole screen, whatever the source.
      'quick-shot': { id: 'quick-shot', label: 'Quick Shot', icon: ICONS.quickShot, enabled: true }
    }
  }

  function menuItems() {
    const status = context.status()
    const catalog = menuCatalog(status)
    // Without the card's panel here (GNOME's controller host) the Text Hooker item has nothing to open.
    const configured = effectiveRadialMenu(context.menuItems?.()).filter((id) => id !== 'card' || context.card)
    // Items that only apply to the other kind of source are left out; a menu of nothing but those
    // shows them all, unavailable, rather than an empty ring.
    return radialItemsFor(configured, Boolean(status.hooked)).map(({ id, inapplicable }) =>
      inapplicable ? { ...catalog[id], enabled: false, lit: false } : catalog[id]
    )
  }

  /**
   * Run a menu item without the menu: its shortcut (`hotkeys.menu…`). Pressed again while its
   * own mode is open, it closes it, as the menu button does; pressed while another mode is open,
   * that one closes first. Read along with no text yet scans first, as Scan does.
   */
  async function runItem(id) {
    // Scan & read along uses the hooked line. Resolve before checking which shortcut closes the reader.
    if (id === 'scan' && context.status().hooked) id = 'dictionary'
    if (mode !== 'idle') {
      const own = { dictionary: ['words', 'dictionary'], history: ['history'], card: ['card', 'place'] }[id] ?? []
      const was = mode
      if (own.includes(was)) return close()
      await end()
    }
    const status = context.status()
    let item = menuCatalog(status)[id]
    if (id === 'dictionary' && item && !item.enabled && !status.hooked) item = menuCatalog(status).scan
    if (!item?.enabled) {
      context.log({ check: 'controller-item-unavailable', id, reason: item?.unavailable ?? 'unknown' })
      // Its shortcut did nothing: say why, or the button reads as broken.
      if (item?.unavailable) context.unavailable?.(item.label, item.unavailable)
      return
    }
    input = 'pad'
    applyAppearance()
    controls.setButtons(context.buttons())
    // These open a mode of their own, which takes the controller from the game; the rest act and
    // leave it alone (Scan takes it once its text is in).
    if (item.id === 'dictionary' || item.id === 'history' || item.id === 'card') await setNav(true)
    context.log({ check: 'controller-item-direct', id: item.id })
    return choose(item.id)
  }

  async function openHistory() {
    menu.close()
    setMode('history')
    controls.reset()
    const ticket = ++generation
    try {
      const entries = await context.history()
      if (ticket !== generation || mode !== 'history') return
      const center = context.status().center ?? {
        x: window.innerWidth / 2,
        y: window.innerHeight / 2
      }
      history.show(entries, center)
    } catch (error) {
      context.log({
        check: 'controller-history-failed',
        error: String(error?.message ?? error)
      })
      if (ticket === generation) await close()
    }
  }

  async function readHistory() {
    if (mode !== 'history' || !history.read()) return
    historical = true
    await enterWords()
  }

  function backToHistory() {
    if (!historical) return
    generation++
    scroll(0)
    if (mode === 'dictionary') leaveDictionary()
    else leaveWords()
    historical = false
    setMode('history')
    controls.reset()
    history.showList()
  }

  async function openMenu(how = 'pad') {
    input = how
    applyAppearance()
    controls.setButtons(context.buttons())
    const status = context.status()
    const center = status.center ?? {
      x: window.innerWidth / 2,
      y: window.innerHeight / 2
    }
    const items = menuItems()
    // With automatic OCR on (or the Text Hooker, whose line is always current) the text is
    // usually already current, so reading along is the likely choice: start on it, and A alone
    // opens it.
    const initial =
      (status.autoOcr || status.hooked) && status.hasText ? items.findIndex((i) => i.id === 'dictionary') : -1
    menu.show(center, items, input, initial)
    if (mode === 'idle') await setNav(true)
    setMode('menu')
    controls.reset()
  }

  /**
   * The reader left controller mode (Back, Escape, the menu button, a mode's own shortcut again):
   * `end`, and the host is told (`context.left`).
   */
  async function close() {
    if (mode === 'idle') return
    await end()
    context.left?.()
  }

  /**
   * Leave controller mode entirely and give the game its focus back. On its own for the passing
   * ends, where one mode makes way for the next or another app took the focus: `close` otherwise.
   */
  async function end() {
    if (mode === 'idle') return
    generation++
    const wasWords = mode === 'words' || mode === 'dictionary'
    // Also from the radial menu opened over the full-screen view, which is still up beneath it.
    leaveDictionary()
    setMode('idle')
    controls.reset()
    scroll(0)
    menu.close()
    // Finished reading. The overlay's own switch is left as the reader set it: with Show
    // overlay off the text goes now that reading no longer holds it, and with it on it stays.
    if (wasWords) leaveWords()
    historical = false
    history.remove()
    leavePlace(true)
    cardPanel.remove()
    context.redraw?.()
    await setNav(false)
  }

  async function choose(id) {
    if (id === 'history') return openHistory()
    if (id === 'card') return openCard()
    if (id === 'dictionary') {
      menu.close()
      return enterWords()
    }
    // Gaming Mode transfers the live input lease to controls before the radial
    // closes. Releasing first lets the game receive input during the handoff.
    if (context.panelInputHandoff && (id === 'controls' || id === 'ocr-settings')) {
      try {
        await context.run(id)
      } finally {
        await end()
      }
      return
    }
    await end()
    await new Promise((resolve) => setTimeout(resolve, ACTION_DELAY_MS))
    if (id !== 'scan') return context.run(id)
    // Scan, then read: once the text is in, go straight to its first word. The game keeps its
    // focus while the scan runs, so it is captured as it looks when it is in front. With
    // automatic OCR on, the scan catches the loop up instead, and when the text drawn is
    // already current (`fresh`) there is nothing new to wait for: straight into reading.
    // The text is going straight into reading, so it lands quiet, as reading draws it: lit by the
    // pointer for a moment and then put out by `enterWords` read as the overlay flickering.
    context.quietText(true)
    const before = context.status().scanId
    let fresh
    try {
      fresh = await context.scan()
    } catch (error) {
      unquiet()
      throw error
    }
    const after = context.status()
    if (mode !== 'idle' || !after.hasText || (after.scanId === before && !fresh)) return void unquiet()
    await setNav(true)
    if (mode !== 'idle') return void unquiet()
    input = 'pad'
    controls.reset()
    await enterWords()
  }

  /** The text back to its ordinary look, unless reading (which holds it quiet) took over meanwhile. */
  function unquiet() {
    if (mode === 'idle') context.quietText(false)
  }

  function handle(command) {
    if (command.type === 'menu') return void close()
    if (mode === 'menu') {
      if (command.type === 'aim') menu.aim(command.x, command.y)
      else if (command.type === 'dir' && command.source !== 'stick' && !command.repeat) menu.direction(command.dir)
      else if (command.type === 'confirm') {
        if (menu.selected < 0) return void close()
        menu.confirm()
      } else if (command.type === 'cancel') void close()
      return
    }
    if (mode === 'card') {
      if (command.type === 'cancel') return cardPanel.inThreads ? cardPanel.back() : void close()
      if (command.type === 'confirm') return void cardPanel.activate()
      if (command.type === 'dir') return void cardPanel.direction(command.dir)
      return
    }
    if (mode === 'place') {
      if (command.type === 'aim') return void steerWith('left', command.x, command.y)
      if (command.type === 'rstick') return void steerWith('right', command.x, command.y)
      if (command.type === 'dir' && command.source !== 'stick') return void nudge(command.dir)
      // Kept either way, as every change in the panel is kept the moment it is made.
      if (command.type === 'confirm' || command.type === 'cancel') return void finishPlace(true)
      return
    }
    if (mode === 'history') {
      if (command.type === 'cancel') return void close()
      if (command.type === 'confirm') return void readHistory()
      if (command.type === 'dir') history.move(command.dir)
      if (command.type === 'scroll') history.content?.scrollBy(0, -command.y * 80)
      return
    }
    if (mode === 'dictionary') {
      // The left stick points at the text's words; a step from the D-pad carries on from there.
      if (command.type === 'aim') return void aimPointer(command.x, command.y)
      if (command.type === 'dir' && command.source !== 'stick') hidePointer()
    }
    if (enginePopup()) return void dictionaryPopupCommand(command)
    if (mode === 'dictionary') {
      if (command.type === 'cancel') return historical ? backToHistory() : void close()
      if (command.type === 'dir' && command.source !== 'stick') return void fullView.move(command.dir)
      if (command.type === 'step') return fullView.step(command.delta)
      if (command.type === 'scroll') return void scroll(command.y)
      if (command.type === 'confirm') return void fullView.confirm()
      if (command.type === 'audio') return void fullView.audio()
      return
    }
    if (mode === 'words') {
      // The list of controls is on top of everything: its own button or B puts it away.
      if (sheet) {
        if (command.type === 'help' || command.type === 'cancel') hideSheet()
        return
      }
      if (command.type === 'help') return void showSheet()
      if (command.type === 'cancel') {
        if (layer === 'popup') return void leavePopup()
        return historical ? backToHistory() : void close()
      }
      // The mouse had the text: any button or direction hands it back to the controller, at the
      // word it was on, and does nothing more — the reader is only picking it back up.
      if (driver === 'mouse') {
        const deliberate =
          command.type === 'dir' ||
          command.type === 'confirm' ||
          command.type === 'step' ||
          command.type === 'unit' ||
          command.type === 'audio' ||
          (command.type === 'aim' && (command.x !== 0 || command.y !== 0)) ||
          (command.type === 'scroll' && command.y !== 0)
        if (deliberate) takeOver('controller')
        return
      }
      if (command.type === 'aim') return void aimPointer(command.x, command.y)
      if (command.type === 'dir') {
        // The left stick drives the free cursor, not steps.
        if (command.source === 'stick') return
        if (layer === 'popup') {
          if (!context.popupControl({ focus: command.dir })) bumpHud()
          return
        }
        if (pointer.active) return void snapToPointer()
        return void moveTo(() => cursor?.move(command.dir))
      }
      if (command.type === 'step') {
        context.log({
          check: 'controller-definition-jump',
          delta: command.delta
        })
        context.popupControl({ step: command.delta })
        // The focus follows to the entry the jump lands on, once it has scrolled there.
        if (layer === 'popup')
          setTimeout(() => {
            if (layer === 'popup') context.popupControl({ focus: 'refocus' })
          }, 180)
        return
      }
      if (command.type === 'scroll') return void scroll(command.y)
      if (command.type === 'confirm') {
        if (layer === 'popup') {
          if (!context.popupControl({ focus: 'press' })) bumpHud()
          return
        }
        if (context.popupFocusable?.() && context.popupControl({ focus: 'enter' })) {
          layer = 'popup'
          context.log({ check: 'controller-popup-focus', entered: true })
          showHud(null)
          return
        }
        return void lookup()
      }
      if (command.type === 'unit') {
        if (layer === 'popup') return
        return void toggleUnit()
      }
      if (command.type === 'audio') {
        if (!context.popupControl({ focus: 'audio' })) bumpHud()
      }
    }
  }

  // --- the Text Hooker card's panel, and placing the card -----------------------------

  const cardPanel = new ControllerCard(host, {
    rows: () => cardRows(),
    threads: () => threadChoices(context.card.hook?.()),
    onPick: (key) => {
      context.log({ check: 'controller-card-thread', key: key ?? 'auto' })
      void context.card.selectThread?.(key)
    },
    onActivate: (id) => void cardActivate(id),
    onChange: (id, step) => void cardChange(id, step),
    onClose: () => void close()
  })
  /** Placing the card: its box as steered, each stick's lean, and the frame moving it. */
  const place = { box: null, moved: false, left: { x: 0, y: 0 }, right: { x: 0, y: 0 }, frame: null, at: 0, bar: null }

  function cardRows() {
    const card = context.card.state()
    const look = CARD_LOOKS.find((l) => l.value === card.look) ?? CARD_LOOKS[0]
    const transparent = card.look === 'transparent'
    const hook = hookSummary(context.card.hook?.())
    return [
      {
        id: 'hook',
        label: 'Hooked text',
        kind: 'hook',
        value: hook.enabled ? '›' : '',
        enabled: hook.enabled,
        hook,
        detail: hook.how
      },
      {
        id: 'shown',
        label: 'Show card',
        kind: 'toggle',
        on: card.shown,
        detail: card.shown ? undefined : 'Hidden over the game. Read along still shows the line while you read.'
      },
      {
        id: 'place',
        label: 'Move and resize',
        kind: 'action',
        value: '›',
        // A Transparent card stays auto-aligned (ui/settings.ts `hookCardLocksAutoAlign`).
        enabled: !transparent,
        detail: transparent ? undefined : card.autoAlign ? 'Turns Auto align off.' : undefined
      },
      {
        id: 'align',
        label: 'Auto align',
        kind: 'toggle',
        on: card.autoAlign,
        enabled: !transparent,
        detail: transparent
          ? "Always on while the card's look is Transparent, so the hidden card stays on the game's text."
          : card.autoAlign
            ? "The card sits on the game's text."
            : undefined
      },
      { id: 'size', label: 'Text size', kind: 'step', value: card.fontPx ? `${Math.round(card.fontPx)} px` : '—' },
      { id: 'opacity', label: 'Background', kind: 'step', value: `${Math.round(card.opacity * 100)}%` },
      { id: 'look', label: 'Look', kind: 'step', value: look.label }
    ]
  }

  /** A setting changed: the panel shows it once the overlay has it (the setting round-trips). */
  async function cardSettled(change) {
    try {
      await change
    } finally {
      cardPanel.render()
      setTimeout(() => mode === 'card' && cardPanel.render(), 120)
    }
  }

  async function cardActivate(id) {
    const card = context.card.state()
    if (id === 'shown') return cardSettled(context.card.setShown(!card.shown))
    const locked = card.look === 'transparent'
    if (id === 'align') return locked ? undefined : cardSettled(context.card.setAutoAlign(!card.autoAlign))
    if (id === 'place') return locked ? undefined : enterPlace()
  }

  async function cardChange(id, step) {
    const card = context.card.state()
    if (id === 'shown' || id === 'align') return cardActivate(id)
    if (id === 'size') return cardSettled(context.card.textSize(step))
    if (id === 'opacity') {
      const levels = [...context.card.opacities].sort((a, b) => a - b)
      return cardSettled(context.card.setOpacity(stepValue(levels, card.opacity, step)))
    }
    if (id === 'look') return cardSettled(context.card.setLook(nextLook(card.look, step)))
  }

  async function openCard() {
    menu.close()
    setMode('card')
    controls.reset()
    // Held up while the panel is open, shown or not, so what changes can be seen.
    context.redraw?.()
    cardPanel.show(context.card.state().box)
    context.log({ check: 'controller-card', open: true })
  }

  function enterPlace() {
    const box = context.card.state().box
    if (!box) return cardPanel.refuse()
    place.box = context.card.steer(box) ?? box
    place.left = { x: 0, y: 0 }
    place.right = { x: 0, y: 0 }
    cardPanel.hide()
    setMode('place')
    controls.reset()
    place.bar = document.createElement('div')
    place.bar.className = 'cm-hud cm-place-bar'
    place.bar.innerHTML =
      `<span class="cm-hint"><kbd class="cm-glyph">L</kbd>Move</span>` +
      `<span class="cm-hint"><kbd class="cm-glyph">R</kbd>Resize</span>` +
      `<span class="cm-hint"><kbd class="cm-glyph">✥</kbd>Nudge</span>` +
      `<span class="cm-hint"><kbd class="cm-glyph cm-confirm">${padGlyphHtml(buttonName(BUTTON.south))}</kbd>Done</span>`
    host.append(place.bar)
    context.log({ check: 'controller-card-place', active: true })
  }

  /** A stick leaned: the card moves (left) or resizes (right) for as long as it is. */
  function steerWith(stick, x, y) {
    place[stick] = { x, y }
    if (place.frame === null) {
      place.at = performance.now()
      place.frame = requestAnimationFrame(tickPlace)
    }
  }

  function tickPlace(now) {
    place.frame = null
    if (mode !== 'place' || !place.box) return
    const seconds = Math.min(0.05, (now - place.at) / 1000)
    place.at = now
    const { left, right } = place
    // y is up on the sticks, down on the screen. The right stick drags the bottom-right corner.
    const next = {
      x: place.box.x + stickTravel(left.x, seconds),
      y: place.box.y - stickTravel(left.y, seconds),
      width: place.box.width + stickTravel(right.x, seconds),
      height: place.box.height - stickTravel(right.y, seconds)
    }
    const moving = [left.x, left.y, right.x, right.y].some((v) => stickTravel(v, 1) !== 0)
    if (moving) place.moved = true
    place.box = context.card.steer(next) ?? next
    if (moving) place.frame = requestAnimationFrame(tickPlace)
  }

  /** The D-pad nudges the card a few points at a time. */
  function nudge(dir) {
    if (!place.box) return
    const step = 4
    const [dx, dy] = { up: [0, -step], down: [0, step], left: [-step, 0], right: [step, 0] }[dir] ?? [0, 0]
    place.moved = true
    place.box = context.card.steer({ ...place.box, x: place.box.x + dx, y: place.box.y + dy }) ?? place.box
  }

  /**
   * Out of placing: the card kept where it is (`commit`; only if it moved, as a move by hand turns
   * Auto align off) or put back.
   */
  function leavePlace(commit) {
    if (place.frame !== null) cancelAnimationFrame(place.frame)
    place.frame = null
    place.bar?.remove()
    place.bar = null
    if (!place.box) return
    const moved = place.moved
    place.box = null
    place.moved = false
    context.card?.release(commit && moved)
    context.log({ check: 'controller-card-place', active: false, kept: commit })
  }

  function finishPlace(commit) {
    leavePlace(commit)
    setMode('card')
    controls.reset()
    context.redraw?.()
    cardPanel.reveal()
    setTimeout(() => mode === 'card' && cardPanel.render(), 150)
  }

  // --- the pop-up's buttons, and the list of controls ------------------------------

  /** Back from the pop-up's buttons to the text, the popup left open. */
  function leavePopup() {
    if (layer !== 'popup') return
    layer = 'text'
    context.popupControl({ focus: 'exit' })
    showHud(null)
  }

  /** A nudge on the hint bar: that press had nothing to do (no button that way, no audio). */
  function bumpHud() {
    if (!hud) return
    hud.classList.remove('cm-hud-bump')
    void hud.offsetWidth
    hud.classList.add('cm-hud-bump')
  }

  function showSheet() {
    if (sheet) return
    sheet = document.createElement('div')
    sheet.className = 'cm-sheet'
    sheet.setAttribute('role', 'dialog')
    sheet.setAttribute('aria-label', 'Controller controls')
    const { area } = context.status()
    if (area) {
      sheet.style.left = `${area.x + area.width / 2}px`
      sheet.style.top = `${area.y + area.height / 2}px`
    }
    sheet.innerHTML = sheetHtml()
    host.append(sheet)
    context.log({ check: 'controller-controls-sheet', open: true })
  }

  function hideSheet() {
    if (!sheet) return
    const leaving = sheet
    sheet = null
    leaving.classList.add('cm-leaving')
    setTimeout(() => leaving.remove(), 200)
  }

  // --- word and character steps, and the free cursor -------------------------------

  /** Step by word, or by character, from where the outline is. */
  function toggleUnit() {
    const next = unit === 'word' ? 'char' : 'word'
    const target = next === 'word' ? wordCursor : charCursor
    if (!target?.words.length) return void bumpHud()
    unit = next
    const at = cursor?.current
    if (at) target.seek(at.unit, at.start)
    hidePointer()
    cursor = target
    context.log({ check: 'controller-unit', unit })
    render()
    void lookup()
  }

  /** The free cursor shown and ready to move, from the text or the pop-up; false when there is no text. */
  function readyPointer() {
    if (mode === 'dictionary') {
      if (!fullView?.open || fullView.index < 0) return false
      if (fullView.layer === 'popup') {
        context.popupControl({ focus: 'exit' })
        fullView.setLayer('text')
      }
    } else if (!charCursor?.words.length) return false
    if (layer === 'popup') leavePopup()
    if (!pointer.active) startPointer()
    return true
  }

  /** The left stick moved: start, steer or rest the free cursor. */
  function aimPointer(x, y) {
    pointer.stick = { x, y }
    if (x === 0 && y === 0) return
    if (!readyPointer()) return
    // From where the system cursor left it, drawn again; the system cursor must move afresh to
    // take it back.
    if (pointer.mouse) {
      pointer.mouse = false
      clearTimeout(pointer.idle)
      pointer.element?.classList.remove('cm-free-cursor-mouse')
      mouseAnchor = lastPointer
    }
    if (pointer.frame === null) {
      pointer.at = performance.now()
      pointer.frame = requestAnimationFrame(tickPointer)
    }
  }

  function startPointer() {
    pointer.active = true
    pointer.char = -1
    if (mode === 'dictionary') {
      // From the lit word, which is already looked up.
      const at = fullView.wordCenter(fullView.index)
      const area = fullView.sentenceRect()
      pointer.char = `${fullView.index}:${fullView.offset ?? 0}`
      pointer.x = at?.x ?? (area ? area.x + area.width / 2 : window.innerWidth / 2)
      pointer.y = at?.y ?? (area ? area.y + area.height / 2 : window.innerHeight / 2)
      if (!pointer.element) {
        pointer.element = document.createElement('div')
        pointer.element.className = 'cm-free-cursor'
        host.append(pointer.element)
      }
      placePointer()
      context.log({ check: 'controller-pointer', active: true, view: 'dictionary' })
      return
    }
    // From the middle of the word the outline is on, so the cursor picks up where the reader is.
    const word = cursor?.current
    const range = word ? rangeFor(word) : null
    const rect = range ? wordRect(range) : null
    const { area } = context.status()
    pointer.x = rect ? rect.left + rect.width / 2 : area ? area.x + area.width / 2 : window.innerWidth / 2
    pointer.y = rect ? rect.top + rect.height / 2 : area ? area.y + area.height / 2 : window.innerHeight / 2
    if (!pointer.element) {
      pointer.element = document.createElement('div')
      pointer.element.className = 'cm-free-cursor'
      host.append(pointer.element)
    }
    placePointer()
    cursor = charCursor
    context.log({ check: 'controller-pointer', active: true })
    showHud(null)
  }

  function tickPointer(now) {
    const { x, y } = pointer.stick
    const magnitude = Math.hypot(x, y)
    if (!pointer.active || (mode !== 'words' && mode !== 'dictionary') || magnitude === 0) {
      pointer.frame = null
      return
    }
    const seconds = Math.min(0.05, (now - pointer.at) / 1000)
    pointer.at = now
    const speed = pointerSpeed(magnitude) * seconds
    // y is up on the stick, down on the screen.
    pointer.x += (x / magnitude) * speed
    pointer.y -= (y / magnitude) * speed
    settlePointer()
    pointer.frame = requestAnimationFrame(tickPointer)
  }

  /**
   * Gaming Mode: the system cursor moved, overlay-local (#326). Steam Input maps a trackpad to the
   * mouse for a game, and Gamescope draws that cursor over Read along, so it is the free cursor:
   * the character under it is looked up once it rests there, as under the stick's. Ours is not
   * drawn meanwhile (two cursors would disagree), and the stick carries on from this point.
   * Unlike the stick's, it is not kept to the text: it goes where the reader puts it. Once it has
   * rested long enough for Gamescope to hide it, ours is drawn on the same spot instead.
   */
  function followMouse(x, y) {
    if (!readyPointer()) return
    if (!pointer.mouse) {
      pointer.mouse = true
      pointer.stick = { x: 0, y: 0 }
      if (pointer.frame !== null) cancelAnimationFrame(pointer.frame)
      pointer.frame = null
      pointer.element?.classList.add('cm-free-cursor-mouse')
      context.log({ check: 'controller-pointer-mouse', x: Math.round(x), y: Math.round(y), view: mode })
    }
    pointer.x = x
    pointer.y = y
    pointer.element?.classList.add('cm-free-cursor-mouse')
    clearTimeout(pointer.idle)
    pointer.idle = setTimeout(() => {
      if (pointer.mouse) pointer.element?.classList.remove('cm-free-cursor-mouse')
    }, MOUSE_IDLE_MS)
    placePointer()
    hoverPointer()
  }

  /** The free cursor kept to the text (scrolling the full-screen text under it), drawn, and looking up. */
  function settlePointer() {
    const { area } = context.status()
    const room = mode === 'dictionary' ? fullView.sentenceRect() : area
    const bounds = room ?? { x: 0, y: 0, width: window.innerWidth, height: window.innerHeight }
    // Pushed past the top or bottom of the full-screen text: the text scrolls under the cursor.
    if (mode === 'dictionary') {
      const over =
        pointer.y < bounds.y
          ? pointer.y - bounds.y
          : pointer.y > bounds.y + bounds.height
            ? pointer.y - bounds.y - bounds.height
            : 0
      if (over) fullView.scrollSentence(over)
    }
    pointer.x = Math.max(bounds.x, Math.min(bounds.x + bounds.width, pointer.x))
    pointer.y = Math.max(bounds.y, Math.min(bounds.y + bounds.height, pointer.y))
    placePointer()
    hoverPointer()
  }

  function placePointer() {
    if (pointer.element) pointer.element.style.transform = `translate(${pointer.x}px, ${pointer.y}px)`
  }

  /** Where every character is, once per reading: the free cursor finds what it is on from these. */
  function pointerTargets() {
    if (!pointer.targets) {
      pointer.targets = charCursor.words.map((word) => {
        const range = rangeFor(word)
        return range ? wordSegments(word, range) : []
      })
    }
    return pointer.targets
  }

  /** The character under the free cursor, looked up once the cursor rests on it. */
  function hoverPointer() {
    if (mode === 'dictionary') {
      // A character, as in the pop-up style: a lookup can start inside a word split wrongly.
      const point = fullView.pointAt(pointer.x, pointer.y, POINTER_REACH)
      const key = point ? `${point.index}:${point.offset}` : null
      if (!key || key === pointer.char) return
      pointer.char = key
      clearTimeout(pointer.dwell)
      pointer.dwell = setTimeout(() => {
        if (pointer.active && mode === 'dictionary' && pointer.char === key) fullView.select(point.index, point.offset)
      }, POINTER_DWELL_MS)
      return
    }
    const index = characterAt(pointerTargets(), pointer.x, pointer.y, POINTER_REACH)
    if (index < 0 || index === pointer.char) return
    pointer.char = index
    charCursor.index = index
    cursor = charCursor
    render()
    clearTimeout(pointer.dwell)
    pointer.dwell = setTimeout(() => {
      if (pointer.active && charCursor?.index === index) void lookup()
    }, POINTER_DWELL_MS)
  }

  /** The D-pad after the free cursor: carry on stepping from the character it was on. */
  function snapToPointer() {
    const at = charCursor?.current
    hidePointer()
    cursor = unit === 'word' ? wordCursor : charCursor
    if (at) cursor.seek(at.unit, at.start)
    render()
    void lookup()
  }

  function hidePointer() {
    if (!pointer.active) return
    pointer.active = false
    pointer.mouse = false
    clearTimeout(pointer.idle)
    mouseAnchor = lastPointer
    clearTimeout(pointer.dwell)
    pointer.dwell = null
    if (pointer.frame !== null) cancelAnimationFrame(pointer.frame)
    pointer.frame = null
    const leaving = pointer.element
    pointer.element = null
    leaving?.classList.add('cm-leaving')
    setTimeout(() => leaving?.remove(), 200)
    context.log({ check: 'controller-pointer', active: false })
  }

  // --- word mode -------------------------------------------------------------

  /**
   * The scan's text in reading order, one unit per run of text a lookup ranges over: the box's text
   * in word mode (each of its lines, for a block drawn line by line), and each laid-out line or
   * word of a group in grouped mode. A run is drawn as one text node, or as several when its glyphs
   * were placed one by one (ui/render.js `appendRunText`: plain text between `.ocr-glyph` spans);
   * the unit is all of them (`nodes`), its text theirs joined, which is the box's own text.
   */
  function readUnits() {
    if (historical) return history.units()
    const units = []
    for (const element of context.words.children) {
      if (!element.dataset?.ocrWordBox) continue
      const vertical = element.classList.contains('ocr-vertical')
      const current = element.querySelector('.ocr-word-current')
      const runs = [...element.querySelectorAll('.ocr-run')]
      const holders = runs.length ? runs : current ? [current] : []
      for (const holder of holders) {
        const nodes = runTextNodes(holder)
        if (!nodes.length) continue
        const range = document.createRange()
        range.setStart(nodes[0], 0)
        range.setEnd(nodes[nodes.length - 1], nodes[nodes.length - 1].length)
        const { left, top, width, height } = range.getBoundingClientRect()
        units.push({
          element,
          node: nodes[0],
          nodes,
          text: nodes.map((node) => node.textContent).join(''),
          vertical,
          // Ends in a word the line broke, which runs straight on into the next (render.js).
          joinsNext: holder.classList.contains('ocr-joins-next'),
          box: { x: left, y: top, width, height }
        })
      }
    }
    // Text drawn outside the scan's boxes: the Text Hooker's card.
    for (const extra of context.extraUnits?.() ?? []) units.push(extra)
    return readingUnits(units, dominantVertical(units), words())
  }

  /**
   * The text nodes a run's text is drawn with, in order: its own, and those of the glyphs placed
   * one by one (`.ocr-glyph`). Not the joiner that follows a run, which is no part of its text.
   */
  function runTextNodes(holder) {
    const text = (parent) => [...parent.childNodes].filter((child) => child.nodeType === Node.TEXT_NODE)
    return [...holder.childNodes]
      .flatMap((child) =>
        child.nodeType === Node.TEXT_NODE ? [child] : child.classList?.contains('ocr-glyph') ? text(child) : []
      )
      .filter((node) => node.length)
  }

  /** A unit's text nodes: one, except a box whose glyphs were placed one by one (`readUnits`). */
  function nodesOf(unit) {
    return unit.nodes ?? [unit.node]
  }

  /** Lean the right stick: scroll the popup until it is back at rest. */
  function scroll(y) {
    // Stick up scrolls up, towards the top of the definitions.
    scrollLean = -scrollSpeed(y)
    if (scrollLean === 0 || scrollFrame !== null) return
    scrollAt = performance.now()
    const tick = (now) => {
      if (scrollLean === 0 || (mode !== 'words' && mode !== 'dictionary')) {
        scrollFrame = null
        return
      }
      const seconds = Math.min(0.05, (now - scrollAt) / 1000)
      scrollAt = now
      if (mode === 'dictionary' && !enginePopup()) fullView.scroll(scrollLean * seconds)
      else context.popupControl({ scroll: scrollLean * seconds })
      scrollFrame = requestAnimationFrame(tick)
    }
    scrollFrame = requestAnimationFrame(tick)
  }

  /** Start word mode, or with `rescan`, start over on new text keeping whoever is reading. */
  async function enterWords(rescan = false) {
    if (fullView && context.fullDictionary.enabled()) return enterDictionary()
    // The style changed to the pop-up while the full-screen view was open.
    if (mode === 'dictionary') leaveDictionary()
    setMode('words')
    if (!rescan) {
      driver = 'controller'
      pointerAnchor = lastPointer
    }
    context.quietText(driver === 'controller')
    const ticket = ++generation
    context.redraw()
    showHud('Reading the text…')
    const parse = parser()
    const units = readUnits()
    const language = words()
    const segmented = await segmentAcross(units, (text) => segmentText(text, parse, language), language)
    if (ticket !== generation || mode !== 'words') return
    hidePointer()
    leavePopup()
    pointer.targets = null
    wordCursor = new WordCursor(segmented)
    charCursor = new WordCursor(characterUnits(segmented))
    // Text the dictionary matched nothing in still has characters to step through.
    if (unit === 'word' && !wordCursor.words.length && charCursor.words.length) unit = 'char'
    cursor = unit === 'word' ? wordCursor : charCursor
    context.log({
      check: 'controller-words',
      boxes: units.length,
      words: wordCursor.words.length,
      characters: charCursor.words.length,
      unit
    })
    if (!cursor.current) {
      showHud('No words found in the last scan', { notice: true })
      return
    }
    render()
    if (driver === 'controller') void lookup()
  }

  /**
   * The language being read, as word-nav.js finds its words: the overlay's (`languageWords`), or
   * Japanese where the context does not say (word-nav's default).
   */
  function words() {
    return context.languageWords?.()
  }

  /**
   * Words split the way the dictionary in use would match them: the Yomitan API's own
   * `/tokenize` with its dictionaries; else the built-in Yomitan's parser; else Hachidori's own
   * segmenter (`hd_segment`); else (10ten) the platform's segmenter, kanji kept with their kana
   * (`tokensFromSegmenter`).
   */
  function parser() {
    if (context.popupType() === 'custom-api') return context.apiParse
    const api = context.dictionary()
    if (!api && typeof context.segment === 'function') {
      return async (text) => {
        const spans = await context.segment(text)
        if (!spans) throw new Error('no segmentation from the dictionary engine')
        return { spans }
      }
    }
    return api
      ? (text) =>
          api('parseText', {
            text,
            optionsContext: { current: true },
            scanLength: SCAN_LENGTH,
            useInternalParser: true,
            useMecabParser: false
          })
      : null
  }

  /**
   * Read along as the full-screen dictionary: the scan's words across the top of the screen and
   * the lit word's dictionary below, the Yomitan API's entries or the engine's own pop-up.
   */
  async function enterDictionary() {
    if (mode === 'words') leaveWords()
    if (mode === 'dictionary' && fullView.source === 'popup') context.dismiss()
    hidePointer()
    setMode('dictionary')
    const ticket = ++generation
    context.redraw()
    const source = context.fullDictionary.source?.() ?? (context.popupType() === 'custom-api' ? 'entries' : 'popup')
    const parse = parser()
    // The text as the Log shows it: a section per detected group, each one run of text however
    // finely the engine boxed it. Without sections (no grouped scan), the drawn boxes as they are.
    const sections = (historical ? history.sections() : (context.sections?.() ?? [])).map(sectionText).filter(Boolean)
    const segmented = sections.length
      ? await Promise.all(sections.map(async (text) => ({ text, tokens: await segmentText(text, parse, words()) })))
      : await segmentAcross(readUnits(), (text) => segmentText(text, parse, words()), words())
    if (ticket !== generation || mode !== 'dictionary') return
    context.log({
      check: 'controller-dictionary',
      boxes: segmented.length,
      sections: sections.length,
      source
    })
    fullView.show(segmented, {
      title: historical ? 'Recent text' : 'Read along',
      source,
      sections: sections.length > 0
    })
  }

  /**
   * Close the full-screen dictionary, and the engine pop-up it placed, which goes back to its own
   * placing. The placing is given back whatever the view's state: left set, the pop-up style's
   * pop-ups opened in the full-screen view's space, the full width of the screen.
   */
  function leaveDictionary() {
    hidePointer()
    const engine = fullView?.source === 'popup' && fullView.open
    fullView?.remove()
    if (engine) {
      context.popupControl({ focus: 'exit' })
      context.dismiss()
    }
    context.placePopup?.(null)
  }

  /**
   * The full-screen dictionary's engine pop-up: look the lit word up (`range`, in the view's own
   * text; `request` its text, sentence and drawn box, for a direct lookup) with the pop-up placed
   * over `rect`, and resolve whether it shows, or `{shown, length}` from a direct lookup.
   */
  async function popupLookup(range, rect, request = null) {
    const ticket = generation
    // A new lookup replaces the pop-up's entries, and the focus on its buttons with them.
    context.popupControl({ focus: 'exit' })
    context.placePopup?.(rect)
    if (request?.word) {
      let result
      try {
        result = await lookupWord(range, { ...request, rect: request.word, vertical: false })
      } catch (error) {
        context.log({ check: 'controller-lookup-failed', error: String(error?.message ?? error) })
        return false
      }
      if (result !== null) return ticket === generation && enginePopup() ? result : false
    }
    try {
      await context.lookupRange(range)
    } catch (error) {
      context.log({ check: 'controller-lookup-failed', error: String(error?.message ?? error) })
      return false
    }
    if (!context.popupShowing) return true
    for (let waited = 0; waited < POPUP_WAIT_MS; waited += 50) {
      if (ticket !== generation || !enginePopup()) return false
      if (context.popupShowing()) return true
      await new Promise((resolve) => setTimeout(resolve, 50))
    }
    return context.popupShowing()
  }

  /** A command in the full-screen dictionary with the engine's pop-up: as in `words`, on its words. */
  function dictionaryPopupCommand(command) {
    const inPopup = fullView.layer === 'popup'
    if (command.type === 'cancel') {
      if (inPopup) {
        context.popupControl({ focus: 'exit' })
        return fullView.setLayer('text')
      }
      return historical ? backToHistory() : void close()
    }
    if (command.type === 'dir' && command.source !== 'stick') {
      if (inPopup) {
        if (!context.popupControl({ focus: command.dir })) fullView.bump()
        return
      }
      if (command.dir === 'up' || command.dir === 'down')
        return void context.popupControl({ scroll: command.dir === 'up' ? -POPUP_SCROLL_STEP : POPUP_SCROLL_STEP })
      return void fullView.move(command.dir)
    }
    if (command.type === 'step') {
      context.popupControl({ step: command.delta })
      // The focus follows to the entry the jump lands on, once it has scrolled there.
      if (inPopup)
        setTimeout(() => {
          if (enginePopup() && fullView.layer === 'popup') context.popupControl({ focus: 'refocus' })
        }, 180)
      return
    }
    if (command.type === 'scroll') return void scroll(command.y)
    if (command.type === 'confirm') {
      if (inPopup) {
        if (!context.popupControl({ focus: 'press' })) fullView.bump()
        return
      }
      if (context.popupFocusable?.() && context.popupControl({ focus: 'enter' })) {
        context.log({ check: 'controller-popup-focus', entered: true, view: 'dictionary' })
        return fullView.setLayer('popup')
      }
      // No buttons to move into (10ten): look the word up again.
      return fullView.select(fullView.index)
    }
    if (command.type === 'audio' && !context.popupControl({ focus: 'audio' })) fullView.bump()
  }

  /**
   * Hand word mode to the controller or the mouse. The mouse gets the text as it always has —
   * lit boxes, hover lookups — with the outline and the controller's popup put away; the
   * controller gets them back where it left off.
   */
  function takeOver(next) {
    if (mode !== 'words' || driver === next) return
    driver = next
    context.log({ check: 'controller-driver', driver: next })
    if (next === 'mouse') {
      scroll(0)
      hidePointer()
      hideSheet()
      leavePopup()
      context.dismiss()
      context.quietText(false)
      for (const segment of segments) segment.classList.add('cm-word-away')
      hud?.classList.add('cm-hud-away')
      return
    }
    pointerAnchor = lastPointer
    context.quietText(true)
    for (const segment of segments) segment.classList.remove('cm-word-away')
    hud?.classList.remove('cm-hud-away')
    render()
    void lookup()
  }

  function leaveWords() {
    driver = 'controller'
    hidePointer()
    hideSheet()
    leavePopup()
    cursor = null
    wordCursor = null
    charCursor = null
    pointer.targets = null
    context.dismiss()
    context.quietText(false)
    for (const segment of segments) segment.remove()
    segments = []
    highlight = null
    hud?.classList.add('cm-leaving')
    const leaving = hud
    setTimeout(() => leaving?.remove(), 250)
    hud = null
    context.redraw()
  }

  function moveTo(step) {
    if (!cursor) return
    leavePopup()
    if (!step()) {
      highlight?.classList.remove('cm-bump')
      void highlight?.offsetWidth
      highlight?.classList.add('cm-bump')
      return
    }
    render()
    void lookup()
  }

  function rangeFor(word) {
    return spanRange(word.unit, word.start, word.end - word.start)
  }

  /**
   * `length` characters from (unit, start), running on through the next units in reading order
   * where they reach past the unit's end (a word OCR split across boxes, or a lookup reading on),
   * as far as the text goes.
   */
  function spanRange(unitIndex, start, length) {
    const unit = cursor.units[unitIndex]
    if (!unit.node.isConnected) return null
    const range = document.createRange()
    const first = nodePosition(nodesOf(unit), start)
    range.setStart(first.node, first.offset)
    let remaining = length
    for (let index = unitIndex; index < cursor.units.length; index++) {
      const next = cursor.units[index]
      if (!next.node.isConnected) break
      if (index > unitIndex && !runsOnInto(cursor.units[index - 1], next)) break
      const from = index === unitIndex ? start : 0
      const take = Math.min(next.text.length - from, remaining)
      const last = nodePosition(nodesOf(next), from + take, true)
      range.setEnd(last.node, last.offset)
      remaining -= take
      if (remaining <= 0) break
    }
    return range
  }

  function wordRect(range) {
    const rects = [...range.getClientRects()].filter((rect) => rect.width > 0 && rect.height > 0)
    if (!rects.length) return range.getBoundingClientRect()
    return union(
      rects.map((rect) => ({
        x: rect.left,
        y: rect.top,
        width: rect.width,
        height: rect.height
      }))
    )
  }

  function union(rects) {
    const left = Math.min(...rects.map((rect) => rect.x))
    const top = Math.min(...rects.map((rect) => rect.y))
    const right = Math.max(...rects.map((rect) => rect.x + rect.width))
    const bottom = Math.max(...rects.map((rect) => rect.y + rect.height))
    return { left, top, width: right - left, height: bottom - top }
  }

  /**
   * Where the word is on the source, one rectangle per line it spans.
   *
   * A word-mode box's characters come from the runs its text is fitted with (`charRects`), which
   * hold even while the box's text is hidden and its lookahead carries the next boxes' words.
   * Grouped text, and a block's lines, are laid over the source as drawn, so there the drawn text
   * is where the word is.
   */
  function wordSegments(word, range) {
    const lines = new Map()
    // The word's characters in its own box, then any it runs on into the next boxes.
    let start = word.start
    let remaining = word.end - word.start
    for (let index = word.unit; index < cursor.units.length && remaining > 0; index++) {
      const unit = cursor.units[index]
      const cells = unit.history ? null : context.charRects?.(unit.element)
      if (!cells) return domSegments(word, range)
      const end = Math.min(unit.text.length, start + remaining)
      for (let at = start; at < end; at++) {
        const cell = cells[at]
        if (!cell) continue
        const key = `${index}:${cell.line}`
        if (!lines.has(key)) lines.set(key, [])
        lines.get(key).push(cell)
      }
      remaining -= end - start
      start = 0
    }
    return lines.size ? [...lines.values()].map(union) : [wordRect(range)]
  }

  /**
   * `wordSegments` for text laid out by the page rather than fitted to a scan's runs (the Text
   * Hooker's card, the recent text): each character's own rectangle, a piece per line it is on.
   * Not the range's rectangles joined: a word the card wraps would cover both rows end to end (the
   * whole card), and a word starting a row can bring a sliver from the end of the row before.
   */
  function domSegments(word, range) {
    const cells = []
    let start = word.start
    let remaining = word.end - word.start
    for (let index = word.unit; index < cursor.units.length && remaining > 0; index++) {
      const unit = cursor.units[index]
      if (index > word.unit && !runsOnInto(cursor.units[index - 1], unit)) break
      if (!unit.node.isConnected) break
      const nodes = nodesOf(unit)
      const end = Math.min(unit.text.length, start + remaining)
      for (let at = start; at < end; at++) cells.push(characterRect(nodes, at))
      remaining -= end - start
      start = 0
    }
    const lines = lineRects(cells, Boolean(cursor.units[word.unit]?.vertical))
    return lines.length ? lines : [wordRect(range)]
  }

  /** Where one character of a unit is drawn: the widest of its range's rectangles (a character
   * at a wrap can also report an empty one where the line before ends), or null. */
  function characterRect(nodes, at) {
    const from = nodePosition(nodes, at)
    const to = nodePosition(nodes, at + 1, true)
    if (!from || !to) return null
    const range = document.createRange()
    range.setStart(from.node, from.offset)
    range.setEnd(to.node, to.offset)
    let best = null
    for (const rect of range.getClientRects()) {
      if (rect.width > 0 && rect.height > 0 && (!best || rect.width * rect.height > best.width * best.height))
        best = rect
    }
    return best && { left: best.left, top: best.top, width: best.width, height: best.height }
  }

  /** The outline pieces, one per line, reusing what is there so a one-line move glides. */
  let segments = []
  /**
   * What the dictionary matched from the character cursor's character, `{word, length}`: drawn as
   * the outline while the cursor stays on that character (`render`). Only for that character.
   */
  let charMatch = null

  function render() {
    const at = cursor?.current
    if (!at) return
    // A character the reader chose (the free cursor, or stepping by character) stays where it
    // is; the outline shows what the dictionary matched from it.
    const word = cursor === charCursor && charMatch?.word === at ? { ...at, end: at.start + charMatch.length } : at
    const range = rangeFor(word)
    if (!range) {
      // The scan was replaced underneath us; start again on the new text.
      void enterWords()
      return
    }
    if (historical) history.ensureVisible(range)
    // Drawn the way this word's own box runs; the keys follow the scan's direction instead.
    const vertical = Boolean(cursor.units[word.unit]?.vertical)
    segments = placeOutline(segments, wordSegments(word, range), vertical, 'cm-word')
    highlight = segments[0]
    for (const segment of segments) segment.classList.toggle('cm-word-away', driver === 'mouse')
    showHud(null)
  }

  /**
   * The outline over `rects` (one per line the word spans, overlay coordinates): `pieces` reused
   * and moved, so a move glides, with as many more or fewer as it takes. Returns the pieces.
   */
  function placeOutline(pieces, rects, vertical, className) {
    const next = [...pieces]
    while (next.length > rects.length) next.pop().remove()
    while (next.length < rects.length) {
      const segment = document.createElement('div')
      segment.className = className
      host.append(segment)
      next.push(segment)
    }
    const pad = 3
    rects.forEach((rect, index) => {
      const segment = next[index]
      Object.assign(segment.style, {
        left: `${rect.left - pad}px`,
        top: `${rect.top - pad}px`,
        width: `${rect.width + pad * 2}px`,
        height: `${rect.height + pad * 2}px`,
        // A word that carries on to the next line fades out where it breaks and back in where it
        // resumes, so the pieces read as one outline.
        maskImage: fadeFor(index > 0, index < rects.length - 1, vertical),
        webkitMaskImage: fadeFor(index > 0, index < rects.length - 1, vertical)
      })
      segment.classList.toggle('cm-word-vertical', vertical)
    })
    return next
  }

  /** The outline over a mouse lookup's match (`outlineMatch`), apart from Read along's own. */
  let matchSegments = []

  /**
   * Outline what a mouse lookup matched, as Read along outlines its word, over text drawn
   * Transparent (overlay.js `syncMatchOutline`): `rects` one per line, in overlay coordinates, or
   * null to take it away. Only while the controller isn't reading: then its own outline shows.
   */
  function outlineMatch(rects, vertical = false) {
    if (!rects?.length || mode !== 'idle') {
      for (const segment of matchSegments) segment.remove()
      matchSegments = []
      return
    }
    if (!matchSegments.length) applyAppearance()
    matchSegments = placeOutline(matchSegments, rects, vertical, 'cm-word cm-word-match')
  }

  function fadeFor(continued, continues, vertical) {
    if (!continued && !continues) return 'none'
    const direction = vertical ? 'to bottom' : 'to right'
    const start = continued ? 'transparent 0%, #000 30%' : '#000 0%'
    const end = continues ? '#000 70%, transparent 100%' : '#000 100%'
    return `linear-gradient(${direction}, ${start}, ${end})`
  }

  /** A bound action's button, as drawn on screen; null when it is unbound. */
  function glyphOf(action) {
    return buttonName(controls.buttons[action])
  }

  const escapeHtml = (text) =>
    String(text).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c])

  /** One hint: its key or button, and what it does; nothing for an unbound button. */
  function hint(glyph, label, tone = '') {
    if (!glyph) return ''
    return `<span class="cm-hint"><kbd class="cm-glyph${tone ? ` cm-${tone}` : ''}">${padGlyphHtml(glyph)}</kbd>${escapeHtml(label)}</span>`
  }

  /** The directions, the way the current text runs: along it for the next stop, across for the next line. */
  function directionGlyphs() {
    const keys = input === 'keys'
    const vertical = cursor?.vertical
    return {
      along: keys ? (vertical ? '↑ ↓' : '← →') : vertical ? '▲ ▼' : '◀ ▶',
      across: keys ? (vertical ? '← →' : '↑ ↓') : vertical ? '◀ ▶' : '▲ ▼',
      all: keys ? '← ↑ ↓ →' : 'D-pad'
    }
  }

  /** What the reader is doing now, for the badge: stepping, pointing, or in the pop-up. */
  function modeLabel() {
    if (layer === 'popup') return 'Pop-up'
    if (pointer.active) return 'Cursor'
    return unit === 'word' ? 'Word' : 'Character'
  }

  /**
   * The line being read, one rectangle per piece (overlay coordinates), with the word's own
   * outline: what the bar must stay off (ui/read-along-bar.js `placeBar`).
   */
  function readLineRects() {
    const word = cursor?.current
    if (!word) return []
    const line = cursor.lines[word.line]
    const rects = segments.map((segment) => segment.getBoundingClientRect())
    if (line && line.end > line.start) {
      const range = spanRange(line.unit, line.start, line.end - line.start)
      if (range) rects.push(...wordSegments({ unit: line.unit, start: line.start, end: line.end }, range))
    }
    return rects.filter((rect) => rect && rect.width > 0 && rect.height > 0)
  }

  /**
   * The bar along the text while reading: what the reader is doing, where they are, and the
   * buttons (as Settings → Overlay → Read along bar has it). Off, only `notice`s show: something
   * the reader has to know because nothing else happened (no words, no entry).
   */
  function showHud(message, { notice = false } = {}) {
    const bar = readAlongBarSettings(context.barSettings?.())
    if (!bar.shown && !notice) {
      hud?.remove()
      hud = null
      return
    }
    if (!hud) {
      hud = document.createElement('div')
      hud.className = 'cm-hud'
      host.append(hud)
    }
    const keys = input === 'keys'
    const dirs = directionGlyphs()
    const vertical = cursor?.vertical
    const count = bar.counter && cursor?.current ? `${cursor.index + 1} / ${cursor.words.length}` : ''
    const back = historical ? 'Recent text' : 'Back'
    // Basic: stepping, looking up and going back, kept when the setting says only those.
    const basic = (glyph, label, tone) => ({ html: hint(glyph, label, tone), basic: true })
    const extra = (glyph, label, tone) => ({ html: hint(glyph, label, tone), basic: false })
    let hints
    if (layer === 'popup') {
      hints = keys
        ? [basic(dirs.all, 'Choose'), basic('return', 'Press', 'confirm'), basic('esc', 'Back to text', 'cancel')]
        : [
            basic(dirs.all, 'Choose'),
            basic(glyphOf('confirm'), 'Press', 'confirm'),
            extra(glyphOf('playAudio'), 'Audio'),
            extra([glyphOf('previousDefinition'), glyphOf('nextDefinition')].filter(Boolean).join(' '), 'Entry'),
            basic(glyphOf('back'), 'Back to text', 'cancel')
          ]
    } else {
      const other = unit === 'word' ? 'By character' : 'By word'
      const select = context.popupFocusable?.() ? 'Pop-up' : 'Look up'
      const steps = [
        basic(dirs.along, unit === 'word' ? 'Word' : 'Character'),
        basic(dirs.across, vertical ? 'Column' : 'Line')
      ]
      hints = keys
        ? [...steps, basic('return', select, 'confirm'), extra('space', other), basic('esc', back, 'cancel')]
        : [
            ...(pointer.active ? [basic('LS', 'Point'), basic('D-pad', 'Step from here')] : steps),
            basic(glyphOf('confirm'), select, 'confirm'),
            extra(glyphOf('toggleUnit'), other),
            extra(glyphOf('showControls'), 'Controls'),
            basic(glyphOf('back'), back, 'cancel')
          ]
    }
    hud.innerHTML = `
      <span class="cm-hud-mark">${'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + ICONS.dictionary + '</svg>'}</span>
      <span class="cm-hud-mode" data-mode="${layer === 'popup' ? 'popup' : pointer.active ? 'pointer' : unit}"></span>
      <span class="cm-hud-message"></span>
      ${barHints(hints, bar.hints)}`
    hud.querySelector('.cm-hud-mode').textContent = modeLabel()
    hud.querySelector('.cm-hud-message').textContent = message ?? count
    hud.classList.toggle('cm-hud-away', driver === 'mouse')
    // Outside a window source where there is room, inside a full-screen one; never on the line.
    const status = context.status()
    const place = placeBar({
      view: { width: window.innerWidth, height: window.innerHeight },
      area: status.area,
      fullscreen: Boolean(status.fullscreen),
      size: { width: hud.offsetWidth, height: hud.offsetHeight },
      avoid: readLineRects()
    })
    hud.style.left = `${place.x}px`
    hud.style.top = `${place.y}px`
    hud.style.bottom = 'auto'
    hud.dataset.edge = place.edge
  }

  /** Every control while reading, with the buttons as they are bound now. */
  function sheetHtml() {
    const pair = (a, b) => [glyphOf(a), glyphOf(b)].filter(Boolean).join(' ')
    const row = (glyph, label, detail) =>
      glyph
        ? `<li><kbd class="cm-glyph">${padGlyphHtml(glyph)}</kbd><span><b>${escapeHtml(label)}</b>${detail ? `<small>${padGlyphHtml(detail)}</small>` : ''}</span></li>`
        : ''
    const popupButtons = context.popupFocusable?.()
    const reading = [
      row('D-pad', 'Step through the text', '◀ ▶ along a line, ▲ ▼ to the next line (columns, in vertical text)'),
      row(
        glyphOf('toggleUnit'),
        'By word or by character',
        'By character, a lookup starts at that character: for a word split in the wrong place'
      ),
      row('LS', 'Free cursor', 'Point at any character with the left stick; the D-pad steps on from there'),
      row(
        glyphOf('confirm'),
        popupButtons ? 'Into the pop-up' : 'Look up again',
        popupButtons ? 'Use its buttons: add to Anki, play audio' : ''
      ),
      row(glyphOf('playAudio'), 'Play audio', ''),
      row(pair('previousDefinition', 'nextDefinition'), 'Previous or next definition', ''),
      row('RS', 'Scroll the pop-up', 'Push further to scroll faster'),
      row(glyphOf('back'), historical ? 'Back to recent text' : 'Back', '')
    ].join('')
    const inPopup = popupButtons
      ? [
          row('D-pad', 'Choose a button', 'The nearest one that way'),
          row(
            glyphOf('confirm'),
            'Press it',
            `Add to Anki is chosen first, so ${glyphOf('confirm')}, ${glyphOf('confirm')} adds the word`
          ),
          row(pair('previousDefinition', 'nextDefinition'), 'Previous or next entry', ''),
          row(glyphOf('back'), 'Back to the text', '')
        ].join('')
      : ''
    return `
      <header><span class="cm-title">Controls</span><span class="cm-sheet-close">${hint(glyphOf('showControls') ?? glyphOf('back'), 'Close')}</span></header>
      <div class="cm-sheet-columns">
        <section><h3>Reading</h3><ul>${reading}</ul></section>
        ${inPopup ? `<section><h3>In the pop-up</h3><ul>${inPopup}</ul></section>` : ''}
      </div>
      <footer>Change these buttons in Settings → Shortcuts &amp; Controls.</footer>`
  }

  /** Bumped on every lookup, so one that answers late cannot speak for a newer word. */
  let lookups = 0

  async function lookup() {
    const word = cursor?.current
    if (!word) return
    const range = rangeFor(word)
    if (!range) return
    const unit = cursor.units[word.unit]
    // From the word on, past the end of its box when the text runs on, as a mouse lookup reads:
    // every dictionary finds the longest match from there itself (作った, not 作).
    const ahead = spanRange(word.unit, word.start, SCAN_LENGTH)
    // A new lookup replaces the popup's entries, and the focus on its buttons with them.
    leavePopup()
    const ticket = ++lookups
    try {
      if (context.popupType() === 'custom-api') {
        const rect = wordRect(range)
        const origin = context.status().origin ?? { x: 0, y: 0 }
        // The word the API finds from here, as a mouse lookup finds it: the outline grows over it
        // (モ: モンスター), from a word's start or from a character the reader chose.
        const length = await context.lookupTerm(
          ahead?.toString() || unit.text.slice(word.start),
          origin.x + rect.left + rect.width / 2,
          origin.y + rect.top + rect.height / 2,
          unit.sentence ?? unit.text
        )
        context.log({ check: 'controller-lookup', length: length ?? null, api: true })
        if (ticket === lookups && length) fitOutline(word, length)
        return
      }
      const slow = setTimeout(() => {
        if (ticket === lookups && cursor?.current === word) showHud('Looking up…')
      }, LOOKING_UP_MS)
      // Beside the word: never in the space the full-screen view gave the pop-up.
      context.placePopup?.(null)
      let result
      try {
        result = await lookupWord(ahead ?? range, {
          text: ahead?.toString() || unit.text.slice(word.start),
          // A unit that is one row of a longer line (the Text Hooker card) carries the whole line.
          sentence: unit.sentence ?? unit.text,
          offset: (unit.sentenceOffset ?? 0) + word.start,
          rect: outlineRect(word, range),
          vertical: Boolean(unit.vertical)
        })
      } finally {
        clearTimeout(slow)
      }
      if (ticket !== lookups || cursor?.current !== word) return
      if (result === null) {
        // This engine has no direct lookup (an extension whose hook is missing): as a pointer would.
        await context.lookupRange(ahead ?? range)
        void fitToMatch(word)
        return
      }
      if (result.length === 0) return void showHud(`No entry for ${word.text}`, { notice: true })
      showHud(null)
      // How much matched isn't known (10ten answering from its cache, Hachidori's answer lost):
      // what the engine marked on the page says, once its pop-up is drawn.
      if (result.length === null || result.length === undefined) return void fitToMatch(word)
      fitOutline(word, result.length)
    } catch (error) {
      context.log({
        check: 'controller-lookup-failed',
        error: String(error?.message ?? error)
      })
    }
  }

  /** The box the outline draws around `word` (where it is on the source), as {left, top, width, height}. */
  function outlineRect(word, range) {
    const pieces = wordSegments(word, range)
    return union(pieces.map((rect) => ({ x: rect.left, y: rect.top, width: rect.width, height: rect.height })))
  }

  /**
   * Look `range` up in the engine and show its pop-up, asked for directly with the text, its
   * sentence and where the word is (`context.lookupText`): no pointer events, key presses or
   * selection. `{shown, length}` (length: the characters matched, 0 for none, null unknown), or
   * null when the engine has no such lookup.
   */
  async function lookupWord(range, { text, sentence, offset, rect, vertical }) {
    if (!context.lookupText) return null
    const started = performance.now()
    const result = await context.lookupText({
      range,
      text,
      sentence,
      offset,
      rect: { x: rect.left, y: rect.top, width: rect.width, height: rect.height, vertical }
    })
    context.log({
      check: 'controller-lookup',
      shown: result?.shown ?? null,
      length: result?.length ?? null,
      direct: result !== null,
      ms: Math.round(performance.now() - started)
    })
    return result
  }

  /**
   * The outline over the `length` characters the dictionary matched from `word`. A word is fitted
   * to the match (the split is a guess: 剣でも for 剣). A character is where the reader chose to
   * start (stepping by character, or the free cursor): the cursor stays on it, and only the
   * outline grows over what was matched from there, as far as the match goes, every engine alike.
   */
  function fitOutline(word, length) {
    if (!length || cursor?.current !== word) return
    if (cursor === wordCursor) {
      if (!cursor.fit(length)) return
      context.log({ check: 'controller-fit-match', length })
      render()
    } else if (cursor === charCursor && length > 1) {
      charMatch = { word, length }
      context.log({ check: 'controller-fit-match', length, character: true })
      render()
    }
  }

  /**
   * Fit the outline to what the dictionary marked on the page as matched, when its lookup didn't
   * say how much (`context.matchedRange`: Hachidori's and 10ten's highlight, Yomitan's selection),
   * when the mark starts where the word does. Waits for the pop-up a little, since the lookup
   * resolves before the engine has drawn it.
   */
  async function fitToMatch(word) {
    if (!context.matchedRange) return
    const unit = cursor.units[word.unit]
    for (let tries = 0; tries < 20; tries++) {
      await new Promise((resolve) => setTimeout(resolve, 50))
      if (cursor?.current !== word) return // moved on
      const match = context.matchedRange()
      if (!match) continue
      if (offsetInNodes(nodesOf(unit), match.startContainer, match.startOffset) !== word.start) return
      // The match's length in this unit's text and the units it runs on into.
      let length = 0
      for (let index = word.unit; index < cursor.units.length; index++) {
        const from = index === word.unit ? word.start : 0
        const end = offsetInNodes(nodesOf(cursor.units[index]), match.endContainer, match.endOffset)
        if (end >= 0) return fitOutline(word, length + end - from)
        length += cursor.units[index].text.length - from
      }
      return
    }
  }

  return {
    get mode() {
      return mode
    },
    outlineMatch,
    /**
     * True while the scan's text must stay drawn, whatever its usual visibility rules say: word
     * mode steps through it, and the full-screen dictionary reads its words from it (cleared
     * first, it found none: "No words to look up in this text").
     */
    get holdsText() {
      return (mode === 'words' || mode === 'dictionary') && !historical
    },
    /** The hook's status or line changed: the Text Hooker panel, if open, shows it now. */
    hookChanged() {
      if (mode === 'card') cardPanel.render()
    },
    /** The text read along moved (Auto align put the Text Hooker's card on its line): the
     * outline goes where the word is now. */
    textMoved() {
      if (mode !== 'words' || historical || !cursor?.current) return
      render()
      context.log({
        check: 'controller-text-moved',
        outline: segments.map((piece) =>
          ['left', 'top', 'width', 'height'].map((k) => Math.round(parseFloat(piece.style[k])))
        )
      })
    },
    /** True while the card's panel is open or the card is being placed: the card stays shown. */
    get holdsCard() {
      return mode === 'card' || mode === 'place'
    },
    /** True while the controller, not the mouse, is reading: the pointer must not drive lookups. */
    get drivesLookups() {
      return (mode === 'words' && driver === 'controller') || mode === 'dictionary'
    },
    /**
     * The pointer moved, in overlay coordinates. Moving it well clear of where it was, near the
     * text, hands word mode to the mouse.
     */
    pointer(x, y) {
      lastPointer = { x, y }
      // Gaming Mode: the system cursor is the free cursor, in either view; it never hands word
      // mode to the mouse.
      if (context.status().gamescope) {
        if (mode !== 'words' && mode !== 'dictionary') return
        if (context.overPopup?.(x, y)) return void (mouseAnchor = { x, y })
        if (!pointer.mouse) {
          if (!mouseAnchor) return void (mouseAnchor = { x, y })
          if (Math.hypot(x - mouseAnchor.x, y - mouseAnchor.y) < MOUSE_FOLLOW) return
        }
        return void followMouse(x, y)
      }
      if (mode !== 'words' || driver !== 'controller') return
      if (!pointerAnchor) {
        pointerAnchor = { x, y }
        return
      }
      if (Math.hypot(x - pointerAnchor.x, y - pointerAnchor.y) < MOUSE_TAKEOVER) return
      if (context.nearText(x, y)) takeOver('mouse')
      else pointerAnchor = { x, y }
    },
    /**
     * The mouse is over the text. Only movement counts: a box under a resting cursor can report
     * the mouse entering it the moment it becomes interactive, which is not the reader reaching
     * for the mouse.
     */
    mouseActivity() {
      if (context.status().gamescope) return
      if (mode !== 'words' || driver !== 'controller' || !pointerAnchor || !lastPointer) return
      const moved = Math.hypot(lastPointer.x - pointerAnchor.x, lastPointer.y - pointerAnchor.y)
      if (moved >= 6) takeOver('mouse')
    },
    /** The mouse clicked the text: it takes over at once. */
    mouseUsed() {
      if (mode === 'words' && !context.status().gamescope) takeOver('mouse')
    },
    /** The menu button: open the menu, or close whatever is open. */
    toggle(how = 'pad') {
      return mode === 'idle' ? openMenu(how) : close()
    },
    /** Run a menu item directly, without the menu: its own shortcut (see `runItem`). */
    runItem,
    /** Open recent text directly, sharing the radial menu's navigation ownership. */
    async recentText() {
      if (typeof context.history !== 'function') return
      if (mode !== 'idle') await end()
      controls.setButtons(context.buttons())
      await setNav(true)
      return openHistory()
    },
    close,
    /** A menu key the overlay received itself, as `controller-key` would deliver it. */
    key: takeKey,
    /** What the overlay must take clicks over while the menu is up. */
    hitRects() {
      const bounds = menu.bounds()
      const historyBounds = history.bounds()
      return [bounds, historyBounds, cardPanel.bounds(), fullView?.bounds()].filter(Boolean)
    },
    /** A new scan was applied: in word mode, carry on over the new text from its first word. */
    scanChanged() {
      if (historical || mode === 'history') return
      if (mode === 'words' || mode === 'dictionary') void enterWords(true)
    }
  }
}

export default { createController }
