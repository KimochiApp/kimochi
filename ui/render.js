/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/**
 * Drawing recognised text over the captured source.
 *
 * A port of src/renderer/src/components/TextOverlay.tsx, including both of its
 * render modes and — more importantly — the interaction contract that makes
 * Yomitan work on top of it:
 *
 *  - every box carries the *next ten* annotations' text, in reading order, unseen
 *    but present in the DOM, so a lookup can run past the end of a box when OCR
 *    split a word (see `.ocr-lookahead` in overlay.html for how it stays scannable)
 *  - while a lookup's selection runs past the hovered box, that box widens to show
 *    the whole matched word and the boxes whose text it swallowed are hidden, so the
 *    reader sees 食べました once, where 食べ was, rather than two lit halves (see
 *    `selectionExtension` and `.ocr-word-current[data-ext]` in overlay.html)
 *  - entering a box dismisses any open popup with a synthetic Escape
 *  - clicking dispatches a synthetic shift+mousedown, which is what Yomitan's
 *    scanner treats as "look this up"; clicking the same box again dismisses
 *  - hovering pauses auto-scan, so the page cannot change out from under a lookup
 *
 * This is deliberately plain DOM rather than a framework: the overlay shares a
 * realm with Yomitan's content script, whose text scanner holds live Ranges over
 * these very text nodes. Re-rendering underneath it would break lookups.
 */

import { mapAnnotations, mapRect } from './geometry.js'
import { visibleAnnotations, groupTextAnnotations, getBoundingBox } from './annotations.js'
import { brokenWordStart, joiner, wordBreak } from './script-text.js'
import { languageOf } from './languages.js'
import { layoutParts, characterCells, charsOf, squeezeMargins, wholeWords } from './text-layout.js'
import { textStyle, textUnits, wordPieces, estimateAdvance, TEXT_FONT_PROPERTY } from './language-style.js'
import { hexToRgbTriplet, highlightStrength } from './settings.js'
import { shownForHits } from './hit-visible.js'
import { isRealPointer } from './real-pointer.js'

const LOOKAHEAD = 10
const PROXIMITY_MAX_DISTANCE = 300
const GROUP_PADDING_X = 8
const GROUP_PADDING_Y = 6
const GROUP_LINE_HEIGHT = 1.3
/** Japanese glyphs are close to square; 0.85 leaves room without clipping. */
const CHAR_ASPECT_RATIO = 0.85
/** The card's own border: its runs are placed against the padding box inside it. */
/** The card's edge is an inset shadow (overlay-text.css), so its padding box is its whole box. */
const GROUP_BORDER = 0
/**
 * Grouped text is set in the platform's Japanese gothic, whose kana and kanji all advance one
 * em, so a run's cells are even and spacing alone can stretch it over the original.
 */
export const GROUP_FONT =
  "'Hiragino Sans', 'Hiragino Kaku Gothic ProN', 'Noto Sans JP', 'Noto Sans CJK JP', 'Yu Gothic', 'Meiryo', sans-serif"

/**
 * The typeface Manga OCR's text is set in: Zen Kaku Gothic Antique, a gothic with the classic
 * kana of manga lettering, bundled (dist/ui/fonts/manga.css, from scripts/prepare.mjs) so it needs
 * no network. Light enough at 500 to read over the page; 700 for text big for its page, which in
 * manga is shouted and lettered bold. The platform gothic stands in until it has loaded.
 */
export const MANGA_FONT = `'Zen Kaku Gothic Antique', ${GROUP_FONT}`

/**
 * How each typeface is drawn: its family, its weight, and the heavier weight big text takes.
 * Light weights: the text is read off an opaque card (overlay-text.css), where a bold face only
 * looks heavy. The platform gothic at its regular (Hiragino W4, Yu Gothic Regular); the manga
 * face at its medium, which is its lighter bundled weight.
 */
const TYPEFACES = {
  default: { family: GROUP_FONT, weight: '400', bold: '700' },
  manga: { family: MANGA_FONT, weight: '500', bold: '700' }
}
/**
 * A typeface as it is drawn for the language being read (`language`, a code from languages.ts):
 * Japanese's as above; any other language's in its own fonts (language-style.ts `textFont`), which
 * overlay-text.css draws with too (`--kimochi-text-font`, set on the renderer's container).
 */
const faceOf = (typeface, language) => {
  const face = TYPEFACES[typeface] ?? TYPEFACES.default
  const style = textStyle(language)
  if (style.japanese) return face
  return { ...face, family: typeface === 'manga' ? `'Zen Kaku Gothic Antique', ${style.font}` : style.font }
}

/** A language other than Japanese, by code, or undefined for Japanese (which measures as it always has). */
const otherLanguage = (language) => {
  const style = textStyle(language)
  return style.japanese ? undefined : style.code
}

/**
 * Text at least this many times its page's typical size, and at least BOLD_SIZE px, is set in
 * its typeface's heavier weight: a heading or a shout, which a manga letters bold. Both bars are
 * high: ordinary dialogue stays light however a page sizes it.
 */
const BOLD_RATIO = 1.8
const BOLD_SIZE = 56

/** Each run's weight in its typeface (`run.weight`), heavier where it is big for its page. */
function weigh(layouts, typefaces) {
  const sizes = layouts.flatMap((runs) => runs.map((run) => run.fontSize)).sort((a, b) => a - b)
  // One run alone is its own typical size, so only the absolute bar applies to it.
  const typical = sizes.length > 1 ? sizes[(sizes.length - 1) >> 1] : 0
  return layouts.map((runs, index) => {
    const face = faceOf(typefaces[index])
    return runs.map((run) => {
      const big = run.fontSize >= BOLD_SIZE && run.fontSize >= BOLD_RATIO * typical
      return { ...run, weight: big ? face.bold : face.weight }
    })
  })
}

const measures = new Map()
/**
 * A typeface's measure: a run's natural advance in ems as drawn, with `.ink`, where its ink is
 * (see `inkOf` in text-layout.js), both read off a canvas set in the face at 100 px. Without a
 * canvas (tests) the advance is one em per full-width character and a little over half for the
 * rest, and the ink unknown.
 *
 * For a language other than Japanese (`language`) the face is the language's (`faceOf`), the
 * fallback advance is per kind of character (language-style.ts `estimateAdvance`), a line break is
 * measured as the space it is drawn as, and the measure carries the language's way of setting
 * text for the layout (`style`: see text-layout.js `charsOf`).
 */
export function measureFor(typeface = 'default', language = undefined) {
  const code = otherLanguage(language)
  const key = code ? `${typeface}\u0000${code}` : typeface
  const known = measures.get(key)
  if (known) return known
  const face = faceOf(typeface, code)
  let context = null
  const canvas = () => {
    if (context === null && typeof document !== 'undefined') {
      context = document.createElement('canvas').getContext?.('2d') ?? false
      if (context) {
        context.font = `${face.weight} 100px ${face.family}`
        // As drawn: `.ocr-word` and `.ocr-run` turn kerning off (overlay.html).
        context.fontKerning = 'none'
      }
    }
    return context
  }
  // Each character is measured on its own and a run is the sum of its characters, as the overlay
  // draws it (no kerning, every mark at its full advance: overlay-text.css). A canvas measuring a
  // whole run trims adjacent CJK punctuation as the browser's `text-spacing-trim` does (。」 is
  // one and a half ems in Chrome and WebView2), and the layout and the drawn text then disagreed
  // by half a glyph after every such pair (#92).
  const glyphs = new Map()
  const glyph = (character) => {
    let known = glyphs.get(character)
    if (known === undefined) {
      const m = canvas().measureText(character)
      const ink = {
        start: -m.actualBoundingBoxLeft / 100,
        end: m.actualBoundingBoxRight / 100,
        ascent: m.actualBoundingBoxAscent / 100,
        descent: m.actualBoundingBoxDescent / 100
      }
      const inked = Object.values(ink).every(Number.isFinite) && ink.end > ink.start && ink.ascent + ink.descent > 0
      known = {
        advance: m.width / 100,
        ink: inked ? ink : null,
        fontAscent: m.fontBoundingBoxAscent / 100,
        fontDescent: m.fontBoundingBoxDescent / 100
      }
      if (glyphs.size > 4000) {
        let evict = 1000
        for (const k of glyphs.keys()) {
          glyphs.delete(k)
          if (--evict <= 0) break
        }
      }
      glyphs.set(character, known)
    }
    return known
  }
  const measure = code
    ? (text) => {
        let ems = 0
        if (canvas()) for (const character of text) ems += glyph(character === '\n' ? ' ' : character).advance
        else ems = estimateAdvance(text.replace(/\n/g, ' '))
        return ems
      }
    : (text) => {
        let ems = 0
        if (canvas()) for (const character of text) ems += glyph(character).advance
        else for (const character of text) ems += /[\u0020-\u024f\uff61-\uff9f]/u.test(character) ? 0.56 : 1
        return ems
      }
  measure.typeface = typeface
  if (code) {
    const style = textStyle(code)
    measure.language = code
    measure.style = {
      ...style,
      units: (text) => textUnits(text, code),
      pieces: (text) => wordPieces(text, code)
    }
  }
  measure.ink = (text) => {
    if (!canvas()) return null
    let at = 0
    let ink = null
    let font = null
    for (const character of text) {
      const g = glyph(character)
      font ??= g
      if (g.ink) {
        const { start, end, ascent, descent } = g.ink
        ink = ink
          ? {
              start: Math.min(ink.start, at + start),
              end: Math.max(ink.end, at + end),
              ascent: Math.max(ink.ascent, ascent),
              descent: Math.max(ink.descent, descent)
            }
          : { start: at + start, end: at + end, ascent, descent }
      }
      at += g.advance
    }
    if (!ink || !(font.fontAscent + font.fontDescent > 0) || !Number.isFinite(font.fontAscent + font.fontDescent))
      return null
    return { ...ink, advance: at, fontAscent: font.fontAscent, fontDescent: font.fontDescent }
  }
  // Measured before the face loaded, these are the fallback's: forget them once it has.
  measure.forget = () => glyphs.clear()
  measures.set(key, measure)
  return measure
}

