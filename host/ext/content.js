/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS host adapter. */
/**
 * The engine's content scripts in an app document (DICTIONARY_ENGINES.md §5.5): injection, the
 * scan scope, the popup's rectangle, and driving a lookup without a mouse.
 */

import { createPopupFocus, FUSHI_FOCUS, HACHIDORI_FOCUS } from '../../ui/popup-focus.js'

/** `contentCss` as links and `contentScripts` as classic scripts, fetched in parallel and executed in manifest order (`async = false`). */
export async function injectContentScripts(win, { origin, descriptor, report }) {
  const doc = win.document
  // An http(s) page (`tauri dev`'s server) may not load a custom scheme's script or stylesheet
  // in no-cors mode in WebKit ("Domains, protocols and ports must match"); in CORS mode it may,
  // since the extension origins answer `Access-Control-Allow-Origin: *`. App-origin pages
  // (bundles) keep the plain load.
  const cors = /^https?:$/.test(win.location.protocol) && !/^https?:/.test(origin)
  for (const file of descriptor.contentCss) {
    const link = doc.createElement('link')
    link.rel = 'stylesheet'
    if (cors) link.crossOrigin = 'anonymous'
    link.href = `${origin}/${file}`
    link.dataset.kimochiExtension = descriptor.id
    doc.head.append(link)
  }
  // Per HTML spec, dynamically inserted classic scripts with `async = false` fetch in parallel
  // while preserving exact insertion-order execution.
  const parent = doc.head ?? doc.documentElement
  await Promise.all(
    descriptor.contentScripts.map(
      (file) =>
        new Promise((resolve, reject) => {
          const script = doc.createElement('script')
          if (cors) script.crossOrigin = 'anonymous'
          script.src = `${origin}/${file}`
          script.async = false
          script.dataset.kimochiExtension = descriptor.id
          script.onload = () => resolve()
          script.onerror = () => reject(Error(`Content script ${file} failed to load from ${origin}`))
          parent.append(script)
        })
    )
  )
  report({ check: 'ext-host-content-injected', scripts: descriptor.contentScripts.length })
}

const OPEN_ROOT_MARK = Symbol.for('kimochi.openPopupRoot')

/**
 * Keep the pop-up's shadow root open (descriptor `openPopupRoot`). Hachidori 0.5 attaches its
 * pop-up's root closed (content.js `attachPopupRoot`) so that Dark Reader, which rewrites the styles
 * in every open root, cannot recolour it; only its search page and an overlay host running user
 * scripts get an open one. No Dark Reader runs in Kimochi, and everything Kimochi does with the
 * pop-up goes through `host.shadowRoot`: its rectangle for the overlay's interactive region
 * (`popupRect`, `observePopup`), the controller's scrolling, entry stepping and button focus, the
 * fill and size styles, and the hit-tests that descend into it (ui/overlay.js, host/
 * windows-pointer.js). A closed root makes all of that see an empty host. So a request for a
 * closed root on the pop-up's host element is answered with an open one; every other element,
 * and an open request, is passed through as it is. Installed before the content scripts.
 */
export function installOpenPopupRoot(win, descriptor) {
  if (!descriptor?.openPopupRoot || !descriptor.popupSelector) return false
  const proto = win.Element?.prototype
  const native = proto?.attachShadow
  if (typeof native !== 'function' || native[OPEN_ROOT_MARK]) return false
  const selector = descriptor.popupSelector
  const isPopupHost = (element) => {
    try {
      return typeof element?.matches === 'function' && element.matches(selector)
    } catch {
      return false
    }
  }
  function attachShadow(init, ...rest) {
    const open = init && typeof init === 'object' && init.mode === 'closed' && isPopupHost(this)
    const root = native.call(this, open ? { ...init, mode: 'open' } : init, ...rest)
    if (open && descriptor.id === 'hachidori' && root && typeof win.document?.createElement === 'function') {
      const style = win.document.createElement('style')
      style.dataset.kimochiEntryContain = ''
      style.textContent =
        '.gsm-hoshidicts-popup .entry:nth-child(n + 5) { content-visibility: auto; contain-intrinsic-size: auto 160px; contain: layout style; }'
      root.append(style)
    }
    return root
  }
  Object.defineProperty(attachShadow, OPEN_ROOT_MARK, { value: true })
  const own = Object.getOwnPropertyDescriptor(proto, 'attachShadow')
  Object.defineProperty(proto, 'attachShadow', {
    configurable: true,
    writable: true,
    enumerable: own?.enumerable ?? true,
    value: attachShadow
  })
  return true
}

/**
 * Confine the extension's scanner to `scope` without touching its code. Both extensions find the
 * text under the pointer with these four calls (Hachidori content-scan.js `caretRangeAt`, its
 * content.js `elementFromPoint`; 10ten get-text.ts), so a point outside the scope, and outside the
 * extension's own popup, answers "nothing here".
 *
 * Only the extension's calls are filtered. The same functions serve Kimochi's own UI in these
 * windows (the Log is React, and its libraries hit-test with `elementFromPoint`), so the caller is
 * told apart by its stack: content scripts are loaded from the extension origin, which appears in
 * the stack of every call they make. A stack the engine will not give is treated as theirs.
 */
export function installScope(win, { origin, popupSelector, state }) {
  const doc = win.document
  const proto = win.Document.prototype
  const native = {
    caretRangeFromPoint: proto.caretRangeFromPoint ?? doc.caretRangeFromPoint,
    caretPositionFromPoint: proto.caretPositionFromPoint ?? doc.caretPositionFromPoint,
    elementFromPoint: proto.elementFromPoint ?? doc.elementFromPoint,
    elementsFromPoint: proto.elementsFromPoint ?? doc.elementsFromPoint
  }
  const fromExtension = () => {
    const stack = new Error().stack
    return !stack || stack.includes(origin)
  }
  const allowed = (element) => {
    if (element?.closest?.('[data-no-scan]')) return false
    if (!state.scope) return true
    const line = element?.closest?.(state.scope)
    // Only an extension scan can change the transcript line used for mining screenshots.
    if (line && line !== state.lastTarget && fromExtension()) state.lastTarget = line
    return Boolean(line || element?.closest?.(popupSelector))
  }
  // Share one hit from elementFromPoint with the immediately following caret probe.
  // Always hit-test elementFromPoint itself afresh: callers can change the DOM synchronously.
  let pending = null
  const clear = () => {
    pending = null
  }
  const wrap = (name, empty) => {
    const original = native[name]
    if (typeof original !== 'function') return
    const single = name === 'elementFromPoint'
    doc[name] = function (x, y, ...rest) {
      const target = this === undefined ? doc : this
      if (target !== doc) return original.call(target, x, y, ...rest)
      if (!state.enabled) {
        pending = null
        return fromExtension() ? empty() : original.call(doc, x, y, ...rest)
      }
      const reuse = !single && pending && pending.x === x && pending.y === y
      const element = reuse ? pending.element : native.elementFromPoint.call(doc, x, y)
      if (single) {
        if (!pending) queueMicrotask(clear)
        pending = { x, y, element }
      } else {
        pending = null
      }

      // App and extension callers agree on allowed hits.
      if (!allowed(element) && fromExtension()) return empty()
      return single ? element : original.call(doc, x, y, ...rest)
    }
  }
  wrap('caretRangeFromPoint', () => null)
  wrap('caretPositionFromPoint', () => null)
  wrap('elementFromPoint', () => null)
  wrap('elementsFromPoint', () => [])
  return { native }
}

