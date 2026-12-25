/**
 * The Log: Super Texthooker's transcript, and the host gate that starts its session owner. The
 * main window (`frontend/main/MainPanel.tsx`) composes these with its sidebar and the Notebook.
 */
import {
  Fragment,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode
} from 'react'
import { onDemand } from '../shell/onDemand'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { AArrowDown, AArrowUp, ChevronUp, ScrollText, X } from 'lucide-react'
import {
  Bar,
  BarSpacer,
  Button,
  Callout,
  EmptyState,
  IconButton,
  isComposing,
  Spinner,
  StatusDot,
  Tooltip,
  type Tone
} from '@kit'
import './log.css'
import { LineRow } from './components/LineRow'
import { dayLabel, dayStarts } from './lib/logDays'
import { getExplainState, subscribeExplainState } from './lib/explain'
import { useOpenShot } from './lib/screenshots'
import { StatsFooter } from './components/StatsFooter'
import { LogMoreMenu } from './components/LogMoreMenu'
import { LineContextMenu } from './components/LineActionsMenu'
import { AddNote } from './components/AddNote'
import { useAddNoteHotkey } from './hooks/useAddNoteHotkey'
import { SessionMenu } from '../main/SessionMenu'
import { ActivityTicker } from './components/ActivityTicker'
import { SelectionBar } from './components/SelectionBar'
import { useLogSelection } from './hooks/useLogSelection'
import { useLogFollow } from './hooks/useLogFollow'
import { followThreshold } from './lib/logFollow'
import { currentSelection, lineKey, prune, selectRange, setSelection, stopSelecting, toggle } from './lib/logSelection'
import { useActivity } from '../bridge/activity'
import { useViewState } from '../bridge/state'
import { onEditModalRequest } from './lib/editModal'
import { getSettings, onSettingsChange, updateSettings } from './lib/settings'
import { getSnapshot, subscribe } from './bridge'
import { isHostCoreReady, startHost, startHostForLog } from './host'
import { useClipboardPoll } from './hooks/useClipboardPoll'
import { useWebSocketInput } from './hooks/useWebSocketInput'
import { useTextHookInput } from './hooks/useTextHookInput'
import type { SocketStatus } from './websocket-input'
import { useScanMode } from './hooks/useScanMode'
import { useLineHotkeys } from './hooks/useLineHotkeys'
import { onLogDoubleClick, onLogMouseDown, stopEditing } from './lib/lineEdit'
import { onRevealRequest, pendingReveal, requestNotesFilter, takeReveal } from './lib/noteNav'
import { isNote } from './lib/types'
import { suppressPanelLookups, usePanelDictionary } from '../shell/panelDictionary'
import { openSettings, panel } from '../bridge/tauri'
import { useAccount } from '../bridge/account'
import { translationAvailable } from '../../ui/account'
import { isEngineRejection } from '../../ui/engine-rejection.js'
import { useTextLang } from '../bridge/useTextLang'

const LazyExplainModal = onDemand(async () => ({ default: (await import('./components/ExplainModal')).ExplainModal }))
const LazyAddToNotebookModal = onDemand(async () => ({
  default: (await import('./components/AddToNotebookModal')).AddToNotebookModal
}))
const LazyScreenshotViewer = onDemand(async () => ({
  default: (await import('./components/ScreenshotViewer')).ScreenshotViewer
}))

/** Lines the Log shows at a time ("Show earlier lines" adds as many again). */
const PAGE_LINES = 100
/** Lines in the Log's first frame, before the rest of the page is laid out. */
const FIRST_FRAME_LINES = 30

/** Starts the session owner, then renders its children; shows progress or the failure meanwhile. */
export function ReaderHost({ children }: { children: ReactNode }) {
  const [ready, setReady] = useState(isHostCoreReady)
  const [error, setError] = useState('')
  useEffect(() => {
    const fail = (event: PromiseRejectionEvent) => {
      // The dictionary engine's own hiccups are logged by its host, not shown (engine-rejection.js).
      if (!isEngineRejection(event.reason)) setError(String(event.reason))
    }
    window.addEventListener('unhandledrejection', fail)
    return () => window.removeEventListener('unhandledrejection', fail)
  }, [])

  useEffect(() => {
    let active = true
    void startHostForLog()
      .then(() => {
        if (active) setReady(true)
        // A late notebook or listener failure must still reach the error screen.
        return startHost()
      })
      .catch((e) => {
        if (active) {
          setError(String(e))
          setReady(false)
        }
      })
    return () => {
      active = false
    }
  }, [])
  if (!ready)
    return error ? (
      <div className="log-loading-error">
        <Callout tone="danger">{error}</Callout>
      </div>
    ) : (
      <div role="status" className="log-loading">
        <Spinner label="Loading" />
        Loading the log…
      </div>
    )
  return children
}

