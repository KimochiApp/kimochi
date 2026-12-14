import { listen } from '@tauri-apps/api/event'
/** Kimochi owns persistence and broadcasts changes across native windows. */
import { invoke } from '@tauri-apps/api/core'
import { getSetting, onSettingsChange as onNativeChange } from '../../bridge/settings'
import { inputSourceOf } from '../input-source'
import { resolveYomitanApiUrl } from '../../../ui/yomitan-api-setup'
import { usableInputSource } from '../../../ui/settings'

/** This system, from the platform script native runs before any page script (unknown: none). */
const systemOs = (): string | undefined =>
  (globalThis as { __KIMOCHI_PLATFORM__?: { os?: string } }).__KIMOCHI_PLATFORM__?.os
import { SETTINGS_DEFAULTS, type Settings } from './types'
let current: Settings = { ...SETTINGS_DEFAULTS }
let loaded = false
let loading: Promise<Settings> | null = null
const subs = new Set<(s: Settings) => void>()
const emit = (): void => {
  for (const fn of subs) fn(current)
}
const applyDictionary = (dictionary: { popupType?: string; customApiUrl?: string } | null | undefined): void => {
  const popupType = dictionary?.popupType ?? 'builtin'
  const customApiUrl = dictionary?.customApiUrl ?? SETTINGS_DEFAULTS.yomitanApiUrl
  current = {
    ...current,
    dictionaryMode: popupType === 'custom-api' ? 'custom-api' : 'builtin',
    // Empty means the helper's default address (127.0.0.1:19633).
    yomitanApiUrl: resolveYomitanApiUrl(customApiUrl)
  }
}
// The demo imports this module before installing its native mocks. Only the Log
// and reader settings clients need these listeners, once they start loading.
let listening = false
function listenForChanges(): void {
  if (listening) return
  listening = true
  onNativeChange((key, value) => {
    if (key === 'superTexthooker') {
      // Gone (removed, or another account's settings loaded without it): the defaults.
      const stored = (value ?? {}) as Partial<Settings>
      current = {
        ...SETTINGS_DEFAULTS,
        ...stored,
        inputSource: usableInputSource(inputSourceOf(stored), systemOs()),
        alwaysOnTop: current.alwaysOnTop,
        dictionaryMode: current.dictionaryMode,
        yomitanApiUrl: current.yomitanApiUrl
      }
      emit()
    }
    if (key === 'yomitanSettings') {
      applyDictionary(value as { popupType?: string; customApiUrl?: string } | null | undefined)
      emit()
    }
  })
  void listen<{ label: string; pinned?: boolean }>('panel:state', (e) => {
    if (e.payload.label === 'log' && typeof e.payload.pinned === 'boolean') {
      current = { ...current, alwaysOnTop: e.payload.pinned }
      emit()
    }
  }).catch((error) => console.error('[reader] panel subscription failed:', error))
}
export function loadSettings(): Promise<Settings> {
  // A reopened Settings view needs the live snapshot, not the initial load's resolved value.
  if (loaded) return Promise.resolve(current)
  listenForChanges()
  if (!loading)
    loading = (async () => {
      const [saved, pins, dictionary] = await Promise.all([
        getSetting<Partial<Settings>>('superTexthooker', {}),
        getSetting<Record<string, boolean>>('nativeWindowPinned', {}),
        getSetting<{ popupType: string; customApiUrl: string }>('yomitanSettings', {
          popupType: 'builtin',
          customApiUrl: SETTINGS_DEFAULTS.yomitanApiUrl
        })
      ])
      current = {
        ...SETTINGS_DEFAULTS,
        ...saved,
        // A Text Hooker input is OCR where games can't be hooked (`usableInputSource`).
        inputSource: usableInputSource(inputSourceOf(saved), systemOs()),
        alwaysOnTop: pins.log ?? true
      }
      applyDictionary(dictionary)
      loaded = true
      emit()
      return current
    })().catch((error) => {
      loading = null
      throw error
    })
  return loading
}
export const getSettings = (): Settings => current
export const isSettingsLoaded = (): boolean => loaded
export async function updateSettings(patch: Partial<Settings>): Promise<Settings> {
  // Dictionary owns these values. Legacy presets/resets cannot create a second URL.
  const writable = { ...patch }
  delete writable.yomitanApiUrl
  delete writable.dictionaryMode
  await invoke('reader_settings_patch', { patch: writable })
  // The command returns after publishing the authoritative merged settings.
  current = { ...current, ...writable }
  emit()
  return current
}
export function onSettingsChange(fn: (s: Settings) => void): () => void {
  subs.add(fn)
  return () => {
    subs.delete(fn)
  }
}