/** The overlay's own typeface's measure: see `measureFor`. */
export const measureEms = measureFor('default')
/** Where a run's ink is in the overlay's own typeface, or null: see `measureFor`. */
export const measureInk = measureEms.ink

/**
 * Whether the bundled typefaces `annotations` are set in have loaded for their characters; if not,
 * starts loading them and calls `done` when they have. The faces are split by character range and
 * load on demand, and a canvas measures with the fallback until they arrive, which would size and
 * space every run for the wrong glyphs.
 */
function typefacesReady(annotations, done) {
  if (typeof document === 'undefined' || !document.fonts?.check) return true
  const text = annotations
    .filter((a) => a.typeface === 'manga')
    .map((a) => a.description ?? '')
    .join('')
  if (!text) return true
  const face = faceOf('manga')
  const specs = [face.weight, face.bold].map((weight) => `${weight} 100px ${face.family}`)
  if (specs.every((spec) => document.fonts.check(spec, text))) return true
  Promise.all(specs.map((spec) => document.fonts.load(spec, text))).then(
    () => {
      for (const [key, measure] of measures) if (key.split('\u0000')[0] === 'manga') measure.forget()
      done()
    },
    () => {}
  )
  return false
}

/**
 * One fitted run as an element (`.ocr-run`), placed against an origin.
 *
 * Grouped runs are absolutely positioned in their card: the origin is its padding box's corner.
 * A word box's lines are zero-size inline blocks (overlay.html), so all of the box's text stays
 * one inline flow a lookup can run through from line to line; each is offset from where it flows,
 * which is the box's top-left for horizontal text, and its top-right, where a vertical-rl line
 * starts, for vertical text.
 */
function runElement(run, origin, vertical, inline, measure, split = null) {
  const span = document.createElement('span')
  span.className = 'ocr-run'
  Object.assign(span.style, runStyle(run, origin, vertical, inline))
  appendRunText(span, run, measure, split)
  if (split) span.classList.add('ocr-joins-next')
  return span
}

/**
 * A box's runs, one after another in its flow. In a language that spaces its words
 * (`measure.language`; Japanese has none), a run that does not end in a space is closed with one
 * (`joiner`), so a lookup that reads on from line to line reads "téseras para", not
 * "téseraspara", which a word lookup cannot find. A run is a zero-size inline block, so the space
 * moves nothing. It has a span of its own, so the controller's word cursor, which reads each run's
 * own text node (controller.js `readUnits`), never takes it for a line's text. Vertical columns
 * are joined with nothing, and so is a word a line broke with a hyphen (`lineBreak`), whose run
 * reads straight on into the next line's (`ocr-joins-next`, which the word cursor reads too) with
 * the hyphen drawn apart from its text (`appendRunText`): within the box, or, for its last run,
 * into the next box (`last`, `boxBreaks`).
 */
function appendRuns(parent, runs, origin, vertical, measure, last = null) {
  runs.forEach((run, index) => {
    const following = runs[index + 1]
    const split = !following
      ? last
      : vertical
        ? null
        : lineBreak(run.text, run.rect, following.text, following.rect, measure.language)
    const element = runElement(run, origin, vertical, true, measure, split)
    const space = following && !vertical && !split ? joiner(run.text, following.text, measure.language) : ''
    if (space) {
      const span = document.createElement('span')
      span.className = 'ocr-joiner'
      span.textContent = space
      element.append(span)
    }
    parent.append(element)
  })
}

/**
 * The hyphen a line broke a word with, drawn as before but no longer text: a span whose
 * pseudo-element draws it (`.ocr-hyphen` in overlay-text.css). Every scanner reads DOM text, so a
 * lookup from `esta-` reads on into the next line's `ba` and finds `estaba`.
 */
function hyphenElement(hyphen) {
  const span = document.createElement('span')
  span.className = 'ocr-hyphen'
  span.dataset.hyphen = hyphen === '\u00ad' ? '-' : hyphen
  return span
}

/** Whether a run is drawn as more than its plain text: see `appendRunText`. */
const placedGlyphs = (run) => Boolean(run.squeeze || run.offsets)

/**
 * A run's text, as the layout placed it (text-layout.js `fit`): each mark it squeezed (SQUEEZE)
 * in a span whose margins cut the blank half of its em, as a font's half-width alternate would,
 * and each glyph the engine's boxes moved off the even pitch (`offsets`) moved by a margin before
 * it. A word set between spaces (`wholeWords`) moves as one, and its span holds all of it, not its
 * first letter alone: a scanner walking back to a word's start stops at an element. Plain inline
 * spans, so the text stays one flow for the engines' scanners. A hyphen a line broke a word with
 * (`split`, `drop`) is drawn apart from the text (`hyphenElement`).
 */
function appendRunText(element, run, measure, split = null) {
  const text = split === 'drop' ? brokenWordStart(run.text, split) : run.text
  const hyphen = text === run.text ? null : hyphenElement(run.text.trimEnd().at(-1))
  if (!placedGlyphs(run)) {
    element.append(document.createTextNode(text))
    if (hyphen) element.append(hyphen)
    return
  }
  // Characters as the layout counted them: a letter and its combining marks are one glyph.
  const all = charsOf(text, measure)
  // Each whole word's first character index → its last.
  const words = new Map(wholeWords(text, measure))
  let plain = ''
  let previous = 0
  // The last character a span has already drawn: the rest of a moved word is in its span.
  let drawnTo = -1
  all.forEach((character, index) => {
    if (index <= drawnTo) return
    const margins = squeezeMargins(character, run.squeeze)
    const offset = run.offsets?.[index] ?? 0
    const move = offset - previous
    previous = offset
    if (!margins && Math.abs(move) < 0.05) {
      plain += character
      return
    }
    if (plain) element.append(document.createTextNode(plain))
    plain = ''
    const glyph = document.createElement('span')
    glyph.className = 'ocr-glyph'
    glyph.style.marginLeft = `${(margins?.before ?? 0) * run.fontSize + move}px`
    if (margins?.after) glyph.style.marginRight = `${margins.after * run.fontSize}px`
    drawnTo = words.get(index) ?? index
    glyph.textContent = all.slice(index, drawnTo + 1).join('')
    element.append(glyph)
  })
  if (plain) element.append(document.createTextNode(plain))
  if (hyphen) element.append(hyphen)
}

/**
 * Every word-mode box's runs, fitted together (text-layout.js), for boxes as `mapAnnotations`
 * gives them. `measure` is the overlay font's (tests pass recorded metrics).
 */
export function wordLayout(mapped, measure = measureEms) {
  return weigh(
    layoutParts(withTypefaces(mapped.map(partOf), mapped, measure), measure),
    mapped.map((box) => box.typeface)
  )
}

/**
 * Parts measured in their own typefaces (`part.measure`), in the overlay's language; a caller's
 * own measure (tests' recorded metrics) measures everything as it is.
 */
function withTypefaces(parts, boxes, measure) {
  if (!measure.typeface) return parts
  return parts.map((part, index) =>
    boxes[index].typeface ? { ...part, measure: measureFor(boxes[index].typeface, measure.language) } : part
  )
}

/** What the layout (text-layout.js) needs of a mapped box: everything OCR said about its text. */
export function partOf(box) {
  return {
    text: box.text,
    rect: { x: box.x, y: box.y, width: box.width, height: box.height },
    lines: box.lines ?? [],
    lineSegments: box.lineSegments,
    lineTexts: box.lineTexts,
    segments: box.segments,
    margin: box.inkMargin,
    block: box.granularity === 'block',
    vertical: box.orientation === 'vertical' || box.isVertical === true
  }
}

/** A fitted layout, rounded, so a render that changes nothing can be told from one that does. */
function runSignature(runs) {
  const round = (value) => Math.round(value * 100) / 100
  return runs.map((run) => [
    run.text,
    ...[run.rect.x, run.rect.y, run.rect.width, run.rect.height].map(round),
    ...[run.fontSize, run.spacing, run.lead, run.shift].map(round),
    ...(run.wordSpacing ? [round(run.wordSpacing)] : []),
    run.weight,
    run.squeeze ?? '',
    ...(run.offsets ?? []).map(round)
  ])
}

