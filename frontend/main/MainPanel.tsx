/**
 * The main window: a resizable sidebar (source and session pickers, Settings at its foot) and the
 * current view: the Log, the Notebook, the session's Anki cards or Stats, switched by tabs across
 * the top, or Settings. The title
 * bar carries the sidebar toggle and the app's name.
 *
 * Steam Deck Gaming Mode has no sidebar, mini mode or sidebar toggle: the window is a full-screen
 * app used by touch. What the sidebar holds is the Source tab instead (GamingSourceView), the
 * first view, and Settings is a tab of its own; Settings' page list is the only sidebar left.
 *
 * The Log stays mounted under the other views: it owns line intake (clipboard, WebSocket, OCR),
 * scan mode and the built-in Yomitan lookups, none of which may stop because of a view.
 */
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type JSX } from 'react'
import { CircleHelp, Maximize2, Minimize2, PanelLeft } from 'lucide-react'
import { listen } from '@tauri-apps/api/event'
import { IconButton, Tooltip } from '@kit'
import { ReaderHost, Transcript } from '@texthooker/App'
import { TitleBarPortal } from '../shell/TitleBarPortal'
import KimochiLogo from '../components/KimochiLogo'
import { useSetting } from '../bridge/useSetting'
import { isGamingMode, useCapabilities } from '../bridge/capabilities'
import { flatpakOverlayBlocked } from '../bridge/flatpakLimits'
import { isPrimaryModifier } from '../panels/settings/accelerator'
import type { SettingsTabName } from '../bridge/tauri'
import { settingsTabOf } from '../panels/settings/settingsNav'
import { useController } from '../panels/useController'
import { ViewTabs } from './ViewTabs'
import { LogActionsProvider } from './LogActionsProvider'
import { engineSwitchRecord, registerMainRoute, rememberEngineSwitch } from './engineSwitch'
import { SWITCH_EVENT } from '../bridge/dictionarySwitch'
import { DEFAULT_WIDTH, MainSidebar, type MainView } from './MainSidebar'
import { useAppLocation } from '../bridge/appLocation'
import { useWhatsNewOnLaunch } from './whatsNewOnLaunch'
import { useBehindGame } from './useBehindGame'
import { panel } from '../bridge/tauri'
import { demoStops, inDemo } from '../bridge/demo'
import './main.css'
import { BootReady, firstPainted, rememberBootShape } from '../entries/boot'
import { onDemand } from '../shell/onDemand'
import { loadedView, loadView, preloadViews, whenIdle } from './lazyViews'
import { preloadSettingsPage, preloadAllSettingsPagesWhenIdle } from '../panels/settings/settingsPages'

const Notebook = onDemand(
  () => loadView('notebook'),
  ViewLoading,
  () => loadedView('notebook')
)
const AnkiCards = onDemand(
  () => loadView('anki'),
  ViewLoading,
  () => loadedView('anki')
)
const Stats = onDemand(
  () => loadView('stats'),
  ViewLoading,
  () => loadedView('stats')
)
const LazyGamingSourceView = onDemand(
  async () => ({ default: (await import('./GamingSourceView')).GamingSourceView }),
  ViewLoading
)
const LazyReaderSettingsProvider = onDemand(
  async () => ({ default: (await import('../panels/settings/ReaderSettingsProvider')).ReaderSettingsProvider }),
  ViewLoading
)
const LazySettingsPageFor = onDemand(
  async () => ({ default: (await import('../panels/settings/SettingsPageFor')).SettingsPageFor }),
  ViewLoading
)
const LazyWhatsNewDialog = onDemand(async () => ({ default: (await import('./WhatsNewDialog')).WhatsNewDialog }))
const LazyMoveToApplicationsDialog = onDemand(async () => ({
  default: (await import('../components/MoveToApplicationsDialog')).MoveToApplicationsDialog
}))
const LazyFlatpakLimitsDialog = onDemand(async () => ({
  default: (await import('../components/FlatpakLimitsDialog')).FlatpakLimitsDialog
}))
const LazyHelpDialog = onDemand(async () => ({ default: (await import('./HelpDialog')).HelpDialog }))
const LazyElevationDialog = onDemand(async () => ({ default: (await import('./ElevationDialog')).ElevationDialog }))

/**
 * Beside BootReady, so it mounts with the window's real content: then, while idle, fetches the
 * other views' chunks (the Notebook and Anki cards, then the Settings pages) so switching to them
 * never shows a loading state.
 */
