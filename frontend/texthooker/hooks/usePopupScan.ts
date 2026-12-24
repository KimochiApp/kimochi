import { useEffect, useRef } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { emit, listen } from '@tauri-apps/api/event'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { createScanner, type ScanPoint } from '@ui/scan-text'
import { currentLanguageInfo, loadLanguage } from '@texthooker/core/language'
import { desktopPointOf } from '@ui/desktop-point'
import { listenToPopup, pagePointOf, popupFrameLevel } from '@texthooker/lib/popupFrame'
import type { AnkiConfig } from '@texthooker/components/PopoverAddToAnki'

/** How many pop-ups can stand on one another (`LEVELS` in src-tauri/src/reader/popover.rs). */
export const POPUP_LEVELS = 5

/** Scanning works on any text in the card: the headword, the definitions and their examples. */
const SCAN_REGION_SELECTOR = '.popover-scroll'

/** Reading forward stops at the edge of one definition line, example or headword. */
const SCAN_BLOCK_SELECTOR =
  'li, p, td, th, .popover-headword-text, .popover-glossary, .nb-hero-name, .notebook-card-alias'

/** How long the overlay's dictionary may take to say which word some text starts with. */
const OVERLAY_ANSWER_MS = 1500

/** How long a native pointer sample keeps this window's own mouse events out of the scan. */
const NATIVE_GRACE_MS = 500

/** This window's place in the stack of pop-ups, from its label: `reader-popup` is 0, then
    `reader-popup-2` is 1, and so on. */
export function popupLevel(): number {
  const framed = popupFrameLevel()
  if (framed !== null) return framed
  let label = 'reader-popup'
  try {
    label = getCurrentWebviewWindow().label
  } catch {
    // No Tauri window (a plain browser page): the first pop-up.
  }
  const n = Number(/^reader-popup-(\d+)$/.exec(label)?.[1] ?? 1)
  return Number.isFinite(n) ? Math.max(0, n - 1) : 0
}

/** What the pop-up on top is opened with: the same dictionary and settings as this one. */
export interface PopupLookup {
  baseUrl: string
  includeMedia: boolean
  audioAutoplay: boolean
  audioVolume: number
  ankiConfig: AnkiConfig | null
  preferredWidth?: number
  preferredHeight?: number
}

/** The dictionary the overlay hosts, for a Notebook card: this window has none of its own. */
export interface OverlayLookup {
  engine: 'overlay'
}

let overlayRequests = 0
/** The word at the start of `text`, as the overlay's dictionary splits it (overlay.js
 * `notebook:dictionary`), in the form of the Yomitan API's `/tokenize`; empty for none. */
async function overlayTokenize(text: string): Promise<unknown[]> {
  const id = `card-${Date.now()}-${++overlayRequests}`
  return new Promise((resolve) => {
    const finish = (word: string | null) => {
      clearTimeout(timer)
      void answer.then((stop) => stop())
      resolve(word ? [{ content: [[{ text: word }]] }] : [])
    }
    const timer = setTimeout(() => finish(null), OVERLAY_ANSWER_MS)
    const answer = listen<{ id: string; word: string | null }>('notebook:dictionary-answer', (e) => {
      if (e.payload.id === id) finish(e.payload.word)
    })
    void answer.then(() => emit('notebook:dictionary', { op: 'word', id, text }))
  })
}

interface NativePointer {
  x: number
  y: number
  screenX: number
  screenY: number
  shift: boolean
}

interface Capabilities {
  session?: { backend?: string }
  overlay?: { shiftGate?: boolean }
}

