/* eslint @typescript-eslint/explicit-function-return-type: "off" */
// A press on a scrollbar, for host/windows-pointer.js. The Windows mouse hook takes the press before
// the game sees it, and the synthetic one replayed in its place has no default action, so the
// browser's own scrollbar never moves. What it would have done is done here: an arrow scrolls a
// step and repeats while held, the track scrolls a page towards the pointer, the thumb is dragged.

/** A press on an arrow scrolls this far (CSS px), as Chromium's does. */
export const ARROW_STEP = 40
/** A held arrow or track starts repeating after this long, then this often (ms). */
export const REPEAT_DELAY = 250
export const REPEAT_EVERY = 50
const MIN_THUMB = 17

const px = (value) => Number.parseFloat(value) || 0

/**
 * The scrollbar of `element` under a point (in its document's coordinates), or null: `along` is how
 * far down (or right) the bar the point is, in the element's own pixels, which a pop-up scaled as
 * a whole (`zoom`, a transform) has more or fewer of than the page.
 */
export function scrollbarAt(element, x, y) {
  const view = element?.ownerDocument?.defaultView
  if (!view || !element.offsetWidth || !element.offsetHeight) return null
  const style = view.getComputedStyle(element)
  const rect = element.getBoundingClientRect()
  const scaleX = rect.width / element.offsetWidth || 1
  const scaleY = rect.height / element.offsetHeight || 1
  const localX = (x - rect.left) / scaleX - px(style.borderLeftWidth)
  const localY = (y - rect.top) / scaleY - px(style.borderTopWidth)
  const width = element.offsetWidth - px(style.borderLeftWidth) - px(style.borderRightWidth)
  const height = element.offsetHeight - px(style.borderTopWidth) - px(style.borderBottomWidth)
  const { clientWidth, clientHeight } = element
  const scrolls = (overflow) => overflow === 'auto' || overflow === 'scroll'
  if (scrolls(style.overflowY) && localX >= clientWidth && localX < width && localY >= 0 && localY < clientHeight) {
    const thickness = width - clientWidth
    const arrow = arrowLength(view, element, style, thickness, 'height')
    return { element, vertical: true, along: localY, length: clientHeight, arrow, scale: scaleY }
  }
  if (scrolls(style.overflowX) && localY >= clientHeight && localY < height && localX >= 0 && localX < clientWidth) {
    const thickness = height - clientHeight
    const arrow = arrowLength(view, element, style, thickness, 'width')
    return { element, vertical: false, along: localX, length: clientWidth, arrow, scale: scaleX }
  }
  return null
}

/**
 * How long the arrow at each end is. The standard scrollbar's are square, and a thin one's too. One
 * styled with `::-webkit-scrollbar` has none unless it gives them a size; `scrollbar-color` and
 * `scrollbar-width` turn that styling off.
 */
function arrowLength(view, element, style, thickness, side) {
  const standard =
    (style.scrollbarColor && style.scrollbarColor !== 'auto') ||
    (style.scrollbarWidth && style.scrollbarWidth !== 'auto') ||
    view.getComputedStyle(element, '::-webkit-scrollbar')[side === 'height' ? 'width' : 'height'] === 'auto'
  return standard ? thickness : px(view.getComputedStyle(element, '::-webkit-scrollbar-button')[side])
}

/** Where the thumb is now, and how far the content scrolls. */
function thumbOf({ element, vertical, length, arrow }) {
  const max = vertical ? element.scrollHeight - element.clientHeight : element.scrollWidth - element.clientWidth
  const track = Math.max(0, length - 2 * arrow)
  const size = Math.min(track, Math.max(MIN_THUMB, (track * length) / (length + max)))
  const offset = vertical ? element.scrollTop : element.scrollLeft
  return { max, travel: track - size, start: arrow + (max > 0 ? ((track - size) * offset) / max : 0), size, offset }
}

/**
 * Starts what a press on `bar` (`scrollbarAt`) does. `move(x, y)` follows the pointer, in the same
 * coordinates as the press; `end()` is the release.
 */
export function pressScrollbar(bar, x, y, timers = globalThis) {
  const { element, vertical, scale } = bar
  const scrollTo = (value) =>
    element.scrollTo(vertical ? { top: value, behavior: 'instant' } : { left: value, behavior: 'instant' })
  const from = vertical ? y : x
  let along = bar.along
  let timer = null
  const end = () => {
    timers.clearTimeout(timer)
    timer = null
  }
  const thumb = thumbOf(bar)
  if (thumb.max <= 0) return { move() {}, end }
  const onArrow = along < bar.arrow ? -1 : along >= bar.length - bar.arrow ? 1 : 0
  if (!onArrow && along >= thumb.start && along < thumb.start + thumb.size) {
    return {
      move(toX, toY) {
        const moved = ((vertical ? toY : toX) - from) / scale
        if (thumb.travel > 0) scrollTo(thumb.offset + (moved / thumb.travel) * thumb.max)
      },
      end
    }
  }
  const side = () => {
    const now = thumbOf(bar)
    return along < now.start ? -1 : along >= now.start + now.size ? 1 : 0
  }
  const towards = onArrow || side()
  const step = () => {
    // The track stops once the thumb reaches the pointer.
    if (!element.isConnected || (!onArrow && side() !== towards)) return false
    scrollTo(thumbOf(bar).offset + towards * (onArrow ? ARROW_STEP : bar.length * 0.875))
    return true
  }
  const repeat = () => {
    timer = step() ? timers.setTimeout(repeat, REPEAT_EVERY) : null
  }
  step()
  timer = timers.setTimeout(repeat, REPEAT_DELAY)
  return {
    move(toX, toY) {
      along = bar.along + ((vertical ? toY : toX) - from) / scale
    },
    end
  }
}
