/**
 * The Yomitan API pop-up (Kimochi's own) over the overlay's text: Shift over a word, as with every
 * dictionary engine, through the scanner the Log uses (`scan-text.ts`).
 *
 * The overlay is click-through and never the key window, so it sees neither the pointer nor
 * Shift for itself. Native reads both and the overlay replays them as `pointermove` events on
 * `window` (the `pointer` listener in overlay.js), the feed every dictionary engine scans from;
 * real events arrive too while the pointer is over a word. Both are read here.
 */
import { lookupButtonsBit } from './lookup-key.js'
import { createScanner, wordAtStart, wholeWords, SCAN_WINDOW, SPACED_SCAN_WINDOW } from './scan-text.js'
import { desktopPointOf } from './desktop-point.js'
import { languageOf } from './languages.js'
import { joinBrokenWords } from './script-text.js'

/** Opens the Yomitan API pop-up for a term at a desktop point, once installed. */
let showTerm = null
/** Hides it and forgets the scan, once installed. */
let hideTerm = null
/** The Yomitan API's `/tokenize`, once installed. */
let tokenizeText = null

/**
 * The Yomitan API's parse of `text` (`parseText` results, as Yomitan's own parser gives them), so
 * the controller's word cursor stops on the words the API's dictionaries match.
 */
export async function apiTokenize(text) {
  if (!tokenizeText) throw Error('The Yomitan API pop-up is not ready')
  return tokenizeText(text)
}

/** The word the Yomitan API finds at the start of some text, once installed. */
let findTerm = null

/**
 * The controller's cursor: look up the word `term` starts with at (x, y), found as a mouse lookup
 * finds it (`/tokenize` over the scan window, `wordAtStart`), so a lookup from モ shows and matches
 * モンスター. Resolves to that word's length, or null when no word starts there (the pop-up then
 * looks up `term` as it is).
 */
export async function lookupTerm(term, x, y, sentence) {
  if (!showTerm) throw Error('The Yomitan API pop-up is not ready')
  const word = (await findTerm?.(term)) ?? null
  await showTerm({ term: word ?? term, cursorX: x, cursorY: y, anchor: null, sentence, focus: false })
  return word ? word.length : null
}

/** Closes the Yomitan API pop-up, when it is the engine in use (the overlay's words changed). */
export function dismissApiLookup() {
  hideTerm?.()
}

/** Stops the scan under way, its pop-up left as it is: the pointer is on a Notebook term. */
let pauseScan = null
export function pauseApiLookup() {
  pauseScan?.()
}

const WORD_BOX = '[data-ocr-word-box]'
const CARD_TEXT = '.hook-card-text'
/**
 * Text the Yomitan API looks words up in: the overlay's OCR boxes, and the Text Hooker's card
 * (ui/hook-card.js), whose text is one block, the hooked line.
 */
const LOOKUP_TEXT = `${WORD_BOX}, ${CARD_TEXT}`
/** The text of one of those: the whole line on the card, a box's own text without its lookahead. */
const textOf = (element) =>
  element.matches(CARD_TEXT)
    ? element.textContent
    : (element.renderText ?? element.querySelector('.ocr-word-current')?.textContent ?? '')
/** How long the overlay's boxes must stay unchanged before their words are warmed. */
const WARM_SETTLE_MS = 300

/** AnkiConnect's address when the setting has none (ankiconnect.rs `DEFAULT_URL`). */
const DEFAULT_ANKI_CONNECT_URL = 'http://127.0.0.1:8765'

/**
 * The pop-up's Add to Anki settings from the reader settings, or null (no Add to Anki button) until
 * mining is on and a deck, a note type and its fields are set: the same rule as the Log's pop-up
 * (`buildAnkiConfigForPopover`), so a half-set-up Settings → Anki never shows a button that fails.
 */
export function popupAnkiConfig(reader) {
  if (!reader?.ankiEnabled || !reader.ankiDeckName || !reader.ankiModelName) return null
  if (!Array.isArray(reader.ankiModelFields) || reader.ankiModelFields.length === 0) return null
  return {
    ankiConnectUrl:
      (typeof reader.ankiConnectUrl === 'string' && reader.ankiConnectUrl.trim()) || DEFAULT_ANKI_CONNECT_URL,
    deck: reader.ankiDeckName,
    model: reader.ankiModelName,
    modelFields: reader.ankiModelFields,
    mappings: Array.isArray(reader.ankiFieldMappings) ? reader.ankiFieldMappings : [],
    // Card enhancement's tags are added in Rust (anki_add_note), for every dictionary.
    tags: []
  }
}

/**
 * The pop-up's audio from the reader settings, with the defaults the Log's settings fill in
 * (`SETTINGS_DEFAULTS` in frontend/texthooker/lib/types.ts): audio on, autoplay on, volume 0.9.
 * Reader settings are saved only once something in them is changed, so a key never touched is
 * absent here, and Settings shows its default (Fetch word audio on). Reading the raw value made
 * the overlay's pop-up skip audio until mining was turned on.
 */