function wordKey(box, runs, split) {
  return JSON.stringify([
    'words',
    box.text,
    box.x,
    box.y,
    box.width,
    box.height,
    box.orientation,
    box.groupId,
    runSignature(runs),
    ...(split ? [split] : [])
  ])
}

// Most words have no duplicate and are matched by their anchor. Only
// serialize a full run key if a later render needs to disambiguate them.
const wordKeyProperty = {
  get() {
    const record = this.ocrRecord
    return (record.key ??= wordKey(record.box, record.runs, this.renderBreak))
  }
}

// Only clone a detached plain word from this render pass. It has never
// been selected or hovered. Match every style input except page position,
// including the exact offsets used by runStyle (no rounded key here).
function sameWordStyle(template, box, run, className, vertical) {
  const { box: old, run: previous } = template
  if (className !== template.className || box.width !== old.width || box.height !== old.height) return false
  const left = (r, b) => (vertical ? r.rect.x + r.rect.width - (b.x + b.width) : r.rect.x - b.x)
  return (
    run.rect.width === previous.rect.width &&
    run.rect.height === previous.rect.height &&
    left(run, box) === left(previous, old) &&
    run.rect.y - box.y === previous.rect.y - old.y &&
    run.fontSize === previous.fontSize &&
    run.weight === previous.weight &&
    run.spacing === previous.spacing &&
    run.wordSpacing === previous.wordSpacing &&
    run.lead === previous.lead &&
    run.shift === previous.shift
  )
}

/** The inline style that places a fitted run: see `runElement`. */
function runStyle(run, origin, vertical, inline) {
  const left = vertical
    ? (inline ? run.rect.x + run.rect.width : run.rect.x) - origin.x + run.shift
    : run.rect.x - origin.x + run.lead
  return {
    left: `${left}px`,
    top: `${run.rect.y - origin.y + (vertical ? run.lead : run.shift)}px`,
    ...(inline ? {} : { width: `${run.rect.width}px`, height: `${run.rect.height}px` }),
    fontSize: `${run.fontSize}px`,
    ...(run.weight ? { fontWeight: run.weight } : {}),
    letterSpacing: `${run.spacing}px`,
    // Proportional text's leftover length, between its words (text-layout.js `fitWith`).
    ...(run.wordSpacing ? { wordSpacing: `${run.wordSpacing}px` } : {}),
    lineHeight: `${vertical ? run.rect.width : run.rect.height}px`
  }
}

/**
 * Reading order within one paragraph, the same order `logicalGroups` (ocr-result.ts) writes
 * a group's text in: vertical text in columns right to left, each read top to bottom;
 * horizontal text in lines top to bottom, each read left to right. Two boxes share a line
 * (or column) when their centres are within 0.7 of the thinner box's line height.
 */
function compareReadingOrder(vertical) {
  return (a, b) => {
    const order = sameLine(a.box, b.box, vertical)
      ? vertical
        ? a.box.y - b.box.y
        : a.box.x - b.box.x
      : vertical
        ? b.box.x + b.box.width / 2 - (a.box.x + a.box.width / 2)
        : a.box.y - b.box.y
    return order || a.index - b.index
  }
}

/**
 * Whether two boxes (x, y, width, height) share a line, or a column when `vertical`: their
 * centres are within 0.7 of the thinner box's line height (`compareReadingOrder`).
 */
function sameLine(a, b, vertical = false) {
  return vertical
    ? Math.abs(a.x + a.width / 2 - (b.x + b.width / 2)) < Math.min(a.width, b.width) * 0.7
    : Math.abs(a.y + a.height / 2 - (b.y + b.height / 2)) < Math.min(a.height, b.height) * 0.7
}

/**
 * How horizontal text `before` (in box `from`) runs into `after` (in box `to`, x, y, width,
 * height) when a line broke a word between them with a hyphen (`wordBreak`): `to` is on another
 * line. Null otherwise.
 */
function lineBreak(before, from, after, to, language) {
  const split = wordBreak(before, after, language)
  return split && !sameLine(from, to) ? split : null
}

/**
 * For each box, the index of the box that follows it in reading order within its paragraph,
 * or -1 for the last box of a paragraph.
 *
 * OCR order is not reading order. Cloud engines return chunks roughly in reading order,
 * but nothing guarantees it, and a column of vertical text read in the wrong order hands
 * Yomitan nonsense to match against. A paragraph is the box's `groupId` (every result
 * normalised by ocr-result.ts carries one); boxes without one are treated as one paragraph.
 *
 * An engine block whose line carries on in the next block (`continuations`) reads on into it:
 * Live Text, OneOCR and Google Lens can call every line a paragraph of its own.
 */
export function readingSuccessors(boxes) {
  const paragraphs = new Map()
  boxes.forEach((box, index) => {
    const key = box.groupId || ''
    const members = paragraphs.get(key)
    if (members) members.push({ box, index })
    else paragraphs.set(key, [{ box, index }])
  })
  const next = boxes.map(() => -1)
  for (const members of paragraphs.values()) {
    const first = members[0].box
    members.sort(compareReadingOrder(first.orientation === 'vertical' || first.isVertical === true))
    for (let i = 0; i + 1 < members.length; i++) next[members[i].index] = members[i + 1].index
  }
  const alone = (box) => paragraphs.get(box.groupId || '').length === 1
  continuations(boxes, alone).forEach((to, from) => {
    if (to !== -1 && next[from] === -1) next[from] = to
  })
  return next
}

/** How far outside its ink an engine draws a box, in ems, across a line: before and after. */
const DEFAULT_INK_MARGIN = 0.05
const isVerticalBox = (box) => box.orientation === 'vertical' || box.isVertical === true

/**
 * A block's line, as the distances `continuations` compares: along the line (where it starts and
 * ends), across it (where it starts and ends, in the direction lines follow each other: down the
 * page for horizontal text, leftwards for vertical), and its glyph size (`em`), its thickness
 * less the engine's ink margins.
 */
function lineMetrics(rect, vertical, margin) {
  const before = margin?.[2] ?? DEFAULT_INK_MARGIN
  const after = margin?.[3] ?? DEFAULT_INK_MARGIN
  const thickness = vertical ? rect.width : rect.height
  const em = thickness / (1 + before + after)
  return vertical
    ? { start: rect.y, end: rect.y + rect.height, top: -(rect.x + rect.width), bottom: -rect.x, em, before, after }
    : { start: rect.x, end: rect.x + rect.width, top: rect.y, bottom: rect.y + rect.height, em, before, after }
}

/** A block's first and last line, in reading order: its `lines`, or the box itself. */
function edgeLines(box, vertical) {
  const lines = box.lines?.length ? box.lines : [box]
  const across = (line) => (vertical ? -(line.x + line.width / 2) : line.y + line.height / 2)
  if (lines.length === 1) return { first: lines[0], last: lines[0] }
  const sorted = [...lines].sort((a, b) => across(a) - across(b))
  return { first: sorted[0], last: sorted[sorted.length - 1] }
}

/**
 * Whether any other box's text lies between line `a` (of box `i`) and line `b` (of box `j`): a
 * line in the gap between them, beside both, is the real next line, or something else entirely.
 * Text much smaller than theirs (furigana over the next line) is not in the way.
 */
function between(lines, i, j, a, b) {
  const middle = (line) => (line.top + line.bottom) / 2
  const low = middle(a)
  const high = middle(b)
  const start = Math.min(a.start, b.start)
  const end = Math.max(a.end, b.end)
  const small = Math.min(a.em, b.em) * 0.6
  // The prefix maximum keeps tall lines that start well above the gap.
  let left = 0
  let right = lines.length
  while (left < right) {
    const mid = (left + right) >>> 1
    if (lines[mid].maxBottom <= low) left = mid + 1
    else right = mid
  }
  for (let k = left; k < lines.length; k++) {
    const line = lines[k]
    if (line.top >= high) break
    if (
      line.index !== i &&
      line.index !== j &&
      line.bottom > low &&
      line.em >= small &&
      line.end > start &&
      line.start < end
    )
      return true
  }
  return false
}

/**
 * For each box, the box its text carries on into on the next line, or -1: when an engine reports
 * every line (or paragraph) as a block of its own, the block whose first line continues the
 * paragraph this one's last line is in, so a word broken at a line's end (デジ|タル) is looked up
 * whole.
 *
 * Only blocks the engine gave as paragraphs of their own (`alone`), in the same direction, never
 * a speech bubble. The next line follows the last one as a wrapped paragraph's lines do: the same
 * size (within 30%), less than about a line's gap between their ink (1.25 em), starting where it
 * started (within 1.5 em, for an indent or a hanging bracket), and running no further than it did
 * (within 1.5 em): a paragraph wraps where its lines are full, so a line that sticks out past the
 * one before is a line of its own, as a speaker's name over their dialogue, or a longer menu entry
 * under a shorter one, is. Each line carries on into at most one, the nearest, and is carried
 * into from at most one.
 */
