/**
 * Kimochi's own pop-ups (a Notebook card, the Yomitan API's dictionary) inside the page that asked
 * for them, in Steam Deck Gaming Mode.
 *
 * Everywhere else each is a window (`reader-popup*`). Gamescope draws the app in front, one overlay
 * and nothing else, so there such a window opened and was never on screen, over the game or over
 * the Log (#513). Instead native sends the page `popover:frame` (src-tauri/src/reader/popover.rs)
 * and the same pop-up page opens here in a frame: where native placed it, and handed the events its
 * window would have had.
 *
 * Coordinates are the page's own CSS pixels. Plain DOM with no imports: the overlay loads `ui/`
 * modules as they are, without a bundler.
 */

/** What native sends: a step of the pop-up at `level`, for the page of the window `host`. */
export interface PopupFrameMessage {
  host: string
  level: number
  /** `place`, `show`, `hide`, or an event for the pop-up's page (`popover:show`, …). */
  event: string
  payload?: unknown
}

type Deliver = (event: string, payload: unknown) => void

/** What the page in a frame finds on its parent (frontend/texthooker/lib/popupFrame.ts). */
export interface PopupFrameHost {
  /** The pop-up at `level` is listening; anything sent before then is delivered now. */
  ready(level: number, deliver: Deliver): void
}

declare global {
  interface Window {
    __kimochiPopupFrames?: PopupFrameHost
  }
}

export const POPUP_FRAME_CLASS = 'kimochi-popup-frame'
/** Above the page and the controller's outline, below a dictionary's own pop-up, which a word
 * looked up inside a Notebook card opens. */
const FRAME_Z_INDEX = 2147482000

interface Frame {
  element: HTMLIFrameElement
  deliver: Deliver | null
  queued: [string, unknown][]
  focus: boolean
}

export interface PopupFramesOptions {
  /** This window's label. */
  host: string
  listen: (event: string, handler: (event: { payload: PopupFrameMessage }) => void) => Promise<unknown>
  /** A press on the page beside an open pop-up. The overlay leaves it out: it decides itself. */
  pressedOutside?: (target: Element | null) => void
  log?: (record: Record<string, unknown>) => void
}

/** Open native's pop-ups in this page. Installed only in Gaming Mode. */
export function installPopupFrames({ host, listen, pressedOutside, log }: PopupFramesOptions): Promise<unknown> {
  const frames = new Map<number, Frame>()

  /** The frame's scheme must be its page's, or the browser backs it with a solid ground. */
  const matchScheme = (element: HTMLIFrameElement): void => {
    const root = element.contentDocument?.documentElement
    if (root) element.style.colorScheme = getComputedStyle(root).colorScheme
  }

  const build = (level: number): Frame => {
    const element = document.createElement('iframe')
    element.className = POPUP_FRAME_CLASS
    element.title = 'Dictionary'
    element.src = `/app/reader-popup.html?level=${level}`
    Object.assign(element.style, {
      position: 'fixed',
      margin: '0',
      border: '0',
      background: 'transparent',
      visibility: 'hidden',
      zIndex: String(FRAME_Z_INDEX + level)
    })
    const frame: Frame = { element, deliver: null, queued: [], focus: false }
    frames.set(level, frame)
    document.body.append(element)
    return frame
  }

  window.__kimochiPopupFrames = {
    ready(level, deliver) {
      const frame = frames.get(level)
      if (!frame) return
      const root = frame.element.contentDocument?.documentElement
      if (root) new MutationObserver(() => matchScheme(frame.element)).observe(root, { attributes: true })
      matchScheme(frame.element)
      frame.deliver = deliver
      for (const [event, payload] of frame.queued.splice(0)) deliver(event, payload)
      if (frame.focus) frame.element.contentWindow?.focus()
      log?.({ check: 'popup-frame-ready', host, level })
    }
  }

  if (pressedOutside) {
    // A press inside a frame is the frame's own, so whatever arrives here is beside it.
    document.addEventListener(
      'pointerdown',
      (event) => {
        const open = [...frames.values()].some(({ element }) => element.style.visibility === 'visible')
        if (open) pressedOutside(event.target instanceof Element ? event.target : null)
      },
      true
    )
  }

  return listen('popover:frame', ({ payload: message }) => {
    // Events reach every page that listens, whichever window they were addressed to.
    if (message.host !== host) return
    const { level, event, payload } = message
    if (event === 'hide') {
      const frame = frames.get(level)
      if (!frame) return
      frame.focus = false
      frame.element.style.visibility = 'hidden'
      // Emptied too: `popover:control` reaches every pop-up page, and must find no card in this one.
      if (frame.deliver) frame.deliver('popover:hide', { level })
      else frame.queued = []
      // Given back to the page, whose keys it would otherwise keep.
      if (document.activeElement === frame.element) frame.element.blur()
      return
    }
    const frame = frames.get(level) ?? build(level)
    if (event === 'place') {
      const { x, y, width, height } = payload as { x: number; y: number; width: number; height: number }
      Object.assign(frame.element.style, {
        left: `${x}px`,
        top: `${y}px`,
        width: `${width}px`,
        height: `${height}px`
      })
    } else if (event === 'show') {
      frame.element.style.visibility = 'visible'
      frame.focus = Boolean((payload as { focus?: boolean } | null)?.focus)
      if (frame.focus && frame.deliver) frame.element.contentWindow?.focus()
    } else if (frame.deliver) frame.deliver(event, payload)
    else frame.queued.push([event, payload])
  })
}
