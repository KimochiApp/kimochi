/**
 * ADAPTED from `src/renderer/src/windows/panel/PanelApp.tsx`.
 *
 * Reproduces the native title bar: title, pin / minimize / close, a compact 28 px frame for every
 * panel, and the controller's content-height autosize.
 *
 * Deltas:
 *  - the snapshot-over-IPC plumbing is gone; each window renders its own panel directly and reads
 *    shared state from the bridge;
 *  - dragging calls `panel(label, 'drag')` rather than relying on `-webkit-app-region: drag`, so
 *    the first click in an INACTIVE window still starts a drag (the POC's user-confirmed fix);
 *  - `useNativeHover()` supplies hover and cursor feedback while the window is inactive, except on
 *    Windows (see below);
 *  - with verbose logging on, pointer diagnostics go to the log (`ui/pointer-diagnostics.js`).
 */
import { WindowErrorBoundary } from './WindowErrorBoundary'
import { useCallback, useEffect, useRef, useState, type JSX, type ReactNode } from 'react'
import { AppWindow, Columns2, Copy, Minus, Pin, PinOff, Square, Volume2, VolumeX, X } from 'lucide-react'
import { nativeError, panel, panelContentHeight, onEvent, quitApp } from '../bridge/tauri'
import type { PanelStateEvent } from '../bridge/types'
import { useGamingControls } from './useGamingControls'
import { useNativeHover } from './useNativeHover'
import { TitleBarSlotContext } from './titleBarSlot'
import { useSetting } from '../bridge/useSetting'
import { recordingAudio } from '@ui/sounds'
import { installPointerDiagnostics } from '@ui/pointer-diagnostics.js'
import { isGamingMode, useCapabilities } from '../bridge/capabilities'

interface PanelShellProps {
  label: string
  title: string
  /** Sizes the window to its content (fixed-size panels only). */
  mini?: boolean
  /** Leave the title text out of the title bar: the panel fills it through `TitleBarPortal`. */
  hideTitle?: boolean
  children: ReactNode
}

