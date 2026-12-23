/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/**
 * The Notebook's names and terms on the overlay (#496): underlined where they stand in the text,
 * and looked up as one word each, their own card opening in place of the dictionary's pop-up.
 *
 * The Log owns the Notebook. It sends what each entry is written as (`notebook:terms`), and an
 * entry's card when one is asked for (`notebook:card-request`, `notebook:card`); the card opens in
 * Kimochi's own pop-up window (`show_popover`, kind `notebook`), whatever the dictionary engine,
 * and with none.
 *
 * `findTerms` and `applyTerms` are pure: Read along (controller.js) and the full-screen dictionary
 * make their stops with them, so a term is one stop there too.
 */
import { findMatches, standsAlone } from './notebook-match.js'
import { caretFromPoint, forwardRange } from './scan-text.js'
import { hexToRgbTriplet } from './settings.js'
import { spanRange, union, wordSegments } from './text-units.js'
import { isWordText, runsOnInto, JAPANESE_WORDS } from './word-nav.js'

// --- terms in units (pure, tested in scripts/notebook-terms.test.mjs) ---------------------------

/** Whether `next` carries on right where `unit` ends, so a word may run through: drawn against
 * it on the same line, or the next row of the same hooked line. */
function touches(unit, next) {
  if (unit.sentence != null && unit.sentence === next.sentence) return true
  const a = unit.box
  const b = next.box
  if (!a || !b || Boolean(unit.vertical) !== Boolean(next.vertical)) return false
  const [along, size, across, thick] = unit.vertical ? ['y', 'height', 'x', 'width'] : ['x', 'width', 'y', 'height']
  const thickness = Math.min(a[thick], b[thick])
  const shared = Math.min(a[across] + a[thick], b[across] + b[thick]) - Math.max(a[across], b[across])
  return shared > thickness / 2 && Math.abs(b[along] - (a[along] + a[size])) < thickness * 0.4
}

/**
 * Where `patterns` (longest first, notebook-match.ts) stand in `units` (in reading order), as
 * `{unit, start, end, text, entryId}`: `start` in the unit it begins in, `end` past that unit's
 * text when OCR split the term across boxes, counted in the units' own characters. Only where it is
 * a word of its own (`standsAlone`); text in a box apart is not part of the same word.
 */
export function findTerms(units, patterns, words = JAPANESE_WORDS) {
  const found = []
  if (!patterns?.length) return found
  const alone = standsAlone(Boolean(words.spaces))
  for (let first = 0; first < units.length;) {
    // One stretch of text that reads on from unit to unit, and which unit each character is in.
    let text = ''
    const at = []
    const apart = new Set()
    let index = first
    for (; index < units.length; index++) {
      const unit = units[index]
      if (index > first) {
        const before = units[index - 1]
        if (!runsOnInto(before, unit)) break
        if (words.spaces && !before.joinsNext && !/\s$/u.test(before.text) && !/^\s/u.test(unit.text)) {
          text += ' '
          at.push(null)
        } else if (!before.joinsNext && !touches(before, unit)) apart.add(text.length)
      }
      for (let i = 0; i < unit.text.length; i++) at.push({ unit: index, offset: i })
      text += unit.text
    }
    const accept = (all, start, end) => {
      const from = apart.has(start) ? start : 0
      return alone(all.slice(from, apart.has(end) ? end : undefined), start - from, end - from)
    }
    for (const match of findMatches(patterns, text, accept)) {
      const own = at.slice(match.start, match.end).filter(Boolean)
      if (!own.length) continue
      const { unit, offset } = own[0]
      found.push({
        unit,
        start: offset,
        end: offset + own.length,
        text: text.slice(match.start, match.end),
        entryId: match.entryId
      })
    }
    first = index
  }
  return found
}

/**
 * `units` (with their tokens, word-nav.js) with each of `terms` as one stop: the tokens it covers
 * are gone, and what it leaves of a token that reached past it (the で of a mis-split 光で) is a
 * stop of its own. A term's token carries `notebook`, its entry.
 */