export function continuations(boxes, alone = () => true) {
  const candidates = boxes.map((box) => (box.granularity === 'block' && !box.bubble && alone(box) ? box : null))
  if (!candidates.some(Boolean)) return boxes.map(() => -1)
  const strips = [[], []]
  const edges = [[], []]
  for (let index = 0; index < boxes.length; index++) {
    const box = boxes[index]
    const vertical = isVerticalBox(box)
    const direction = Number(vertical)
    if (!box.lines?.length) {
      const line = lineMetrics(box, vertical, box.inkMargin)
      line.index = index
      strips[direction].push(line)
      if (candidates[index])
        edges[direction].push({ index, first: line, last: line, ink: line.top + line.before * line.em })
      continue
    }
    const lines = box.lines
    const ends = candidates[index] && edgeLines(box, vertical)
    let first, last
    for (const rect of lines) {
      const line = lineMetrics(rect, vertical, box.inkMargin)
      line.index = index
      strips[direction].push(line)
      if (rect === ends?.first) first = line
      if (rect === ends?.last) last = line
    }
    if (ends) edges[direction].push({ index, first, last, ink: first.top + first.before * first.em })
  }
  const pairs = []
  for (let direction = 0; direction < 2; direction++) {
    const rows = edges[direction]
    if (rows.length < 2) continue
    rows.sort((a, b) => a.ink - b.ink)
    const strip = strips[direction]
    strip.sort((a, b) => a.top - b.top)
    let bottom = -Infinity
    for (const line of strip) {
      bottom = Math.max(bottom, line.bottom)
      line.maxBottom = bottom
    }
    for (const from of rows) {
      const a = from.last
      // A compatible line is at most 1.3 times as thick, hence the pair's
      // mean is at most 1.15 em. Use a slightly wider band for rounding and
      // search by ink, so even asymmetric margins cannot hide a match.
      const end = a.bottom - a.after * a.em
      const low = end - 0.36 * a.em
      const high = end + 1.5 * a.em
      let left = 0
      let right = rows.length
      while (left < right) {
        const mid = (left + right) >>> 1
        if (rows[mid].ink < low) left = mid + 1
        else right = mid
      }
      for (let k = left; k < rows.length; k++) {
        const to = rows[k]
        if (to.ink > high) break
        if (from === to) continue
        const b = to.first
        if (Math.max(a.em, b.em) > Math.min(a.em, b.em) * 1.3) continue
        const em = (a.em + b.em) / 2
        const gap = (to.ink - end) / em
        if (gap < -0.3 || gap > 1.25) continue
        if (Math.abs(a.start - b.start) > em * 1.5 || b.end > a.end + em * 1.5) continue
        if (!between(strip, from.index, to.index, a, b)) pairs.push({ from: from.index, to: to.index, gap })
      }
    }
  }
  // Preserve input order for equal gaps, regardless of spatial sort order.
  pairs.sort((p, q) => p.gap - q.gap || p.from - q.from || p.to - q.to)
  const out = boxes.map(() => -1)
  const taken = new Set()
  for (const { from, to } of pairs) {
    if (out[from] !== -1 || taken.has(to)) continue
    out[from] = to
    taken.add(to)
  }
  return out
}

/**
 * The text a lookup may run into after each box: the next `count` boxes of its paragraph in
 * reading order, joined with nothing. Japanese has no spaces between words and Yomitan ends
 * a match at whitespace, so any joiner would cut every split word back in two. A language that
 * spaces its words (`language`, absent: Japanese) is the other way round: two boxes are two
 * words, and joined with nothing a match would run on from one into the next (`can` + `not`),
 * so each box's text follows a space (`joiner`), except where a line broke a word with a hyphen
 * (`boxBreaks`): the next line's half follows with nothing, and the hyphen goes (the box's own
 * is drawn apart from its text, `appendRunText`).
 */
export function lookaheadTexts(
  boxes,
  next = readingSuccessors(boxes),
  count = LOOKAHEAD,
  language,
  breaks = boxBreaks(boxes, next, language)
) {
  const spaced = languageOf(language).spaces
  return boxes.map((box, index) => {
    let text = ''
    let previous = index
    for (let j = next[index], n = 0; j !== -1 && n < count; j = next[j], n++) {
      const split = breaks[previous]
      if (split && text) text = brokenWordStart(text, split)
      text += (split || !spaced ? '' : joiner(boxes[previous].text, boxes[j].text, language)) + boxes[j].text
      previous = j
    }
    return text
  })
}

/** For each box, how it runs into the box after it (`next`) across a word a line broke (`lineBreak`). */
export function boxBreaks(boxes, next, language) {
  return boxes.map((box, index) => {
    const following = boxes[next[index]]
    return following && !isVerticalBox(box) ? lineBreak(box.text, box, following.text, following, language) : null
  })
}

/**
 * How a selection that starts in one word-mode box and runs into its lookahead should show.
 *
 * `extension` is the matched text past the end of the box, drawn after the box's own text
 * so the reader sees the whole word in one place; `consumed` are the indices of the following
 * boxes whose entire text the selection covers, which are hidden while it stands (their
 * text is now on the first box). A box the selection ends inside is neither: its text past
 * the match still belongs where it was. Nothing happens when the selection does not start
 * with the box's text, or `startIndex` is not a box.
 *
 * With `spaced` (a language that spaces its words, whose lookahead puts a space before each
 * box's text, `lookaheadTexts`) the space the selection crosses before a box is part of the
 * extension, and not part of the box.
 *
 * @param {string} selectedText
 * @param {number} startIndex
 * @param {{text: string, next: number}[]} words — each box's text and reading-order successor
 * @param {boolean} [spaced]
 * @returns {{extension: string, consumed: number[]}}
 */
export function selectionExtension(selectedText, startIndex, words, spaced = false) {
  const start = words[startIndex]
  if (!start || !selectedText || !selectedText.startsWith(start.text)) return { extension: '', consumed: [] }
  let overflow = selectedText.slice(start.text.length)
  let extension = ''
  const consumed = []
  for (let j = start.next ?? -1; j !== -1 && overflow.length > 0; j = words[j]?.next ?? -1) {
    const space = spaced ? (/^\s+/u.exec(overflow)?.[0] ?? '') : ''
    if (space) {
      extension += space
      overflow = overflow.slice(space.length)
    }
    const text = words[j].text
    if (overflow.startsWith(text)) {
      consumed.push(j)
      extension += text
      overflow = overflow.slice(text.length)
    } else {
      if (text.startsWith(overflow)) extension += overflow
      break
    }
  }
  return { extension, consumed }
}

/**
 * How a box shows for the pointer: `lit`, the card with its text (hovered, or a selection's);
 * else `near`, 0–1, how much its resting highlight brightens as the pointer approaches, so the
 * reader can see what is hoverable without the overlay obscuring the source (overlay-text.css
 * reads both).
 */
function proximityStyle(mouse, centerX, centerY, hovering) {
  const distance = Math.hypot(mouse.x - centerX, mouse.y - centerY)
  const near = Math.max(0, 1 - distance / PROXIMITY_MAX_DISTANCE)
  return { near: Math.round(near * 100) / 100, lit: hovering }
}

/**
 * The hovered card's padding past the box, in px: a share of the text's size, so a caption's
 * card is snug and a headline's roomy, within sensible bounds. Nothing inside moves for it.
 */
function cardPadding(fontSize) {
  return Math.round(Math.max(5, Math.min(14, fontSize * 0.32)))
}

/** The fade a box leaves by, where the Web Animations API exists (not in the tests' DOM). */
const LEAVE_MS = 180

function settleBox(event) {
  if (event.target.ocrRecord && event.target.parentNode === event.currentTarget && event.animationName === 'ocr-appear')
    event.target.dataset.settled = ''
}

function dispatchEscape() {
  document.dispatchEvent(
    new KeyboardEvent('keydown', {
      key: 'Escape',
      code: 'Escape',
      keyCode: 27,
      which: 27,
      bubbles: true,
      cancelable: true
    })
  )
}

/** What Yomitan's scanner reads as a lookup gesture. */
function dispatchLookup(element, clientX, clientY) {
  element.dispatchEvent(
    new MouseEvent('mousedown', {
      bubbles: true,
      cancelable: true,
      view: window,
      clientX,
      clientY,
      shiftKey: true
    })
  )
}

function shimmer(width, height, radius) {
  const bar = document.createElement('div')
  bar.className = 'skeleton'
  Object.assign(bar.style, {
    width: `${width}px`,
    height: `${height}px`,
    borderRadius: `${radius}px`
  })
  return bar
}

