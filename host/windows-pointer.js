/* eslint @typescript-eslint/explicit-function-return-type: "off" */
// The Windows hook consumed these buttons before the foreground game saw them.
// Deliver them to the actual DOM target, including Yomitan's same-origin frames.
//
// A replayed press is a synthetic event, and a synthetic mousedown has no default action: it
// cannot start a text selection. So a drag over a dictionary pop-up selected nothing (#373), and
// Anki's {popup-selection-text} stayed empty. The selection is made here instead: the window
// still gets the real mouse moves while the hook holds the button (only presses are consumed;
// the window is hit-testable over its regions), with `buttons` 0, so they are followed from the
// replayed press until its release. A press on a scrollbar has no default action either
// (scrollbar-press.js); the hook sends the moves of a held left press too (`move`), because a thumb
// is dragged past the window's edge, where the page gets no moves of its own.
import { pressScrollbar, scrollbarAt } from './scrollbar-press.js'

/** Moves shorter than this (CSS px) leave a press a click. */
export const DRAG_THRESHOLD = 4
const DOUBLE_CLICK_MS = 500

// A press on these clicks; it never starts or clears a selection, as natively a press on a
// button keeps the selection that, for example, Anki's mine button reads. A link without an
// `href` is text natively (Yomitan's headword kanji): a drag selects it, a press still clicks it.
const INTERACTIVE =
  'a[href], button, input, textarea, select, option, label, summary, [contenteditable=""], [contenteditable="true"], [role="button"], [role="link"], .action-button'

function onText(target, view) {
  if (!target || target.nodeType !== 1 || target.closest?.(INTERACTIVE)) return false
  try {
    return view.getComputedStyle?.(target).userSelect !== 'none'
  } catch {
    return true
  }
}

// `roots`: the open shadow roots over the point (Hachidori's and 10ten's pop-ups), which a caret
// lookup otherwise stops at the host of.
function caretAt(doc, x, y, roots = []) {
  const position = doc.caretPositionFromPoint?.(x, y, roots.length ? { shadowRoots: roots } : undefined)
  if (position?.offsetNode) return { node: position.offsetNode, offset: position.offset }
  const range = doc.caretRangeFromPoint?.(x, y)
  if (range?.startContainer) return { node: range.startContainer, offset: range.startOffset }
  return null
}

// The outermost `user-select: all` element around a node: natively a press anywhere in it selects
// all of it. A dictionary's custom CSS sets it, for example so a click on a tag selects its text
// for an Anki handlebar (#530).
function selectedWhole(node, view) {
  let whole = null
  try {
    let element = node?.nodeType === 1 ? node : node?.parentElement
    while (element && view.getComputedStyle(element).userSelect === 'all') {
      whole = element
      element = element.parentElement
    }
  } catch {
    // No styles to read: ordinary text.
  }
  return whole
}