export function popupAudio(reader) {
  const audioEnabled = reader?.audioEnabled ?? true
  const audioAutoplay = reader?.audioAutoplay ?? true
  return {
    includeMedia: Boolean(audioEnabled || reader?.ankiEnabled),
    audioAutoplay: Boolean(audioEnabled && audioAutoplay),
    audioVolume: typeof reader?.audioVolume === 'number' ? reader.audioVolume : 0.9
  }
}

/**
 * The pointer event property for a lookup key (`overlayLookupKey`: "shift", "ctrl", "alt" or
 * "meta"); anything else is Shift, as native reads it (`Modifiers::holds`), and so is a mouse
 * button (native sends one held as Shift, ui/lookup-key.ts).
 * @param {unknown} key
 */
export function lookupKeyProperty(key) {
  if (key === 'ctrl') return 'ctrlKey'
  if (key === 'alt') return 'altKey'
  if (key === 'meta') return 'metaKey'
  return 'shiftKey'
}

/**
 * Where a pointer event over the overlay happened, in desktop points, as the scanner takes it.
 * Where the overlay is an ordinary window (GNOME's shared overlay), Wayland reports its real
 * events' screen points from the window's corner, and `linux-scan-input.js` passes some of those
 * on as untrusted copies that look like native's replays: there, `origin` (where the overlay is on
 * the desktop) plus the event's client point is the desktop point, for its own events and for
 * native's replays alike. Elsewhere screen coordinates are desktop points (`desktopPointOf`).
 * @param {{clientX: number, clientY: number, screenX: number, screenY: number, isTrusted?: boolean}} event
 * @param {{x: number, y: number} | null | undefined} origin
 */
export function scanPointOf(event, origin) {
  const desktop = origin ? { x: origin.x + event.clientX, y: origin.y + event.clientY } : desktopPointOf(event)
  return { x: event.clientX, y: event.clientY, screenX: desktop.x, screenY: desktop.y }
}

/**
 * `embedded`: Built-in Yomitan is loaded in this document (its own pop-up is switched off while
 * the Yomitan API is the engine). The Yomitan API on its own (`startApiEngine` in overlay.js) loads
 * none of Yomitan's files, so there is nothing to switch. `onVisibilityChange(visible)`: told when
 * this word's pop-up opens or closes, so automatic OCR can hold still while it's read.
 * `windowOrigin()`: where the overlay window is on the desktop when its own events report
 * window-local screen coordinates (`scanPointOf`), else null.
 */