export function applyTerms(units, terms) {
  if (!terms?.length) return units
  // Everything on one scale: characters from the start of the first unit.
  const starts = []
  let text = ''
  for (const unit of units) {
    starts.push(text.length)
    text += unit.text
  }
  const covers = terms
    .map((term) => ({ ...term, from: starts[term.unit] + term.start, to: starts[term.unit] + term.end }))
    .sort((a, b) => a.from - b.from)
  const tokens = units.map(() => [])
  const add = (from, to, extra) => {
    let unit = starts.length - 1
    while (unit > 0 && starts[unit] > from) unit--
    tokens[unit].push({ start: from - starts[unit], end: to - starts[unit], text: text.slice(from, to), ...extra })
  }
  units.forEach((unit, index) => {
    for (const token of unit.tokens ?? []) {
      const to = starts[index] + token.end
      let from = starts[index] + token.start
      const over = covers.filter((cover) => cover.from < to && cover.to > from)
      if (!over.length) {
        tokens[index].push(token)
        continue
      }
      for (const cover of over) {
        const piece = text.slice(from, cover.from)
        if (cover.from > from) add(from, cover.from, { word: token.word && isWordText(piece) })
        from = Math.max(from, cover.to)
      }
      if (from < to) add(from, to, { word: token.word && isWordText(text.slice(from, to)) })
    }
  })
  for (const cover of covers)
    tokens[cover.unit].push({
      start: cover.start,
      end: cover.end,
      text: cover.text,
      word: true,
      notebook: cover.entryId
    })
  return units.map((unit, index) => ({ ...unit, tokens: tokens[index].sort((a, b) => a.start - b.start) }))
}

// --- the overlay's side --------------------------------------------------------------------------

/** How long the pointer rests on a term before its card opens: a glide passes over (scan-text.ts). */
const DWELL_MS = 20
/** How long the Log may take to answer with a card. */
const CARD_WAIT_MS = 4000
/** Text the pointer can look words up in (api-lookup.js `LOOKUP_TEXT`). */
const TEXT_BLOCK = '[data-ocr-word-box], .hook-card-text'

/**
 * @param {object} context
 * @param {HTMLElement} context.layer where the marks are drawn, over the text
 * @param {() => object[]} context.units the text on screen, in reading order (text-units.js)
 * @param {() => unknown[]} context.stamp what that text and its places follow from; the marks are
 *   placed again when any of it changes
 * @param {(element: HTMLElement) => object[]|null} context.charRects render.js `charRects`
 * @param {(term: object) => boolean} context.covered whether something drawn over the text hides a term
 * @param {() => object|undefined} context.words the language being read (word-nav.js `JAPANESE_WORDS`)
 * @param {() => {x: number, y: number}|null} context.origin where the overlay is on the desktop
 * @param {() => object|null} context.lookup what a lookup made inside the card goes to
 *   (PopoverApp.tsx `NotebookLookup`)
 * @param {(up: boolean) => void} context.shown the card opened or closed
 * @param {() => void} context.quietEngine stop the dictionary's own lookup and close its pop-up
 * @param {() => boolean} context.replaces whether the dictionary's next pop-up takes the card's
 *   window (the Yomitan API's), so the card need not be closed for it
 * @param {(command: string, args: object) => Promise<unknown>} context.invoke
 * @param {(event: string, payload?: unknown) => Promise<unknown>} context.emit
 * @param {(event: string, handler: (event: {payload: any}) => void) => Promise<unknown>} context.listen
 * @param {(record: object) => void} context.log
 */