/**
 * Shift over a word in this pop-up opens the next pop-up on top of it, beside the word, as
 * Yomitan nests its pop-ups (up to `POPUP_LEVELS`). The same scanner as the Log's
 * (`scan-text.ts`), through the same Yomitan API.
 *
 * The pointer and Shift come from the native cursor poll (`popover:pointer`), which sends them to
 * the pop-up under the pointer whether or not it has the keyboard yet: a word scans the moment
 * the pointer is on it with Shift held, and the text underneath the pop-up never sees the scan.
 * Its own mouse events stand in ONLY where there is no native feed (Wayland without a pointer
 * feed). There a window without the keyboard is not told Shift either, so Shift also comes from
 * `linux-dictionary-modifier` (GNOME Shell or the desktop's shortcut, as for Yomitan's own popups:
 * host/linux-scan-input.js).
 */
export function usePopupScan(level: number, lookup: PopupLookup | OverlayLookup | null): void {
  const lookupRef = useRef(lookup)
  useEffect(() => {
    lookupRef.current = lookup
  }, [lookup])
  const overlay = lookup !== null && 'engine' in lookup && lookup.engine === 'overlay'
  // What the scanner is made for: another dictionary is another scanner.
  const baseUrl = lookup === null ? null : overlay ? 'overlay' : (lookup as PopupLookup).baseUrl
  const canNest = level + 1 < POPUP_LEVELS

  useEffect(() => {
    if (!baseUrl || !canNest) return
    void loadLanguage()
    let wayland = false
    // Every platform except Wayland without a pointer feed drives nested scans from Rust's
    // `popover:pointer` (which targets ONLY the topmost visible pop-up under the cursor).
    // Never fall back to DOM mousemove/linux-dictionary-modifier while the native feed is active:
    // on KDE/Hyprland Wayland, `popover:pointer` is idle while Shift is up, so a timeout-based
    // fallback made parent pop-ups re-scan stale mousemove points whenever Shift was pressed in a
    // child pop-up (clobbering children and feeding untranslated window-local coordinates).
    let hasNativeFeed = true
    const applyCaps = (caps: Capabilities | null | undefined) => {
      if (!caps) return
      wayland = caps.session?.backend === 'wayland'
      hasNativeFeed = !wayland || caps.overlay?.shiftGate === true
    }
    void invoke<Capabilities>('platform_capabilities')
      .then(applyCaps)
      .catch(() => {})
    const capsChanged = listen<Capabilities>('platform-capabilities', (e) => applyCaps(e.payload))

    /** Whether the current scan point came from DOM `mousemove` rather than `popover:pointer`. */
    let activeFromDom = false
    const scanner = createScanner({
      // A language that spaces its words is looked up from the start of the hovered word.
      spaces: () => currentLanguageInfo().spaces,
      region: SCAN_REGION_SELECTOR,
      block: SCAN_BLOCK_SELECTOR,
      sentenceOf: (node) => node.parentElement?.closest(SCAN_BLOCK_SELECTOR)?.textContent?.trim() ?? null,
      tokenize: (text, scanLength) =>
        overlay
          ? overlayTokenize(text)
          : invoke('yomitan_tokenize', { baseUrl, body: { text, scan_length: scanLength } }),
      prefetch: overlay ? undefined : (term) => void invoke('yomitan_prefetch', { baseUrl, term }).catch(() => {}),
      show: ({ term, sentence, sentenceWord, anchor, point }) => {
        const current = lookupRef.current
        if (!current) return
        const card = document.querySelector('.popover-card')?.getBoundingClientRect()
        if (!('baseUrl' in current)) {
          // The overlay's own dictionary opens beside this card (overlay.js `lookUpFromCard`).
          const dx = point.screenX - point.x
          const dy = point.screenY - point.y
          void emit('notebook:dictionary', {
            op: 'lookup',
            text: term,
            sentence,
            offset: sentenceWord ?? 0,
            anchor,
            card: card && { x: card.left + dx, y: card.top + dy, width: card.width, height: card.height }
          })
          return
        }
        const needsWaylandOrigin = wayland && activeFromDom
        void (async () => {
          let cursorX = point.screenX
          let cursorY = point.screenY
          let placedAnchor = anchor
          // On Wayland when the DOM mousemove fallback drove the scan (no native pointer feed),
          // `event.screenX/Y` are popup-window-local: translate via this popup's desktop origin.
          if (needsWaylandOrigin) {
            const bounds = await invoke<{ x: number; y: number }>('window_bounds').catch(() => null)
            if (bounds && Number.isFinite(bounds.x) && Number.isFinite(bounds.y)) {
              const dx = bounds.x - (point.screenX - point.x)
              const dy = bounds.y - (point.screenY - point.y)
              cursorX += dx
              cursorY += dy
              if (placedAnchor) {
                placedAnchor = { ...placedAnchor, x: placedAnchor.x + dx, y: placedAnchor.y + dy }
              }
            }
          }
          await invoke('show_popover', {
            term,
            cursorX,
            cursorY,
            anchor: placedAnchor,
            width: current.preferredWidth ?? card?.width ?? 480,
            height: current.preferredHeight ?? card?.height ?? 360,
            baseUrl: current.baseUrl,
            focus: false,
            sentence,
            sentenceWord,
            includeMedia: current.includeMedia,
            audioAutoplay: current.audioAutoplay,
            audioVolume: current.audioVolume,
            ankiConfig: current.ankiConfig,
            level: level + 1
          })
        })().catch((err) => console.warn('[popup scan] show_popover failed', err))
      }
    })

    let lastNative = -Infinity
    /** Shift as the desktop reports it, where the window's own events cannot (Linux). */
    let desktopShift = false
    /** The pointer's last place from this window's own events, for a Shift press without a move. */
    let last: ScanPoint | null = null
    const feed = (point: ScanPoint, shift: boolean, fromDom: boolean) => {
      if (shift) {
        activeFromDom = fromDom
        scanner.scan(point)
      } else {
        scanner.stop()
      }
    }
    const native = listenToPopup<NativePointer>('popover:pointer', (e) => {
      lastNative = performance.now()
      const { x, y, screenX, screenY, shift } = e.payload
      feed({ x, y, screenX, screenY }, shift, false)
    })
    const onMouseMove = (e: MouseEvent) => {
      if (hasNativeFeed || performance.now() - lastNative < NATIVE_GRACE_MS) return
      const desktop = pagePointOf(e) ?? desktopPointOf(e)
      last = { x: e.clientX, y: e.clientY, screenX: desktop.x, screenY: desktop.y }
      feed(last, e.shiftKey || desktopShift, true)
    }
    const desktop = listen<{ shift?: boolean }>('linux-dictionary-modifier', (e) => {
      desktopShift = !!e.payload?.shift
      if (hasNativeFeed || performance.now() - lastNative < NATIVE_GRACE_MS || !last) return
      feed(last, desktopShift, true)
    })
    const onLeave = () => {
      last = null
      if (!hasNativeFeed) scanner.stop()
    }
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.key === 'Shift') scanner.stop()
    }
    // The word stays selected while its pop-up is open, and is let go with it.
    // When this pop-up itself closes, also stop any active scan and forget DOM pointer state.
    const hidden = listen<{ level?: number } | null>('popover:hide', (e) => {
      const closed = e.payload?.level ?? 0
      if (closed <= level) {
        last = null
        scanner.stop()
        scanner.clearSelection()
      } else if (closed <= level + 1) {
        scanner.clearSelection()
      }
    })
    window.addEventListener('mousemove', onMouseMove)
    document.documentElement.addEventListener('mouseleave', onLeave)
    window.addEventListener('keyup', onKeyUp)
    return () => {
      void native.then((stop) => stop())
      void hidden.then((stop) => stop())
      void desktop.then((stop) => stop())
      void capsChanged.then((stop) => stop())
      window.removeEventListener('mousemove', onMouseMove)
      document.documentElement.removeEventListener('mouseleave', onLeave)
      window.removeEventListener('keyup', onKeyUp)
      scanner.stop()
    }
  }, [baseUrl, overlay, canNest, level])
}
