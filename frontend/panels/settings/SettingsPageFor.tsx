/** One settings page by name, for the Settings window and the main window's Settings view. */
import { useEffect, useState, type ComponentType, type ReactNode } from 'react'
import { onDemand } from '../../shell/onDemand'
import type { SettingsTabName } from '../../bridge/tauri'
import { loadedSettingsPage, loadSettingsPage, preloadAllSettingsPagesWhenIdle } from './settingsPages'
// The page scroller's and settings panel's styles. Imported here, not eagerly in MainPanel,
// so the Log's initial bundle only pays for them when Settings is opened.
import '../../components/settings-note.css'
import '../settings-panel.css'
import './settings-shell.css'

function page(tab: SettingsTabName): ComponentType {
  return onDemand(
    () => loadSettingsPage(tab),
    PageLoading,
    () => loadedSettingsPage(tab)
  )
}
const PAGES: Record<SettingsTabName, ComponentType> = {
  general: page('general'),
  language: page('language'),
  sources: page('sources'),
  browser: page('browser'),
  texthooker: page('texthooker'),
  ocr: page('ocr'),
  overlay: page('overlay'),
  log: page('log'),
  stats: page('stats'),
  dictionary: page('dictionary'),
  anki: page('anki'),
  assist: page('assist'),
  controls: page('controls'),
  account: page('account'),
  cli: page('cli'),
  about: page('about')
}

/** Shown while a page's chunk loads, only once that takes long enough to notice. */
const LOADING_DELAY_MS = 150

function PageLoading(): ReactNode {
  const [shown, setShown] = useState(false)
  useEffect(() => {
    const id = setTimeout(() => setShown(true), LOADING_DELAY_MS)
    return () => clearTimeout(id)
  }, [])
  return (
    <div className="settings-page-loading" role="status">
      {shown && (
        <>
          <span className="k-spinner" aria-hidden="true" />
          <span className="sr-only">Loading settings</span>
        </>
      )}
    </div>
  )
}

/** Mounts with the first page that renders, then fetches the other pages while idle. */
function PageLoaded({ children }: { children: ReactNode }): ReactNode {
  useEffect(preloadAllSettingsPagesWhenIdle, [])
  return children
}

export function SettingsPageFor({ tab }: { tab: SettingsTabName }): ReactNode {
  const Page = PAGES[tab]
  return (
    <PageLoaded>
      <Page />
    </PageLoaded>
  )
}