export function createNotebookTerms(context) {
  let patterns = []
  /** Where the terms on screen are: `findTerms`'s, with `segments`, `range` and `marks`. */
  let placed = []
  let stamp = null
  const cards = new Map()
  const waiting = new Map()
  let requests = 0
  /** The term whose card is open or opening. */
  let active = null
  let pending = null
  let hovered = null
  let runs = 0

  // --- marks ----------------------------------------------------------------------------------

  /** The marks follow the text: called after it is drawn, and on the overlay's 100 ms tick. */
  function refresh(force = false) {
    if (!patterns.length && !placed.length) return
    const next = context.stamp()
    if (!force && stamp && next.length === stamp.length && next.every((value, i) => Object.is(value, stamp[i]))) return
    stamp = next
    const units = patterns.length ? context.units() : []
    const before = placed
    const marks = before.flatMap((term) => term.marks)
    placed = findTerms(units, patterns, context.words())
      .map((term) => {
        const range = spanRange(units, term.unit, term.start, term.end - term.start)
        if (!range) return null
        const unit = units[term.unit]
        const segments = wordSegments(units, term, range, context.charRects).filter((r) => r.width > 0 && r.height > 0)
        return { ...term, range, segments, element: unit.element, node: unit, vertical: Boolean(unit.vertical) }
      })
      .filter((term) => term?.segments.length && !context.covered(term))
    for (const term of placed) {
      term.marks = term.segments.map((rect) => {
        const mark = marks.pop() ?? context.layer.appendChild(document.createElement('div'))
        mark.className = 'notebook-mark'
        mark.toggleAttribute('data-vertical', term.vertical)
        Object.assign(mark.style, {
          left: `${rect.left}px`,
          top: `${rect.top}px`,
          width: `${rect.width}px`,
          height: `${rect.height}px`
        })
        return mark
      })
    }
    for (const mark of marks) mark.remove()
    hovered = null
    light()
  }

  /** The term under the pointer, and the one whose card is open, marked whole. */
  function light() {
    for (const term of placed) {
      const lit = term === hovered || (active !== null && sameTerm(term, active))
      for (const mark of term.marks) mark.toggleAttribute('data-lit', lit)
    }
  }

  const sameTerm = (a, b) =>
    a.entryId === b.entryId && a.element === b.element && a.start === b.start && a.text === b.text

  /** The term drawn at a point of the overlay. */
  function at(x, y) {
    if (!placed.length) return null
    const on = placed.find((term) =>
      term.segments.some(
        (r) => x >= r.left && x <= r.left + r.width && y >= r.top - 2 && y <= r.top + r.height + 2 && r.width > 0
      )
    )
    // A dictionary reads the character under the pointer by its own box, which may stand a little
    // outside the glyph: whatever it would read of the term is the term.
    const caret = on ? null : caretFromPoint(x, y)
    const term =
      on ??
      (caret &&
        placed.find(
          ({ range }) =>
            range.isPointInRange(caret.node, caret.offset) && range.isPointInRange(caret.node, caret.offset + 1)
        ))
    return term ?? null
  }

  // --- the pointer ---------------------------------------------------------------------------

  function cancelPending() {
    if (pending) clearTimeout(pending.timer)
    pending = null
  }

  /** Light the term at a point (null: the pointer is nowhere it could look up). */
  function hover(point) {
    const next = point ? at(point.x, point.y) : null
    if (next === hovered) return
    hovered = next
    light()
  }

  /**
   * The pointer at (x, y) of the overlay, asking for a lookup or not. True when it is on a term:
   * the lookup is the Notebook's, and the dictionary must not hear of it.
   */
  function scan(x, y, asking, { now = false } = {}) {
    if (!asking) {
      cancelPending()
      return false
    }
    const term = at(x, y)
    if (!term) {
      cancelPending()
      // On to an ordinary word, whose own pop-up takes over. Off the text, the card stays.
      if (active && caretFromPoint(x, y)?.node.parentElement?.closest(TEXT_BLOCK)) leave()
      return false
    }
    if (active && sameTerm(term, active)) {
      cancelPending()
      return true
    }
    if (pending && sameTerm(term, pending.term) && !now) return true
    cancelPending()
    context.quietEngine()
    const open = () => {
      pending = null
      void lookUp({
        ...term,
        rect: union(term.segments.map((r) => ({ x: r.left, y: r.top, width: r.width, height: r.height }))),
        sentence: term.node.sentence ?? term.node.text,
        select: true
      })
    }
    if (now) open()
    else pending = { term, timer: setTimeout(open, DWELL_MS) }
    return true
  }

  /** Select the term, as every engine does its match: the box then shows it whole (render.js). */
  function select(term) {
    const node = term.range?.startContainer
    // Text drawn again under the open card leaves its range on the element that held it.
    if (!node?.isConnected || node.nodeType !== Node.TEXT_NODE) return
    const block = node.parentElement?.closest(TEXT_BLOCK) ?? null
    const range = forwardRange(node, term.range.startOffset, term.text.length, block) ?? term.range
    const selection = window.getSelection()
    selection?.removeAllRanges()
    selection?.addRange(range)
    term.selected = range.cloneRange()
  }

  // --- the card ------------------------------------------------------------------------------

  /** An entry's card from the Log, `{entry, width, height}`, or null. Kept until the Notebook changes. */
  function card(entryId) {
    let answer = cards.get(entryId)
    if (!answer) {
      const id = `${Date.now()}-${++requests}`
      answer = new Promise((resolve) => {
        const timer = setTimeout(() => {
          waiting.delete(id)
          cards.delete(entryId)
          resolve(null)
        }, CARD_WAIT_MS)
        waiting.set(id, (value) => {
          clearTimeout(timer)
          resolve(value)
        })
      })
      cards.set(entryId, answer)
      void context.emit('notebook:card-request', { id, entryId })
    }
    return answer
  }

  /**
   * Open the card of `term` (`{entryId, text}`) beside `rect` (overlay coordinates), in place of
   * the dictionary's pop-up. Resolves whether it opened.
   */
  async function lookUp(term) {
    const run = ++runs
    cancelPending()
    context.quietEngine()
    active = { ...term, open: false, nested: false }
    context.shown(true)
    if (term.select) select(active)
    light()
    const found = await card(term.entryId)
    if (run !== runs) return false
    const origin = context.origin() ?? { x: 0, y: 0 }
    const { rect } = term
    try {
      if (!found) throw new Error('The Log did not answer with the entry')
      active.open = true
      await context.invoke('show_popover', {
        kind: 'notebook',
        term: term.text,
        cursorX: origin.x + rect.left + rect.width / 2,
        cursorY: origin.y + rect.top + rect.height / 2,
        anchor: { x: origin.x + rect.left, y: origin.y + rect.top, width: rect.width, height: rect.height },
        width: found.width,
        height: found.height,
        baseUrl: '',
        focus: false,
        sentence: term.sentence ?? null,
        notebookEntry: found.entry,
        notebookLookup: context.lookup()
      })
      context.log({ check: 'notebook-term-lookup', shown: true })
      return run === runs
    } catch (error) {
      context.log({ check: 'notebook-term-lookup', shown: false, error: String(error?.message ?? error) })
      if (run === runs) forget()
      return false
    }
  }

  /** The card is gone, or no longer the one showing. */
  function forget({ replaced = false } = {}) {
    if (!active) return
    const { selected } = active
    active = null
    runs++
    if (!replaced) {
      const selection = window.getSelection()
      const current = selected && selection?.rangeCount === 1 ? selection.getRangeAt(0) : null
      if (
        current?.startContainer === selected?.startContainer &&
        current?.startOffset === selected?.startOffset &&
        current?.endContainer === selected?.endContainer
      )
        selection?.removeAllRanges()
      context.shown(false)
    }
    light()
  }

  /** Close the card. */
  function dismiss() {
    cancelPending()
    if (!active) return
    forget()
    void context.invoke('hide_popover', {}).catch(() => {})
  }

  /** The dictionary is about to look another word up: the card makes way for its pop-up. */
  function leave() {
    if (context.replaces()) forget({ replaced: true })
    else dismiss()
  }

  /** Scroll the open card, or press its button, for the controller (as overlay.js `controlPopup`). */
  function control({ scroll, step, focus }) {
    if (!active) return false
    if (scroll || focus) void context.emit('popover:control', { scroll, focus })
    if (step) return false
    return ['enter', 'exit', 'press', 'refocus', 'up', 'down'].includes(focus)
  }

  /** The 100 ms tick: the marks kept in place, and the open card kept the only pop-up. */
  function tick(enginePopupUp) {
    refresh()
    if (!active || active.nested) return
    // A lookup the dictionary had under way when the pointer reached the term.
    if (enginePopupUp) context.quietEngine()
    if (active.selected && window.getSelection()?.isCollapsed !== false) select(active)
  }

  const ready = Promise.all([
    context.listen('notebook:terms', ({ payload }) => {
      patterns = Array.isArray(payload?.patterns) ? payload.patterns : []
      cards.clear()
      refresh(true)
    }),
    context.listen('notebook:card', ({ payload }) => {
      const answer = waiting.get(payload?.id)
      waiting.delete(payload?.id)
      answer?.(payload.card ?? null)
    }),
    context.listen('popover:hide', ({ payload }) => {
      if (!payload?.level && active?.open) forget()
    })
  ]).then(() => context.emit('notebook:terms-request'))

  return {
    ready,
    refresh,
    /** The marks in the reader's highlight colour, `#rrggbb` (Settings → Overlay → Overlay
     * appearance); overlay-text.css draws them. */
    setColor(color) {
      const rgb = hexToRgbTriplet(color)
      if (rgb) context.layer.style.setProperty('--ocr-hl-rgb', rgb)
      else context.layer.style.removeProperty('--ocr-hl-rgb')
    },
    /** Whether the terms are underlined (`overlayNotebookUnderlines`). Off, only the line goes: each
     * term is still found, pointed at and looked up as one. */
    setUnderlines(on) {
      context.layer.toggleAttribute('data-no-underline', !on)
    },
    tick,
    hover,
    scan,
    at,
    card,
    lookUp,
    leave,
    dismiss,
    control,
    /** The dictionary's pop-up took the card's window. */
    replaced: () => forget({ replaced: true }),
    /** The terms in `units`, each one stop (`applyTerms`). */
    apply: (units) => applyTerms(units, findTerms(units, patterns, context.words())),
    /** A lookup made inside the card opened the dictionary's pop-up beside it: both stay. */
    nest() {
      if (active) active.nested = true
      return Boolean(active)
    },
    get active() {
      return active
    },
    /** What the open card is of, as marked in the text (overlay.js `matchedRange`). */
    get range() {
      return active?.range?.startContainer.isConnected ? active.range : null
    }
  }
}

export default { createNotebookTerms, findTerms, applyTerms }
