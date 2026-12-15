/**
 * Shift-scan for the Yomitan API pop-up (Kimochi's own), shared by the Log (frontend
 * `useScanMode`) and the overlay (`api-lookup.js`).
 *
 * The caller says where the pointer is while Shift is held (`scan`) and when it is let go
 * (`stop`). The scanner finds the character under the pointer, asks the Yomitan API which word
 * starts there (`/tokenize` over the next 16 characters), selects that word, as Yomitan does, and
 * asks the caller to show it with the word's box, so the pop-up can sit beside the word.
 *
 * Japanese is looked up from the character under the pointer: any character may start a word. In a
 * language that spaces its words (`spaces`) the lookup starts where the word under the pointer
 * starts, as Yomitan's own scanner does, and reads whole words only: hovering the `d` of
 * `reading` looks up `reading`, not `ding`.
 *
 * Plain DOM with no imports: the overlay loads `ui/` modules as they are, without a bundler.
 */

/** Characters read from the pointer onwards; the longest word Yomitan can match. */
export const SCAN_WINDOW = 16
/** Characters before a word read to find it in its sentence (`wordInSentence`). */
const BEFORE_CONTEXT = 64
/** How often the pointer is looked at while it moves: about a frame. A word already found (`cache`)
    costs nothing to find again, and one lookup at a time keeps a fast glide from piling up. */
const THROTTLE_MS = 10
/** How long the pointer rests on a new word before it is shown: only skips the words a fast glide
    crosses. The word's entries are already being fetched meanwhile (`prefetch`), so it costs
    little or nothing. */
const DWELL_MS = 20
/** Characters past the pointer whose words are found ahead of it, while it rests, so moving on
    along the line finds them at once (`readAhead`). */
const AHEAD = 8
/** Characters read from a word's start in a language that spaces its words: room for a long
    compound (German, Finnish) or a few words of an expression, cut back to whole words. */
export const SPACED_SCAN_WINDOW = 32
/** Words past the pointer's whose entries are found ahead of it, in a spaced language. */
const AHEAD_WORDS = 2

/** What a word is made of in a language that spaces its words: letters, marks, digits, and an
    apostrophe inside it (don't, l'eau). */
const WORD_CHARACTER = /[\p{L}\p{M}\p{N}'’]/u
const isWordCharacter = (c: string | undefined): boolean => c !== undefined && WORD_CHARACTER.test(c)

export interface ScanPoint {
  /** In the document's viewport. */
  x: number
  y: number
  /** On the desktop, in the units `show_popover` takes. */
  screenX: number
  screenY: number
}

export interface ScanHit {
  term: string
  /** The text the word was found in (the Anki card's sentence). */
  sentence: string | null
  /** Where `term` starts in `sentence` (UTF-16), the occurrence the pointer was on; null when it
      isn't found there. A card bolds it (`cardBoldWord`). */
  sentenceWord: number | null
  /** The word's box on the desktop. */
  anchor: { x: number; y: number; width: number; height: number } | null
  point: ScanPoint
}

export interface ScannerOptions {
  /** A hit must be inside an element matching this. */
  region: string
  /** Reading forward stops at the edge of the closest element matching this. */
  block: string
  /** The sentence for a word found in `node`. */
  sentenceOf: (node: Text) => string | null
  /** The Yomitan API's `/tokenize` for `text`, scanning `scanLength` characters. */
  tokenize: (text: string, scanLength: number) => Promise<unknown>
  /** Open the pop-up. */
  show: (hit: ScanHit) => void
  /** A word the pop-up may soon open on (the one under the pointer, the next along the line):
      start fetching its entries now. */
  prefetch?: (term: string) => void
  /** Whether the language being read puts spaces between words, asked at each lookup; absent or
      false is Japanese, looked up from the character under the pointer. */
  spaces?: () => boolean
}

interface CaretHit {
  node: Text
  offset: number
}

/** Whether a glyph's box holds the point. Some glyphs (ruby-influenced) give several boxes. */
function glyphHolds(node: Text, index: number, x: number, y: number): boolean {
  if (index < 0 || index >= node.data.length) return false
  const range = document.createRange()
  try {
    range.setStart(node, index)
    range.setEnd(node, index + 1)
  } catch {
    return false
  }
  for (const rect of Array.from(range.getClientRects())) {
    if (rect.width === 0 && rect.height === 0) continue
    if (x >= rect.left && x < rect.right && y >= rect.top - 1 && y <= rect.bottom + 1) return true
  }
  return false
}

/**
 * The text node and offset of the glyph under (x, y). The browser's caret lookup finds a nearby
 * text node; the glyphs around the caret are then tested against their own boxes, horizontal or
 * vertical text alike, since the caret is often one glyph off.
 */
export function caretFromPoint(x: number, y: number): CaretHit | null {
  type CaretFn = (x: number, y: number) => { offsetNode: Node; offset: number } | null
  const position = (document as Document & { caretPositionFromPoint?: CaretFn }).caretPositionFromPoint
  let node: Text | null = null
  let caret = 0
  if (typeof position === 'function') {
    const p = position.call(document, x, y)
    if (p?.offsetNode?.nodeType === Node.TEXT_NODE) {
      node = p.offsetNode as Text
      caret = p.offset
    }
  } else {
    const r = document.caretRangeFromPoint?.(x, y)
    if (r?.startContainer?.nodeType === Node.TEXT_NODE) {
      node = r.startContainer as Text
      caret = r.startOffset
    }
  }
  if (!node) return null
  // Most likely first: the glyph ending at the caret, the one starting there, then outwards.
  for (let d = 0; d <= 4; d++) {
    if (glyphHolds(node, caret - 1 - d, x, y)) return { node, offset: caret - 1 - d }
    if (d > 0 && glyphHolds(node, caret - 1 + d, x, y)) return { node, offset: caret - 1 + d }
  }
  return null
}

/** The text nodes after `start` inside `block`, skipping ruby readings. */
function* following(start: Text, block: Element): Generator<Text> {
  const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT)
  let passed = false
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (n === start) {
      passed = true
      continue
    }
    if (!passed || n.parentElement?.nodeName === 'RT') continue
    yield n as Text
  }
}

