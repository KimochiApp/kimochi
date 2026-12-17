/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Linux runtime bridge. */
import { gnomeWordCells, packGnomeWords } from './gnome-word-cells.js'
import { measureFor } from './render.js'
import { mapAnnotations } from './geometry.js'
import { visibleAnnotations } from './annotations.js'
import { languageOf } from './languages.js'

/**
 * GNOME places the original annotation WebView; the shared renderer owns its UI. `ownContent` names
 * the source the WebView has something of its own to show over with no OCR text (the Text Hooker's
 * card), or null: the Shell then keeps it up over that window without words.
 */
export async function installGnomeOverlay(
  native,
  state,
  enabled,
  log,
  { renderer, setting, settleMs = 250, ownContent = () => null }
) {
  if (window.__KIMOCHI_PLATFORM__?.os !== 'linux') return null
  const gnomeRequest = (operation, payload = null) =>
    window.__TAURI__.core.invoke('gnome_overlay', { operation, payload })
  let busy = false
  let lastError = null
  let shared = false
  let placement = null
  let placementSignature = null
  /** The surface's own pop-up as last told to the Shell (`popup`). */
  let popupSignature = null
  /** The source the surface was last opened over: its pointer and placement reports are this one's. */
  let surfaceSource = null
  // While the source window is being dragged, the Shell's samples move its text every 20 ms, a
  // jump at a time. The text fades out where it was instead, and back in at the window's new place
  // once the button is up and the window has been still for `settleMs`: a drag that pauses, or
  // whose samples stall for a moment, is still a drag.
  let moving = null
  let held = false
  let movedAt = 0
  const settle = () => {
    clearTimeout(moving)
    moving = setTimeout(() => {
      // A button that never reports going up (the Shell went quiet) holds the text for 3 s at most.
      if (held && performance.now() - movedAt < 3000) {
        settle()
        return
      }
      moving = null
      render()
      void update()
    }, settleMs)
  }
  const render = () => {
    if (!shared || !placement?.visible) {
      renderer.clear()
      return
    }
    if (moving) return
    // Where the WebView is, for the card too when there is no OCR text to draw.
    state.origin = placement.origin
    if (!enabled() || !state.geometry) {
      renderer.clear()
      return
    }
    renderer.render({
      annotations: state.annotations,
      info: state.info,
      origin: placement.origin,
      bounds: placement.bounds,
      grouping: setting('textOverlayGrouping'),
      opacity: setting('overlayOpacity'),
      scanning: state.scanning
    })
  }
  const closeSurface = async () => {
    clearTimeout(moving)
    moving = null
    renderer.clear()
    placement = null
    placementSignature = null
    popupSignature = null
    if (shared) {
      shared = false
      await gnomeRequest('surface', { operation: 'close' })
    }
  }
  const pointer = (payload) => {
    if (!shared || payload.sourceId !== surfaceSource || !payload.origin || !payload.bounds) return
    const wasHeld = held
    held = Boolean(payload.down)
    const next = { origin: payload.origin, bounds: payload.bounds, visible: payload.visible }
    const signature = JSON.stringify(next)
    if (signature !== placementSignature) {
      const moved =
        placement?.visible &&
        next.visible &&
        placement.bounds &&
        ['x', 'y', 'width', 'height'].some((k) => placement.bounds[k] !== next.bounds[k])
      placement = next
      placementSignature = signature
      if (moved) {
        if (!moving) renderer.clear({ fade: true })
        movedAt = performance.now()
        settle()
        return
      }
      render()
    } else if (moving && wasHeld && !held) settle()
  }
  const update = async () => {
    // Not while the window moves: the bounds read here are stale by the time `present` checks
    // them. Its text is published again where it stops (`settle`).
    if (busy || moving) return
    busy = true
    try {
      const status = await gnomeRequest('status')
      if (!status.available) {
        renderer.clear()
        shared = false
        return
      }
      // OCR text to draw, and whether the WebView is wanted at all: for its text, or for its own
      // (the source its own content, the Text Hooker's card, stands over).
      const text = enabled() && Boolean(state.geometry)
      const own = ownContent()
      // With nothing read (Auto align and OCR other text both off, so OCR never runs, or a reading
      // cleared), the card still needs the surface: it stands on the Shell's own bounds of the
      // window, not on a reading's, which may be gone or stale.
      const ownTracked = !text && own && status.tracked?.sourceId === own ? status.tracked : null
      const info = ownTracked?.bounds
        ? {
            source_id: own,
            full_width: ownTracked.bounds.width,
            full_height: ownTracked.bounds.height,
            source_bounds: ownTracked.bounds,
            crop_pixels: [0, 0]
          }
        : state.info
      const screen = /^(portal|wayland):display:/.test(info?.source_id ?? '')
      const tracked = !screen && status.tracked?.sourceId === info?.source_id ? status.tracked : null
      const monitor = screen ? (status.monitors?.length === 1 ? status.monitors[0] : null) : tracked?.bounds
      if (
        !(text || own) ||
        (!text && own !== info?.source_id) ||
        !info?.full_width ||
        !info?.full_height ||
        !monitor ||
        (!screen &&
          ((!tracked?.visible && !tracked?.covered) ||
            !info.source_bounds ||
            Math.abs(info.source_bounds.width - monitor.width) >= 2 ||
            Math.abs(info.source_bounds.height - monitor.height) >= 2))
      ) {
        await closeSurface()
        await gnomeRequest('clear')
        return
      }
      const sx = monitor.width / info.full_width
      const sy = monitor.height / info.full_height
      const [cx, cy] = info.crop_pixels ?? [0, 0]
      // A language that spaces its words gets a cell per word, not per character.
      const spaced = languageOf(setting('language')).spaces
      // Measured in the language's own fonts and way (render.js `measureFor`).
      const measure = measureFor('default', setting('language'))
      const words = (text ? state.annotations : [])
        .filter((a) => a.granularity !== 'aggregate' && a.description && a.boundingPoly?.vertices?.length)
        .slice(0, 500)
        .flatMap((a) => {
          const xs = a.boundingPoly.vertices.map((p) => p.x)
          const ys = a.boundingPoly.vertices.map((p) => p.y)
          const x = monitor.x + (cx + Math.min(...xs)) * sx
          const y = monitor.y + (cy + Math.min(...ys)) * sy
          const width = (Math.max(...xs) - Math.min(...xs)) * sx
          const height = (Math.max(...ys) - Math.min(...ys)) * sy
          return width > 0 && height > 0
            ? gnomeWordCells(
                a.description,
                { x, y, width, height },
                a.orientation === 'vertical' || a.isVertical === true,
                measure,
                spaced
              )
            : []
        })
        .slice(0, 500)
      const textRects = mapAnnotations(
        info,
        text ? visibleAnnotations(state.annotations, setting('textOverlayGrouping')) : [],
        { x: 0, y: 0 },
        monitor
      )
        .slice(0, 2000)
        .map(({ x, y, width, height }) =>
          Object.fromEntries(Object.entries({ x, y, width, height }).map(([k, v]) => [k, Math.round(v * 1000) / 1000]))
        )
      await gnomeRequest('present', {
        sourceKind: screen ? 'screen' : 'window',
        sourceId: info.source_id,
        referenceBounds: screen ? undefined : monitor,
        frameId: state.appliedScanId,
        textRects,
        ...(status.sharedOverlay
          ? packGnomeWords(words, Math.max(64, 220000 - JSON.stringify(textRects).length))
          : { words })
      })
      if (status.sharedOverlay) {
        const result = await gnomeRequest('surface', {
          operation: 'open',
          sourceKind: screen ? 'screen' : 'window',
          sourceId: info.source_id,
          content: Boolean(own)
        })
        shared = true
        surfaceSource = info.source_id
        placement = { origin: result.rect, bounds: monitor, visible: result.visible !== false }
        placementSignature = null
        // A surface the Shell made anew holds no pop-up: tell it again at the next `popup`.
        popupSignature = null
        render()
      }
      lastError = null
    } catch (error) {
      const message = String(error)
      // The window moved between reading its bounds and presenting them: a drag starting. Closing
      // the surface for that blinked all of it off and on; the next tick presents again.
      if (moving || /current bounds/.test(message)) return
      renderer.clear()
      await closeSurface().catch(() => {})
      if (message !== lastError) log({ check: 'gnome-overlay-error', error: message })
      lastError = message
    } finally {
      busy = false
    }
  }
  // The full vendor Popup/Display runs in the dedicated native popup host. This
  // bridge publishes annotations only; it never flattens dictionary entries.
  setInterval(() => void update(), 1000)
  const pause = async () => {
    // Finish any in-flight publication before clearing its reactive word targets.
    while (busy) await new Promise((resolve) => setTimeout(resolve, 20))
    busy = true
    try {
      await closeSurface()
      if ((await gnomeRequest('status')).available) await gnomeRequest('clear')
    } finally {
      busy = false
    }
  }
  /**
   * Where the pop-up drawn in this WebView is (Hachidori's, 10ten's), with what goes with it, in
   * desktop points; empty once it closes. The Shell closes it on any press outside these
   * (`Dismiss`, `gnome-popup-dismiss`), wherever the press lands. Sent only when it changes.
   */
  const popup = (rects) => {
    if (!shared) return
    const signature = JSON.stringify(rects)
    if (signature === popupSignature) return
    popupSignature = signature
    gnomeRequest('surface', { operation: 'popup', rects }).catch(() => {
      popupSignature = null
    })
  }
  const flush = async () => {
    while (busy) await new Promise((resolve) => setTimeout(resolve, 20))
    await update()
  }
  return {
    update,
    pause,
    flush,
    pointer,
    popup,
    get shared() {
      return shared
    }
  }
}