/** The element holding the top-level pop-up. */
const popupHost = (win, descriptor) => win.document.querySelector(descriptor.popupRoot ?? descriptor.popupSelector)

/** The pop-up's parts, outermost first: what its host holds, or the hosts themselves (`popupHosts`). */
function popupParts(win, descriptor) {
  if (descriptor.popupHosts) return [...win.document.querySelectorAll(descriptor.popupSelector)]
  const host = popupHost(win, descriptor)
  const root = host?.shadowRoot ?? host
  return root ? [...root.querySelectorAll(descriptor.popupParts)] : []
}

/** The popup's union rectangle in this document's CSS pixels, or null when nothing is shown. */
export function popupRect(win, descriptor) {
  return partsRect(win, popupParts(win, descriptor))
}

function partsRect(win, parts) {
  let left = Infinity
  let top = Infinity
  let right = -Infinity
  let bottom = -Infinity
  for (const element of parts) {
    const style = win.getComputedStyle(element)
    if (style.display === 'none' || style.visibility === 'hidden') continue
    const rect = element.getBoundingClientRect()
    if (rect.width <= 0 || rect.height <= 0) continue
    left = Math.min(left, rect.left)
    top = Math.min(top, rect.top)
    right = Math.max(right, rect.right)
    bottom = Math.max(bottom, rect.bottom)
  }
  if (left === Infinity) return null
  return { x: left, y: top, width: right - left, height: bottom - top }
}

/**
 * Watch the popup: a MutationObserver on the document (the host element is created lazily) and
 * on its open shadow root (popups move by restyling and hide by attribute or class), plus a
 * ResizeObserver on the shown parts. Changes are coalesced to one report per frame.
 */
export function observePopup(win, descriptor, callback) {
  const doc = win.document
  let last = null
  let scheduled = false
  let observedHost = null
  let observedRoot = null
  let stopped = false
  const observedParts = new Set()
  const hosts = Boolean(descriptor.popupHosts)
  const resize = typeof win.ResizeObserver === 'function' ? new win.ResizeObserver(() => schedule()) : null
  const inner = new win.MutationObserver((records) => {
    // ResizeObserver covers content reflow. Ignore changes strictly inside a visible
    // part, but keep watching its ancestors and hidden siblings for the next show.
    if (
      hosts ||
      !resize ||
      !records ||
      records.some(({ target }) => !target.parentElement?.closest(descriptor.popupParts))
    )
      schedule()
  })
  const sameRect = (a, b) =>
    (a === null && b === null) || (a && b && a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height)
  const measure = () => {
    scheduled = false
    if (stopped) return
    const host = hosts ? null : doc.querySelector(descriptor.popupSelector)
    const root = host?.shadowRoot ?? host ?? null
    if (root !== observedRoot) {
      inner.disconnect()
      observedRoot = root
      observedHost = host
      if (root) {
        const attributes = { attributes: true, attributeFilter: ['hidden', 'class', 'style'] }
        inner.observe(root, { ...attributes, subtree: true, childList: true })
        if (host !== root) inner.observe(host, attributes)
      }
    }
    const parts = new Set(popupParts(win, descriptor))
    if (hosts) {
      // Each is moved and hidden by its own style. Observing one again changes nothing.
      for (const element of parts) inner.observe(element, { attributes: true, attributeFilter: ['style', 'hidden'] })
    }
    if (resize && parts.size) {
      // Re-observing unchanged elements would cause an endless resize loop.
      for (const element of observedParts) {
        if (!parts.has(element)) {
          resize.unobserve(element)
          observedParts.delete(element)
        }
      }
      for (const element of parts) {
        if (!observedParts.has(element)) {
          observedParts.add(element)
          resize.observe(element)
        }
      }
    } else if (resize && observedParts.size) {
      resize.disconnect()
      observedParts.clear()
    }
    const rect = partsRect(win, parts)
    // A pop-up growing into place moves without a change to see; look again until it is there.
    if (hosts && [...parts].some((part) => part.getAnimations?.().some((a) => a.playState === 'running'))) schedule()
    if (sameRect(rect, last)) return
    last = rect
    try {
      callback({ visible: rect !== null, rect })
    } catch (error) {
      console.error(error)
    }
  }
  const schedule = () => {
    if (scheduled) return
    scheduled = true
    ;(win.requestAnimationFrame ?? ((f) => setTimeout(f, 16)))(measure)
  }
  // Scrolling *inside* the popup shadow root does not move its outer bounding rect.
  const onScroll = (event) => {
    if (observedHost && event.composedPath().includes(observedHost)) return
    if (hosts && event.composedPath().some((node) => observedParts.has(node))) return
    schedule()
  }
  const outer = new win.MutationObserver(() => schedule())
  // Popup hosts (`hachidori-host`, `#tenten-ja-window`) mount as direct children of
  // `documentElement` or `body`; avoiding `subtree: true` stops overlay word redraws and Log
  // updates from firing `observePopup` on every DOM node change.
  outer.observe(doc.documentElement, { childList: true })
  if (doc.body) outer.observe(doc.body, { childList: true })
  win.addEventListener('scroll', onScroll, true)
  win.addEventListener('resize', schedule)
  schedule()
  return () => {
    stopped = true
    outer.disconnect()
    inner.disconnect()
    resize?.disconnect()
    win.removeEventListener('scroll', onScroll, true)
    win.removeEventListener('resize', schedule)
  }
}

/**
 * The stylesheet that puts an engine's top-level pop-up exactly over `rect` (CSS pixels of this
 * document), for Read along's full-screen dictionary: it goes in the pop-up host's open shadow
 * root, and its `!important` rules outrank the inline position and size the engine writes on
 * every show. '' for no rect or an engine without one.
 *
 *  - Hachidori: its root level, `.gsm-hoshidicts-popup[data-hoshidicts-depth="0"]`, positioned
 *    from its zero-sized fixed host with inline `left`/`top`/`width`/`height` (content.js
 *    `placePopup`). Its nested levels keep their own placing, beside the word they look up.
 *  - 10ten: `.container` at `--tenten-left`/`--tenten-top`, its `.window` sized by content up to
 *    `--tenten-max-width` (600px) and `--tenten-max-height` (popup/show-popup.ts). The window is
 *    held at the box's width, and between its height as a minimum and a maximum, so a short entry
 *    still fills the box and a long one scrolls inside it; the arrow at the word is hidden.
 */
/**
 * The most room 10ten's pop-up may take, by the `tentenPopupSize` setting: `compact` (the
 * default; Yomitan's own 400 × 250), `medium`, or `large`, which leaves 10ten's own sizing (up to
 * 600 px wide and as tall as the window).
 */
export const TENTEN_POPUP_SIZES = {
  compact: { width: 400, height: 250 },
  medium: { width: 480, height: 400 },
  large: null
}

