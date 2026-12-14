/**
 * Settings client: a thin, typed layer over `settings_get` / `settings_set` / `settings:changed`,
 * with the shared defaults applied on read.
 *
 * The schema and its defaults live in ONE place for the whole app — `ui/settings.ts`, owned by the
 * overlay workstream — and this module imports them rather than re-declaring them. Transport is
 * deliberately not in that file: the native backend owns the store and each window reaches it
 * through its own client, which is what this is.
 */
import { onSettingsChanged, settingsAll, settingsGet, settingsSet } from './tauri'
import {
  SETTINGS_DEFAULTS,
  DEFAULT_VOICE_ID,
  OCR_MODES,
  ocrModeInfo,
  withDefaults,
  type Settings,
  type OcrMode
} from '@ui/settings'

export { SETTINGS_DEFAULTS, DEFAULT_VOICE_ID, OCR_MODES, ocrModeInfo, withDefaults }
export type { Settings, OcrMode }

type Listener = (key: string, value: unknown) => void

const listeners = new Set<Listener>()
let subscribed: Promise<void> | null = null
// Share concurrent reads (including StrictMode mounts), never cache a settled value unless
// the whole store has been seeded and `settings:changed` is subscribed to keep it current.
const pendingReads = new Map<string, Promise<unknown>>()
// Only top-level keys with live notifications can stay cached. Native window placement
// and pin/source commands also write directly to disk, without a settings event.
let seeded: Map<string, unknown> | null = null
interface EarlySettings {
  changes: { key: string; value: unknown }[]
  receive?: Listener
  ready: Promise<boolean>
  snapshot?: Promise<Record<string, unknown> | null>
}
const early = (globalThis as { __kimochiSettings?: EarlySettings }).__kimochiSettings
let seeding: Map<string, unknown> | null = early ? new Map() : null

function shapeValue(key: string, value: unknown): unknown {
  return Object.hasOwn(SETTINGS_DEFAULTS, key) ? withDefaults(key as keyof Settings, value) : value
}

function updateSeeded(key: string, value: unknown): void {
  const top = key.split('.')[0]
  // Native announces the whole parent after dotted settings writes. Other native events
  // (browserExtension.pages) may only announce a leaf, so invalidate until then.
  for (const cache of [seeding, seeded]) {
    if (!cache) continue
    if (key === top) cache.set(key, value)
    else cache.set(top, INVALID)
  }
}
const INVALID = Symbol('invalid')

export function hasSeed(key: string): boolean {
  return (
    seeded !== null &&
    !key.includes('.') &&
    key !== 'nativeWindowBounds' &&
    key !== 'nativeWindowPinned' &&
    key !== 'lastSelectedSource' &&
    seeded.get(key) !== INVALID
  )
}

export function seededValue<T>(key: string, fallback?: T): T {
  if (!seeded?.has(key)) return (Object.hasOwn(SETTINGS_DEFAULTS, key) ? shapeValue(key, undefined) : fallback) as T
  return (Object.hasOwn(SETTINGS_DEFAULTS, key) ? seeded.get(key) : (seeded.get(key) ?? fallback)) as T
}

function readStored(key: string): Promise<unknown> {
  const pending = pendingReads.get(key)
  if (pending) return pending
  const request = settingsGet(key).finally(() => {
    if (pendingReads.get(key) === request) pendingReads.delete(key)
  })
  pendingReads.set(key, request)
  return request
}

/** Tells every listener; one that throws is reported and skipped, never silencing the rest. */
function notify(key: string, value: unknown): void {
  for (const listener of listeners) {
    try {
      listener(key, value)
    } catch (error) {
      console.error(`[settings] a listener for "${key}" failed:`, error)
    }
  }
}

function ensureSubscribed(): Promise<void> {
  if (subscribed) return subscribed
  const receive: Listener = (key, value) => {
    pendingReads.clear()
    // Shaped like a read: a value set elsewhere (another window, `kimochi settings set`) is
    // checked here too, not only when it is loaded.
    const usable = shapeValue(key, value)
    updateSeeded(key, usable)
    notify(key, usable)
  }
  const subscribe = () => onSettingsChanged(receive).then(() => undefined)
  const pending = early
    ? early.ready.then((ok) => {
        if (!ok) return subscribe()
        early.receive = receive
        for (const { key, value } of early.changes) receive(key, value)
        early.changes.length = 0
      })
    : subscribe()
  pending.catch((error) => {
    seeded = null
    if (subscribed === pending) subscribed = null
    console.error('[settings] change subscription failed:', error)
  })
  subscribed = pending
  return pending
}

/** Reuse only the subscribed HTML snapshot. Events received during the read win. */
export async function seedSettings(): Promise<void> {
  await ensureSubscribed()
  const changes = seeding ?? new Map<string, unknown>()
  seeding = changes
  try {
    const all = (await early?.snapshot) ?? (await settingsAll())
    for (const [key, value] of Object.entries(all)) {
      if (!changes.has(key)) changes.set(key, shapeValue(key, value))
    }
    seeded = changes
  } finally {
    if (early) delete early.snapshot
    seeding = null
  }
}

/**
 * Reads a setting. A stored object is merged over the shared default (via `withDefaults`), so a
 * value written before a field existed does not leave that field undefined.
 */
export async function getSetting<T>(key: string, fallback?: T): Promise<T> {
  if (hasSeed(key)) return seededValue(key, fallback)
  const stored = await readStored(key)
  if (key in SETTINGS_DEFAULTS) return withDefaults(key as keyof Settings, stored) as T
  if (stored !== null && stored !== undefined) return stored as T
  return fallback as T
}

export async function setSetting(key: string, value: unknown): Promise<void> {
  pendingReads.clear()
  await settingsSet(key, value)
  pendingReads.clear()
  const usable = shapeValue(key, value)
  updateSeeded(key, usable)
  // The backend broadcasts to every window including this one, but notifying locally first keeps
  // the writing window responsive if the round trip is slow.
  notify(key, usable)
}

export function onSettingsChange(listener: Listener): () => void {
  void ensureSubscribed()
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export const allSettings = (): Promise<Record<string, unknown>> => settingsAll()
