/**
 * Custom hook process (#459): for an app whose window shows a game running in a process of its own
 * (gamescope upscaling it, ShaderGlass drawing it through shaders), the reader picks the game's
 * process from those running, or its program on disk (Browse…). Only the program's file name is
 * kept (`hookProcess`, ui/hook-games.ts), so the choice holds on later launches wherever the game
 * is installed; choosing the app's window then hooks it while it runs (text_hook/through.rs).
 *
 * Opened from the source panel's Text menu, for the chosen window (`sourceId`: native names its
 * program and where it is), and from Settings → Text Hooker → an app → Custom hook process
 * (`app`). What is done with the choice is the opener's (`onChoose`).
 *
 * Opened by Hook on a window that cannot be hooked (`reason`), it says so first and explains when
 * another process is the answer, before any list: most such windows are not a game shown through
 * another app, and a list straight away reads as "pick anything and it hooks". Cancel there
 * changes nothing (the Text choice stays as it was).
 */
import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { AppWindow, FolderOpen, RefreshCw } from 'lucide-react'
import { open as openFile } from '@tauri-apps/plugin-dialog'
import { Badge, Button, Dialog, DialogContent, EmptyState, IconButton, Input, Spinner } from '@kit'
import { texthookProcesses, type HookProcess } from '../bridge/textHook'
import { exeTitle, programName } from './hookGames'
import './hook-process.css'

/** The window's program, as native found it: its file name and its path. */
export interface HookWindowApp {
  name: string | null
  exe: string | null
}

interface Props {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The window the process is hooked for. */
  sourceId?: string | null
  /** That window's program, when it is known already (an app's page in Settings). */
  app?: string | null
  /** What that app is called, where Kimochi knows it by a name of its own (in Settings). */
  appLabel?: string | null
  /** Why the window cannot be hooked itself, when Hook was chosen for it: said first. */
  reason?: string | null
  /** The process chosen (`exe` its path), with the window's program; the dialog closes after. */
  onChoose: (process: { name: string; exe: string }, window: HookWindowApp) => Promise<void> | void
}

/** The dialog; its contents are made afresh each time it opens (no filter or choice left over). */
export function HookProcessDialog(props: Props): ReactNode {
  return (
    <Dialog open={props.open} onOpenChange={props.onOpenChange}>
      {props.open && <Picker {...props} />}
    </Dialog>
  )
}

/** A reason as a sentence of its own: capitalised, with its full stop. */
const sentence = (text: string): string => {
  const trimmed = text.trim()
  const capital = trimmed.charAt(0).toUpperCase() + trimmed.slice(1)
  return /[.!?。]$/.test(capital) ? capital : `${capital}.`
}

function Picker({ onOpenChange, sourceId, app, appLabel, reason, onChoose }: Props): ReactNode {
  const [explained, setExplained] = useState(!reason)
  // The list, with which Refresh it answers: older than `asked`, a new one is on its way.
  const [found, setFound] = useState<{
    asked: number
    window: HookWindowApp
    processes: HookProcess[]
    error?: string
  } | null>(null)
  const [filter, setFilter] = useState('')
  const [chosen, setChosen] = useState<string | null>(null)
  const [asked, setAsked] = useState(0)
  const [chooseError, setChooseError] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    void texthookProcesses(sourceId).then(
      (next) =>
        live && setFound({ asked, window: { name: next.window, exe: next.windowExe }, processes: next.processes }),
      (caught: unknown) =>
        live && setFound({ asked, window: { name: null, exe: null }, processes: [], error: String(caught) })
    )
    return () => {
      live = false
    }
  }, [sourceId, asked])
  const loading = !found || found.asked !== asked
  const error = chooseError ?? (loading ? null : (found.error ?? null))

  const windowApp = app ?? found?.window.name ?? null
  const shown = useMemo(() => {
    const words = filter.trim().toLowerCase()
    // Not the app itself: its window is the one the process is hooked for.
    const own = windowApp ? programName(windowApp) : null
    const all = (found?.processes ?? []).filter((p) => programName(p.name) !== own)
    return words ? all.filter((p) => `${p.name} ${p.exe}`.toLowerCase().includes(words)) : all
  }, [found, filter, windowApp])
  const picked = found?.processes.find((p) => p.exe === chosen) ?? null
  const appName = appLabel ?? (windowApp ? exeTitle(windowApp) : 'this app')

  const choose = async (process: { name: string; exe: string } | null): Promise<void> => {
    if (!process) return
    try {
      await onChoose(process, found?.window ?? { name: windowApp, exe: null })
      onOpenChange(false)
    } catch (caught) {
      setChooseError(String(caught))
    }
  }
  // A game that is not running yet: its program on disk. Only its file name is kept.
  const browse = async (): Promise<void> => {
    const path = await openFile({
      title: 'Choose the game’s program',
      multiple: false,
      directory: false,
      filters: [{ name: 'Programs', extensions: ['exe'] }]
    }).catch(() => null)
    if (typeof path !== 'string') return
    await choose({ name: path.split(/[\\/]/).pop() ?? path, exe: path })
  }

  if (!explained)
    return (
      <DialogContent
        className="hp-dialog"
        title="This window can’t be hooked"
        footer={
          <>
            <Button variant="secondary" onClick={() => onOpenChange(false)}>
              Cancel
            </Button>
            <Button variant="primary" onClick={() => setExplained(true)}>
              Choose the game…
            </Button>
          </>
        }
      >
        <p className="hp-why">{sentence(reason ?? '')}</p>
        <p className="hp-why">
          If this window is showing a game that runs as a program of its own, as with gamescope or ShaderGlass, you can
          hook the game instead.
        </p>
      </DialogContent>
    )

  return (
    <DialogContent
      className="hp-dialog"
      title="Custom hook process"
      description={`The game to hook when ${appName}’s window is chosen.`}
      actions={
        <IconButton label="Refresh" size="sm" onClick={() => setAsked((n) => n + 1)} disabled={loading}>
          <RefreshCw />
        </IconButton>
      }
      footer={
        <>
          <Button variant="ghost" className="k-dialog-footer-start" onClick={() => void browse()}>
            <FolderOpen /> Browse…
          </Button>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button variant="primary" disabled={!picked} onClick={() => void choose(picked)}>
            {picked ? `Hook ${exeTitle(picked.name)}` : 'Hook'}
          </Button>
        </>
      }
    >
      <Input
        className="hp-filter"
        aria-label="Filter processes"
        placeholder="Filter running programs"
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
          title={filter.trim() ? 'Nothing matches' : 'No other game found'}
        >
          {filter.trim()
            ? 'Try another name, or clear the filter.'
            : 'This list excludes the window’s own program. Start another game and select Refresh, or Browse for its program.'}
        </EmptyState>
      ) : (
        <div className="hp-list" role="listbox" aria-label="Running programs">
          {shown.map((process) => (
            <button
              key={process.exe}
              type="button"
              role="option"
              aria-selected={process.exe === chosen}
              className="hp-item"
              onClick={() => setChosen(process.exe)}
              onDoubleClick={() => void choose(process)}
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