/** Where the word holding `text[offset]` starts in `text`; `offset` itself when that is no word. */
export function wordStartIn(text: string, offset: number): number {
  if (!isWordCharacter(text[offset])) return offset
  let start = offset
  while (start > 0 && isWordCharacter(text[start - 1])) start--
  return start
}

/**
 * `text` (read `max` characters and one more) cut back to the end of its last whole word, so the
 * window handed to the dictionary never ends in the middle of one. A single word longer than the
 * window is kept as far as it goes.
 */
export function wholeWords(text: string, max: number): string {
  if (text.length <= max) return text
  let end = max
  if (isWordCharacter(text[max]) && isWordCharacter(text[max - 1])) {
    while (end > 0 && isWordCharacter(text[end - 1])) end--
    if (end === 0) end = max
  }
  return text.slice(0, end).trimEnd()
}

/** The offsets in `text` after its first character where a word starts. */
export function wordStarts(text: string): number[] {
  const starts: number[] = []
  for (let i = 1; i < text.length; i++) if (isWordCharacter(text[i]) && !isWordCharacter(text[i - 1])) starts.push(i)
  return starts
}

/** The text node before `start` inside `block`, skipping ruby readings. */
function previousText(start: Text, block: Element): Text | null {
  const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT)
  let previous: Text | null = null
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (n === start) return previous
    if (n.parentElement?.nodeName !== 'RT') previous = n as Text
  }
  return null
}

/** The box of one glyph, or null when it has none. */
function glyphBox(node: Text, index: number): DOMRect | null {
  const range = document.createRange()
  try {
    range.setStart(node, index)
    range.setEnd(node, index + 1)
  } catch {
    return null
  }
  const box = range.getBoundingClientRect()
  return box.width || box.height ? box : null
}

/**
 * Bounding box of a matched range, ignoring zero-area client rects (such as collapsed
 * `.ocr-lookahead` spans or line-boundary artifacts) so they never pull the pop-up anchor off
 * the visible glyphs.
 */
function rangeBox(range: Range | null): { left: number; top: number; width: number; height: number } | null {
  if (!range) return null
  const rects =
    typeof range.getClientRects === 'function'
      ? Array.from(range.getClientRects()).filter((r) => r.width > 0 && r.height > 0)
      : []
  if (rects.length === 0) {
    const box = range.getBoundingClientRect()
    return box.width || box.height ? box : null
  }
  const left = Math.min(...rects.map((r) => r.left))
  const top = Math.min(...rects.map((r) => r.top))
  const right = Math.max(...rects.map((r) => r.right))
  const bottom = Math.max(...rects.map((r) => r.bottom))
  return { left, top, width: right - left, height: bottom - top }
}

