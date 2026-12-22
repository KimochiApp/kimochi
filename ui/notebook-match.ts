/**
 * Finding the Notebook's names and terms in text: the Log's chips (frontend
 * `texthooker/lib/nameMatch.ts`) and the overlay's marks (`notebook-terms.js`) share this.
 *
 * Pure, with no imports: the overlay loads `ui/` modules as they are, without a bundler.
 */

/** Text that stands for an entry: its name, or one of its nicknames. */
export interface NotebookPattern {
  entryId: string
  text: string
  /** Higher = preferred when several entries claim the same text. */
  priority: number
}

export interface NotebookMatch {
  entryId: string
  /** UTF-16 offsets into the text searched. */
  start: number
  end: number
}

/** Whether a match at `start`–`end` of `text` counts. */
export type AcceptMatch = (text: string, start: number, end: number) => boolean

/** One pattern per text (the higher priority, then the earlier, wins), the longest first. */
export function orderPatterns(patterns: readonly NotebookPattern[]): NotebookPattern[] {
  const byText = new Map<string, NotebookPattern>()
  for (const pattern of patterns) {
    if (!pattern.text) continue
    const existing = byText.get(pattern.text)
    if (!existing || pattern.priority > existing.priority) byText.set(pattern.text, pattern)
  }
  return [...byText.values()].sort((a, b) => b.text.length - a.text.length || b.priority - a.priority)
}

/**
 * The matches in `text`, left to right and never overlapping: at each place the longest of
 * `patterns` (already in order, `orderPatterns`) that `accept` allows.
 */
export function findMatches(
  patterns: readonly NotebookPattern[],
  text: string,
  accept: AcceptMatch = () => true
): NotebookMatch[] {
  const out: NotebookMatch[] = []
  if (!patterns.length) return out
  let at = 0
  while (at < text.length) {
    const from = at
    const hit = patterns.find((p) => text.startsWith(p.text, from) && accept(text, from, from + p.text.length))
    if (hit) {
      out.push({ entryId: hit.entryId, start: at, end: at + hit.text.length })
      at += hit.text.length
    } else at++
  }
  return out
}

const KANJI = /[\p{Script=Han}々〆ヶ]/u
const KATAKANA = /[\p{Script=Katakana}ー]/u
const WORD_CHARACTER = /[\p{L}\p{M}\p{N}]/u

/** The whole character that ends at `at`, and the one that starts there ('' past either end). */
function around(text: string, at: number): [string, string] {
  const low = text.charCodeAt(at - 1)
  const before = at <= 0 ? '' : low >= 0xdc00 && low <= 0xdfff ? text.slice(Math.max(0, at - 2), at) : text[at - 1]
  const next = text.codePointAt(at)
  return [before, next === undefined ? '' : String.fromCodePoint(next)]
}

/**
 * Whether a match stands as a word of its own. On the overlay a Notebook term takes the place of
 * the dictionary's word, so text that merely contains it must keep its lookup: with spaces between
 * words, a term is whole words (Ann, not Ann in Annual); in Japanese and Chinese, a term of one
 * kanji is not part of a longer kanji word (光, not 観光), and a term's katakana edge is not the
 * middle of a longer katakana word (レナ, not レナード).
 */
export function standsAlone(spaces: boolean): AcceptMatch {
  return (text, start, end) => {
    const [before, first] = around(text, start)
    const [last, after] = around(text, end)
    if (spaces)
      return (
        !(WORD_CHARACTER.test(before) && WORD_CHARACTER.test(first)) &&
        !(WORD_CHARACTER.test(last) && WORD_CHARACTER.test(after))
      )
    if (KATAKANA.test(first) && KATAKANA.test(before)) return false
    if (KATAKANA.test(last) && KATAKANA.test(after)) return false
    const single = [...text.slice(start, end)].length === 1
    return !(single && KANJI.test(first) && (KANJI.test(before) || KANJI.test(after)))
  }
}
