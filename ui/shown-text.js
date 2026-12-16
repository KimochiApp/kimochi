/**
 * The overlay's words are see-through until a key lights their card, and then fade in
 * (overlay-text.css `.ocr-word-text`). 10ten looks nothing up in text it cannot see: it asks
 * `checkVisibility` with opacity. A move that adds Shift with the pointer at rest arrives in the
 * same tick that lights the card, while that text is still at opacity 0, so 10ten found no word
 * there, and with the pointer still nothing asked it again.
 */

/** Whether `target` can be seen, its ancestors' opacity included (true where nobody can tell). */
export function textShown(target) {
  return typeof target?.checkVisibility === 'function'
    ? target.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })
    : true
}

/**
 * Calls `send(target)` once, on the first frame the element `find()` returns can be seen, while
 * `wanted()` still holds; gives up after `frames` frames. Asked each frame: lighting a card can
 * draw its word afresh, leaving the element the first move went to out of the page. Returns a
 * function that cancels it.
 */
export function whenShown(find, send, { wanted = () => true, frames = 12, frame = requestAnimationFrame } = {}) {
  let left = frames
  let cancelled = false
  const step = () => {
    if (cancelled || !wanted() || left-- <= 0) return
    const target = find()
    if (target && textShown(target)) send(target)
    else frame(step)
  }
  frame(step)
  return () => {
    cancelled = true
  }
}