export class TextOverlayRenderer {
  /**
   * @param {HTMLElement} container
   * @param {{onLookupStart: () => void, onActivity: () => void}} hooks
   */
  constructor(container, hooks = {}) {
    this.container = container
    this.hooks = hooks
    this.mouse = { x: -1000, y: -1000 }
    this.words = []
    /** Grouped mode's regions, which light on hover as word boxes do: {element, index, box, centerX, centerY}. */
    this.regions = []
    this.lastLookupIndex = null
    /** Boxes a selection starts in: lit as if hovered. */
    this.selectionIndices = new Set()
    /** Boxes whose whole text the selection swallowed past the box it started in: hidden. */
    this.consumedIndices = new Set()
    /** The text drawn after one box's own to show the whole selected word, or null. */
    this.extension = null
    /** While the controller reads word by word, boxes stay dark: its outline is the only mark. */
    this.quiet = false
    this.mode = 'words'
    this.frame = null
    /** Boxes fading out, each with the timer that removes it; see `retire`. */
    this.leaving = new Map()
    /** Cached local-coordinate hit rects (invalidated on layout/DOM mutations; refreshed on fresh `hitRects`). */
    this._localHitRects = null

    // Real moves only. The overlay also dispatches synthetic `mousemove`s at the dictionary engine
    // (Hachidori listens for them, overlay.js) wherever the pointer is, including where words must
    // stay unlit (click-through without Shift): taking those too relit the box right after the
    // native feed had cleared it, so its fade reversed on every sample and stuttered.
    this.onMouseMove = (event) => {
      if (isRealPointer(event)) this.setPointer(event.clientX, event.clientY)
    }
    // mouseenter does not bubble. Capture the event for each box itself,
    // ignoring enters for spans and glyphs within it.
    this.boxEvents = new AbortController()
    const { signal } = this.boxEvents
    const onBoxEnter = (event) => {
      if (!event.target.ocrRecord || event.target.parentNode !== container) return
      dispatchEscape()
      this.hooks.onActivity?.()
    }
    const eventBox = (event) => {
      const box = event.target.closest?.('[data-ocr-word-box]')
      return box?.parentNode === container && box.ocrRecord ? box : null
    }
    const onBoxMove = (event) => {
      if (eventBox(event)) this.hooks.onActivity?.()
    }
    const onBoxClick = (event) => {
      const element = eventBox(event)
      if (!element) return
      event.preventDefault()
      event.stopPropagation()
      this.hooks.onActivity?.()
      if (this.lastLookupIndex === element.ocrIndex) {
        dispatchEscape()
        this.lastLookupIndex = null
        return
      }
      this.hooks.onLookupStart?.()
      dispatchLookup(element, event.clientX, event.clientY)
      this.lastLookupIndex = element.ocrIndex
    }
    container.addEventListener('mouseenter', onBoxEnter, { capture: true, signal })
    container.addEventListener('mousemove', onBoxMove, { signal })
    container.addEventListener('click', onBoxClick, { signal })
    container.addEventListener('animationend', settleBox, { signal })
    this.onSelectionChange = () => this.updateSelectionHighlight()
    window.addEventListener('mousemove', this.onMouseMove)
    document.addEventListener('selectionchange', this.onSelectionChange)
  }

  /**
   * Where the pointer is, in this window's own coordinates.
   *
   * Fed from two places, and the second is the important one. The overlay is
   * click-through everywhere except over the words themselves, and the reader's own
   * application owns the pointer while they read — so a `mousemove` of its own only
   * arrives once the pointer is already on a word. The proximity effect is what tells
   * them a word is *there*, so it has to follow a pointer this window never sees, and
   * native sends it (see the cursor poll in `main.rs`).
   *
   * Cosmetic only: nothing here takes focus, and neither does arriving on a word.
   */
  setPointer(x, y) {
    if (this.mouse.x === x && this.mouse.y === y) return
    this.mouse = { x, y }
    this.scheduleProximityUpdate()
  }

  /**
   * Light the box under the pointer now rather than on the next frame. 10ten looks up as the
   * pointer event arrives and drops text it cannot see (`checkVisibility({checkOpacity: true})`
   * in 10ten-ja-content.js `isVisible`), and an unlit box's text is at opacity 0, so the event
   * that brings the pointer onto a box must find it lit. Yomitan waits before it scans, and
   * Hachidori does not check.
   */
  flushPointer() {
    // Lookup needs visibility immediately. Leave distance-dependent
    // highlights to the scheduled animation frame.
    this.updateProximity(true)
  }

  /** What lights as the pointer nears and rests on it: word boxes, or grouped mode's regions. */
  hoverables() {
    return this.mode === 'groups' ? this.regions : this.words
  }

  /** Hold every box unlit and unmarked (true), or let hovering and selection show again. */
  setQuiet(quiet) {
    if (this.quiet === quiet) return
    this.quiet = quiet
    this.updateProximity()
  }

  /**
   * The look (Settings → Overlay → Overlay appearance): the highlight colour, `#rrggbb`, and
   * the cards' appearance, light, dark, blend or transparent (no card, the highlight alone). Set on the container, where overlay-text.css reads
   * them; everything drawn, or still to be drawn, follows.
   */
  setStyle({ color, theme, opacity }) {
    if (Number.isFinite(opacity)) {
      this.container.style.setProperty('--ocr-hl-strength', String(highlightStrength(opacity)))
    } else this.container.style.removeProperty('--ocr-hl-strength')
    const rgb = hexToRgbTriplet(color)
    if (rgb) this.container.style.setProperty('--ocr-hl-rgb', rgb)
    else this.container.style.removeProperty('--ocr-hl-rgb')
    if (theme === 'light' || theme === 'dark' || theme === 'blend' || theme === 'transparent')
      this.container.dataset.ocrTheme = theme
    else delete this.container.dataset.ocrTheme
  }

  /**
   * Where each character of a word-mode box is on the source, one cell per code unit of its text
   * (see `characterCells`), from the runs the box's text is drawn with. Null for anything but a
   * word-mode box drawn as one run: a block's lines are each their own text node, which the
   * controller reads (and outlines, from the drawn text) one at a time.
   */
  charRects(element) {
    const word = this.words.find((candidate) => candidate.element === element)
    if (!word?.runs || word.runs.length !== 1 || word.runs[0].text !== word.box.text) return null
    if (word._charRects !== undefined) return word._charRects
    const { box } = word
    const vertical = box.orientation === 'vertical' || box.isVertical === true
    word._charRects = characterCells(
      box.text,
      word.runs,
      vertical,
      measureFor(box.typeface ?? 'default', this.language)
    )
    return word._charRects
  }

  /** The pointer has gone somewhere this window cannot see; let the effect fade. */
  clearPointer() {
    this.setPointer(-100000, -100000)
  }

  destroy() {
    this.boxEvents.abort()
    window.removeEventListener('mousemove', this.onMouseMove)
    document.removeEventListener('selectionchange', this.onSelectionChange)
    this.clear()
  }

  /**
   * Take everything off screen: at once, so text that belongs to a window the reader just
   * left goes with its click targets; or, `fade`, each box fading out where it was (a scan
   * that found nothing).
   */
  clear({ fade = false } = {}) {
    this.renderSignature = null
    this.placementSignature = null
    this.invalidateHitRects()
    if (fade) for (const element of [...this.container.children]) this.retire(element)
    else {
      for (const timer of this.leaving.values()) clearTimeout(timer)
      this.leaving.clear()
      if (this.container.children.length) this.container.replaceChildren()
    }
    this.words = []
    this.regions = []
    this.lastLookupIndex = null
    this.selectionIndices = new Set()
    this.consumedIndices = new Set()
    this.extension = null
  }

  /**
   * Fade a box out and remove it. It stops being a hit target at once (`hitRects`,
   * `[data-leaving]`), stays a child until it has faded, and is revived if the next render wants
   * it back (`render`): a scan that flickers a word away and back does not blink it. Without
   * the Web Animations API (the tests' DOM) it goes at once.
   */
  retire(element) {
    if (this.leaving.has(element)) return
    this.invalidateHitRects()
    if (typeof element.animate !== 'function') {
      element.remove()
      return
    }
    element.dataset.leaving = ''
    element.animate([{ opacity: 1 }, { opacity: 0 }], { duration: LEAVE_MS, easing: 'ease-out', fill: 'forwards' })
    this.leaving.set(
      element,
      setTimeout(() => {
        this.leaving.delete(element)
        element.remove()
      }, LEAVE_MS + 20)
    )
  }

  /** A box on its way out that the next render wants after all: back to stay. */
  revive(element) {
    const timer = this.leaving.get(element)
    if (timer === undefined) return
    this.invalidateHitRects()
    clearTimeout(timer)
    this.leaving.delete(element)
    delete element.dataset.leaving
    for (const animation of element.getAnimations?.() ?? []) animation.cancel()
  }

  /**
   * Where the first rendered box currently sits, in overlay-local points.
   *
   * Diagnostic only: the overlay is capture-protected, so a screenshot cannot
   * show whether text moved with its window. This is the checkable number.
   */
  firstBox() {
    const first = this.words[0]?.box ?? null
    if (first) return { x: first.x, y: first.y, width: first.width, height: first.height }
    const element = this.container.firstElementChild
    if (!element) return null
    const rect = element.getBoundingClientRect()
    return { x: rect.x, y: rect.y, width: rect.width, height: rect.height }
  }