/**
 * Where the word under (node, offset) starts, in a language that spaces its words: back along its
 * text node, and on into the text node before when the word carries on there on the same line
 * (a highlight or a match drawn around part of a word). Lines drawn as nodes of their own (the
 * overlay's runs) touch with no space between, so a word never runs back across a line break.
 */
export function wordStart(node: Text, offset: number, block: Element | null): CaretHit {
  if (!isWordCharacter(node.data[offset])) return { node, offset }
  let at: CaretHit = { node, offset: wordStartIn(node.data, offset) }
  while (at.offset === 0 && block) {
    const before = previousText(at.node, block)
    const last = before ? before.data.length - 1 : -1
    if (!before || !isWordCharacter(before.data[last])) break
    const a = glyphBox(before, last)
    const b = glyphBox(at.node, 0)
    const sameLine =
      a && b && Math.abs(a.top + a.height / 2 - (b.top + b.height / 2)) < Math.min(a.height, b.height) / 2
    if (!sameLine) break
    at = { node: before, offset: wordStartIn(before.data, last) }
  }
  return at
}

/** Up to `length` characters from (start, offset), across text nodes within `block`. */
export function readForward(start: Text, offset: number, length: number, block: Element | null): string {
  let out = start.data.slice(offset)
  if (out.length >= length || !block) return out.slice(0, length)
  for (const node of following(start, block)) {
    out += node.data
    if (out.length >= length) break
  }
  return out.slice(0, length)
}

/** Up to `length` characters before (start, offset), across text nodes within `block`, skipping
    ruby readings. */
export function readBackward(start: Text, offset: number, length: number, block: Element | null): string {
  let out = start.data.slice(0, offset)
  if (!block) return out.slice(-length)
  const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT)
  const before: string[] = []
  for (let n = walker.nextNode(); n && n !== start; n = walker.nextNode()) {
    if (n.parentElement?.nodeName !== 'RT') before.push((n as Text).data)
  }
  for (let i = before.length - 1; i >= 0 && out.length < length; i--) out = before[i] + out
  return out.slice(-length)
}

/**
 * Where `term` starts in `sentence`, at the occurrence whose preceding text best matches `before`
 * (what was on the page before the word). The sentence may be the line's stored text rather than
 * what the page shows, so the place is found by its context, not by counting: of the occurrences,
 * the one with the longest run of the same characters before it, the nearest to `before`'s length
 * on a tie. Null when the word isn't in the sentence.
 */
export function wordInSentence(sentence: string | null, term: string, before: string): number | null {
  if (!sentence || !term) return null
  let best: number | null = null
  let bestScore = -1
  let bestDistance = Infinity
  for (let at = sentence.indexOf(term); at !== -1; at = sentence.indexOf(term, at + 1)) {
    let score = 0
    while (score < at && score < before.length && sentence[at - 1 - score] === before[before.length - 1 - score])
      score++
    const distance = Math.abs(at - before.length)
    if (score > bestScore || (score === bestScore && distance < bestDistance)) {
      best = at
      bestScore = score
      bestDistance = distance
    }
  }
  return best
}

/** A Range over exactly `length` characters from (start, offset), or null if they run out. */
export function forwardRange(start: Text, offset: number, length: number, block: Element | null): Range | null {
  const range = document.createRange()
  range.setStart(start, offset)
  const first = Math.min(start.data.length - offset, length)
  range.setEnd(start, offset + first)
  let remaining = length - first
  if (remaining === 0) return range
  if (!block) return null
  for (const node of following(start, block)) {
    const take = Math.min(node.data.length, remaining)
    range.setEnd(node, take)
    remaining -= take
    if (remaining === 0) return range
  }
  return null
}

interface Headword {
  sources?: Array<{ originalText?: string }>
}
interface ParsedEntry {
  text?: string
  headwords?: Headword[][]
}

/**
 * The word Yomitan's `/tokenize` found at the very start of `windowText`, or null.
 *
 * Its parser anchors at the characters it matched, but an inflected form's whole span (書き込み,
 * not 書) is in `headwords[*][*].sources[*].originalText`; the longest of those that starts with
 * the anchor and is literally in the text is the word.
 */
