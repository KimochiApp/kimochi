/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/**
 * Linux (#392): the real wheels and presses a dictionary pop-up hears, into the diagnostics log.
 *
 * Native records the presses it sees start on a pop-up's card (`popup-input`, main.rs
 * `watch_popup_input`, with what the X server made of them). This side says whether such a press,
 * or a wheel, reached the pop-up at all: the first trusted `pointerdown` and `wheel` at most every
 * {@link EVERY_MS} each, as `popup-host-input` (the name the pop-up host has used since #394).
 * Synthetic events (the scan feed, `replayIntoPopup`) are never counted.
 */

/** At most one record of each kind this often, per window. */
export const EVERY_MS = 20000

/** Whether an event is worth a record now, given when each kind was last recorded. */
export function dueInputNote(last, event, now) {
  if (!event?.isTrusted) return false
  const at = last.get(event.type)
  if (at !== undefined && now - at < EVERY_MS) return false
  last.set(event.type, now)
  return true
}

/**
 * A recorder for one window. `report(value)` writes a diagnostic; `extra(event)` adds fields to
 * a record (or returns null to skip an event that was not on a pop-up). Linux only: elsewhere
 * `watchWindow` does nothing.
 */
export function popupInputNotes({ report, extra = () => ({}), os = globalThis.__KIMOCHI_PLATFORM__?.os, now }) {
  const last = new Map()
  const watched = new WeakSet()
  const clock = now ?? (() => Date.now())
  const note = (event) => {
    if (!event?.isTrusted) return
    const fields = extra(event)
    if (fields === null || !dueInputNote(last, event, clock())) return
    report({ check: 'popup-host-input', kind: event.type, button: event.button ?? null, ...fields })
  }
  /** Listens on `win` (a window, or a pop-up frame's), once. Cross-origin frames are skipped. */
  const watchWindow = (win) => {
    if (os !== 'linux' || !win) return
    try {
      if (watched.has(win)) return
      watched.add(win)
      for (const type of ['pointerdown', 'wheel']) win.addEventListener(type, note, { capture: true, passive: true })
    } catch {
      // A frame of another origin keeps its events to itself; nothing to watch.
    }
  }
  return { note, watchWindow }
}