  /**
   * The desktop rectangles this renderer wants the mouse for.
   *
   * None of them ask for focus. A word is something to point at, not something to
   * type into, and the keyboard the overlay would be taking belongs to the game the
   * reader is playing. Looking a word up needs no focus at all: the modifier arrives
   * with the pointer from native (see the cursor poll in `main.rs`).
   *
   * All of them are Shift-only (`shift`): words are drawn over the game's own buttons, so
   * a click goes to the game unless Shift, the key that looks words up, is held.
   */
  invalidateHitRects() {
    this._localHitRects = null
  }

  hitRects(origin) {
    if (!origin) return []
    // The renderer owns these children. While every box has its original
    // dimensions we can avoid walking a live HTMLCollection on every poll.
    const records = this.hoverables()
    if (records && !this.extension && records.length + this.leaving.size === this.container.children.length) {
      const boxes = []
      for (const record of records) {
        if (!record.consumed && record.box.width > 0 && record.box.height > 0) boxes.push(record.box)
      }
      this._localHitRects = boxes
      return this.cachedHitRects(origin)
    }
    // Selection extensions grow past the OCR box. Only those and unmanaged
    // children need browser geometry. Consumed words are hidden by CSS.
    const local = []
    for (const element of this.container.children) {
      if (this.leaving.has(element)) continue
      const record = element.ocrRecord
      if (record && !record.extended) {
        if (!record.consumed && record.box.width > 0 && record.box.height > 0) local.push(record.box)
        continue
      }
      const style = getComputedStyle(element)
      if (!shownForHits(style, style.opacity === '0' ? (element.getAnimations?.() ?? []) : [])) continue
      const rect = element.getBoundingClientRect()
      if (rect.width > 0 && rect.height > 0) local.push(rect)
    }
    this._localHitRects = local
    return this.cachedHitRects(origin)
  }

  /**
   * Cached hit rects for high-frequency pointer handlers (up to 125 Hz): avoids calling
   * `getComputedStyle` + `getBoundingClientRect` on every mouse move (which forces synchronous
   * style/layout recalculation right after `updateProximity` dirties styles). Invalidated on
   * every DOM render/clear/mark change and refreshed every 100 ms by `startRegionLoop`.
   */
  cachedHitRects(origin) {
    if (!origin) return []
    if (!this._localHitRects) return this.hitRects(origin)
    return this._localHitRects.map((rect) => ({
      x: origin.x + rect.x,
      y: origin.y + rect.y,
      width: rect.width,
      height: rect.height,
      focus: false,
      shift: true
    }))
  }

  /**
   * Replace everything on screen with this scan's text.
   *
   * @param {{annotations: unknown[], info: object, origin: object,
   *          grouping: object, opacity: number, scanning: boolean}} view
   */
  render(view) {
    const { annotations, info, origin, grouping, opacity, bounds } = view
    if (!annotations?.length || !info || !origin) {
      this.clear({ fade: true })
      return
    }
    const placement = JSON.stringify([
      info.full_width,
      info.full_height,
      info.crop_pixels,
      bounds ?? info.source_bounds,
      origin,
      grouping,
      opacity
    ])
    const samePlacement = placement === this.placementSignature
    this.placementSignature = placement
    // The overlay replaces its annotation array on each scan. Repaints
    // of that snapshot need no traversal or serialization.
    if (samePlacement && this.renderSignature?.annotations === annotations)
      return { created: 0, retained: this.container.children.length - this.leaving.size, removed: 0 }
    const signature = { annotations }
    this.renderSignature = signature
    const filtered = visibleAnnotations(annotations, grouping)
    if (!filtered.length) {
      this.clear({ fade: true })
      return
    }
    // Laid out now in the fallback if a bundled face is still loading, and again once it has.
    typefacesReady(filtered, () => {
      if (this.renderSignature !== signature) return
      this.renderSignature = null
      this.render(view)
    })

    // Existing recognized words remain usable while another request runs.
    // Loading belongs on the controller, not in place of known text.
    const oldChildren = [...this.container.children]
    const selected = new Set(
      this.words.filter((word) => this.selectionIndices.has(word.index)).map((word) => word.element)
    )
    const consumed = new Set(
      this.words.filter((word) => this.consumedIndices.has(word.index)).map((word) => word.element)
    )
    const extended = this.words.find((word) => word.index === this.extension?.index)?.element ?? null
    const lookup = oldChildren.find((element) => element.ocrIndex === this.lastLookupIndex)
    this.words = []
    this.regions = []
    this.mode = grouping.enabled ? 'groups' : 'words'
    this.setLanguage(grouping.language)
    // Index the old nodes before building any DOM. A fading node keeps its
    // record (including live text nodes) until the animation removes it.
    const oldSet = new Set(oldChildren)
    const available = new Map()
    for (const element of oldChildren) {
      const bucket = available.get(element.renderText)
      if (bucket) bucket.add(element)
      else available.set(element.renderText, new Set([element]))
    }
    const reuse = (makeKey, text, box, className, index, split) => {
      const bucket = available.get(text)
      if (!bucket) return null
      // A sole candidate within the nudge tolerance wins regardless of
      // its key. With duplicates, keep preferring an exact layout match.
      const key = samePlacement && bucket.size === 1 ? null : makeKey()
      let match
      for (const element of bucket) {
        if (element.className !== className || element.renderBreak !== split) continue
        if (key !== null && element.renderKey === key) {
          match = element
          break
        }
        // Compare nudges to the original anchor, never accumulate drift.
        const anchor = element.renderBox
        if (
          !match &&
          samePlacement &&
          Math.abs(anchor.x - box.x) <= 2 &&
          Math.abs(anchor.y - box.y) <= 2 &&
          Math.abs(anchor.width - box.width) <= 2 &&
          Math.abs(anchor.height - box.height) <= 2
        )
          match = element
      }
      if (!match) return null
      bucket.delete(match)
      this.revive(match)
      match.ocrIndex = index
      match.ocrRecord.index = index
      return match.ocrRecord
    }
    if (grouping.enabled) this.renderGroups(filtered, info, origin, grouping, opacity, false, bounds, reuse)
    else this.renderWords(filtered, info, origin, false, bounds, grouping.language, reuse)
    const desired = this.hoverables().map((record) => {
      record.element.ocrRecord = record
      return record.element
    })
    const keep = new Set(desired)
    for (const element of oldChildren) if (!keep.has(element)) this.retire(element)
    // A new page has no live ranges to preserve. Append in one operation
    // without walking a live HTMLCollection after every insertion.
    if (!oldChildren.length) this.container.append(...desired)
    else
      desired.forEach((element, index) => {
        if (this.container.children[index] !== element)
          this.container.insertBefore(element, this.container.children[index] ?? null)
      })
    this.invalidateHitRects()
    this.selectionIndices = new Set(this.words.filter((word) => selected.has(word.element)).map((word) => word.index))
    // The extension and the hidden boxes belong to one selection, from the box it started
    // in; if that box did not survive, nothing stays hidden on its account.
    const extendedWord = extended && this.words.find((word) => word.element === extended)
    this.extension = extendedWord ? { index: extendedWord.index, text: this.extension.text } : null
    this.consumedIndices = new Set(
      extendedWord ? this.words.filter((word) => consumed.has(word.element)).map((word) => word.index) : []
    )
    this.applySelectionMarks()
    this.lastLookupIndex = lookup && keep.has(lookup) ? lookup.ocrIndex : null
    this.scheduleProximityUpdate()
    let created = 0
    let retained = 0
    for (const element of desired) {
      if (oldSet.has(element)) retained++
      else created++
    }
    let removed = 0
    for (const element of oldChildren) if (!keep.has(element)) removed++
    return { created, retained, removed }
  }

  // --- per-word mode --------------------------------------------------------

  /**
   * The language being read (`grouping.language`): the text is measured and laid out in its fonts
   * and its way (`measureFor`), and the container carries its `lang` and font
   * (`--kimochi-text-font`, read by overlay-text.css). Japanese sets neither, so it is drawn
   * exactly as it was before the language setting existed.
   */
  setLanguage(language) {
    const style = textStyle(language)
    const code = style.japanese ? undefined : style.code
    if (code === this.language) return
    this.language = code
    const container = this.container
    if (style.japanese) {
      container.style?.removeProperty?.(TEXT_FONT_PROPERTY)
      container.removeAttribute?.('lang')
    } else {
      container.style?.setProperty?.(TEXT_FONT_PROPERTY, style.font)
      container.setAttribute?.('lang', style.lang)
    }
  }

