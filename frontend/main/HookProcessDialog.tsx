/**
 * Hook another process (#459): for a game shown through another app's window (gamescope
 * upscaling it, ShaderGlass drawing it through shaders), the reader picks the game's own process
 * from those running. The game is linked to the window's program (`hookWindow`,
 * ui/hook-games.ts), by file name, so the link holds on later launches wherever either is
 * installed; choosing a window of that program then hooks the game while it runs
 * (text_hook/through.rs).
 *
 * Opened from the source panel, for the chosen window (`sourceId`: native names its program), and
 * from Settings → Text Hooker → a game → Advanced, for that game's program (`app`).
 */
import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { AppWindow, RefreshCw } from 'lucide-react'
import { Badge, Button, Dialog, DialogContent, EmptyState, IconButton, Input, Spinner } from '@kit'
import { texthookProcesses, type HookProcess } from '../bridge/textHook'
import { exeTitle, programName, updateHookGame, withHookWindow } from './hookGames'
import './hook-process.css'

interface Props {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The window whose program the game is linked to. */
  sourceId?: string | null
  /** That program, when it is known already (a game's page in Settings). */
  app?: string | null
  /** What that app is called, where Kimochi knows it by a name of its own (a game's in Settings). */
  appLabel?: string | null
  /** After the game at `exe` is linked. */
  onLinked?: (exe: string) => void
}

/** The dialog; its contents are made afresh each time it opens (no filter or choice left over). */
export function HookProcessDialog(props: Props): ReactNode {
  return (
    <Dialog open={props.open} onOpenChange={props.onOpenChange}>
      {props.open && <Picker {...props} />}
    </Dialog>
  )
}

function Picker({ onOpenChange, sourceId, app, appLabel, onLinked }: Props): ReactNode {
  // The list, with which Refresh it answers: older than `asked`, a new one is on its way.
  const [found, setFound] = useState<{
    asked: number
    window: string | null
    processes: HookProcess[]
    error?: string
  } | null>(null)
  const [filter, setFilter] = useState('')
  const [chosen, setChosen] = useState<string | null>(null)
  const [asked, setAsked] = useState(0)
  const [linkError, setLinkError] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    void texthookProcesses(sourceId).then(
      (next) => live && setFound({ asked, ...next }),
      (caught: unknown) => live && setFound({ asked, window: null, processes: [], error: String(caught) })
    )
    return () => {
      live = false
    }
  }, [sourceId, asked])
  const loading = !found || found.asked !== asked
  const error = linkError ?? (loading ? null : (found.error ?? null))

  const windowApp = app ?? found?.window ?? null
  const shown = useMemo(() => {
    const words = filter.trim().toLowerCase()
    // Not the app itself: its window is the one being linked from.
    const own = windowApp ? programName(windowApp) : null
    const all = (found?.processes ?? []).filter((p) => programName(p.name) !== own)
    return words ? all.filter((p) => `${p.name} ${p.exe}`.toLowerCase().includes(words)) : all
  }, [found, filter, windowApp])
  const picked = found?.processes.find((p) => p.exe === chosen) ?? null
  const appName = appLabel ?? (windowApp ? exeTitle(windowApp) : 'this app')

  const link = async (process: HookProcess | null): Promise<void> => {
    if (!process || !windowApp) return
    try {
      await updateHookGame(process.exe, (game) => withHookWindow(game, process.exe, windowApp, Date.now()))
      onOpenChange(false)
      onLinked?.(process.exe)
    } catch (caught) {
      setLinkError(String(caught))
    }
  }

  return (
    <DialogContent
      className="hp-dialog"
      title="Hook another process"
      description={
        <>
          For a game shown through {appName}’s window. Choose the game’s own process: Kimochi remembers it by name and
          hooks it whenever it runs with {appName}’s window chosen.
        </>
      }
      actions={
        <IconButton label="Refresh" size="sm" onClick={() => setAsked((n) => n + 1)} disabled={loading}>
          <RefreshCw />
        </IconButton>
      }
      footer={
        <>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button variant="primary" disabled={!picked || !windowApp} onClick={() => void link(picked)}>
            {picked ? `Hook ${exeTitle(picked.name)}` : 'Hook'}
          </Button>
        </>
      }
    >
      <Input
        className="hp-filter"
        aria-label="Filter processes"
        placeholder="Filter by name or folder"
        value={filter}
        onChange={(event) => setFilter(event.target.value)}
      />
      {error ? (
        <p className="k-description hp-error">{error}</p>
      ) : loading || !found ? (
        <div className="hp-loading">
          <Spinner /> Looking for running games…
        </div>
      ) : shown.length === 0 ? (
        <EmptyState
          className="hp-empty"
          icon={<AppWindow />}
          title={found.processes.length ? 'Nothing matches' : 'No game to hook is running'}
        >
          {found.processes.length
            ? 'Try another name, or clear the filter.'
            : 'Start the game, then Refresh. On Linux, Windows games running under Wine or Proton are listed.'}
        </EmptyState>
      ) : (
        <div className="hp-list" role="listbox" aria-label="Running processes">
          {shown.map((process) => (
            <button
              key={process.exe}
              type="button"
              role="option"
              aria-selected={process.exe === chosen}
              className="hp-item"
              onClick={() => setChosen(process.exe)}
              onDoubleClick={() => void link(process)}
            >
              <AppWindow className="hp-item-icon" aria-hidden />
              <span className="hp-item-text">
                <span className="hp-item-name">{process.name}</span>
                <span className="hp-item-path" title={process.exe}>
                  {process.exe}
                </span>
              </span>
              <span className="hp-item-badges">
                {process.wine && <Badge>Wine</Badge>}
                <Badge>{process.bits}-bit</Badge>
              </span>
            </button>
          ))}
        </div>
      )}
    </DialogContent>
  )
}