/** The size `tentenPopupSize` asks for: one of {@link TENTEN_POPUP_SIZES}, compact if unknown. */
export function tentenPopupSize(value) {
  return Object.hasOwn(TENTEN_POPUP_SIZES, value) ? TENTEN_POPUP_SIZES[value] : TENTEN_POPUP_SIZES.compact
}

/**
 * The stylesheet that keeps 10ten's pop-up within `size`, in the host's shadow root. 10ten has no
 * setting for it (only Font size), but its own rules read the room it may take from two custom
 * properties it writes on the host while the window is too small (`--tenten-max-width`,
 * `--tenten-max-height`): the cap is the smaller of theirs and ours, so it still fits the window,
 * and is in force while 10ten measures the pop-up to place it. Not shown, the pop-up fades out at
 * the cap as it does at the window's edge; once it is interactive, it scrolls. '' for no cap.
 */
export function sizeCss(engine, size) {
  if (engine !== 'tenten' || !size) return ''
  const width = `min(var(--tenten-max-width, ${size.width}px), ${size.width}px)`
  const height = `min(var(--tenten-max-height, ${size.height}px), ${size.height}px)`
  const fade = `linear-gradient(to bottom, black calc(${height} - 5px), transparent)`
  return `.window { max-width: ${width} !important; }
.container:not(.interactive) {
  max-height: ${height} !important;
  -webkit-mask-image: ${fade} !important; mask-image: ${fade} !important;
}
.container.interactive .window { max-height: ${height} !important; }`
}

/**
 * The stylesheet that draws the whole pop-up at `opacity`% (`dictionaryPopupOpacity`, 10–100), on
 * the shadow host the engine hangs it from. '' at 100 or anything else.
 */
export function opacityCss(opacity) {
  if (!Number.isFinite(opacity) || opacity >= 100) return ''
  return `:host { opacity: ${Math.max(10, Math.round(opacity)) / 100} !important; }`
}

export function fillCss(engine, rect) {
  if (!rect || !(rect.width > 0) || !(rect.height > 0)) return ''
  const px = (value) => `${Math.round(value * 100) / 100}px`
  const [x, y, width, height] = [px(rect.x), px(rect.y), px(rect.width), px(rect.height)]
  if (engine === 'hachidori') {
    return `.gsm-hoshidicts-popup[data-hoshidicts-depth="0"] {
  left: ${x} !important; top: ${y} !important;
  width: ${width} !important; height: ${height} !important;
  min-width: 0 !important; min-height: 0 !important; max-width: none !important; max-height: none !important;
}`
  }
  if (engine === 'tenten') {
    return `.container {
  left: ${x} !important; top: ${y} !important;
  padding: 0 !important; max-height: none !important;
  -webkit-mask-image: none !important; mask-image: none !important;
}
.container .window {
  box-sizing: border-box !important;
  width: ${width} !important; max-width: ${width} !important;
  min-height: ${height} !important; max-height: ${height} !important;
}
.container .arrow { display: none !important; }`
  }
  if (engine === 'fushi') {
    return `:host {
  left: ${x} !important; top: ${y} !important; zoom: 1 !important; box-sizing: border-box !important;
  width: ${width} !important; max-width: none !important;
  height: ${height} !important; max-height: none !important;
}`
  }
  return ''
}

/** Hachidori's in-page command channel (content.js `onReaderCommand`). */
const readerCommand = (action) => ({ target: 'hachidori-reader', type: 'hd_reader_command', action })

const firstRect = (range) => {
  const rects = [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 0)
  return rects[0] ?? range.getBoundingClientRect()
}

/**
 * Where to point for a range: the centre of its first character. Both scanners look up the text
 * *starting* at the hit point, so the centre of the whole range (§5.5 as first written) looked up
 * the word's tail: for 食べました, 10ten answered ました.
 */
function lookupPoint(range) {
  const node = range.startContainer
  if (node?.nodeType === 3 && typeof range.cloneRange === 'function' && range.startOffset < node.length) {
    const first = range.cloneRange()
    first.setEnd(node, Math.min(node.length, range.startOffset + 1))
    const rect = firstRect(first)
    if (rect.width > 0 && rect.height > 0) return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 }
  }
  const rect = firstRect(range)
  return { x: rect.left + Math.min(rect.width / 2, rect.height / 2), y: rect.top + rect.height / 2 }
}

const cachedScrollers = new WeakMap()
const SCROLLER_CANDIDATES =
  '.gsm-hoshidicts-content-scroll, .gsm-hoshidicts-result-chrome, .gsm-hoshidicts-note-form, [class*="scroll"]'

function pickScrollerIn(win, elements) {
  let best = null
  for (const element of elements) {
    if (element.scrollHeight <= element.clientHeight + 1) continue
    const overflow = win.getComputedStyle(element).overflowY
    if (overflow !== 'auto' && overflow !== 'scroll') continue
    if (!best || element.clientHeight > best.clientHeight) best = element
  }
  return best
}

function scroller(win, descriptor) {
  const parts = popupParts(win, descriptor)
  const activePart = parts[parts.length - 1]
  if (!activePart) return null
  const cached = cachedScrollers.get(activePart)
  if (
    cached &&
    cached.isConnected &&
    (cached === activePart || activePart.contains(cached)) &&
    cached.scrollHeight > cached.clientHeight + 1
  ) {
    return cached
  }
  // Search from the deepest popup level backwards, trying targeted scroll containers before
  // ever falling back to `part.querySelectorAll('*')`.
  for (let i = parts.length - 1; i >= 0; i--) {
    const part = parts[i]
    const targeted = [part, ...part.querySelectorAll(SCROLLER_CANDIDATES)]
    const found = pickScrollerIn(win, targeted) ?? pickScrollerIn(win, part.querySelectorAll('*'))
    if (found) {
      if (part === activePart) cachedScrollers.set(activePart, found)
      return found
    }
  }
  return null
}

/** The deepest open popup level: the last visible part (`descriptor.popupParts`). */
function popupLevel(win, descriptor) {
  const parts = popupParts(win, descriptor)
  return parts[parts.length - 1] ?? null
}

/**
 * 10ten's dictionary tabs (popup/tabs.ts: `.tab-bar .tabs > li.tab`, the selected one
 * `aria-selected`, each a button that switches to its dictionary): the one `step` tabs from the
 * selected one, wrapping, clicked. Its `nextDictionary` keys only go forwards. False without tabs.
 */
function stepTenTenTab(win, descriptor, step) {
  const host = win.document.querySelector(descriptor.popupSelector)
  const tabs = [...(host?.shadowRoot?.querySelectorAll('.tab-bar .tabs > .tab') ?? [])].filter(
    (tab) => !tab.classList.contains('disabled') && tab.querySelector('button, a')
  )
  if (tabs.length < 2) return false
  const selected = tabs.findIndex((tab) => tab.getAttribute('aria-selected') === 'true')
  const next = tabs[(Math.max(0, selected) + step + tabs.length) % tabs.length]
  next.querySelector('button, a').click()
  return true
}

function keydown(win, key, code) {
  win.dispatchEvent(new win.KeyboardEvent('keydown', { key, code, bubbles: true, cancelable: true }))
  win.dispatchEvent(new win.KeyboardEvent('keyup', { key, code, bubbles: true, cancelable: true }))
}

