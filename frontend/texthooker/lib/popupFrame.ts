import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import type { PopupFrameHost } from '@ui/popup-frames'

/**
 * The pop-up page's side of ui/popup-frames.ts: in Steam Deck Gaming Mode it runs in a frame of the
 * overlay or the Log, not in a window of its own, and hears what is addressed to it from there.
 */
function hostOf(win: Window): PopupFrameHost | null {
  if (win.parent === win) return null
  try {
    return win.parent.__kimochiPopupFrames ?? null
  } catch {
    return null // a cross-origin parent
  }
}

const host = hostOf(window)
export const isPopupFrame = host !== null

/** The frame's place in the stack of pop-ups, from its address; null in a window. */
export function popupFrameLevel(): number | null {
  if (!isPopupFrame) return null
  return Number(new URLSearchParams(location.search).get('level')) || 0
}

const handlers = new Map<string, Set<(event: { payload: unknown }) => void>>()

/** Listen for an event native addresses to this one pop-up. */
export async function listenToPopup<T>(event: string, handler: (event: { payload: T }) => void): Promise<UnlistenFn> {
  if (!isPopupFrame) return getCurrentWebviewWindow().listen<T>(event, handler)
  const own = handlers.get(event) ?? new Set()
  handlers.set(event, own)
  own.add(handler as (event: { payload: unknown }) => void)
  return () => void own.delete(handler as (event: { payload: unknown }) => void)
}

/** Every listener is on: take what native has sent, and what it sends from now on. */
export function popupFrameReady(): void {
  host?.ready(popupFrameLevel() ?? 0, (event, payload) => {
    for (const handler of handlers.get(event) ?? []) handler({ payload })
  })
}

/** Where a pointer event is, in the units `show_popover` takes in Gaming Mode: the CSS pixels of
 * the page the pop-ups open in. Null elsewhere, where they are desktop points. */
export function pagePointOf(event: { clientX: number; clientY: number }): { x: number; y: number } | null {
  const gaming = (window as { __KIMOCHI_PLATFORM__?: { gamescope?: boolean } }).__KIMOCHI_PLATFORM__?.gamescope
  if (!gaming) return null
  const frame = isPopupFrame ? window.frameElement?.getBoundingClientRect() : null
  return { x: event.clientX + (frame?.left ?? 0), y: event.clientY + (frame?.top ?? 0) }
}