export default function PanelShell({
  label,
  title,
  mini = false,
  hideTitle = false,
  children
}: PanelShellProps): JSX.Element {
  const [slot, setSlot] = useState<HTMLDivElement | null>(null)
  const panelRef = useRef<HTMLDivElement>(null)
  const [pinned, setPinned] = useState(false)
  // Whether the window can be maximized (a resizable window, not the main window in Mini mode)
  // and is: the maximize button shows only then, and its icon follows.
  const [resizable, setResizable] = useState(false)
  const [maximized, setMaximized] = useState(false)
  // Hyprland only: whether the window floats (null elsewhere). Omarchy's floating workspaces put a
  // title bar of the compositor's on floating windows, with a button that tiles them; Kimochi keeps
  // that bar off its windows (it would be a second one), so this one tiles and floats instead.
  const [floating, setFloating] = useState<boolean | null>(null)
  const [compact, setCompact] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [soundEffects, setSoundEffects] = useSetting<boolean>('soundEffects', true)
  const soundOn = soundEffects !== false
  // While sentence audio records, sound effects are off whatever this says: no speaker to press.
  const [sentenceAudio] = useSetting<unknown>('sentenceAudio', null)
  const recording = recordingAudio(sentenceAudio)

  const capabilities = useCapabilities()
  // Not on Windows: WebView2 keeps `:hover` and the cursor up to date in an inactive window
  // itself, so the bridge only adds a second highlight, and a wrong one whenever the system cursor
  // and the page's last pointer differ (a pen tablet in range is a pointer of its own).
  useNativeHover(capabilities.os !== 'windows')
  const controllerNote = useGamingControls(label)
  const gaming = isGamingMode(capabilities)
  // Gaming Mode: a long press is a right-click, and WebKitGTK's context menu (Back, Reload…) takes a
  // grab Gamescope never lets go of, leaving every Kimochi window untappable. Nothing here needs it.
  useEffect(() => {
    if (!gaming) return
    const block = (event: Event): void => event.preventDefault()
    document.addEventListener('contextmenu', block, true)
    return () => document.removeEventListener('contextmenu', block, true)
  }, [gaming])
  useEffect(() => installPointerDiagnostics(`panel:${label}`, { label }), [label])

  useEffect(() => {
    document.title = title
  }, [title])

  useEffect(() => {
    let active = true
    panel(label, 'inspect')
      .then((info) => {
        if (!active) return
        setPinned(Boolean(info?.pinned))
        setResizable(Boolean(info?.resizable))
        setMaximized(Boolean(info?.maximized))
        setFloating(typeof info?.floating === 'boolean' ? info.floating : null)
        setCompact(Boolean(info?.mini))
      })
      .catch(() => {
        /* The window may not be registered yet; the panel:state event corrects this. */
      })
    let unlisten: (() => void) | undefined
    onEvent<PanelStateEvent>('panel:state', (payload) => {
      if (payload?.label !== label) return
      setPinned(Boolean(payload.pinned))
      if (payload.maximized !== undefined && payload.maximized !== null) setMaximized(Boolean(payload.maximized))
      if (payload.mini !== undefined && payload.mini !== null) setCompact(Boolean(payload.mini))
    })
      .then((stop) => {
        if (active) unlisten = stop
        else stop()
      })
      .catch(() => undefined)
    return () => {
      active = false
      unlisten?.()
    }
  }, [label])

  // Maximized or restored some other way (the desktop's own shortcut, a snap to the edge), or
  // tiled or floated by Hyprland's own key: the buttons follow, read again once a resize settles.
  useEffect(() => {
    if (!resizable) return
    let timer = 0
    const onResize = (): void => {
      window.clearTimeout(timer)
      timer = window.setTimeout(() => {
        panel(label, 'inspect')
          .then((info) => {
            setMaximized(Boolean(info?.maximized))
            if (typeof info?.floating === 'boolean') setFloating(info.floating)
          })
          .catch(() => undefined)
      }, 300)
    }
    window.addEventListener('resize', onResize)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('resize', onResize)
    }
  }, [label, resizable])

  // Fixed-size panels only: report rendered height so the native window hugs its menu rows.
  useEffect(() => {
    const element = panelRef.current
    if (!mini || !element) return
    let last = 0
    const measure = (): void => {
      const height = Math.ceil(element.getBoundingClientRect().height)
      if (height !== last && height > 0) {
        last = height
        panelContentHeight(label, height).catch(() => undefined)
      }
    }
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    measure()
    return () => observer.disconnect()
  }, [mini, label])

  const canMaximize = !gaming && !mini && !compact && resizable
  const canFloat = canMaximize && floating !== null
  const headerRef = useRef<HTMLElement>(null)
  const run = useCallback(
    (action: 'pin' | 'unpin' | 'minimize' | 'maximize' | 'float' | 'hide' | 'drag') => {
      // The icon flips on the click; the reply confirms it (or reverts it on failure below).
      if (action === 'pin' || action === 'unpin') setPinned(action === 'pin')
      panel(label, action)
        .then((info) => {
          if (action === 'pin' || action === 'unpin') setPinned(Boolean(info?.pinned))
          if (action === 'maximize') setMaximized(Boolean(info?.maximized))
          if (action === 'float' && typeof info?.floating === 'boolean') setFloating(info.floating)
          setError(null)
        })
        .catch((caught) => {
          if (action === 'pin' || action === 'unpin') setPinned(action !== 'pin')
          setError(nativeError(caught).message)
        })
    },
    [label]
  )

  // A DOM listener, not React's onMouseDown: controls a panel portals into the title bar belong to
  // the panel's React tree, so their events never reach a React handler on the header. Anything
  // that is not a control starts a window drag.
  useEffect(() => {
    const header = headerRef.current
    if (!header) return
    const onMouseDown = (event: MouseEvent): void => {
      if (event.button !== 0) return
      const target = event.target as HTMLElement
      if (target.closest('button, [role="button"], [role="radio"], a, input, select, textarea')) return
      run('drag')
    }
    // A double click on the title bar maximizes or restores, as on every desktop.
    const onDoubleClick = (event: MouseEvent): void => {
      const target = event.target as HTMLElement
      if (!canMaximize || target.closest('button, [role="button"], [role="radio"], a, input, select, textarea')) return
      run('maximize')
    }
    header.addEventListener('mousedown', onMouseDown)
    header.addEventListener('dblclick', onDoubleClick)
    return () => {
      header.removeEventListener('mousedown', onMouseDown)
      header.removeEventListener('dblclick', onDoubleClick)
    }
  }, [run, canMaximize])

  return (
    <div ref={panelRef} className={`native-panel native-panel-${label}`}>
      <header ref={headerRef} className="native-titlebar">
        {hideTitle ? null : <span className="native-titlebar-title">{title}</span>}
        <div ref={setSlot} className="native-titlebar-slot" />
        <div className="native-window-actions">
          {/* The same setting as Settings → General → Sound effects. Muting is silent; turning
              sound back on plays its own sound, the one that plays while the setting is off.
              Hidden while sentence audio records (no sound effect plays then). */}
          {!recording && (
            <button
              title={soundOn ? 'Mute sound effects' : 'Turn on sound effects'}
              aria-label={soundOn ? 'Mute sound effects' : 'Turn on sound effects'}
              data-sound={soundOn ? 'none' : 'sound-on'}
              onClick={() => void setSoundEffects(!soundOn)}
            >
              {soundOn ? <Volume2 /> : <VolumeX />}
            </button>
          )}
          {/* Gaming Mode windows fill the screen on their own: nothing to keep on top or minimize. */}
          {!gaming && (
            <button
              title={pinned ? 'Unpin window' : 'Keep on top'}
              aria-label={pinned ? 'Unpin window' : 'Keep on top'}
              aria-pressed={pinned}
              className="native-pin"
              onClick={() => run(pinned ? 'unpin' : 'pin')}
            >
              {pinned ? <Pin /> : <PinOff />}
            </button>
          )}
          {!gaming && (
            <button aria-label="Minimize window" title="Minimize" onClick={() => run('minimize')}>
              <Minus />
            </button>
          )}
          {canFloat && (
            <button
              aria-label={floating ? 'Tile window' : 'Float window'}
              title={floating ? 'Tile' : 'Float'}
              className="native-float"
              onClick={() => run('float')}
            >
              {floating ? <Columns2 /> : <AppWindow />}
            </button>
          )}
          {canMaximize && (
            <button
              aria-label={maximized ? 'Restore window size' : 'Maximize window'}
              title={maximized ? 'Restore' : 'Maximize'}
              className="native-maximize"
              onClick={() => run('maximize')}
            >
              {maximized ? <Copy /> : <Square />}
            </button>
          )}
          {/* The main window is the app: closing it quits. Every other window just hides. */}
          <button
            aria-label={label === 'log' ? 'Quit Kimochi' : 'Close window'}
            title={label === 'log' ? 'Quit Kimochi' : 'Close'}
            onClick={() =>
              label === 'log' ? void quitApp().catch((caught) => setError(nativeError(caught).message)) : run('hide')
            }
          >
            <X />
          </button>
        </div>
      </header>
      {error && (
        <div className="native-panel-error" role="status">
          {error}
        </div>
      )}
      {controllerNote && (
        <div className="native-panel-note" role="status">
          {controllerNote}
        </div>
      )}
      <main className="native-content">
        <TitleBarSlotContext.Provider value={slot}>
          <WindowErrorBoundary window={label}>{children}</WindowErrorBoundary>
        </TitleBarSlotContext.Provider>
      </main>
    </div>
  )
}