/**
 * A synthetic pointer move at (x, y) as the engine listens for it (`descriptor.pointerEvents`):
 * `pointermove` as a mouse PointerEvent, `mousemove` as a MouseEvent. `expando` is copied onto
 * each event (10ten's `fromPuck`).
 */
export function dispatchPointer(win, descriptor, target, x, y, expando = {}) {
  for (const type of descriptor.pointerEvents) {
    const init = { clientX: x, clientY: y, buttons: 0, bubbles: true, cancelable: true, composed: true }
    const event =
      type.startsWith('pointer') && typeof win.PointerEvent === 'function'
        ? new win.PointerEvent(type, { ...init, pointerType: 'mouse' })
        : new win.MouseEvent(type, init)
    Object.assign(event, expando)
    target.dispatchEvent(event)
  }
}

/**
 * Run `fn` with `element` and its ancestors that are at opacity 0 made all but invisible
 * instead (0.001), then put them back. 10ten finds the text to look up as the pointer event
 * arrives and drops it when `checkVisibility({checkOpacity: true})` says it is not shown
 * (10ten-ja-content.js `isVisible`), and the overlay holds its text at opacity 0 while the
 * controller reads, drawing its own outline instead. Only for the event: Yomitan's scanner
 * relies on opacity 0 to end a lookup at a box's edge, so it is never left changed.
 */
export function withTextShown(win, element, fn) {
  const changed = []
  for (let at = element; at && at.nodeType === 1; at = at.parentElement) {
    if (win.getComputedStyle(at).opacity !== '0') continue
    changed.push([at, at.style.getPropertyValue('opacity'), at.style.getPropertyPriority('opacity')])
    at.style.setProperty('opacity', '0.001', 'important')
  }
  try {
    return fn()
  } finally {
    for (const [at, value, priority] of changed.reverse()) {
      if (value) at.style.setProperty('opacity', value, priority)
      else at.style.removeProperty('opacity')
    }
  }
}

/** A press and release away from the popup, which both extensions read as "dismiss". */
function clickAway(win, descriptor) {
  const rect = popupRect(win, descriptor)
  const w = win.innerWidth || 1
  const h = win.innerHeight || 1
  const corners = [
    [1, 1],
    [w - 2, 1],
    [1, h - 2],
    [w - 2, h - 2]
  ]
  const [x, y] =
    corners.find(
      ([cx, cy]) => !rect || cx < rect.x || cx > rect.x + rect.width || cy < rect.y || cy > rect.y + rect.height
    ) ?? corners[0]
  const target = win.document.documentElement
  for (const type of ['mousedown', 'mouseup']) {
    target.dispatchEvent(
      new win.MouseEvent(type, {
        clientX: x,
        clientY: y,
        button: 0,
        buttons: type === 'mousedown' ? 1 : 0,
        bubbles: true,
        cancelable: true,
        composed: true
      })
    )
  }
}

/** A hover lookup showed its pop-up within 190 ms on a Steam Deck; past this the selection path tries. */
const HOVER_WAIT_MS = 800
/** Hachidori segments a scan in about 100 ms on a Steam Deck; past this read-along guesses. */
const SEGMENT_TIMEOUT_MS = 3000
/** The longest match Hachidori tries at each position, as its hover does. */
const SEGMENT_SCAN_LENGTH = 16

/** How long read along waits for the engine to answer a lookup it asked for. */
const LOOKUP_WAIT_MS = 4000
/** A 10ten lookup that sent nothing in this long was answered from its own cache. */
const CACHED_LOOKUP_MS = 80
/** As much text as Fushi's own lookups send (content.js `FUSHI_MAX_LEN`). */
const FUSHI_SCAN_LENGTH = 400
/** How long a found word's pop-up may take to draw once the engine has answered. */
const DRAW_WAIT_MS = 1500
/** Hachidori: how many times a lookup it gave up before drawing is asked for again. */
const LOOKUP_RETRIES = 2
/** The `frameId` of the frame 10ten takes a `lookup` message's coordinates from (see `tentenFrame`). */
const TENTEN_FRAME_ID = 2147480001

/** The first text position at or after a range's start: Hachidori's lookups start at a text node. */
function textStart(range) {
  const node = range.startContainer
  if (node?.nodeType === 3) return { node, offset: range.startOffset ?? 0 }
  const doc = node?.ownerDocument ?? node
  if (typeof doc?.createTreeWalker !== 'function' || !range.commonAncestorContainer) return null
  const walker = doc.createTreeWalker(range.commonAncestorContainer, 4)
  for (let at = walker.nextNode(); at; at = walker.nextNode()) {
    if (at.length && range.intersectsNode(at)) return { node: at, offset: 0 }
  }
  return null
}

/**
 * The box of the first `count` characters of `range`, across text nodes, as 10ten's
 * `textBoxSizes` entries are ({left, top, width, height}, this document's CSS pixels).
 */
export function prefixBox(range, count) {
  const start = textStart(range)
  const doc = start?.node.ownerDocument
  if (!start || typeof doc?.createRange !== 'function') {
    const { left, top, width, height } = firstRect(range)
    return { left, top, width, height }
  }
  const part = doc.createRange()
  part.setStart(start.node, start.offset)
  part.setEnd(start.node, start.offset)
  const root = range.commonAncestorContainer
  const walker = doc.createTreeWalker(root.nodeType === 3 ? root.parentNode : root, 4)
  walker.currentNode = start.node
  let left = count
  for (let node = start.node, offset = start.offset; node && left > 0; node = walker.nextNode(), offset = 0) {
    if (node !== start.node && !range.intersectsNode(node)) break
    const end = node === range.endContainer ? range.endOffset : node.length
    const take = Math.min(left, Math.max(0, end - offset))
    if (take > 0) part.setEnd(node, offset + take)
    left -= take
    if (node === range.endContainer) break
  }
  const { left: x, top, width, height } = part.getBoundingClientRect()
  return { left: x, top, width, height }
}

/**
 * The frame 10ten maps a `lookup` message's coordinates from. The message is how an iframe asks
 * the top frame for a pop-up, so 10ten adds the origin of the iframe it names (content.ts
 * `findIframeElement`, which matches a `data-frame-id` when the browser has no
 * `runtime.getFrameId`, and takes the only iframe there is outright). One of Kimochi's own, empty
 * and out of sight, is always the one named, and the origin 10ten will add is taken off again.
 */
function tentenFrame(win) {
  const doc = win.document
  let frame = doc.querySelector('iframe[data-kimochi-lookup-frame]')
  if (!frame) {
    frame = doc.createElement('iframe')
    frame.dataset.kimochiLookupFrame = ''
    frame.dataset.frameId = String(TENTEN_FRAME_ID)
    frame.setAttribute('aria-hidden', 'true')
    frame.tabIndex = -1
    frame.style.cssText =
      'position:fixed;left:0;top:0;width:0;height:0;border:0;padding:0;margin:0;visibility:hidden;pointer-events:none'
    ;(doc.documentElement ?? doc.body).append(frame)
  }
  // As 10ten's getIframeOrigin adds it: each frame's box plus its border and padding, outwards.
  let x = 0
  let y = 0
  for (let at = frame, depth = 0; at && depth < 20; depth++) {
    const rect = at.getBoundingClientRect?.() ?? { left: 0, top: 0 }
    const view = at.ownerDocument?.defaultView ?? win
    const style = view.getComputedStyle?.(at) ?? {}
    const px = (value) => parseFloat(value) || 0
    x += rect.left + px(style.borderLeftWidth) + px(style.borderTopWidth)
    y += rect.top + px(style.paddingLeft) + px(style.paddingTop)
    try {
      const parent = view?.frameElement
      at = parent && /^(IFRAME|FRAME)$/.test(parent.tagName) ? parent : null
    } catch {
      at = null
    }
  }
  return { frame, origin: { x, y } }
}

