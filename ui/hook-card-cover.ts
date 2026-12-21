/**
 * Where the Text Hooker's card counts as text for `cover.rs`: while one of Kimochi's own windows
 * is in front, the text over the game (the card included) stays only as long as none of them is
 * on top of it (#481).
 *
 * Like the overlay's OCR text, the card has to keep reporting where it would be while it is hidden
 * because the game is not in front: reporting nothing would make it uncovered, and bring it
 * straight back under the window that hid it. Hidden for any other reason (no line, the card
 * turned off, the game gone), there is nothing to cover.
 */
export interface CoverRect {
  x: number
  y: number
  width: number
  height: number
}

/** Why the card can be hidden only because something else is in front (`hookCardHidden`). */
const BEHIND = new Set(['game-behind'])

/**
 * The card's rectangles to report: where it is while shown, where it last was while it is hidden
 * behind something, otherwise none.
 *
 * @param shown The card's rectangles now, in desktop points (empty while it is hidden).
 * @param hidden Why the card is hidden (`hookCardHidden`), or null while it is shown.
 * @param last What this returned last time.
 */
export function hookCardCover(
  shown: readonly CoverRect[],
  hidden: string | null | undefined,
  last: readonly CoverRect[]
): CoverRect[] {
  if (!hidden && shown.length) return shown.map((r) => ({ x: r.x, y: r.y, width: r.width, height: r.height }))
  return hidden && BEHIND.has(hidden) ? [...last] : []
}
