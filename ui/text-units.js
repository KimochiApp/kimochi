/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/**
 * The overlay's text as units, one per run of text a lookup ranges over, and where characters of
 * them are drawn. Read along (controller.js) steps through these, and the Notebook's marks
 * (notebook-terms.js) are found in and drawn over them, so both agree on what a word is.
 */
import { lineRects, nodePosition, runsOnInto } from './word-nav.js'

/**
 * The text nodes a run's text is drawn with, in order: its own, and those of the glyphs placed
 * one by one (`.ocr-glyph`). Not the joiner that follows a run, which is no part of its text.
 */
export function runTextNodes(holder) {
  const text = (parent) => [...parent.childNodes].filter((child) => child.nodeType === Node.TEXT_NODE)
  return [...holder.childNodes]
    .flatMap((child) =>
      child.nodeType === Node.TEXT_NODE ? [child] : child.classList?.contains('ocr-glyph') ? text(child) : []
    )
    .filter((node) => node.length)
}

/** A unit's text nodes: one, except a box whose glyphs were placed one by one (`boxUnits`). */
export function nodesOf(unit) {
  return unit.nodes ?? [unit.node]
}

/**
 * The units of the boxes in `container` (render.js), in document order: the box's text in word
 * mode (each of its lines, for a block drawn line by line), and each laid-out line or word of a
 * group in grouped mode. A run is drawn as one text node, or as several when its glyphs were placed
 * one by one (render.js `appendRunText`: plain text between `.ocr-glyph` spans); the unit is all
 * of them (`nodes`), its text theirs joined, which is the box's own text.
 */
export function boxUnits(container) {
  const units = []
  for (const element of container.children) {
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
  return units
}

/**
 * A Range over `length` characters from (`unitIndex`, `start`), running on through the next units
 * in reading order where they reach past the unit's end (a word OCR split across boxes, or a
 * lookup reading on), as far as the text goes. Null once the text is no longer on the page.
 */
export function spanRange(units, unitIndex, start, length) {
  const unit = units[unitIndex]
  if (!unit?.node.isConnected) return null
  const range = document.createRange()
  const first = nodePosition(nodesOf(unit), start)
  range.setStart(first.node, first.offset)
  let remaining = length
  for (let index = unitIndex; index < units.length; index++) {
    const next = units[index]
    if (!next.node.isConnected) break
    if (index > unitIndex && !runsOnInto(units[index - 1], next)) break
    const from = index === unitIndex ? start : 0
    const take = Math.min(next.text.length - from, remaining)
    const last = nodePosition(nodesOf(next), from + take, true)
    range.setEnd(last.node, last.offset)
    remaining -= take
    if (remaining <= 0) break
  }
  return range
}

/** The box around `rects` ({x, y, width, height}), as {left, top, width, height}. */
export function union(rects) {
  const left = Math.min(...rects.map((rect) => rect.x))
  const top = Math.min(...rects.map((rect) => rect.y))
  const right = Math.max(...rects.map((rect) => rect.x + rect.width))
  const bottom = Math.max(...rects.map((rect) => rect.y + rect.height))
  return { left, top, width: right - left, height: bottom - top }
}

export function wordRect(range) {
  const rects = [...range.getClientRects()].filter((rect) => rect.width > 0 && rect.height > 0)
  if (!rects.length) return range.getBoundingClientRect()
  return union(rects.map((rect) => ({ x: rect.left, y: rect.top, width: rect.width, height: rect.height })))
}

/**
 * Where a word (`{unit, start, end}`, drawn by `range`) is on the source, one rectangle per line it
 * spans.
 *
 * A word-mode box's characters come from the runs its text is fitted with (`charRects`), which
 * hold even while the box's text is hidden and its lookahead carries the next boxes' words.
 * Grouped text, and a block's lines, are laid over the source as drawn, so there the drawn text
 * is where the word is.
 */
export function wordSegments(units, word, range, charRects) {
  const lines = new Map()
  // The word's characters in its own box, then any it runs on into the next boxes.
  let start = word.start
  let remaining = word.end - word.start
  for (let index = word.unit; index < units.length && remaining > 0; index++) {
    const unit = units[index]
    const cells = unit.history ? null : charRects?.(unit.element)
    if (!cells) return domSegments(units, word, range)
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
function domSegments(units, word, range) {
  const cells = []
  let start = word.start
  let remaining = word.end - word.start
  for (let index = word.unit; index < units.length && remaining > 0; index++) {
    const unit = units[index]
    if (index > word.unit && !runsOnInto(units[index - 1], unit)) break
    if (!unit.node.isConnected) break
    const nodes = nodesOf(unit)
    const end = Math.min(unit.text.length, start + remaining)
    for (let at = start; at < end; at++) cells.push(characterRect(nodes, at))
    remaining -= end - start
    start = 0
  }
  const lines = lineRects(cells, Boolean(units[word.unit]?.vertical))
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
    if (rect.width > 0 && rect.height > 0 && (!best || rect.width * rect.height > best.width * best.height)) best = rect
  }
  return best && { left: best.left, top: best.top, width: best.width, height: best.height }
}