export function createDriver(win, { descriptor, context, report, backgroundSender, cancelLookups = () => {} }) {
  const engine = descriptor.id
  const command = (action) => context.deliverLocal(readerCommand(action), backgroundSender())
  const visible = () => popupRect(win, descriptor) !== null
  const fushi = engine === 'fushi' ? createFushiDriver(win, { context, report }) : null
  // The controller's focus on the popup's buttons; 10ten's popup has none to press.
  const focus =
    engine === 'hachidori'
      ? createPopupFocus({
          root: () => (visible() ? popupLevel(win, descriptor) : null),
          spec: HACHIDORI_FOCUS,
          scroller: () => scroller(win, descriptor)
        })
      : fushi
        ? createPopupFocus({
            root: () => (visible() ? fushi.entries() : null),
            spec: FUSHI_FOCUS,
            scroller: () => scroller(win, descriptor)
          })
        : null
  // The selection a Hachidori lookup left behind (see `dismiss`).
  let ownSelection = null
  // The latest `lookupRange`: an earlier one still waiting gives up rather than fall back, since
  // its fallback's pointer events would cancel the lookup that replaced it.
  let lookups = 0
  let segments = 0
  const sameRange = (a, b) =>
    a.startContainer === b.startContainer &&
    a.startOffset === b.startOffset &&
    a.endContainer === b.endContainer &&
    a.endOffset === b.endOffset

  /**
   * Where the top-level pop-up must go (`place`), as {@link fillCss} in the host's shadow root.
   * The host is made on the first lookup and 10ten may make it again, so while a rectangle is set
   * a MutationObserver puts the stylesheet back the moment a host appears: the observer runs
   * before the next paint, so the pop-up is never drawn in its own place first.
   */
  let fill = null
  let fillWatch = null
  let fillClear = 0
  const FILL_ATTRIBUTE = 'data-kimochi-fill'
  function applyFill() {
    const root = popupHost(win, descriptor)?.shadowRoot
    if (!root) return
    let style = root.querySelector(`style[${FILL_ATTRIBUTE}]`)
    const css = fillCss(engine, fill)
    if (!css) return void style?.remove()
    if (!style) {
      style = win.document.createElement('style')
      style.setAttribute(FILL_ATTRIBUTE, '')
      root.append(style)
    }
    if (style.textContent !== css) style.textContent = css
  }
  /**
   * The room the pop-up may take (`size`, as {@link sizeCss}) and how opaque it is drawn
   * (`opacity`, as {@link opacityCss}), kept in the host's shadow root like the fill: the host is
   * made lazily and 10ten may make it again. The size not while a fill is in force, which sizes the
   * pop-up itself.
   */
  let size = null
  let opacity = 100
  let sizeWatch = null
  let sizeRoot = null
  const SIZE_ATTRIBUTE = 'data-kimochi-size'
  function applySize() {
    const root = popupHost(win, descriptor)?.shadowRoot
    if (!root) return
    if (root !== sizeRoot && sizeWatch) {
      // 10ten may empty its shadow root to redraw: watch this one too.
      sizeRoot = root
      sizeWatch.observe(root, { childList: true })
    }
    let style = root.querySelector(`style[${SIZE_ATTRIBUTE}]`)
    const css = [fill ? '' : sizeCss(engine, size), opacityCss(opacity)].filter(Boolean).join('\n')
    if (!css) return void style?.remove()
    if (!style) {
      style = win.document.createElement('style')
      style.setAttribute(SIZE_ATTRIBUTE, '')
    }
    // Last, after the engine's own stylesheet.
    if (root.lastElementChild !== style) root.append(style)
    if (style.textContent !== css) style.textContent = css
  }
  function setSize(next) {
    size = next ? { width: next.width, height: next.height } : null
    watchStyle()
  }
  function setOpacity(next) {
    opacity = next
    watchStyle()
  }
  function watchStyle() {
    const wanted = Boolean(size) || opacity < 100
    if (wanted && !sizeWatch && typeof win.MutationObserver === 'function') {
      sizeWatch = new win.MutationObserver(() => applySize())
      sizeWatch.observe(win.document.documentElement, { childList: true })
      if (win.document.body) sizeWatch.observe(win.document.body, { childList: true })
    } else if (!wanted && sizeWatch) {
      sizeWatch.disconnect()
      sizeWatch = null
      sizeRoot = null
    }
    applySize()
  }

  function watchFill(on) {
    if (on && !fillWatch && typeof win.MutationObserver === 'function') {
      fillWatch = new win.MutationObserver(() => applyFill())
      fillWatch.observe(win.document.documentElement, { childList: true })
      if (win.document.body) fillWatch.observe(win.document.body, { childList: true })
    } else if (!on && fillWatch) {
      fillWatch.disconnect()
      fillWatch = null
    }
  }

  const waitForPopup = (ms) =>
    new Promise((resolve) => {
      const started = Date.now()
      const tick = () => {
        if (visible()) return resolve(true)
        if (Date.now() - started >= ms) return resolve(false)
        setTimeout(tick, 50)
      }
      tick()
    })

  /**
   * `scanTextAtSelection`, re-sent after a scroll. Any scroll in the document while the lookup is
   * in flight cancels it (content.js `onScroll` → `cancelCandidateScan`, a capture listener, so an
   * element scrolling counts: the Log's transcript following a new line, the harness's log pane),
   * which would otherwise leave the popup to the 1.5 s fallback below.
   */
  /**
   * Hachidori's own pointer lookup: its activation key (Shift, its default) pressed, then the
   * pointer moved onto the word's first character. In its default `activationSticky` mode the
   * pop-up stays after the key is let go. Resolves whether a pop-up showed.
   */
  async function hoverLookup(range, x, y, current) {
    const start = range.startContainer
    const element = (start?.nodeType === 1 ? start : start?.parentElement) ?? win.document.body
    const key = (type) => {
      const init = {
        key: 'Shift',
        code: 'ShiftLeft',
        shiftKey: type === 'keydown',
        bubbles: true,
        cancelable: true,
        composed: true
      }
      win.dispatchEvent(new win.KeyboardEvent(type, init))
    }
    // The last word's pop-up would answer for this one: close it, so what shows next is this
    // word's (the hover's lookup is asynchronous; its pop-up replaces nothing in time).
    if (visible()) {
      await command('close')
      for (const started = Date.now(); visible() && Date.now() - started < 300;) {
        await new Promise((resolve) => setTimeout(resolve, 10))
      }
      if (!current()) return false
    }
    key('keydown')
    try {
      withTextShown(win, element, () => {
        const target = win.document.elementFromPoint(x, y) ?? element
        for (const type of ['pointermove', 'mousemove']) {
          const init = {
            clientX: x,
            clientY: y,
            shiftKey: true,
            buttons: 0,
            bubbles: true,
            cancelable: true,
            composed: true,
            view: win
          }
          target.dispatchEvent(
            type === 'pointermove' && typeof win.PointerEvent === 'function'
              ? new win.PointerEvent(type, { ...init, pointerType: 'mouse' })
              : new win.MouseEvent(type, init)
          )
        }
      })
      for (const started = Date.now(); Date.now() - started < HOVER_WAIT_MS;) {
        if (visible()) return true
        if (!current()) return false
        await new Promise((resolve) => setTimeout(resolve, 20))
      }
      return visible()
    } finally {
      key('keyup')
    }
  }

  async function scanSelection(current) {
    let scrolled = false
    const onScroll = () => (scrolled = true)
    win.addEventListener('scroll', onScroll, true)
    try {
      await command('scanTextAtSelection')
      const started = Date.now()
      let retries = 3
      while (Date.now() - started < 1500) {
        if (visible()) return true
        if (!current()) return false
        if (scrolled && retries > 0) {
          scrolled = false
          retries -= 1
          await command('scanTextAtSelection')
        }
        await new Promise((resolve) => setTimeout(resolve, 25))
      }
      return visible()
    } finally {
      win.removeEventListener('scroll', onScroll, true)
    }
  }

  return {
    visible,
    /**
     * Put the top-level pop-up over `rect` (this document's CSS pixels) from now on, or with null
     * give it back to the engine's own placing. That waits until the pop-up it filled has closed
     * (up to a second), so a dismissal does not jump it to the word on its way out.
     */
    /** Keep the pop-up within `{width, height}` (CSS pixels), or with null leave it to the engine. */
    size: setSize,
    /** Draw the whole pop-up at `percent`, as {@link opacityCss}. */
    opacity: setOpacity,
    place(rect) {
      const clear = ++fillClear
      if (rect) {
        fill = { x: rect.x, y: rect.y, width: rect.width, height: rect.height }
        watchFill(true)
        applyFill()
        applySize()
        return
      }
      if (!fill) return
      const started = Date.now()
      const release = () => {
        if (clear !== fillClear) return
        if (visible() && Date.now() - started < 1000) return void setTimeout(release, 50)
        fill = null
        watchFill(false)
        applyFill()
        applySize()
      }
      release()
    },
    /** Whether the controller can focus the popup's buttons (10ten has none). */
    focusable: Boolean(focus),
    /**
     * The text the open popup's lookup matched, as the engine marks it on the page
     * (`descriptor.matchHighlights`, else the selection when `matchSelection`): the start of its
     * first range and the end of its last. Null while nothing is marked.
     */
    matched() {
      if (!visible()) return null
      if (fushi) return fushi.matched()
      for (const name of descriptor.matchHighlights ?? []) {
        const ranges = [...(win.CSS?.highlights?.get(name) ?? [])]
        if (!ranges.length) continue
        const first = ranges[0]
        const last = ranges[ranges.length - 1]
        return {
          startContainer: first.startContainer,
          startOffset: first.startOffset,
          endContainer: last.endContainer,
          endOffset: last.endOffset
        }
      }
      if (!descriptor.matchSelection) return null
      const selection = win.getSelection()
      if (!selection || selection.isCollapsed || selection.rangeCount !== 1) return null
      const range = selection.getRangeAt(0)
      return {
        startContainer: range.startContainer,
        startOffset: range.startOffset,
        endContainer: range.endContainer,
        endOffset: range.endOffset
      }
    },
    /**
     * Hachidori: select the range and send `scanTextAtSelection` (content.js `runKeybindAction`:
     * it needs a single non-collapsed selection and `hoverEnabled`); if no popup follows, the
     * reader's own `scanSelectedText` (exposed through `HDReaderReady`), then a synthetic
     * `mousemove`. 10ten: a `pointermove` carrying `fromPuck`, which is how its puck asks for a
     * lookup (content.ts `onInterFrameMessage`): it skips the hold-to-show keys and the
     * "moving too fast" filter (`isEnRouteToPopup`).
     */
    /**
     * Hachidori: `text` split into the words a lookup there would match, as its engine's
     * `hd_segment` spans (`{start, length, functionWord}` in UTF-16 units), the same split its
     * own word highlighter uses. Null for 10ten, which has no such call, or on any failure.
     */
    segment(text) {
      const runtime = win.chrome?.runtime
      if (engine !== 'hachidori' || typeof runtime?.sendMessage !== 'function' || !text) return Promise.resolve(null)
      return new Promise((resolve) => {
        const timer = setTimeout(() => resolve(null), SEGMENT_TIMEOUT_MS)
        const request = {
          type: 'hd_segment',
          target: 'hoshidicts-offscreen',
          requestId: `kimochi-segment-${++segments}`,
          chunks: [{ id: 0, text }],
          scanLength: SEGMENT_SCAN_LENGTH,
          options: {}
        }
        try {
          runtime.sendMessage(request, (reply) => {
            clearTimeout(timer)
            const spans = reply?.ok === true ? reply.segments?.[0]?.spans : null
            resolve(Array.isArray(spans) ? spans : null)
          })
        } catch {
          clearTimeout(timer)
          resolve(null)
        }
      })
    },
    /**
     * Read along's lookup: the text from `range` on, as the engine itself looks text up, its
     * pop-up beside the word (or over the rectangle `place` set). No pointer events, key presses
     * or selection: Hachidori through its own lookup at a text position (host/ext/patches.json
     * `hachidori-lookup-at`), 10ten through the message its iframes send the top frame for a
     * pop-up (`lookup`). Resolves `{shown, length}`: whether a pop-up shows for it, and how many
     * characters the engine matched (0: nothing, null: not known), or null when this engine
     * cannot (the patch missing), for the caller to fall back to `lookupRange`.
     */
    async lookupText({ range, text }) {
      const lookup = ++lookups
      const current = () => lookup === lookups
      const watch = (match) => {
        let remove = () => {}
        let sent = false
        const answered = new Promise((resolve) => {
          const timer = setTimeout(() => finish(null), LOOKUP_WAIT_MS)
          const finish = (value) => {
            clearTimeout(timer)
            remove()
            resolve(value)
          }
          remove = context.onReply((event) => {
            if (!match(event.message, event)) return
            if (event.phase === 'sent') sent = true
            else finish(event)
          })
        })
        return { answered, sent: () => sent, cancel: () => remove() }
      }
      const drawn = async () => {
        for (const started = Date.now(); Date.now() - started < DRAW_WAIT_MS;) {
          if (visible() || !current()) break
          await new Promise((resolve) => setTimeout(resolve, 20))
        }
        return visible()
      }
      const lost = { shown: false, length: null }

      if (fushi) {
        const reply = watch((message) => message?.type === 'lookup' && message.clientSentEpochMs !== undefined)
        if (!fushi.lookUp(range, text)) {
          reply.cancel()
          if (visible()) fushi.close()
          return { shown: false, length: 0 }
        }
        const answer = await reply.answered
        if (!current()) return lost
        if (!answer) return { shown: visible(), length: null }
        if (answer.error || !answer.reply?.ok) {
          // The last word's pop-up must not stay up as though it were this one's.
          if (visible()) fushi.close()
          return lost
        }
        const length = answer.reply.data?.result?.bestLength || null
        if (!fushi.found(answer.reply)) {
          if (visible()) fushi.close()
          return { shown: false, length: 0 }
        }
        return { shown: await drawn(), length }
      }

      if (engine === 'hachidori') {
        const reader = await Promise.race([
          win.HDReaderReady,
          new Promise((resolve) => setTimeout(resolve, 500))
        ]).catch(() => null)
        if (typeof reader?.kimochiLookupAt !== 'function') {
          report({ check: 'ext-host-lookup-text-unavailable', engine })
          return null
        }
        const start = textStart(range)
        if (!start || !current()) return lost
        const holder = start.node.parentElement ?? win.document.body
        /**
         * One lookup at the text position, and its answer. Its own answer, by its request id: the
         * first request Hachidori sends once `kimochiLookupAt` is called (its `sendMessage` goes
         * out a microtask later). The answer to a word stepped past a moment ago can still be on
         * its way, and read as this word's (another word's length, or a miss). `dropped`: the
         * answer found entries but Hachidori had given the lookup up meanwhile, and will not
         * draw it (a window blur cancels a lookup in flight, content.js `onWindowBlur`).
         */
        const ask = async () => {
          let asking = false
          let requestId = null
          let dropped = false
          const reply = watch((message, event) => {
            if (message?.type !== 'hd_lookup') return false
            if (event.phase === 'sent') {
              if (asking) {
                asking = false
                requestId = message.requestId
              }
              return false
            }
            if (requestId === null || message.requestId !== requestId) return false
            // The last word's entries go now, as Hachidori is about to draw this one's in the
            // same task (this listener runs before its own reply callback), so nothing shows
            // empty; otherwise it restyles and lays them out once more first, the most of a
            // step's time on a Steam Deck. Only while Hachidori will still draw this answer:
            // emptied for one it dropped, the pop-up would stay up blank.
            const found = Array.isArray(event.reply?.results) && event.reply.results.some((result) => result?.term)
            if (found && current()) dropped = reader.kimochiClear?.() === false
            return true
          })
          // Hachidori skips text it cannot see, and the overlay holds its text at opacity 0 while
          // the controller reads; the candidate is resolved before this returns.
          asking = true
          const asked = withTextShown(win, holder, () => reader.kimochiLookupAt(start.node, start.offset))
          if (!asked) {
            asking = false
            reply.cancel()
            return { asked, answer: null, dropped }
          }
          return { asked, answer: await reply.answered, dropped }
        }
        let attempt = await ask()
        for (let retries = 0; attempt.dropped && retries < LOOKUP_RETRIES && current(); retries++) {
          report({ check: 'ext-host-lookup-retried', engine })
          attempt = await ask()
        }
        const { asked, answer } = attempt
        if (!asked) {
          // Nothing there Hachidori would look up (not Japanese, with its default "only Japanese"):
          // the last word's pop-up must not stay up as though it were this one's.
          if (visible()) await command('close')
          return { shown: false, length: 0 }
        }
        if (!current()) return lost
        if (!answer) return { shown: visible(), length: null }
        if (answer.error) return lost
        const results = (Array.isArray(answer.reply?.results) ? answer.reply.results : []).filter(
          (result) => result?.term
        )
        if (!results.length) {
          // A notice when no dictionary is loaded, which stays; otherwise Hachidori hides a miss a
          // moment later, and the last word's pop-up is closed now rather than then.
          if (answer.reply?.dictionaryCount === 0) return { shown: visible(), length: 0 }
          if (visible()) await command('close')
          return { shown: false, length: 0 }
        }
        const matched = results[0].matched || results[0].term.expression || ''
        if (attempt.dropped) return { shown: false, length: matched.length || null }
        return { shown: await drawn(), length: matched.length || null }
      }

      if (engine === 'tenten') {
        const { frame, origin } = tentenFrame(win)
        const point = lookupPoint(range)
        const textBoxSizes = {}
        for (const size of [1, 4, 8, 12, 16]) {
          const box = prefixBox(range, size)
          textBoxSizes[size] = {
            left: box.left - origin.x,
            top: box.top - origin.y,
            width: box.width,
            height: box.height
          }
        }
        const start = range.startContainer
        const element = (start?.nodeType === 1 ? start : start?.parentElement) ?? win.document.body
        const vertical = Boolean(win.getComputedStyle?.(element)?.writingMode?.startsWith('vertical'))
        // A pop-up the pointer opened leaves 10ten holding its text range, which a lookup by message
        // would highlight again; clearing first costs nothing while no pop-up shows.
        if (!visible()) context.deliverLocal({ type: 'clearResult', frame: 'top' }, backgroundSender())
        const words = watch((message) => message?.type === 'searchWords')
        const other = watch((message) => message?.type === 'searchOther')
        context.deliverLocal(
          {
            type: 'lookup',
            frame: 'top',
            dictMode: 'default',
            text,
            wordLookup: true,
            point: { x: point.x - origin.x, y: point.y - origin.y },
            targetProps: { textBoxSizes, contentType: 'text', isVerticalText: vertical },
            source: {
              frameId: TENTEN_FRAME_ID,
              currentSrc: frame.src || 'about:blank',
              dimensions: { width: 0, height: 0 }
            },
            sourceContext: null
          },
          backgroundSender()
        )
        await new Promise((resolve) => setTimeout(resolve, CACHED_LOOKUP_MS))
        if (!words.sent()) {
          // From 10ten's cache: it has already drawn (or cleared) the pop-up.
          words.cancel()
          other.cancel()
          return current() ? { shown: visible(), length: null } : lost
        }
        const answer = await words.answered
        if (!current() || !answer || answer.error || answer.reply === 'aborted') {
          other.cancel()
          return current() && !answer ? { shown: visible(), length: null } : lost
        }
        const found = answer.reply?.words
        if (found) {
          other.cancel()
          return { shown: await drawn(), length: found.matchLen ?? null }
        }
        // No word: 10ten still shows a name or the first character's kanji, when it has one.
        const rest = await other.answered
        if (!current()) return lost
        const names = rest?.reply?.names
        if (!rest?.reply || (!names && !rest.reply.kanji)) return { shown: false, length: 0 }
        return { shown: await drawn(), length: names?.matchLen ?? 1 }
      }
      return null
    },
    async lookupRange(range) {
      if (fushi) return Boolean((await this.lookupText({ range, text: null }))?.shown)
      const { x, y } = lookupPoint(range)
      const lookup = ++lookups
      const current = () => lookup === lookups
      if (engine === 'hachidori') {
        const started = Date.now()
        // First as a hover with the activation key held, the lookup Hachidori makes for a
        // pointer: the longest match from the word's first character, and no selection. A
        // selection was unreliable in WebKitGTK (cleared again a moment later on every other
        // lookup) and, with Hachidori's personal dictionary on, started its own exact lookup of
        // the whole 16 characters, which found nothing and hid the pop-up again.
        if (await hoverLookup(range, x, y, current)) return true
        if (!current()) return false
        const selection = win.getSelection()
        selection.removeAllRanges()
        selection.addRange(range)
        ownSelection = typeof range.cloneRange === 'function' ? range.cloneRange() : range
        if (await scanSelection(current)) return true
        if (!current()) return false
        try {
          const reader = await Promise.race([win.HDReaderReady, new Promise((resolve) => setTimeout(resolve, 500))])
          if (current() && reader?.scanSelectedText?.() && (await waitForPopup(1500))) return true
        } catch {
          // Fall through to the pointer.
        }
        if (!current()) return false
        const target = win.document.elementFromPoint(x, y) ?? win.document.body
        dispatchPointer(win, descriptor, target, x, y)
        report({
          check: 'ext-host-lookup-fallback',
          engine,
          via: descriptor.pointerEvents.join('+'),
          waitedMs: Date.now() - started
        })
        return true
      }
      const start = range.startContainer
      const target = (start.nodeType === 1 ? start : start.parentElement) ?? win.document.body
      withTextShown(win, target, () => dispatchPointer(win, descriptor, target, x, y, { fromPuck: true }))
      return true
    },
    /**
     * The controller in the popup: `scroll` points, `step` entries (10ten: dictionary tabs), and
     * `focus`, its buttons (see ui/popup-focus.js): 'enter', 'exit', 'refocus', a direction,
     * 'press' or 'audio'. Returns whether a `focus` request did anything.
     */
    popupControl({ scroll, step, focus: request } = {}) {
      if (typeof scroll === 'number' && scroll !== 0) {
        const element = scroller(win, descriptor)
        if (element) element.scrollBy({ top: scroll, behavior: 'auto' })
        else report({ check: 'ext-host-popup-control', engine, missing: 'scroller' })
      }
      if (step === 1 || step === -1) {
        if (engine === 'hachidori') void command(step === 1 ? 'nextEntry' : 'previousEntry')
        else if (fushi) fushi.step(step)
        // 10ten has no entry cursor; its step is the next or previous dictionary tab (words →
        // kanji → names). Without tabs, the `nextDictionary` keys (default Shift / Enter;
        // content.ts `handleKey`), which only go forwards.
        else if (!stepTenTenTab(win, descriptor, step)) keydown(win, 'Enter', 'Enter')
      }
      if (!request) return false
      if (!focus) return false
      if (request === 'enter') return focus.enter()
      if (request === 'exit') return (focus.exit(), true)
      if (request === 'refocus') return focus.refocus()
      if (request === 'press') return focus.press()
      if (request === 'audio') return focus.playAudio()
      if (request === 'available') return focus.available()
      return focus.move(request)
    },
    async dismiss() {
      if (fushi) {
        lookups += 1
        cancelLookups()
        fushi.close()
        return
      }
      if (engine === 'hachidori') {
        await command('close')
        // The selection lookupRange made outlives the popup, and Hachidori keeps treating it as
        // the live lookup: content.js `retainSelectedLookup` (called from `scanActivatedPointer`)
        // makes the next Shift+hover re-show the selected word instead of the one under the
        // pointer, and `onSelectionChange` looks it up again on the next selection event. Drop it
        // once the popup is closed (clearing it while the popup shows would close the popup,
        // `onSelectionChange` → `hide()`), and only if it is still the one this driver made.
        const selection = win.getSelection()
        if (ownSelection && selection?.rangeCount === 1 && sameRange(selection.getRangeAt(0), ownSelection))
          selection.removeAllRanges()
        ownSelection = null
      } else {
        // The message read along's lookups open it with; Escape for one the pointer opened.
        context.deliverLocal({ type: 'clearResult', frame: 'top' }, backgroundSender())
        if (visible()) keydown(win, 'Escape', 'Escape')
      }
      await new Promise((resolve) => setTimeout(resolve, 0))
      if (visible()) clickAway(win, descriptor)
    }
  }
}

