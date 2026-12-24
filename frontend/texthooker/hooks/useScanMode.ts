import { useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { createScanner, type ScanPoint } from '@ui/scan-text'
import { currentLanguageInfo, loadLanguage } from '@texthooker/core/language'
import { desktopPointOf } from '@ui/desktop-point'
import { pagePointOf } from '@texthooker/lib/popupFrame'
import { buildAnkiConfigForPopover } from '@texthooker/lib/ankiConfig'
import { getSettings } from '@texthooker/lib/settings'

/** Scanning works on any text inside an element with this class — the lines
    container and the Explain modal both opt in. */
const SCAN_REGION_SELECTOR = '.scan-region'

/** The block that bounds a scan: reading forward (for the lookup window and
    the highlight range) never crosses this element's edge. `.line` rows in
    the main view; ordinary block elements in markdown content. */
const SCAN_BLOCK_SELECTOR = '.line, p, li, h1, h2, h3, h4, td, th, blockquote, pre'

/** Shift-hover lookups with the Yomitan API pop-up, in the Log and the Explain modal. */
export function useScanMode(enabled = true) {
  useEffect(() => {
    if (!enabled) return
    void loadLanguage()
    // Wayland never tells an ordinary client window where it sits on screen (`event.screenX/Y`
    // are window-local). Ask native `window_bounds` (backed by KWin/Hyprland/GNOME on Wayland)
    // so both `overPopup` and `show_popover` use output-local desktop coordinates.
    let wayland = false
    let nativeLayerShell = false
    let origin = { x: 0, y: 0 }
    let originAt = -Infinity
    let originPending: Promise<{ x: number; y: number }> | null = null
    const refreshOrigin = (force = false): Promise<{ x: number; y: number }> => {
      if (!wayland) return Promise.resolve(origin)
      if (!force && performance.now() - originAt < 250) return Promise.resolve(origin)
      if (originPending && !force) return originPending
      const run = invoke<{ x: number; y: number }>('window_bounds')
        .then((bounds) => {
          if (bounds && Number.isFinite(bounds.x) && Number.isFinite(bounds.y)) {
            origin = { x: bounds.x, y: bounds.y }
          }
          originAt = performance.now()
          return origin
        })
        .catch(() => origin)
        .finally(() => {
          if (originPending === run) originPending = null
        })
      originPending = run
      return run
    }
    void invoke<{ session?: { backend?: string; nativeLayerShell?: boolean } }>('platform_capabilities')
      .then((caps) => {
        wayland = caps?.session?.backend === 'wayland'
        nativeLayerShell = caps?.session?.nativeLayerShell === true
        if (wayland) void refreshOrigin(true)
      })
      .catch(() => {})

    const scanner = createScanner({
      // A language that spaces its words is looked up from the start of the hovered word.
      spaces: () => currentLanguageInfo().spaces,
      region: SCAN_REGION_SELECTOR,
      block: SCAN_BLOCK_SELECTOR,
      // .line rows carry the canonical text in a data attribute; for other
      // scan regions (e.g. the Explain modal) fall back to the block's text.
      sentenceOf: (node) =>
        node.parentElement?.closest<HTMLElement>('.line')?.dataset.lineText ??
        node.parentElement?.closest(SCAN_BLOCK_SELECTOR)?.textContent?.trim() ??
        null,
      tokenize: (text, scanLength) =>
        invoke('yomitan_tokenize', {
          baseUrl: getSettings().yomitanApiUrl,
          body: { text, scan_length: scanLength }
        }),
      prefetch: (term) =>
        void invoke('yomitan_prefetch', { baseUrl: getSettings().yomitanApiUrl, term }).catch(() => {}),
      show: ({ term, sentence, sentenceWord, anchor, point }) => {
        const settings = getSettings()
        void (async () => {
          let cursorX = point.screenX
          let cursorY = point.screenY
          let placedAnchor = anchor
          if (wayland) {
            const latest = await refreshOrigin(true)
            const dx = latest.x - (point.screenX - point.x)
            const dy = latest.y - (point.screenY - point.y)
            cursorX += dx
            cursorY += dy
            if (placedAnchor) {
              placedAnchor = { ...placedAnchor, x: placedAnchor.x + dx, y: placedAnchor.y + dy }
            }
          }
          await invoke('show_popover', {
            term,
            cursorX,
            cursorY,
            anchor: placedAnchor,
            width: settings.popoverWidth,
            height: settings.popoverHeight,
            baseUrl: settings.yomitanApiUrl,
            focus: false,
            sentence,
            sentenceWord,
            includeMedia: settings.audioEnabled || settings.ankiEnabled,
            audioAutoplay: settings.audioEnabled && settings.audioAutoplay,
            audioVolume: settings.audioVolume,
            ankiConfig: buildAnkiConfigForPopover(settings)
          })
        })().catch((err) => console.warn('[scan] show_popover failed', err))
      }
    })

    let shift = false
    /** The pointer's last position, kept while Shift is up too, so pressing
        Shift over a word scans it without the mouse having to move. */
    let pointer: ScanPoint | null = null
    /** Native Wayland enter/leave state for any `reader-popup*` layer surface: while the pointer
        is over a pop-up surface, the Log window still keeps keyboard focus and must never re-scan
        its last seen cursor position when Shift is pressed to open a nested pop-up. */
    let popupPointerOver = false
    /** The visible pop-ups, in desktop points (`popover:cards`). This window keeps the
        keyboard, so it keeps getting the pointer's moves while the pointer is over a pop-up:
        those belong to the pop-up, not to the line it covers. */
    let cards: { x: number; y: number; width: number; height: number }[] = []
    const overPopup = (p: ScanPoint) =>
      cards.some((c) => p.screenX >= c.x && p.screenX < c.x + c.width && p.screenY >= c.y && p.screenY < c.y + c.height)
    const scan = (p: ScanPoint) => {
      if (popupPointerOver || overPopup(p)) scanner.stop()
      else scanner.scan(p)
    }

    const setShift = (down: boolean) => {
      if (down === shift) return
      shift = down
      document.body.classList.toggle('scan-mode', down)
      if (down) {
        if (pointer) scan(pointer)
      } else scanner.stop()
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Shift') setShift(true)
      else if (e.key === 'Escape' && !e.defaultPrevented && !e.isComposing && cards.length > 0) {
        // On Wayland layer-shell, `reader-popup*` surfaces keep `keyboard=NONE`, so Escape lands
        // here while the Log has focus; pop the topmost open pop-up before any modal/selection
        // underneath reacts to Escape.
        e.preventDefault()
        e.stopPropagation()
        void invoke('hide_popover', { top: true })
      }
    }
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.key === 'Shift') setShift(false)
    }
    const onBlur = () => {
      setShift(false)
      pointer = null
      // On Wayland layer-shell, hovering or clicking a pop-up (`keyboard=NONE`) never blurs the
      // Log, so blur means the user switched to another window/app — dismiss any open pop-ups.
      if (nativeLayerShell && cards.length > 0 && !popupPointerOver) {
        void invoke('hide_popover', { level: 0 })
      }
    }
    const onFocus = () => {
      if (wayland) void refreshOrigin(true)
    }
    const onMouseLeave = () => {
      pointer = null
      scanner.stop()
    }
    const onMouseDown = (e: MouseEvent) => {
      if (cards.length === 0) return
      if ((e.target as Element | null)?.closest?.('.notebook-chip')) return
      void invoke('hide_popover', { level: 0 })
    }
    const onMouseMove = (e: MouseEvent) => {
      if (wayland) void refreshOrigin()
      // Desktop points, like the pop-ups' rectangles and what show_popover takes.
      const desktop = wayland
        ? { x: origin.x + e.clientX, y: origin.y + e.clientY }
        : (pagePointOf(e) ?? desktopPointOf(e))
      pointer = { x: e.clientX, y: e.clientY, screenX: desktop.x, screenY: desktop.y }
      // event.shiftKey is the source of truth: keydown can be missed when the
      // window doesn't have focus, but mousemove carries the modifier state.
      if (e.shiftKey !== shift) setShift(e.shiftKey)
      else if (shift) scan(pointer)
    }
    // Only the first pop-up is this word's; the ones nested on it close on their own.
    const stopClearing = listen<{ level?: number } | null>('popover:hide', (e) => {
      if (!e.payload?.level) scanner.clearSelection()
    })

    const stopCards = listen<typeof cards>('popover:cards', (e) => {
      cards = Array.isArray(e.payload) ? e.payload : []
      if (pointer && overPopup(pointer)) scanner.stop()
    })

    const stopPopupPointer = listen<boolean>('wayland-layer-popup-pointer', (e) => {
      popupPointerOver = Boolean(e.payload)
      if (popupPointerOver) {
        pointer = null
        scanner.stop()
      }
    })

    window.addEventListener('keydown', onKeyDown, true)
    window.addEventListener('keyup', onKeyUp)
    window.addEventListener('blur', onBlur)
    window.addEventListener('focus', onFocus)
    window.addEventListener('mousemove', onMouseMove)
    window.addEventListener('mousedown', onMouseDown)
    document.documentElement.addEventListener('mouseleave', onMouseLeave)
    return () => {
      void stopClearing.then((stop) => stop())
      void stopCards.then((stop) => stop())
      void stopPopupPointer.then((stop) => stop())
      window.removeEventListener('keydown', onKeyDown, true)
      window.removeEventListener('keyup', onKeyUp)
      window.removeEventListener('blur', onBlur)
      window.removeEventListener('focus', onFocus)
      window.removeEventListener('mousemove', onMouseMove)
      window.removeEventListener('mousedown', onMouseDown)
      document.documentElement.removeEventListener('mouseleave', onMouseLeave)
      document.body.classList.remove('scan-mode')
      scanner.stop()
    }
  }, [enabled])
}
