/**
 * ADAPTED from `src/renderer/src/hooks/useSetting.ts`.
 * Deltas: `window.settings.get/set/onChange` -> the Tauri settings client. Semantics are unchanged:
 * load once on mount, live updates from other windows, optimistic local set, revert on failure, and
 * the "don't clobber my own write" guard.
 */
import { useCallback, useEffect, useRef, useState } from 'react'
import { getSetting, hasSeed, seededValue, onSettingsChange, setSetting } from './settings'
import { SETTINGS_DEFAULTS, withDefaults, type Settings } from '@ui/settings'

/**
 * The last value seen for each key in this window, from a load, a write or another window's
 * change. A hook mounting later starts from it instead of its default, so a view that opens
 * after the value is known (Settings → OCR, after the sidebar loaded `ocrMode`) renders
 * the real value on its first frame rather than the default for one frame and the real one next.
 */
const known = new Map<string, unknown>()

/** Structural equality for JSON-shaped setting values so identical objects never re-render. */
function sameValue(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true
  if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object') return false
  if (Array.isArray(a) || Array.isArray(b)) {
    if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false
    for (let i = 0; i < a.length; i++) {
      if (!sameValue(a[i], b[i])) return false
    }
    return true
  }
  const aObj = a as Record<string, unknown>
  const bObj = b as Record<string, unknown>
  const aKeys = Object.keys(aObj)
  const bKeys = Object.keys(bObj)
  if (aKeys.length !== bKeys.length) return false
  for (const k of aKeys) {
    if (!Object.prototype.hasOwnProperty.call(bObj, k) || !sameValue(aObj[k], bObj[k])) return false
  }
  return true
}

/**
 * Remembers provisional first-render values from a whole-store read taken as the window
 * loaded (`settings_all`, started by `panel.html`), shaped as `getSetting` shapes a stored value.
 * The subscribed snapshot takes priority when available.
 */
export function rememberPrefetch(all: Record<string, unknown>): void {
  for (const [key, stored] of Object.entries(all)) {
    if (stored === null || stored === undefined || known.has(key)) continue
    known.set(key, key in SETTINGS_DEFAULTS ? withDefaults(key as keyof Settings, stored) : stored)
  }
}

function remember<T>(key: string, value: T): T {
  known.set(key, value)
  return value
}

function initialValue<T>(key: string, defaultValue: T): T {
  if (hasSeed(key)) return seededValue(key, defaultValue)
  if (known.has(key)) return known.get(key) as T

  return defaultValue
}

export function useSetting<T>(key: string, defaultValue: T): [T, (value: T) => Promise<void>] {
  const [value, setValue] = useState<T>(() => initialValue(key, defaultValue))
  const defaultValueRef = useRef<T>(defaultValue)
  const isSettingRef = useRef(false)

  // The original assigned this during render; doing it in an effect is equivalent here (the load
  // effect below runs after this one) and keeps the ref out of the render pass.
  useEffect(() => {
    defaultValueRef.current = defaultValue
  })

  useEffect(() => {
    let mounted = true
    getSetting<T>(key, defaultValueRef.current)
      .then((loaded) => {
        if (!mounted) return
        const next = remember(key, loaded !== undefined && loaded !== null ? loaded : defaultValueRef.current)
        setValue((prev) => (sameValue(prev, next) ? prev : next))
      })
      .catch((error) => {
        console.error(`Failed to load setting "${key}":`, error)
        if (mounted) setValue((prev) => (sameValue(prev, defaultValueRef.current) ? prev : defaultValueRef.current))
      })
    return () => {
      mounted = false
    }
  }, [key])

  useEffect(() => {
    return onSettingsChange((changedKey, newValue) => {
      if (changedKey !== key || isSettingRef.current) return
      const next = remember(
        key,
        newValue !== undefined && newValue !== null ? (newValue as T) : defaultValueRef.current
      )
      setValue((prev) => (sameValue(prev, next) ? prev : next))
    })
  }, [key])

  const setSettingValue = useCallback(
    async (newValue: T): Promise<void> => {
      try {
        isSettingRef.current = true
        remember(key, newValue)
        setValue((prev) => (sameValue(prev, newValue) ? prev : newValue))
        await setSetting(key, newValue)
      } catch (error) {
        console.error(`Failed to save setting "${key}":`, error)
        const current = await getSetting<T>(key, defaultValueRef.current).catch(() => defaultValueRef.current)
        const next = remember(key, current !== undefined && current !== null ? current : defaultValueRef.current)
        setValue((prev) => (sameValue(prev, next) ? prev : next))
      } finally {
        setTimeout(() => {
          isSettingRef.current = false
        }, 100)
      }
    },
    [key]
  )

  return [value, setSettingValue]
}