function PreloadViews(): null {
  useEffect(() => {
    let live = true
    let stopViews: (() => void) | undefined
    let stopSettings: (() => void) | undefined
    void firstPainted.then(() => {
      if (!live) return
      stopViews = whenIdle(() =>
        preloadViews([LazyHelpDialog.preload, LazyReaderSettingsProvider.preload, LazySettingsPageFor.preload])
      )
      stopSettings = preloadAllSettingsPagesWhenIdle()
    })
    return () => {
      live = false
      stopViews?.()
      stopSettings?.()
    }
  }, [])
  return null
}

function ViewLoading(): JSX.Element {
  const [shown, setShown] = useState(false)
  useEffect(() => {
    const id = setTimeout(() => setShown(true), 150)
    return () => clearTimeout(id)
  }, [])
  return (
    <div className="main-view-loading" role="status">
      {shown && (
        <>
          <span className="k-spinner" aria-hidden="true" />
          <span className="sr-only">Loading</span>
        </>
      )}
    </div>
  )
}

/** Gaming Mode, as native says before the first frame (platform::platform_prelude). */
const gamingAtBoot = (): boolean =>
  Boolean((window as { __KIMOCHI_PLATFORM__?: { gamescope?: boolean } }).__KIMOCHI_PLATFORM__?.gamescope)

function initialView(): MainView {
  const view = new URLSearchParams(location.search).get('view')
  if (view === 'notebook' || view === 'anki' || view === 'stats' || view === 'settings') return view
  if (view === 'source' && gamingAtBoot()) return view
  // Reloaded by a dictionary-engine switch made in Settings: open on that page, not the Log.
  const switched = engineSwitchRecord()?.view
  if (switched && (switched !== 'source' || gamingAtBoot())) return switched
  // Gaming Mode starts where a reader sets up: the Source view.
  return gamingAtBoot() ? 'source' : 'log'
}