export function wordAtStart(chunks: unknown, windowText: string): string | null {
  for (const chunk of Array.isArray(chunks) ? chunks : []) {
    const content = (chunk as { content?: unknown })?.content
    for (const group of Array.isArray(content) ? content : []) {
      const entry = (Array.isArray(group) ? group[0] : null) as ParsedEntry | null
      if (!entry?.text) continue
      // Anchors arrive in order: one that is not at the start means no word starts here.
      if (!windowText.startsWith(entry.text)) return null
      let widest = entry.text
      for (const headwords of entry.headwords ?? []) {
        for (const headword of Array.isArray(headwords) ? headwords : []) {
          for (const source of headword?.sources ?? []) {
            const text = source?.originalText
            if (text && text.length > widest.length && text.startsWith(entry.text) && windowText.startsWith(text))
              widest = text
          }
        }
      }
      return widest
    }
  }
  return null
}

export interface Scanner {
  /** The pointer is at `point` with Shift held. */
  scan(point: ScanPoint): void
  /** Shift was let go: nothing more is looked up. The pop-up and its word's selection stay. */
  stop(): void
  /** The pop-up closed: clear its word's selection, unless the reader selected something else. */
  clearSelection(): void
}

export function createScanner(options: ScannerOptions): Scanner {
  let active = false
  let latest: ScanPoint | null = null
  let lastTick = 0
  let tickTimer: ReturnType<typeof setTimeout> | null = null
  let inFlight = false
  let rerun = false
  let pending: { key: string; timer: ReturnType<typeof setTimeout> } | null = null
  let shown: string | null = null
  let selected: Range | null = null
  const cache = new Map<string, string>()
  /** Words being found, by their window: the pointer and `readAhead` share one request. */
  const finding = new Map<string, Promise<string | null>>()
  let aheadRun = 0
  /** Where the last lookup read from, for `readAhead`. */
  let lastHit: { node: Text; offset: number; block: Element | null; term: string | null } | null = null

  const cancelPending = (): void => {
    if (pending) clearTimeout(pending.timer)
    pending = null
  }

  function wordAt(windowText: string): Promise<string | null> {
    const cached = cache.get(windowText)
    if (cached !== undefined) return Promise.resolve(cached || null)
    const already = finding.get(windowText)
    if (already) return already
    const found = (async (): Promise<string | null> => {
      try {
        const word = wordAtStart(await options.tokenize(windowText, windowText.length), windowText)
        if (cache.size >= 2000) {
          let drop = 500
          for (const k of cache.keys()) {
            cache.delete(k)
            if (--drop <= 0) break
          }
        }
        cache.set(windowText, word ?? '')
        return word
      } catch (error) {
        console.warn('[scan] tokenize failed', error)
        return null // not cached: the API may be back on the next try
      } finally {
        finding.delete(windowText)
      }
    })()
    finding.set(windowText, found)
    return found
  }

  /**
   * The words starting at the next few characters past (node, offset), found while the pointer
   * rests, one at a time and never while the pointer's own lookup runs; the next word's entries
   * are fetched too. Moving on along the line then finds its word, and its entries, waiting.
   */
  async function readAhead(node: Text, offset: number, block: Element | null, term: string | null): Promise<void> {
    const run = ++aheadRun
    if (options.spaces?.()) {
      // Words start only after a space or a mark: the next few of them, not every character.
      const text = readForward(node, offset, SPACED_SCAN_WINDOW * 2, block)
      const starts = wordStarts(text).slice(0, AHEAD_WORDS)
      const next = starts.find((start) => start >= (term?.length ?? 1))
      for (const start of starts) {
        if (run !== aheadRun || !active || inFlight) return
        const windowText = wholeWords(text.slice(start, start + SPACED_SCAN_WINDOW + 1), SPACED_SCAN_WINDOW)
        if (!windowText.trim()) continue
        const word = await wordAt(windowText)
        if (word && start === next && run === aheadRun && active) options.prefetch?.(word)
      }
      return
    }
    const text = readForward(node, offset, SCAN_WINDOW + AHEAD, block)
    const next = term ? term.length : 1
    // Prioritize the next word boundary first (and at most 2 nearby offsets), instead of flooding
    // single-threaded Yomitan with 8 sequential mid-word `/tokenize` requests on every hover pause.
    const offsets = [next, next + 1]
    if (next > 1) offsets.push(1)
    for (const i of offsets) {
      if (i <= 0 || i > AHEAD || i >= text.length) continue
      if (run !== aheadRun || !active || inFlight) return
      const windowText = text.slice(i, i + SCAN_WINDOW)
      if (!windowText.trim()) continue
      const word = await wordAt(windowText)
      if (word && i === next && run === aheadRun && active) options.prefetch?.(word)
    }
  }

  function select(range: Range): void {
    const selection = window.getSelection()
    if (!selection || !range.startContainer.isConnected) return
    selection.removeAllRanges()
    selection.addRange(range)
    selected = range.cloneRange()
  }

  async function look(): Promise<void> {
    const point = latest
    if (!active || !point) return
    const hit = caretFromPoint(point.x, point.y)
    if (!hit || !hit.node.parentElement?.closest(options.region)) return
    const block = hit.node.parentElement.closest(options.block)
    const spaced = options.spaces?.() ?? false
    // In a language that spaces its words, from the start of the word under the pointer, and
    // only whole words; in Japanese, from the character under it.
    if (spaced) Object.assign(hit, wordStart(hit.node, hit.offset, block))
    const windowText = spaced
      ? wholeWords(readForward(hit.node, hit.offset, SPACED_SCAN_WINDOW + 1, block), SPACED_SCAN_WINDOW)
      : readForward(hit.node, hit.offset, SCAN_WINDOW, block)
    if (!windowText.trim()) return
    const term = await wordAt(windowText)
    if (!active) return
    lastHit = { node: hit.node, offset: hit.offset, block, term }
    if (!term) {
      // Off any word: whatever was about to open is not wanted. The pop-up already open stays.
      cancelPending()
      return
    }
    const range = forwardRange(hit.node, hit.offset, term.length, block)
    const box = rangeBox(range)
    // screen − client is where this document's viewport sits on the desktop.
    const anchor =
      box && (box.width || box.height)
        ? {
            x: box.left + point.screenX - point.x,
            y: box.top + point.screenY - point.y,
            width: box.width,
            height: box.height
          }
        : null
    // The same word at the same place is the pop-up already showing; elsewhere it moves.
    const key = `${term}@${Math.round(anchor?.x ?? point.screenX)},${Math.round(anchor?.y ?? point.screenY)}`
    const sentence = options.sentenceOf(hit.node)
    if (key === shown) {
      cancelPending()
      return
    }
    if (pending?.key === key) return
    cancelPending()
    // Its entries are fetched while the pointer rests, rather than once the pop-up asks.
    options.prefetch?.(term)
    const timer = setTimeout(() => {
      pending = null
      if (!active) return
      shown = key
      if (range) select(range)
      const before = readBackward(hit.node, hit.offset, BEFORE_CONTEXT, block)
      options.show({ term, sentence, sentenceWord: wordInSentence(sentence, term, before), anchor, point })
    }, DWELL_MS)
    pending = { key, timer }
  }

  async function tick(): Promise<void> {
    tickTimer = null
    if (inFlight) {
      // One lookup at a time: run once more with the latest point when it lands.
      rerun = true
      return
    }
    inFlight = true
    lastTick = performance.now()
    lastHit = null
    try {
      await look()
    } finally {
      inFlight = false
      if (rerun) {
        rerun = false
        if (active) void tick()
      } else if (lastHit && active) {
        const { node, offset, block, term } = lastHit
        void readAhead(node, offset, block, term)
      }
    }
  }

  return {
    scan(point) {
      active = true
      latest = point
      const since = performance.now() - lastTick
      if (since >= THROTTLE_MS) void tick()
      else tickTimer ??= setTimeout(() => void tick(), THROTTLE_MS - since)
    },
    stop() {
      if (!active) return
      active = false
      shown = null
      rerun = false
      aheadRun++
      cancelPending()
      if (tickTimer) clearTimeout(tickTimer)
      tickTimer = null
    },
    clearSelection() {
      const selection = window.getSelection()
      const current = selection?.rangeCount === 1 ? selection.getRangeAt(0) : null
      if (
        selected &&
        current &&
        current.startContainer === selected.startContainer &&
        current.startOffset === selected.startOffset &&
        current.endContainer === selected.endContainer &&
        current.endOffset === selected.endOffset
      )
        selection?.removeAllRanges()
      selected = null
      shown = null
    }
  }
}