interface TranscriptProps {
  /** Shows the Notebook, with one entry open when an id is given. */
  onOpenNotebook: (entryId?: string) => void
  /** False while another view covers the Log; its intake and lookups keep running. */
  visible: boolean
}

export function Transcript({ onOpenNotebook, visible }: TranscriptProps) {
  const textLang = useTextLang()
  const snap = useSyncExternalStore(subscribe, getSnapshot)
  const [settings, setSettings] = useState(getSettings)
  // Translate is offered when the chosen provider can be used: a DeepL key, or Kimochi Cloud.
  const { cloud } = useAccount()
  const translateEnabled = translationAvailable(settings.translationProvider, settings.deeplApiKey, cloud)
  const [error, setError] = useState('')
  useEffect(() => {
    const fail = (event: PromiseRejectionEvent) => {
      // The dictionary engine's own hiccups are logged by its host, not shown (engine-rejection.js).
      if (!isEngineRejection(event.reason)) setError(String(event.reason))
    }
    window.addEventListener('unhandledrejection', fail)
    return () => window.removeEventListener('unhandledrejection', fail)
  }, [])

  const [addText, setAddText] = useState<string | null>(null)
  const explainOpen = useSyncExternalStore(subscribeExplainState, () => getExplainState() !== null)
  const openShot = useOpenShot()
  const hasActivity = useActivity().length > 0
  // Auto OCR running: the ticker then just says so (and the Log keeps room for it).
  // It stays on with no source chosen (the last one closed), but nothing is running then.
  const view = useViewState().state
  const autoOcr = Boolean(view.autoOcrEnabled && view.source) && settings.inputSource === 'ocr'
  // The scan feed is OCR's (a hooked game's lines speak for themselves: then it only says why a
  // scan read nothing into the Log), and it can be turned off.
  const showTicker = settings.showActivityTicker
  // The first frame lays out only the newest lines (laying out a full page of furigana held the
  // window's first frame back by ~130 ms); the rest follow right after it, below the fold.
  const [shown, setShown] = useState(FIRST_FRAME_LINES)
  useEffect(() => {
    const frame = requestAnimationFrame(() => setTimeout(() => setShown((n) => Math.max(n, PAGE_LINES)), 0))
    return () => cancelAnimationFrame(frame)
  }, [])
  const apiMode = settings.dictionaryMode === 'custom-api'
  const lookup = usePanelDictionary(!apiMode)
  // Selection mode (lib/logSelection.ts): rows are picked, not read, so nothing is looked up.
  const selection = useLogSelection()
  const selecting = selection.active
  // New lines keep the Log at its end while the reader is at or near it (hooks/useLogFollow.ts);
  // picking rows holds it still, so nothing moves under the pointer.
  const { scroll, following, setFollowing, toEnd, settle, onScroll } = useLogFollow(
    '.log-lines',
    followThreshold(settings.fontSizePx),
    selecting
  )

  useEffect(() => onSettingsChange(setSettings), [])
  const openNotebook = useRef(onOpenNotebook)
  useLayoutEffect(() => {
    openNotebook.current = onOpenNotebook
  })
  useEffect(() => onEditModalRequest((entryId) => openNotebook.current(entryId)), [])
  useEffect(() => {
    const listeners = [
      listen<{ message: string }>('reader:error', (e) => setError(e.payload.message)),
      listen<{ entryId: string }>('notebook:edit-request', (e) => {
        void invoke('hide_popover')
        openNotebook.current(e.payload.entryId)
        // Gaming Mode shows one app: from the overlay's card, this window is behind the game.
        if ((window as { __KIMOCHI_PLATFORM__?: { gamescope?: boolean } }).__KIMOCHI_PLATFORM__?.gamescope)
          void panel('log', 'show')
      })
    ]
    return () => {
      for (const pending of listeners) void pending.then((stop) => stop())
    }
  }, [])
  const [inputStatus, setInputStatus] = useState<SocketStatus | null>(null)
  const [dismissedDictionaryWarning, dismissDictionaryWarning] = useState<string | null>(null)
  if (lookup.status === 'ready' && dismissedDictionaryWarning !== null) dismissDictionaryWarning(null)
  const socketStatus = useCallback((status: SocketStatus | null) => setInputStatus(status), [])
  useClipboardPoll()
  useWebSocketInput(socketStatus)
  useTextHookInput()
  useScanMode(apiMode && !selecting)
  useLineHotkeys(!selecting)
  useAddNoteHotkey(visible && !selecting)
  // While selecting, the dictionary looks nothing up in the Log: not the engine under the pointer
  // or for the controller (`suppressPanelLookups`), not the Yomitan API's Shift scan (above), and
  // the transcript is `data-no-scan` as well. A pop-up already open closes. On the way out every
  // lookup comes back as it was. An edit still open closes (opening the line's menu has already
  // saved it, as any click away does).
  useLayoutEffect(() => {
    suppressPanelLookups(selecting)
    if (!selecting) return
    stopEditing()
    void invoke('hide_popover').catch(() => undefined)
    window.getSelection()?.removeAllRanges()
    // The bar takes the ticker's room at the foot: the newest line stays in view above it.
    if (following()) toEnd(true)
  }, [selecting, following, toEnd])
  useEffect(() => () => suppressPanelLookups(false), [])
  // Escape leaves selection mode (a dialog or menu open over the Log takes its own Escape).
  useEffect(() => {
    if (!selecting || !visible) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || isComposing(e)) return
      if (document.querySelector('[role="menu"], [role="dialog"], [role="alertdialog"]')) return
      e.preventDefault()
      stopSelecting()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [selecting, visible])
  // Another view covers the Log: the selection goes with it.
  useEffect(() => {
    if (!visible) stopSelecting()
  }, [visible])
  // Lines deleted elsewhere (the other window, Sync) leave the selection; the Log cleared ends it.
  useEffect(() => {
    if (!currentSelection().active) return
    if (!snap.lines.length) return stopSelecting()
    setSelection(prune(currentSelection(), new Set(snap.lines.map(lineKey))))
  }, [snap.lines])
  // Another session opened (chosen here, or switched to for a browser tab's lines): start at
  // its newest line, wherever the last one was scrolled to. A new line, or the last line read
  // again (OCR's fuller reading of it), follows by its id and text: at the line limit a line in
  // means the oldest out, so the count stays the same.
  const shownSession = useRef(snap.sessions.activeId)
  const tail = snap.lines.at(-1)
  const tailKey = tail ? `${tail.id}:${tail.text}` : ''
  useLayoutEffect(() => {
    if (shownSession.current !== snap.sessions.activeId) {
      shownSession.current = snap.sessions.activeId
      setFollowing(true)
      // Another session's lines: nothing in them was selected.
      stopSelecting()
      // Its lines are numbered afresh: an edit open in the last session is not one of them.
      stopEditing()
    }
    settle()
  }, [snap.lines.length, tailKey, snap.sessions.activeId, shown, setFollowing, settle])
  const changeFont = (delta: number) =>
    void updateSettings({
      fontSizePx: Math.max(12, Math.min(48, settings.fontSizePx + delta))
    })
  const statusTone: Record<SocketStatus['state'], Tone> = {
    connected: 'ok',
    connecting: 'warn',
    retrying: 'warn',
    invalid: 'danger'
  }
  // Show in Log (a note in the Notebook): once the Log shows, lay out lines back to that one,
  // centre it and mark it for a moment. Following new lines stops, so it stays where it is.
  const [revealing, setRevealing] = useState(pendingReveal)
  useEffect(() => onRevealRequest(() => setRevealing(pendingReveal())), [])
  useLayoutEffect(() => {
    if (!revealing || !visible) return
    const index = snap.lines.findIndex((line) => line.uid === revealing)
    const done = () => {
      takeReveal()
      setRevealing(null)
    }
    if (index === -1) return done()
    setFollowing(false)
    const need = snap.lines.length - index
    if (shown < need) {
      // Lay out back to the line first; this effect scrolls to it on the next pass.
      // eslint-disable-next-line react-hooks/set-state-in-effect
      setShown(need)
      return
    }
    done()
    const row = scroll.current?.querySelector<HTMLElement>(`.log-lines [data-line-id="${snap.lines[index].id}"]`)
    if (!row) return
    row.scrollIntoView({ block: 'center' })
    row.removeAttribute('data-flash')
    void row.offsetWidth
    row.setAttribute('data-flash', '')
    window.setTimeout(() => row.removeAttribute('data-flash'), 2000)
  }, [revealing, visible, shown, snap.lines, scroll, setFollowing])
  const noteCount = useMemo(() => snap.lines.filter(isNote).length, [snap.lines])

  const shownLines = snap.lines.slice(-shown)
  // A divider above each day's first line, once the session spans more than one day.
  const newDays = dayStarts(snap.lines, shownLines)

  return (
    <div className="texthooker app-root log-root" hidden={!visible}>
      {inputStatus && (
        <div role="status" className="log-status">
          <StatusDot tone={statusTone[inputStatus.state]} />
          <span>{inputStatus.message}</span>
        </div>
      )}
      {(error || (!apiMode && lookup.status === 'unavailable' && lookup.message !== dismissedDictionaryWarning)) && (
        <div className="log-callouts">
          {error && (
            <Callout tone="danger">
              <span className="log-callout-row">
                <span>{error}</span>
                <Button variant="ghost" size="sm" onClick={() => setError('')}>
                  Dismiss
                </Button>
              </span>
            </Callout>
          )}
          {!apiMode && lookup.status === 'unavailable' && lookup.message !== dismissedDictionaryWarning && (
            <Callout tone="warn">
              <span className="log-callout-row">
                <span>Dictionary: {lookup.message}</span>
                <IconButton
                  label="Dismiss dictionary warning"
                  size="sm"
                  onClick={() => dismissDictionaryWarning(lookup.message)}
                >
                  <X />
                </IconButton>
              </span>
            </Callout>
          )}
        </div>
      )}
      <div
        className="log-transcript-frame"
        data-activity={selecting || (showTicker && (hasActivity || autoOcr)) || undefined}
      >
        <main ref={scroll} onScroll={onScroll} className="log-transcript">
          {!snap.lines.length && (
            <EmptyState
              className="log-empty"
              icon={<ScrollText />}
              title="No lines yet"
              actions={
                <Button size="sm" onClick={() => void openSettings('sources')}>
                  Source settings
                </Button>
              }
            >
              Choose a source in the sidebar.
            </EmptyState>
          )}
          {snap.lines.length > shown && (
            <div className="log-earlier">
              <Button variant="ghost" size="sm" onClick={() => setShown((n) => n + PAGE_LINES)}>
                <ChevronUp />
                Show earlier lines
              </Button>
            </div>
          )}
          <LineContextMenu lines={snap.lines} translateEnabled={translateEnabled} onAddToNotebook={setAddText}>
            <div
              className="jp-text scan-region log-lines"
              data-selecting={selecting || undefined}
              data-no-scan={selecting || undefined}
              aria-multiselectable={selecting || undefined}
              // Selecting: a click on a row (or its checkbox, or Space on it) toggles it, and
              // Shift+click selects from the row last clicked. Nothing on the row reacts to the
              // click itself (a notebook chip, a note's Show more, a screenshot).
              onClickCapture={(e) => {
                if (!currentSelection().active) return
                e.preventDefault()
                e.stopPropagation()
                const row = (e.target as Element).closest<HTMLElement>('[data-line-id]')
                const line = row && snap.lines.find((l) => String(l.id) === row.dataset.lineId)
                if (!line) return
                const key = lineKey(line)
                setSelection(
                  e.shiftKey
                    ? selectRange(currentSelection(), key, snap.lines.map(lineKey))
                    : toggle(currentSelection(), key)
                )
              }}
              onMouseDownCapture={(e) => {
                // No text selection from a Shift+click, and no focus moving onto the text.
                if (currentSelection().active && !(e.target as Element).closest('.line-select')) e.preventDefault()
              }}
              onDoubleClick={(e) => {
                if (!selecting) onLogDoubleClick(e, snap.lines)
              }}
              onMouseDown={selecting ? undefined : onLogMouseDown}
              translate="no"
              lang={textLang}
              style={{ fontSize: settings.fontSizePx }}
            >
              {shownLines.map((line, i) => (
                <Fragment key={`${snap.sessions.activeId}:${line.id}`}>
                  {newDays.has(i) && (
                    <div className="log-day" role="separator" aria-label={dayLabel(line.ts)}>
                      <span>{dayLabel(line.ts)}</span>
                    </div>
                  )}
                  <LineRow line={line} translateEnabled={translateEnabled} />
                </Fragment>
              ))}
              <AddNote />
            </div>
          </LineContextMenu>
        </main>
        {selecting ? (
          <SelectionBar lines={snap.lines} selection={selection} />
        ) : (
          showTicker && <ActivityTicker visible={visible} auto={autoOcr} hooked={settings.inputSource === 'hook'} />
        )}
      </div>
      <Bar position="bottom">
        <StatsFooter
          lineCount={snap.lines.length - noteCount}
          noteCount={noteCount}
          onOpenNotes={() => {
            requestNotesFilter()
            onOpenNotebook()
          }}
        />
        <BarSpacer />
        <div className="log-bar-actions">
          <Tooltip content="Smaller text">
            <IconButton
              label="Smaller text"
              size="sm"
              disabled={settings.fontSizePx <= 12}
              onClick={() => changeFont(-1)}
            >
              <AArrowDown />
            </IconButton>
          </Tooltip>
          <Tooltip content="Larger text">
            <IconButton
              label="Larger text"
              size="sm"
              disabled={settings.fontSizePx >= 48}
              onClick={() => changeFont(1)}
            >
              <AArrowUp />
            </IconButton>
          </Tooltip>
          <span className="log-bar-divider" aria-hidden />
          <SessionMenu />
          <LogMoreMenu />
        </div>
      </Bar>
      {addText !== null && <LazyAddToNotebookModal text={addText} onClose={() => setAddText(null)} />}
      {explainOpen && <LazyExplainModal />}
      {openShot && <LazyScreenshotViewer />}
    </div>
  )
}
