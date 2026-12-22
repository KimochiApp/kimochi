/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Linux GNOME runtime. */
/**
 * The Notebook's terms for Read along in GNOME's controller host (gnome-controller-host.js, #496).
 *
 * That window holds only the text, as units made from the Shell's words; the terms' marks and their
 * card are the overlay's (notebook-terms.js). So the stops are made here, from the same patterns
 * and by the same rules, and opening one asks the overlay for its card.
 */
import { applyTerms, findTerms } from './notebook-terms.js'
import { union } from './text-units.js'

/** The Shell's words (`cells`: `{index, offset, x, y, width, height}`) that hold any of `start`–`end`. */
export function cellsIn(cells, start, end) {
  return cells.filter((cell, at) => cell.offset < end && (cells[at + 1]?.offset ?? Infinity) > start)
}

/** The Shell's words a Range over the host's text covers, through each unit it runs over. */
export function rangeCells(range) {
  const first = range.startContainer.parentElement?.parentElement
  const last = range.endContainer.parentElement?.parentElement
  const found = []
  for (let unit = first; unit?.cells; unit = unit.nextElementSibling) {
    found.push(
      ...cellsIn(unit.cells, unit === first ? range.startOffset : 0, unit === last ? range.endOffset : Infinity)
    )
    if (unit === last) break
  }
  return found
}

/**
 * @param {object} context
 * @param {(event: string, handler: (event: {payload: any}) => void) => Promise<unknown>} context.listen
 * @param {(event: string, payload?: unknown) => Promise<unknown>} context.emit
 * @param {(args: object) => Promise<unknown>} context.overlay the overlay's `notebook` command
 * @param {(index: number) => Promise<unknown>} context.unmark take the Shell's highlight off the text
 * @param {() => object|undefined} context.words the language being read (word-nav.js `JAPANESE_WORDS`)
 */
export function createGnomeNotebook(context) {
  let patterns = []
  /** The term whose card is open or opening: `{open}`. */
  let active = null

  const ready = Promise.all([
    context.listen('notebook:terms', ({ payload }) => {
      patterns = Array.isArray(payload?.patterns) ? payload.patterns : []
    }),
    context.listen('popover:hide', ({ payload }) => {
      if (!payload?.level && active?.open) active = null
    })
  ]).then(() => context.emit('notebook:terms-request'))

  return {
    ready,
    /** `units` with each term one stop. Where the text is comes from the Shell, not this page's
     * own hidden layout: a term OCR split across boxes is only one where the boxes touch. */
    apply(units) {
      const placed = units.map((unit) => {
        const cells = unit.element?.cells
        if (!cells?.length) return unit
        const { left, top, width, height } = union(cells)
        return { ...unit, box: { x: left, y: top, width, height } }
      })
      return applyTerms(units, findTerms(placed, patterns, context.words()))
    },
    async lookUp({ entryId, text, sentence, range }) {
      const cells = rangeCells(range)
      if (!cells.length) return false
      const mine = (active = { open: false })
      try {
        // The word before keeps the Shell's highlight, and its lookup may still be under way.
        await context.unmark(cells[0].index).catch(() => {})
        const { left, top, width, height } = union(cells)
        const { x, y, width: w, height: h } = cells[0]
        const opened = await context.overlay({
          op: 'lookup',
          entryId,
          text,
          sentence,
          rect: { x: left, y: top, width, height },
          at: { x: x + w / 2, y: y + h / 2 }
        })
        if (active === mine) {
          if (opened) mine.open = true
          else active = null
        }
        return opened === true
      } catch {
        if (active === mine) active = null
        return false
      }
    },
    /** An ordinary word is looked up next: its pop-up is another window, so the card closes. */
    leave() {
      if (!active) return
      active = null
      void context.overlay({ op: 'leave' }).catch(() => {})
    },
    card: () => Promise.resolve(null),
    /** Scroll the open card or press its button (as notebook-terms.js `control`). */
    control({ scroll, focus }) {
      if (scroll || focus) void context.emit('popover:control', { scroll, focus })
      return ['enter', 'exit', 'press', 'refocus', 'up', 'down'].includes(focus)
    },
    /** Whether the card is up: what the controller's buttons then go to. */
    get open() {
      return Boolean(active?.open)
    }
  }
}