/**
 * Fushi's reader, driven through the functions its content script defines on the page (content.js
 * `fushiSendLookup`, `fushiRemoveContainer`, vendor/selection.js, vendor/popup.js): the same ones
 * its own hover uses, so nothing has to be pointed at or typed.
 */
function createFushiDriver(win, { context, report }) {
  /** Where the lookup on screen started and how much of it matched. */
  let match = null
  let asked = null
  const found = (reply) => {
    const entries = reply?.data?.popupJson
    return typeof entries === 'string' && entries !== '[]' && entries !== ''
  }
  context.onReply(({ phase, message, reply }) => {
    // Lookups from inside a pop-up leave the word on the page as it was.
    if (message?.type !== 'lookup' || message.clientSentEpochMs === undefined) return
    if (phase === 'sent') {
      const selection = win.fushiSelection?.selection
      asked = selection?.startNode ? { node: selection.startNode, offset: selection.startOffset } : null
    } else if (reply?.ok) {
      const length = reply.data?.result?.bestLength
      match = asked && length > 0 ? { ...asked, length } : null
    }
  })
  return {
    found,
    entries: () =>
      win.document.querySelector('#fushi-popup-host')?.shadowRoot?.querySelector('#entries-container') ?? null,
    close() {
      match = null
      win.fushiRemoveContainer?.()
    },
    step: (step) => win.fushiFocusDictionaryEntryMove?.(step === 1 ? 'next' : 'prev'),
    matched() {
      if (!match?.node.isConnected) return null
      // `length` characters on from the start, over the text nodes the word runs through.
      const walker = win.document.createTreeWalker(win.document.body, 4)
      walker.currentNode = match.node
      let left = match.length
      let offset = match.offset
      for (let node = match.node; node; node = walker.nextNode(), offset = 0) {
        if (offset + left <= node.length)
          return {
            startContainer: match.node,
            startOffset: match.offset,
            endContainer: node,
            endOffset: offset + left
          }
        left -= node.length - offset
      }
      return null
    },
    /**
     * Look up the text from `range` on, `text` being the same characters when the caller knows
     * how far they run (a line drawn as several boxes, where Fushi's own scan stops at each).
     * False when there is nothing there to look up.
     */
    lookUp(range, text) {
      const start = textStart(range)
      const selection = win.fushiSelection
      if (!start || typeof selection?.selectFromPosition !== 'function' || typeof win.fushiSendLookup !== 'function') {
        if (start) report({ check: 'ext-host-lookup-text-unavailable', engine: 'fushi' })
        return false
      }
      const point = lookupPoint(range)
      const scanned = selection.selectFromPosition(start.node, start.offset, FUSHI_SCAN_LENGTH, point.x, point.y)
      if (!scanned?.trim()) return false
      const longer = typeof text === 'string' && text.startsWith(scanned) ? text.slice(0, FUSHI_SCAN_LENGTH) : scanned
      const { left, top, width, height } = prefixBox(range, 1)
      const anchor = { x: left, y: top, left, top, width, height, right: left + width, bottom: top + height }
      const ruby = win.fushiSelectionRuby?.(longer) ?? null
      win.fushiSendLookup(longer, anchor, null, false, start, false, ruby)
      return true
    }
  }
}