  renderWords(annotations, info, origin, scanning, bounds, language, reuse) {
    const mapped = mapAnnotations(info, annotations, origin, bounds)
    const successors = readingSuccessors(mapped)
    // How each box runs into the next across a word a line broke with a hyphen (`boxBreaks`).
    const breaks = boxBreaks(mapped, successors, language)
    const ahead = lookaheadTexts(mapped, successors, LOOKAHEAD, language, breaks)
    // Whether the lookahead spaces its boxes apart, which a selection running into it crosses.
    this.spaced = languageOf(language).spaces
    // Every box fitted over the text it was read from, rows set at one size (text-layout.js).
    const measure = measureFor('default', language)
    const layouts = scanning ? [] : wordLayout(mapped, measure)

    let template
    mapped.forEach((box, index) => {
      const vertical = box.orientation === 'vertical' || box.isVertical === true
      const block = box.granularity === 'block' || box.text.includes('\n')
      const className = `ocr-word${vertical ? ' ocr-vertical' : ''}${block ? ' ocr-block' : ''}${
        box.typeface === 'manga' ? ' ocr-manga' : ''
      }`
      const runs = layouts[index]
      const split = breaks[index]
      const makeKey = () => wordKey(box, runs, split)
      const retained = !scanning && reuse(makeKey, box.text, box, className, index, split)
      if (retained) {
        retained.next = successors[index]
        if (retained.lookahead.textContent !== ahead[index]) retained.lookahead.textContent = ahead[index]
        this.words.push(retained)
        return
      }
      let element, text, current, lookahead
      const run = runs?.[0]
      const simple = run && runs.length === 1 && run.text === box.text && !placedGlyphs(run) && !split && !box.surface
      if (simple && template && sameWordStyle(template, box, run, className, vertical)) {
        element = template.element.cloneNode(true)
        element.style.left = `${box.x}px`
        element.style.top = `${box.y}px`
        text = element.firstElementChild
        current = text.firstElementChild
        current.textContent = box.text
        lookahead = text.lastElementChild
        lookahead.textContent = ahead[index]
      } else {
        element = document.createElement('div')
        element.dataset.ocrWordBox = 'true'
        const style = element.style
        style.left = `${box.x}px`
        style.top = `${box.y}px`
        style.width = `${box.width}px`
        style.height = `${box.height}px`
        // The box OCR saw, for the floor a box extended past its text keeps (overlay.html).
        element.style.setProperty('--ocr-width', `${box.width}px`)
        element.style.setProperty('--ocr-height', `${box.height}px`)

        if (scanning) {
          element.className = 'ocr-skeleton'
          element.append(shimmer(box.width, Math.max(box.height * 0.7, 8), box.height * 0.35))
          return
        }

        element.className = className
        // What the box sits on (surface.rs), which a Blend card is filled with (overlay-text.css).
        if (box.surface) {
          element.dataset.surface = box.surface.ink
          element.style.setProperty('--ocr-surface-top', box.surface.top)
          element.style.setProperty('--ocr-surface-bottom', box.surface.bottom)
        }
        // The hovered card reaches this far past the box (overlay-text.css); the text stays put.
        element.style.setProperty('--ocr-pad', `${cardPadding(Math.max(...runs.map((run) => run.fontSize), 0))}px`)
        // A word or a single line is drawn as the box's own text; a block's lines each as a run.
        const single = runs.length === 1 && runs[0].text === box.text
        // Where the box's text starts to flow: its top-left, or top-right for a vertical-rl line.
        const flow = { x: vertical ? box.x + box.width : box.x, y: box.y }

        style.fontSize = single ? `${run.fontSize}px` : '0px'
        if (single && run.weight) style.fontWeight = run.weight
        style.lineHeight = single ? `${vertical ? run.rect.width : run.rect.height}px` : '0px'
        // The visible word, then the following words: present in the DOM for a lookup
        // to run into, and never seen. Cloud OCR splits words (食べ|ました), and a lookup
        // that stops at the end of this box can only ever find the first half.
        //
        // Two constraints pull against each other, and `.ocr-lookahead` in overlay.html
        // satisfies both (the details, and why the obvious alternatives fail, are there):
        //  - Yomitan's `DOMTextScanner` only enters an element its computed style calls
        //    visible: not `opacity: 0`, not `font-size: 0`, not `visibility: hidden`, not
        //    transparent unless selectable; and it ends a scan at an absolutely positioned
        //    or block-level element. So the text has to be "visible" inline content.
        //  - Yomitan positions the popup from `Range.getClientRects()` of the whole match,
        //    so text the reader is not pointing at must contribute no rectangle with area,
        //    or the popup follows the following words instead of the hovered one.
        text = document.createElement('span')
        text.className = 'ocr-word-text'
        current = document.createElement('span')
        current.className = 'ocr-word-current'
        // Held still while hovered: the text stays over the source it was read from.
        current.style.textAlign = 'left'
        // A word the line broke with a hyphen, ending this box, reads on into the next line's box:
        // no space, and the hyphen drawn apart from the text (`appendRunText`).
        if (single) {
          Object.assign(current.style, runStyle(runs[0], flow, vertical, true), {
            width: `${runs[0].rect.width}px`,
            height: `${runs[0].rect.height}px`
          })
          if (placedGlyphs(runs[0]) || split === 'drop') appendRunText(current, runs[0], measure, split)
          else current.textContent = box.text
          if (split) current.classList.add('ocr-joins-next')
        } else {
          appendRuns(current, runs, flow, vertical, measure, split)
        }
        lookahead = document.createElement('span')
        lookahead.className = 'ocr-lookahead'
        lookahead.textContent = ahead[index]
        text.append(current, lookahead)
        element.append(text)

        if (simple && element.cloneNode) template = { element, box, run, className }
      }
      Object.defineProperty(element, 'renderKey', wordKeyProperty)
      element.renderText = box.text
      // Whether the box ends in a word the line broke (`boxBreaks`), drawn apart from its text.
      element.renderBreak = split
      element.renderBox = { x: box.x, y: box.y, width: box.width, height: box.height }
      element.ocrIndex = index
      this.words.push({
        element,
        text,
        current,
        lookahead,
        // How the box's text is laid over the source, for placing its characters (`charRects`).
        runs,
        // The box's text as a lookup reads it: without the hyphen a line broke a word with.
        scanText: split ? brokenWordStart(box.text, split) : box.text,
        index,
        // The word after this one in reading order, which is where its lookahead begins.
        next: successors[index],
        centerX: box.x + box.width / 2,
        centerY: box.y + box.height / 2,
        box
      })
    })
  }

  // --- grouped mode ---------------------------------------------------------

