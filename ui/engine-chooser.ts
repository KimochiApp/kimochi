/**
 * The engine choosers in Settings (OCR → Engine, Dictionary → Engine), as pure
 * decisions. Both are a list beside a panel: the list only chooses what the panel shows (the
 * VIEWED engine); the panel's header is where an engine is made ACTIVE, with "Use <name>".
 */

/**
 * Where a key moves the highlight in an engine list of `count` items, from `index`; null for a
 * key the list leaves alone. Enter and Space are not here: on a row they only view it (it is
 * viewed already), and making an engine active is the panel's button.
 */
export function listKeyTarget(key: string, index: number, count: number): number | null {
  if (count <= 0) return null
  switch (key) {
    case 'ArrowDown':
      return Math.min(index + 1, count - 1)
    case 'ArrowUp':
      return Math.max(index - 1, 0)
    case 'Home':
      return 0
    case 'End':
      return count - 1
    default:
      return null
  }
}

/** The label of the panel's button that makes the viewed engine active. */
export const activateLabel = (name: string): string => `Use ${name}`

/**
 * What the OCR panel's header offers for the engine it shows: "Active" when it is in use,
 * "Confirming…" while its model download is being asked about, else "Use <name>", disabled for
 * an engine this computer cannot run (the panel says why). A model that is not downloaded yet is
 * still "Use": choosing it asks to download first (`useEngineSelection`).
 */
export type OcrUseAction = 'active' | 'pending' | 'use' | 'unavailable'

export function ocrUseAction(state: { inUse: boolean; pending: boolean; selectable: boolean }): OcrUseAction {
  if (state.inUse) return 'active'
  if (state.pending) return 'pending'
  return state.selectable ? 'use' : 'unavailable'
}

/**
 * What the dictionary panel's header offers: "Active", "Switching when ready" while a switch
 * waits for its download, "Use <name>" when the engine's download is ready (or there is nothing
 * to download), and otherwise the download itself leads: "Download · 15 MB" for one never
 * downloaded, "Use when downloaded" for one under way, paused or failed. Either starts (or
 * resumes) the download and switches once it is ready.
 */
export type DictionaryUseAction = 'active' | 'pending' | 'use' | 'download' | 'resume' | 'unavailable'

export function dictionaryUseAction(state: {
  inUse: boolean
  pending: boolean
  /** The download's state, or null when there is none to report (nothing to download). */
  download: string | null
  /** False for an engine that cannot read the language being learned: "Use" is disabled. */
  reads?: boolean
}): DictionaryUseAction {
  if (state.inUse) return 'active'
  if (state.reads === false) return 'unavailable'
  if (state.pending) return 'pending'
  if (state.download === null || state.download === 'ready') return 'use'
  return state.download === 'absent' ? 'download' : 'resume'
}

/**
 * The line under the dictionary chooser while a switch waits for its download ("Use when
 * downloaded"): the download goes on in the background and the switch is made once it is ready,
 * whatever page is open. `current` is the engine looking words up meanwhile (null when there is
 * none yet, as on a first run).
 */
export function pendingSwitchLine(name: string, current: string | null): string {
  return current
    ? `Kimochi switches to ${name} once it’s downloaded. ${current} looks words up until then.`
    : `Kimochi starts using ${name} once it’s downloaded. You can carry on meanwhile.`
}

/**
 * What the main window's sidebar says about a switch waiting for its download, besides its
 * progress in the dictionary picker: a download that stopped needs the reader (Retry, Resume);
 * one under way needs nothing. Null when there is nothing to say.
 */
export interface PendingSwitchNotice {
  tone: 'warn' | 'danger'
  text: string
  action: 'retry' | 'resume'
}

export function pendingSwitchNotice(name: string, download: string | null): PendingSwitchNotice | null {
  if (download === 'failed') return { tone: 'danger', text: `${name} download failed.`, action: 'retry' }
  if (download === 'paused') return { tone: 'warn', text: `${name} download paused.`, action: 'resume' }
  return null
}
