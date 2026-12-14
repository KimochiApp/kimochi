/**
 * The settings pages' chunks. They are fetched while the window is idle: the main window's once
 * its first content is up, the Settings window's once its first page has rendered (and a page's
 * chunk on hover over its nav row), so switches are instant. Nothing here runs during startup.
 */
import type { ComponentType } from 'react'
import type { SettingsTabName } from '../../bridge/tauri'

type PageModule = Promise<{ default: ComponentType }>

const LOADERS: Record<SettingsTabName, () => PageModule> = {
  general: () => import('./GeneralTab').then((m) => ({ default: m.GeneralTab })),
  language: () => import('./LanguageTab').then((m) => ({ default: m.LanguageTab })),
  sources: () => import('./SourcesTab').then((m) => ({ default: m.SourcesTab })),
  browser: () => import('./BrowserTab').then((m) => ({ default: m.BrowserTab })),
  texthooker: () => import('./TextHookerTab').then((m) => ({ default: m.TextHookerTab })),
  ocr: () => import('./OcrTab').then((m) => ({ default: m.OcrTab })),
  overlay: () => import('./OverlayTab').then((m) => ({ default: m.OverlayTab })),
  log: () => import('./LogTab').then((m) => ({ default: m.LogTab })),
  stats: () => import('./StatsTab').then((m) => ({ default: m.StatsTab })),
  dictionary: () => import('./DictionaryTab').then((m) => ({ default: m.DictionaryTab })),
  anki: () => import('./AnkiTab').then((m) => ({ default: m.AnkiTab })),
  assist: () => import('./AssistTab').then((m) => ({ default: m.AssistTab })),
  controls: () => import('./ControlsTab').then((m) => ({ default: m.ControlsTab })),
  account: () => import('./AccountTab').then((m) => ({ default: m.AccountTab })),
  cli: () => import('./CliTab').then((m) => ({ default: m.CliTab })),
  about: () => import('./AboutTab').then((m) => ({ default: m.AboutTab }))
}

// One request per page, shared by `lazy` and the preloads; and the pages that have arrived.
const pending = new Map<SettingsTabName, PageModule>()
const loaded = new Map<SettingsTabName, ComponentType>()

/** A page that has already arrived, to render without suspending; otherwise undefined. */
export function loadedSettingsPage(tab: SettingsTabName): ComponentType | undefined {
  return loaded.get(tab)
}

/** A page's module, fetched once (a failed fetch is retried by the next call). */
export function loadSettingsPage(tab: SettingsTabName): PageModule {
  let module = pending.get(tab)
  if (!module) {
    module = LOADERS[tab]()
    module.then(
      (m) => loaded.set(tab, m.default),
      () => pending.delete(tab)
    )
    pending.set(tab, module)
  }
  return module
}

/** Fetches a page's chunk ahead of its first show (nav hover or focus). Unknown names are ignored. */
export function preloadSettingsPage(tab: string): void {
  if (Object.hasOwn(LOADERS, tab)) void loadSettingsPage(tab as SettingsTabName).catch(() => undefined)
}

let preloadedAll = false

/**
 * Drip-feeds every settings page chunk one at a time after native deferred startup has settled
 * (avoiding colliding with `boot.rs`'s T+300ms `finish_setup()`); returns a cancel for cleanup.
 */
export function preloadAllSettingsPagesWhenIdle(): () => void {
  if (preloadedAll) return () => undefined
  let cancelled = false
  let timerId: ReturnType<typeof setTimeout> | null = null
  let idleId = 0
  const tabs = Object.keys(LOADERS) as SettingsTabName[]
  let index = 0

  const scheduleNext = (): void => {
    if (cancelled) return
    while (index < tabs.length && (loaded.has(tabs[index]) || pending.has(tabs[index]))) index++
    if (index >= tabs.length) {
      preloadedAll = true
      return
    }
    const tab = tabs[index++]
    preloadSettingsPage(tab)
    if (index >= tabs.length) {
      preloadedAll = true
      return
    }
    timerId = setTimeout(runStep, 150)
  }

  const runStep = (): void => {
    timerId = null
    if (cancelled) return
    // WebKit (macOS, Linux) has no requestIdleCallback.
    if (typeof requestIdleCallback === 'function') {
      idleId = requestIdleCallback(
        () => {
          idleId = 0
          scheduleNext()
        },
        { timeout: 1000 }
      )
    } else {
      scheduleNext()
    }
  }

  // Wait past native `finish_setup()` (~300ms + WebView creation) and initial user paint.
  timerId = setTimeout(runStep, 2800)
  return () => {
    cancelled = true
    if (timerId !== null) clearTimeout(timerId)
    if (idleId && typeof cancelIdleCallback === 'function') cancelIdleCallback(idleId)
  }
}