  renderGroups(annotations, info, origin, grouping, opacity, scanning, bounds, reuse) {
    const groups = groupTextAnnotations(annotations, grouping.proximityThreshold ?? 100, grouping.language)
    // Each line or word goes where OCR found it, fitted to it, every row at one size, the
    // same way word mode lays its boxes; see text-layout.js.
    const partsOf = groups.map((group) =>
      mapAnnotations(info, group.annotations, origin, bounds).map((box) => ({
        ...partOf(box),
        vertical: group.orientation === 'vertical'
      }))
    )
    const boxes = partsOf.flat()
    const typefaces = groups.flatMap((group, index) => partsOf[index].map(() => group.annotations[0]?.typeface))
    const measure = measureFor('default', grouping.language)
    const fitted = scanning
      ? []
      : weigh(
          layoutParts(
            withTypefaces(
              boxes,
              typefaces.map((typeface) => ({ typeface })),
              measure
            ),
            measure
          ),
          typefaces
        )
    let nextPart = 0
    const runsOf = partsOf.map((parts) => parts.flatMap(() => fitted[nextPart++] ?? []))

    groups.forEach((group, index) => {
      const { boundingBox, text } = group
      const rect = mapRect(
        info,
        origin,
        {
          x: boundingBox.minX,
          y: boundingBox.minY,
          width: boundingBox.width,
          height: boundingBox.height
        },
        bounds
      )

      const vertical = group.orientation === 'vertical'
      const className = `ocr-group${vertical ? ' ocr-vertical' : ''}${
        group.annotations[0]?.typeface === 'manga' ? ' ocr-manga' : ''
      }`
      const runs = runsOf[index]
      const makeKey = () => JSON.stringify([this.mode, text, rect, runSignature(runs), opacity, group.orientation])
      const retained = !scanning && reuse(makeKey, text, rect, className, index)
      if (retained) {
        this.regions.push(retained)
        return
      }
      const lines = text.split('\n')
      // A line's length in ems: near-square glyphs at CHAR_ASPECT_RATIO each, or proportional
      // text measured in its font.
      const proportional = Boolean(measure.style && !measure.style.fullWidth)
      const ems = (line) => (proportional ? measure(line) : line.length * CHAR_ASPECT_RATIO)
      const longest = Math.max(...lines.map(ems))
      const semanticBlock = group.annotations.some((a) => a.granularity === 'block')
      const fontSize = Math.max(
        1,
        Math.min(
          semanticBlock && lines.length === 1
            ? Math.sqrt(
                (rect.width * rect.height) /
                  Math.max(1, proportional ? measure(text) : [...text].length) /
                  GROUP_LINE_HEIGHT
              )
            : Math.min(
                (vertical ? rect.width : rect.height) / (lines.length * GROUP_LINE_HEIGHT),
                (vertical ? rect.height : rect.width) / longest
              ),
          48
        )
      )

      const element = document.createElement('div')
      element.className = className
      element.dataset.ocrWordBox = 'true'
      Object.assign(element.style, {
        left: `${rect.x - GROUP_PADDING_X}px`,
        top: `${rect.y - GROUP_PADDING_Y}px`,
        width: `${rect.width + GROUP_PADDING_X * 2}px`,
        height: `${rect.height + GROUP_PADDING_Y * 2}px`,
        fontSize: `${fontSize}px`,
        lineHeight: String(GROUP_LINE_HEIGHT)
      })

      // What the cluster sits on, for Blend: its boxes' readings combined (`groupSurface`).
      const surface = groupSurface(group.annotations)
      if (surface) {
        element.dataset.surface = surface.ink
        element.style.setProperty('--ocr-surface-top', surface.top)
        element.style.setProperty('--ocr-surface-bottom', surface.bottom)
      }

      if (scanning) {
        element.classList.add('scanning')
        const stack = document.createElement('div')
        stack.className = 'skeleton-stack'
        stack.style.gap = `${fontSize * 0.3}px`
        for (const line of lines) {
          stack.append(
            shimmer(
              Math.min(
                proportional ? measure(line) * fontSize : line.length * fontSize * CHAR_ASPECT_RATIO,
                rect.width
              ),
              fontSize,
              fontSize * 0.5
            )
          )
        }
        element.append(stack)
        return
      }

      const body = document.createElement('span')
      body.className = 'ocr-runs'
      // The card's padding box, which its text is laid in. The runs are inline, one flow from
      // the first to the last, as a word box's lines are: an absolutely positioned run ends
      // Yomitan's scan (two newlines), so each line, or piece of a line cut at a gap, would be
      // a sentence of its own and no word could run on past a line's end. Each run is offset
      // from where the flow starts: the box's top-left, or top-right for vertical-rl.
      const corner = {
        x: rect.x - GROUP_PADDING_X + GROUP_BORDER,
        y: rect.y - GROUP_PADDING_Y + GROUP_BORDER
      }
      const inner = {
        width: rect.width + GROUP_PADDING_X * 2 - GROUP_BORDER * 2,
        height: rect.height + GROUP_PADDING_Y * 2 - GROUP_BORDER * 2
      }
      Object.assign(body.style, { width: `${inner.width}px`, height: `${inner.height}px` })
      const flow = { x: vertical ? corner.x + inner.width : corner.x, y: corner.y }
      appendRuns(body, runs, flow, vertical, measure)
      const lookahead = document.createElement('span')
      lookahead.className = 'ocr-lookahead'
      lookahead.textContent = '' // Semantic groups must not extend a lookup into another bubble.
      body.append(lookahead)
      element.append(body)

      element.renderKey = makeKey()
      element.renderText = text
      element.renderBox = rect
      element.ocrIndex = index
      // A shared box over the cluster: highlighted at rest and lit on hover, as a word box is.
      const region = {
        x: rect.x - GROUP_PADDING_X,
        y: rect.y - GROUP_PADDING_Y,
        width: rect.width + GROUP_PADDING_X * 2,
        height: rect.height + GROUP_PADDING_Y * 2
      }
      this.regions.push({
        element,
        index,
        box: region,
        centerX: region.x + region.width / 2,
        centerY: region.y + region.height / 2
      })
    })
  }

  // --- interaction ----------------------------------------------------------

  scheduleProximityUpdate() {
    if (this.hoverables().length === 0 || this.frame !== null) return
    this.frame = requestAnimationFrame(() => {
      this.frame = null
      this.updateProximity()
    })
  }

  updateProximity(litOnly = false) {
    const far = { x: -100000, y: -100000 }
    const mouse = this.quiet ? far : this.mouse
    const hasConsumed = this.consumedIndices.size > 0
    const hasSelection = this.selectionIndices.size > 0
    for (const word of this.hoverables()) {
      const { box } = word
      const consumed = hasConsumed && this.consumedIndices.has(word.index)
      const hovering =
        !this.quiet &&
        !consumed &&
        ((hasSelection && this.selectionIndices.has(word.index)) ||
          (this.mouse.x >= box.x &&
            this.mouse.x <= box.x + box.width &&
            this.mouse.y >= box.y &&
            this.mouse.y <= box.y + box.height))

      // Lit, the box turns into its card and shows its text (`[data-lit]`, overlay-text.css), and
      // moves and resizes nothing: the text stays exactly over the source it was read from (an
      // extended box only grows past its end, over the boxes it hides). At rest its highlight
      // brightens with the pointer's approach. Attributes and a custom property, never a class:
      // `render` matches a nudged box on its class name.
      // Only mutate the DOM when lit/near actually changed so stationary/distant boxes never
      // invalidate styles or repaint on mouse movement.
      const lit = hovering
      if (word._lit !== lit) {
        word._lit = lit
        if (lit) word.element.dataset.lit = ''
        else delete word.element.dataset.lit
      }
      if (litOnly) continue
      if (
        word._near === 0 &&
        (Math.abs(mouse.x - word.centerX) >= PROXIMITY_MAX_DISTANCE ||
          Math.abs(mouse.y - word.centerY) >= PROXIMITY_MAX_DISTANCE)
      )
        continue
      const style = proximityStyle(mouse, word.centerX, word.centerY, hovering)
      if (word._near !== style.near) {
        word._near = style.near
        word.element.style.setProperty('--ocr-near', String(style.near))
      }
    }
  }

  /**
   * Mark the boxes for the selection as it stands: the extension on the box it starts
   * in, hidden on the boxes it swallowed. Attributes only — the class names take part
   * in `render`'s matching of nudged boxes, and the text nodes hold Yomitan's Range.
   */
  applySelectionMarks() {
    for (const word of this.words) {
      const extension = this.extension?.index === word.index ? this.extension.text : ''
      const consumed = this.consumedIndices.has(word.index)
      if ((word.extended ?? '') === extension && Boolean(word.consumed) === consumed) continue
      this.invalidateHitRects()
      word.extended = extension
      word.consumed = consumed
      if (extension) {
        word.current.dataset.ext = extension
        word.element.dataset.extended = ''
      } else {
        delete word.current.dataset.ext
        delete word.element.dataset.extended
      }
      if (consumed) word.element.dataset.consumed = ''
      else delete word.element.dataset.consumed
    }
  }

  /**
   * Show a selection that ran past its box as one word.
   *
   * A lookup from the first half of a split word selects that box's text and the
   * matched part of its lookahead, which is invisible by default. The box the
   * selection starts in is lit and shows the whole word (`selectionExtension`), and
   * the boxes whose text that covers are hidden under it, so the reader sees the word
   * once, where it begins, until the selection clears.
   */
  updateSelectionHighlight() {
    if (this.mode !== 'words' || this.words.length === 0) return
    const selection = window.getSelection()
    const selected = selection?.toString().trim() ?? ''
    const next = new Set()
    const consumed = new Set()
    let extension = null

    if (selected) {
      const anchor = selection?.anchorNode
      const start = anchor?.nodeType === Node.ELEMENT_NODE ? anchor : (anchor?.parentElement ?? null)
      const host = start?.closest?.('[data-ocr-word-box]') ?? null
      const index = this.words.findIndex((word) => word.element === host)
      if (index !== -1) {
        const chain = this.words.map((word) => ({ text: word.scanText, next: word.next ?? -1 }))
        const result = selectionExtension(selected, index, chain, this.spaced)
        if (selected.startsWith(chain[index].text)) {
          next.add(this.words[index].index)
          for (const j of result.consumed) consumed.add(this.words[j].index)
          if (result.extension) extension = { index: this.words[index].index, text: result.extension }
        }
      }
    }

    const same = (a, b) => a.size === b.size && [...a].every((i) => b.has(i))
    if (
      same(next, this.selectionIndices) &&
      same(consumed, this.consumedIndices) &&
      extension?.index === this.extension?.index &&
      extension?.text === this.extension?.text
    )
      return
    this.selectionIndices = next
    this.consumedIndices = consumed
    this.extension = extension
    this.applySelectionMarks()
    this.updateProximity()
  }
}

/**
 * What a grouped region sits on, from what its boxes do (surface.rs reads each box's own): the
 * top box's colour above, the bottom box's below, and the text most of them call for (light on
 * a tie). Null when none of them has a reading.
 */
function groupSurface(annotations) {
  const read = annotations.filter((a) => a.surface)
  if (!read.length) return null
  const y = (a) => getBoundingBox(a)
  const top = read.reduce((best, a) => (y(a).minY < y(best).minY ? a : best))
  const bottom = read.reduce((best, a) => (y(a).maxY > y(best).maxY ? a : best))
  const dark = read.filter((a) => a.surface.ink === 'dark').length
  return {
    top: top.surface.top,
    bottom: bottom.surface.bottom,
    ink: dark > read.length - dark ? 'dark' : 'light'
  }
}

export { proximityStyle, dispatchEscape, dispatchLookup, getBoundingBox, groupSurface }