export async function installWindowsPointer(win = window, getPopups = () => []) {
  if (win.__windowsPointerInstalled) return
  win.__windowsPointerInstalled = true
  const pressed = new Map()
  // The left press being followed for a selection, and the last click on text (double-click).
  let gesture = null
  let lastClick = null
  // The left press held on a scrollbar, with its document's offset from `win`.
  let scrolling = null

  // Resolve a window point to the innermost element under it, through closed shadow roots and
  // same-origin frames. `docs` is every document passed through, with its offset from `win`;
  // `roots` the open shadow roots passed through in the last of them.
  const resolve = (px, py) => {
    let doc = win.document
    let x = px
    let y = py
    let target = doc.elementFromPoint(x, y)
    const docs = [{ doc, left: 0, top: 0 }]
    let roots = []
    // Yomitan puts its frames in closed shadow roots. Use the popup objects,
    // just as hit-region publication does, rather than clicking the empty host.
    const frames = []
    for (const root of getPopups()) {
      for (let popup = root; popup?.isVisibleSync(); popup = popup.child) {
        if (popup._frame) frames.push(popup._frame)
      }
    }
    for (const frame of frames.reverse()) {
      const r = frame.getBoundingClientRect()
      if (x >= r.left && x < r.right && y >= r.top && y < r.bottom) {
        target = frame
        break
      }
    }
    while (target) {
      if (target.shadowRoot) {
        const inner = target.shadowRoot.elementFromPoint(x, y)
        if (inner && inner !== target) {
          roots.push(target.shadowRoot)
          target = inner
          continue
        }
      }
      if (target.tagName !== 'IFRAME') break
      let inner
      try {
        inner = target.contentDocument
      } catch {
        break
      }
      if (!inner) break
      const bounds = target.getBoundingClientRect()
      x -= bounds.left + target.clientLeft
      y -= bounds.top + target.clientTop
      doc = inner
      roots = []
      docs.push({ doc, left: px - x, top: py - y })
      target = doc.elementFromPoint(x, y)
    }
    return { target, doc, x, y, docs, roots }
  }

  // Extend the followed selection to a point in the pressed document's coordinates.
  const extend = (x, y) => {
    const g = gesture
    if (!g?.anchor) return
    if (!g.selecting) {
      if (Math.hypot(x - g.x, y - g.y) < DRAG_THRESHOLD) return
      g.selecting = true
    }
    const focus = caretAt(g.doc, x, y, g.roots)
    if (!focus) return
    try {
      g.doc.getSelection()?.setBaseAndExtent(g.anchor.node, g.anchor.offset, focus.node, focus.offset)
    } catch {
      // A node that left the document between moves: keep the last selection.
    }
  }

  const endGesture = () => {
    for (const stop of gesture?.listeners ?? []) stop()
    gesture = null
  }

  // Real moves arrive in whichever document is under the pointer: the pressed frame, or one it
  // sits in once the pointer leaves it. Each is converted to the pressed document's coordinates.
  const follow = (docs, own) =>
    docs.map(({ doc, left, top }) => {
      const view = doc.defaultView
      const onMove = (event) => {
        extend(event.clientX + left - own.left, event.clientY + top - own.top)
      }
      view?.addEventListener?.('mousemove', onMove, true)
      return () => view?.removeEventListener?.('mousemove', onMove, true)
    })

  // A double-click on text selects the word under it, as natively.
  const selectWord = (doc, x, y, roots) => {
    const caret = caretAt(doc, x, y, roots)
    const selection = doc.getSelection?.()
    if (!caret || !selection?.modify) return
    try {
      selection.collapse(caret.node, caret.offset)
      selection.modify('move', 'backward', 'word')
      selection.modify('extend', 'forward', 'word')
    } catch {
      // Nothing selectable there.
    }
  }

  // A global Tauri listener also receives emit_to events for other windows.
  // Replaying popup-local coordinates in the Log clears its source selection
  // and hides the popup before its release can arrive.
  const label = win.__TAURI__.window.getCurrentWindow().label
  await win.__TAURI__.event.listen(
    'windows-pointer-button',
    ({ payload }) => {
      if (payload.move) {
        scrolling?.press.move(payload.x - scrolling.left, payload.y - scrolling.top)
        return
      }
      const first = pressed.get(payload.button)
      let { target, doc, x, y, docs, roots } = resolve(payload.x, payload.y)
      const releasedOn = target
      const { button, down } = payload
      if (!down) pressed.delete(button)
      // The release carries the selection to where it happened, in the pressed document's
      // coordinates, even when the pointer has left that frame.
      const drag = !down && button === 0 ? gesture : null
      if (drag) {
        extend(payload.x - drag.left, payload.y - drag.top)
        endGesture()
      }
      const scrolled = button === 0 ? scrolling : null
      if (scrolled) {
        if (!down) scrolled.press.move(payload.x - scrolled.left, payload.y - scrolled.top)
        scrolled.press.end()
        scrolling = null
        win.__windowsScrollbarHeld = false
      }
      if (!target && first) target = first
      if (!target) return
      const view = target.ownerDocument?.defaultView ?? doc.defaultView
      const init = {
        bubbles: true,
        cancelable: true,
        clientX: x,
        clientY: y,
        button,
        buttons: down ? (button === 0 ? 1 : 2) : 0,
        pointerType: 'mouse',
        isPrimary: true,
        pointerId: 1
      }
      target.dispatchEvent(new view.PointerEvent(down ? 'pointerdown' : 'pointerup', init))
      const mouse = new view.MouseEvent(down ? 'mousedown' : 'mouseup', init)
      target.dispatchEvent(mouse)
      if (down) {
        pressed.set(button, target)
        if (button !== 0) return
        endGesture()
        const own = docs.find((d) => d.doc === doc) ?? docs[0]
        const bar = mouse.defaultPrevented ? null : scrollbarAt(target, x, y)
        if (bar) {
          scrolling = { press: pressScrollbar(bar, x, y), left: own.left, top: own.top }
          // The page hears no moves meanwhile, as in a browser (ui/overlay.js).
          win.__windowsScrollbarHeld = true
          return
        }
        // A press on text that its page did not claim starts a selection there and, until the
        // pointer moves, collapses the one there was, as a native press would. In a
        // `user-select: all` element it selects all of it, and a drag from there starts at the
        // element's start.
        if (!onText(target, view) || mouse.defaultPrevented) return
        const whole = selectedWhole(target, view)
        const anchor = whole ? { node: whole, offset: 0 } : caretAt(doc, x, y, roots)
        const selection = doc.getSelection?.()
        if (whole) selection?.selectAllChildren?.(whole)
        else if (anchor) selection?.collapse?.(anchor.node, anchor.offset)
        else selection?.removeAllRanges?.()
        gesture = { doc, roots, x, y, left: own.left, top: own.top, anchor, selecting: false, listeners: [] }
        gesture.listeners = follow(docs, gesture)
        return
      }
      // A drag selected text, or a scrollbar was pressed: not a click on what it started or ended on.
      if (drag?.selecting || scrolled) {
        lastClick = null
        return
      }
      if (!releasedOn || !(first === releasedOn || first?.contains(releasedOn) || releasedOn.contains(first))) return
      target.dispatchEvent(new view.MouseEvent(button === 0 ? 'click' : 'contextmenu', init))
      if (button !== 0) return
      if (drag?.doc !== doc) {
        lastClick = null
        return
      }
      // Already selected whole by the press: a double-click keeps it.
      if (selectedWhole(target, view)) {
        lastClick = null
        return
      }
      // A second click on text in place selects the word under it, as a native double-click.
      const now = Date.now()
      const again =
        lastClick?.doc === doc &&
        now - lastClick.at < DOUBLE_CLICK_MS &&
        Math.hypot(x - lastClick.x, y - lastClick.y) < DRAG_THRESHOLD
      if (again) selectWord(doc, x, y, roots)
      lastClick = again ? null : { doc, x, y, at: now }
    },
    { target: { kind: 'Window', label } }
  )
}