export default function MainPanel(): JSX.Element {
  const capabilities = useCapabilities()
  const gaming = isGamingMode(capabilities) || gamingAtBoot()
  useBehindGame(gaming)
  const [sidebar, setSidebar] = useSetting<boolean>('mainSidebarOpen', true)
  const [sidebarWidth, setSidebarWidth] = useSetting<number>('mainSidebarWidth', DEFAULT_WIDTH)
  // The next launch's first frame (panel.html) draws the sidebar where it will be.
  useEffect(() => rememberBootShape({ sidebar, sidebarWidth }), [sidebar, sidebarWidth])
  // `?view=` picks the first view (used by the UI preview pages).
  const [view, setViewState] = useState<MainView>(initialView)
  const [mini, setMini] = useState(false)
  const [miniError, setMiniError] = useState<string | null>(null)
  const changeMini = useCallback(async (enabled: boolean): Promise<void> => {
    try {
      await panel('log', enabled ? 'mini' : 'expand')
      setMini(enabled)
      document.documentElement.toggleAttribute('data-mini', enabled)
      setMiniError(null)
    } catch (error) {
      setMiniError(String(error))
    }
  }, [])
  useEffect(() => {
    const pending = listen<boolean>('main:mini', ({ payload }) => {
      setMini(payload)
      document.documentElement.toggleAttribute('data-mini', payload)
    })
    void panel('log', 'inspect')
      .then((info) => {
        const enabled = Boolean(info.mini)
        setMini(enabled)
        document.documentElement.toggleAttribute('data-mini', enabled)
      })
      .catch(() => {})
    return () => void pending.then((stop) => stop())
  }, [])
  // After an engine switch the stored page is known before the setting loads: the first frame
  // shows it rather than General.
  const [storedTab, setStoredTab] = useSetting<string>('settingsActiveTab', engineSwitchRecord()?.tab ?? 'general')
  const settingsTab = settingsTabOf(storedTab)
  // Start the selected page alongside the Settings provider on a cold open.
  useEffect(() => {
    if (view === 'settings') preloadSettingsPage(settingsTab)
  }, [view, settingsTab])
  const [editing, setEditing] = useState<string | null>(null)
  // Where Back returns to from Settings.
  const lastView = useRef<Exclude<MainView, 'settings'>>(
    engineSwitchRecord()?.back ?? (gamingAtBoot() ? 'source' : 'log')
  )
  const settingsScroll = useRef<HTMLDivElement>(null)
  const { props: controller, error, dismissError } = useController()
  // Outside Applications (macOS) the move is offered first, and What's new waits for a launch
  // from there; until the location is known, it waits too.
  const appLocation = useAppLocation()
  // What's new (or the Changelog on a same-minor patch) opens once on the first launch of a new version.
  const [whatsNew, closeWhatsNew] = useWhatsNewOnLaunch(!appLocation || appLocation.needsMove)
  // Keep Help mounted after its first opening so a half-written report survives closing.
  const [help, setHelp] = useState<boolean>()

  const setView = (next: MainView): void => {
    if (next === 'settings' && demoStops('Settings')) return
    if (next !== 'settings') lastView.current = next
    setViewState(next)
  }
  const openSettings = (tab: SettingsTabName): void => {
    void setStoredTab(tab)
    setView('settings')
  }
  const openNotebook = (entryId?: string): void => {
    setView('notebook')
    if (entryId) setEditing(entryId)
  }

  // A switch of dictionary engine reloads this window; it records where Settings was first.
  const tabNow = useRef(settingsTab)
  const viewNow = useRef(view)
  useEffect(() => {
    tabNow.current = settingsTab
    viewNow.current = view
  }, [settingsTab, view])
  // One native makes once a download is ready ("Use when downloaded") is announced just before
  // the reload: this window comes back on the view it is on.
  useEffect(() => {
    let unlisten: (() => void) | null = null
    let alive = true
    listen<{ engine?: unknown }>(SWITCH_EVENT, ({ payload }) => {
      const engine = payload?.engine
      if (
        engine === 'yomitan' ||
        engine === 'hachidori' ||
        engine === 'tenten' ||
        engine === 'fushi' ||
        engine === 'owotan'
      )
        rememberEngineSwitch(engine, 'here')
    })
      .then((stop) => (alive ? (unlisten = stop) : stop()))
      .catch(() => undefined)
    return () => {
      alive = false
      unlisten?.()
    }
  }, [])
  useEffect(
    () =>
      registerMainRoute(() => ({
        view: viewNow.current,
        tab: tabNow.current,
        back: lastView.current,
        scrollTop: settingsScroll.current?.scrollTop ?? 0
      })),
    []
  )
  // ...and puts the Settings page back where it was scrolled to, once, before the first paint.
  useLayoutEffect(() => {
    const top = engineSwitchRecord()?.scrollTop ?? 0
    const scroller = settingsScroll.current
    if (!top || !scroller) return
    scroller.scrollTop = top
    // Sections that render from a setting still loading can be short on the first frame.
    const frame = requestAnimationFrame(() => {
      if (scroller.scrollTop < top) scroller.scrollTop = top
    })
    return () => cancelAnimationFrame(frame)
  }, [])
  // Another Settings page starts at its top, as each page does in the Settings window.
  const shownTab = useRef(settingsTab)
  useLayoutEffect(() => {
    if (shownTab.current === settingsTab) return
    shownTab.current = settingsTab
    if (settingsScroll.current) settingsScroll.current.scrollTop = 0
  }, [settingsTab])

  // Other windows (the tray, a pop-up) ask for Settings by event; the page is already stored.
  useEffect(() => {
    const pending = listen('main:show-settings', () => {
      if (demoStops('Settings')) return
      void changeMini(false).then(() => setViewState('settings'))
    })
    return () => void pending.then((stop) => stop())
  }, [changeMini])

  // ...and for one of the main views (`kimochi open log|notebook|anki`, cli/server.rs), which also
  // leaves Settings.
  useEffect(() => {
    const pending = listen<{ view?: string }>('main:show-view', ({ payload }) => {
      const next = payload?.view
      if (next !== 'log' && next !== 'notebook' && next !== 'anki') return
      void changeMini(false).then(() => setViewState(next))
    })
    return () => void pending.then((stop) => stop())
  }, [changeMini])

  // ...and for a new source: the sidebar's Change source menu, opened on its window grid.
  const [chooseRequest, setChooseRequest] = useState(0)
  useEffect(() => {
    const pending = listen('main:choose-source', () => {
      if (gaming) {
        setViewState('source')
      } else {
        void changeMini(false)
        void setSidebar(true)
        setViewState((current) => (current === 'settings' ? lastView.current : current))
      }
      setChooseRequest((count) => count + 1)
    })
    return () => void pending.then((stop) => stop())
  }, [setSidebar, changeMini, gaming])

  // ⌘1 to ⌘4 and ⌘, switch views (Ctrl+1 to Ctrl+4 and Ctrl+, off macOS).
  useEffect(() => {
    const onKey = (event: KeyboardEvent): void => {
      if (!isPrimaryModifier(event, capabilities)) return
      if (event.key === '1') setView('log')
      else if (event.key === '2') setView('notebook')
      else if (event.key === '3') setView('anki')
      else if (event.key === '4') setView('stats')
      else if (event.key === ',') setView('settings')
      else return
      event.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [capabilities])

  return (
    <ReaderHost>
      <LogActionsProvider>
        <TitleBarPortal>
          {!mini && !gaming && (
            <Tooltip content={sidebar ? 'Hide sidebar' : 'Show sidebar'}>
              <IconButton
                label={sidebar ? 'Hide sidebar' : 'Show sidebar'}
                size="sm"
                className="main-sidebar-toggle"
                data-sound={sidebar ? 'sidebar-hide' : 'sidebar-show'}
                onClick={() => void setSidebar(!sidebar)}
              >
                <PanelLeft />
              </IconButton>
            </Tooltip>
          )}
          {!gaming && (
            <IconButton label={mini ? 'Expand Kimochi' : 'Mini mode'} size="sm" onClick={() => void changeMini(!mini)}>
              {mini ? <Maximize2 /> : <Minimize2 />}
            </IconButton>
          )}
          <span className="main-title" aria-hidden="true">
            <KimochiLogo size={16} />
            <span>Kimochi</span>
          </span>
          {/* Not on the site's demo: its forms would send real reports. */}
          {!inDemo() && (
            <Tooltip content="Help">
              <IconButton label="Help" size="sm" className="main-help" onClick={() => setHelp(true)}>
                <CircleHelp />
              </IconButton>
            </Tooltip>
          )}
        </TitleBarPortal>
        {miniError && (
          <div role="alert" className="native-panel-error" onClick={() => setMiniError(null)}>
            {miniError}
          </div>
        )}
        <div className="main-frame">
          {error && (
            <div className="native-panel-error" role="status" onClick={dismissError} title="Dismiss">
              {error}
            </div>
          )}
          {/* Gaming Mode: the tabs span the window, with Settings' page list under them. */}
          {gaming && <ViewTabs view={view} onView={setView} gaming />}
          <div className="main-layout">
            {(gaming ? view === 'settings' : sidebar || mini) && (
              <MainSidebar
                width={sidebarWidth}
                onResize={setSidebarWidth}
                view={mini && !gaming ? 'log' : view}
                mini={mini && !gaming}
                onChooseSource={() => {
                  void changeMini(false).then(() => {
                    void setSidebar(true)
                    setViewState(lastView.current)
                    setChooseRequest((count) => count + 1)
                  })
                }}
                controller={controller}
                onOpenSourceSettings={() => {
                  void changeMini(false).then(() => openSettings('sources'))
                }}
                chooseRequest={chooseRequest}
                settingsTab={settingsTab}
                onSettingsTab={(tab) => {
                  void changeMini(false).then(() => openSettings(tab))
                }}
                // Gaming Mode: Settings is a tab, so there is nothing to go back to.
                onBack={gaming ? undefined : () => setView(lastView.current)}
              />
            )}
            <div className="main-view" style={mini && !gaming ? { display: 'none' } : undefined}>
              {!gaming && view !== 'settings' && <ViewTabs view={view} onView={setView} />}
              {gaming && view === 'source' && (
                <LazyGamingSourceView
                  controller={controller}
                  onOpenSettings={openSettings}
                  chooseRequest={chooseRequest}
                />
              )}
              <Transcript visible={view === 'log'} onOpenNotebook={openNotebook} />
              {view === 'notebook' && (
                <Notebook
                  editingId={editing}
                  onEdit={setEditing}
                  onCloseEditor={() => setEditing(null)}
                  onShowLog={() => setView('log')}
                />
              )}
              {view === 'anki' && <AnkiCards />}
              {view === 'stats' && <Stats />}
              {view === 'settings' && (
                <LazyReaderSettingsProvider>
                  <div ref={settingsScroll} className="settings-page-scroll main-settings">
                    <LazySettingsPageFor tab={settingsTab} />
                  </div>
                </LazyReaderSettingsProvider>
              )}
            </div>
          </div>
        </div>
        {whatsNew && <LazyWhatsNewDialog open view={whatsNew} onOpenChange={(open) => !open && closeWhatsNew()} />}
        {appLocation?.needsMove && !appLocation.dismissed && <LazyMoveToApplicationsDialog location={appLocation} />}
        {!inDemo() && flatpakOverlayBlocked(capabilities) && <LazyFlatpakLimitsDialog />}
        {!inDemo() && help !== undefined && <LazyHelpDialog open={help} onOpenChange={setHelp} />}
        {!inDemo() && capabilities.os === 'windows' && <LazyElevationDialog />}
        <BootReady label="log" />
        <PreloadViews />
      </LogActionsProvider>
    </ReaderHost>
  )
}