export async function installApiLookup({
  embedded = true,
  onVisibilityChange = () => {},
  windowOrigin = () => null
} = {}) {
  const { setEmbeddedEnabled } = embedded ? await import('/spike/frontend-mode.js') : { setEmbeddedEnabled: () => {} }
  const { invoke } = window.__TAURI__.core
  // Fetch all 4 settings in parallel instead of 4 serial IPC round-trips.
  let [settings, reader, lookupKey, language] = await Promise.all([
    invoke('settings_get', { key: 'yomitanSettings' }),
    invoke('settings_get', { key: 'superTexthooker' }),
    // The overlay's lookup key (`overlayLookupKey`): the modifier the native feed and hover lookup
    // hold for a lookup (ui/scan-input.ts `withHoverKey`). Shift unless the reader chose another.
    invoke('settings_get', { key: 'overlayLookupKey' }),
    // The language being read: one that spaces its words is looked up from the word's start.
    invoke('settings_get', { key: 'language' })
  ])
  reader = reader || {}
  const apiMode = () => settings?.popupType === 'custom-api'
  // Empty means the helper's default address (resolveYomitanApiUrl in yomitan-api-setup.ts).
  const baseUrl = () => settings?.customApiUrl?.trim() || 'http://127.0.0.1:19633'

  async function open({ term, cursorX, cursorY, anchor, sentence, sentenceWord = null, focus }) {
    try {
      onVisibilityChange(true)
      await invoke('show_popover', {
        term: term.trim(),
        cursorX,
        cursorY,
        anchor,
        width: reader.popoverWidth || 480,
        height: reader.popoverHeight || 360,
        baseUrl: baseUrl(),
        focus,
        sentence,
        // Where the word is in the sentence, when it was found there: the card bolds it.
        sentenceWord:
          typeof sentenceWord === 'number' && sentence?.startsWith(term.trim(), sentenceWord) ? sentenceWord : null,
        ...popupAudio(reader),
        ankiConfig: popupAnkiConfig(reader)
      })
    } catch (error) {
      onVisibilityChange(false)
      console.error('API dictionary popup:', error)
    }
  }

  const scanner = createScanner({
    region: LOOKUP_TEXT,
    // A box's own text and, after it, the next boxes' text (`.ocr-lookahead`), so a word OCR
    // split across two boxes is still found whole.
    block: LOOKUP_TEXT,
    sentenceOf: (node) => {
      const box = node.parentElement?.closest(LOOKUP_TEXT)
      // A word a line broke with a hyphen goes on the card whole.
      return box ? joinBrokenWords(textOf(box), language) : null
    },
    tokenize: (text, scanLength) =>
      invoke('yomitan_tokenize', { baseUrl: baseUrl(), body: { text, scan_length: scanLength } }),
    prefetch: (term) => void invoke('yomitan_prefetch', { baseUrl: baseUrl(), term }).catch(() => {}),
    show: ({ term, sentence, sentenceWord, anchor, point }) =>
      void open({ term, cursorX: point.screenX, cursorY: point.screenY, anchor, sentence, sentenceWord, focus: false }),
    spaces: () => languageOf(language).spaces
  })

  const update = () => {
    setEmbeddedEnabled(!apiMode())
    if (!apiMode()) scanner.stop()
  }
  update()
  // New text on the overlay: its words' first entries are fetched while the reader isn't looking
  // anything up (`yomitan_warm`), so pointing at one opens from the cache. Boxes in document
  // order, and the Text Hooker's card while it shows a line (not its example, `data-no-scan`); the
  // same text twice (automatic OCR redraws) is warmed once.
  let warmed = ''
  let warmTimer = null
  const warmBoxes = () => {
    warmTimer = null
    if (!apiMode() || settings?.prefetchScreen !== true) return
    const texts = [...document.querySelectorAll(LOOKUP_TEXT)]
      .filter((box) => !box.closest('.hook-card[hidden], [data-no-scan]'))
      .map((box) => textOf(box).trim())
      .filter(Boolean)
    const key = texts.join('\n')
    if (!key || key === warmed) return
    warmed = key
    void invoke('yomitan_warm', { baseUrl: baseUrl(), texts }).catch(() => {})
  }
  // (Absent where tests run the overlay without a DOM.)
  if (globalThis.MutationObserver) {
    // The card is not among the words, and is made when it is first needed: the page is watched,
    // and what changes elsewhere on it (the controller, the hints) is passed over.
    const words = document.getElementById('words')
    const isText = ({ target }) => !words || words.contains(target) || Boolean(target.closest?.(CARD_TEXT))
    new MutationObserver((changes) => {
      if (!changes.some(isText)) return
      clearTimeout(warmTimer)
      warmTimer = setTimeout(warmBoxes, WARM_SETTLE_MS)
    }).observe(document.body, { childList: true, subtree: true })
  }

  await window.__TAURI__.event.listen('settings:changed', ({ payload }) => {
    if (payload.key === 'yomitanSettings') {
      const warmingTurnedOn = payload.value?.prefetchScreen === true && settings?.prefetchScreen !== true
      settings = payload.value
      update()
      // Turned on: the text already on screen is warmed now, not with the next line.
      if (warmingTurnedOn) {
        warmed = ''
        warmBoxes()
      }
      if (!apiMode()) void invoke('hide_popover')
    }
    if (payload.key === 'superTexthooker') reader = payload.value || {}
    if (payload.key === 'overlayLookupKey') lookupKey = payload.value
    if (payload.key === 'language') language = payload.value
  })
  // Only the first pop-up is this word's; the ones nested on it close on their own.
  await window.__TAURI__.event.listen('popover:hide', ({ payload }) => {
    if (payload?.level) return
    onVisibilityChange(false)
    scanner.clearSelection()
  })

  // Desktop points: a real event's screen coordinates need the webview's scale factor
  // applied (Windows), or the window's origin added (GNOME); a replayed one's are desktop points
  // already.
  const pointOf = (event) => scanPointOf(event, windowOrigin())
  window.addEventListener(
    'pointermove',
    (event) => {
      if (!apiMode()) return
      // A lookup button held over the overlay is in the real event's `buttons`, not its keys.
      if (event[lookupKeyProperty(lookupKey)] || event.buttons & lookupButtonsBit(lookupKey))
        scanner.scan(pointOf(event))
      else scanner.stop()
    },
    true
  )

  showTerm = open
  findTerm = async (text) => {
    // The window a mouse lookup reads from the same place (the scanner in scan-text.ts).
    const windowText = languageOf(language).spaces
      ? wholeWords(text.slice(0, SPACED_SCAN_WINDOW + 1), SPACED_SCAN_WINDOW)
      : text.slice(0, SCAN_WINDOW)
    if (!apiMode() || !windowText.trim()) return null
    try {
      const chunks = await invoke('yomitan_tokenize', {
        baseUrl: baseUrl(),
        body: { text: windowText, scan_length: windowText.length }
      })
      return wordAtStart(chunks, windowText)
    } catch {
      return null
    }
  }
  tokenizeText = (text) => invoke('yomitan_tokenize', { baseUrl: baseUrl(), body: { text, scan_length: 16 } })
  pauseScan = () => scanner.stop()
  hideTerm = () => {
    if (!apiMode()) return
    scanner.stop()
    onVisibilityChange(false)
    void invoke('hide_popover')
  }
}
