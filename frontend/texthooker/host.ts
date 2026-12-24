import type { OcrGroup } from '../../ui/ocr-result'
/** Always-loaded Log realm: sole owner of session files, serialized RPC and OCR intake. */
import { emit, listen } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import { getSetting, setSetting, onSettingsChange } from '../bridge/settings'
import * as sessions from './core/sessions'
import * as store from './core/store'
import * as notebook from './core/notebook'
import * as stats from './core/stats'
import * as presets from './core/presets'
import * as replacements from './core/replacements'
import { ingestText, preparedText } from './core/ingest'
import { flushHistory, setHistorySource } from './core/history'
import { loadSettings, getSettings } from './lib/settings'
import { notebookPatterns } from './lib/nameMatch'
import { loadLanguage } from './core/language'
import { acceptSnapshot, setLocalHost, type ReaderSnapshot } from './bridge'
import { matchedSession, sourceKey, type SourceName } from './source-sessions'
import { decodeBootBundle, seedProfileRoot, loadProfileRoot, setWritesPaused } from './core/profile'
import { gameKey, type HookGames } from '../../ui/hook-games'

/** What a Sync merge changed on disk (`sync_core::Changed`). */
interface SyncChanged {
  sessions: boolean
  lines: string[]
  notebook: string[]
  presets: boolean
}
const releases = new Map<number, (changed: SyncChanged | null) => void>()
let pokeTimer: ReturnType<typeof setTimeout> | null = null
/** The files changed: Sync sends them a few quiet seconds later (it debounces again natively). */
function pokeSync(): void {
  if (pokeTimer) return
  pokeTimer = setTimeout(() => {
    pokeTimer = null
    void invoke('sync_local_changed', { reason: 'write' }).catch(() => undefined)
  }, 1000)
  if (typeof pokeTimer === 'object' && pokeTimer !== null && 'unref' in pokeTimer) pokeTimer.unref()
}
/**
 * `sync:hold`: write what is pending, stop writing, tell native, and wait for `sync:release`
 * while Sync merges another computer's changes into the files; then reload what changed. Runs in
 * the queue, so no Log operation interleaves.
 */
async function holdForSync(id: number): Promise<void> {
  await sessions.flushSessions()
  await flush()
  setWritesPaused(true)
  let changed: SyncChanged | null = null
  try {
    const released = new Promise<SyncChanged | null>((resolve) => {
      const timer = setTimeout(() => {
        releases.delete(id)
        resolve(null)
      }, 90_000)
      releases.set(id, (value) => {
        clearTimeout(timer)
        resolve(value)
      })
    })
    await invoke('sync_hold_ready', { id })
    changed = await released
  } finally {
    setWritesPaused(false)
  }
  const active = sessions.getActiveSession().id
  // No answer: reload everything, whatever Sync managed to write.
  const what = changed ?? { sessions: true, lines: [active], notebook: [active], presets: true }
  const activeChanged = what.sessions ? await sessions.reloadSessions() : false
  const sid = sessions.getActiveSession().id
  if (activeChanged) {
    await store.onActiveSessionChanged()
    await notebook.onActiveSessionChanged()
  } else {
    if (what.lines.includes(sid)) await store.reloadLines()
    if (what.notebook.includes(sid)) await notebook.onActiveSessionChanged()
  }
  if (what.presets) await presets.loadPresets()
  // Anything held back while paused.
  await flush()
}
let startup: Promise<void> | null = null
let coreStartup: Promise<void> | null = null
let coreReady = false
let queue: Promise<unknown> = Promise.resolve()
let currentSource: SourceName | null = null
let bindings: Record<string, string> = {}
let seen: string[] = []
/** Whether another WebView window (e.g. standalone Settings) has connected over `reader:request`. */
let hasExternalClient = false
let lastEmittedSession: string | null = null
let lastEmittedLineId = 0
/** The game whose session was last settled (`linkHookedGame`), until it is unhooked. */
let linkedGame: string | null = null
/** The game hooked now, while Text hooking is off too (its session waits for it to come back on). */
let hookedExe: string | null = null
export const enqueue = <T>(fn: () => Promise<T>): Promise<T> => {
  // Never mutate an incompletely loaded profile, even after a failed startup.
  const result = queue.then(async () => {
    await startup
    return fn()
  })
  queue = result.catch(() => undefined)
  return result
}
const snapshot = (): ReaderSnapshot => ({
  sessions: sessions.getManifest(),
  lines: store.snapshotLines(),
  notebook: notebook.getNotebook(),
  stats: stats.snapshotStats(),
  running: stats.isRunning(),
  presets: presets.getPresetsState(),
  replacements: replacements.getReplacements(),
  dirtyPreset: presets.isDirty()
})
function broadcast(boot = false): void {
  const value = snapshot()
  acceptSnapshot(value)
  // Settings hides on close and stays subscribed. Once a remote client has
  // connected it needs full snapshots for the rest of this window's lifetime.
  if (hasExternalClient) {
    void emit('reader:snapshot', value)
    return
  }
  // CLI watch starts from disk and only consumes session switches and higher
  // line ids. Sync may reorder lines, so use the maximum, not the last element.
  const switched = value.sessions.activeId !== lastEmittedSession
  let latest: ReaderSnapshot['lines'][number] | undefined
  const added = []
  for (const line of value.lines) {
    if (!latest || line.id > latest.id) latest = line
    if (!boot && !switched && line.id > lastEmittedLineId) added.push(line)
  }
  lastEmittedSession = value.sessions.activeId
  lastEmittedLineId = latest?.id ?? 0
  if (!boot && (switched || added.length)) {
    const lines = switched && latest ? [latest] : added
    void emit('reader:snapshot', { sessions: value.sessions, lines })
  }
}
async function flush(): Promise<void> {
  await store.flushLines()
  await notebook.flushNotebook()
  await stats.flushStats()
  await flushHistory()
}
/** What the reading history records as the next lines' source: the window and the hooked game. */
function followHistorySource(): void {
  setHistorySource({
    window: currentSource?.name,
    app: currentSource?.appName,
    exe: hookedExe ?? undefined
  })
}
async function selectSource(source: SourceName | null, force = false): Promise<void> {
  if (!force && sourceKey(source) === sourceKey(currentSource)) return
  currentSource = source
  followHistorySource()
  // A hooked game keeps its own session, whatever its window is called now.
  if (getSettings().inputSource === 'hook' && linkedGame) return
  if (
    !['ocr', 'hook'].includes(getSettings().inputSource) ||
    !source ||
    !sourceKey(source) ||
    !getSettings().autoMatchSource
  )
    return
  const match = matchedSession(source, sessions.listSessions(), bindings)
  if (match) await sessions.switchSession(match)
  else await sessions.createSession(source.name || source.appName)
  bindings[sourceKey(source)!] = sessions.getActiveSession().id
  await setSetting('texthookerSourceSessions', { ...bindings })
}
/**
 * A hooked game and its session go together (Settings → Text Hooker): the game's lines go to its
 * session, and renaming one renames the other. The first time a game is hooked, it takes the
 * session chosen for its window (by its name, `selectSource`); after that, hooking it switches to
 * that session whatever its window is called. Only with "Auto switch sessions" on.
 */
async function linkHookedGame(exe: string): Promise<boolean> {
  const key = gameKey(exe)
  if (linkedGame === key || getSettings().inputSource !== 'hook') return false
  linkedGame = key
  const games = { ...((await getSetting<HookGames>('textHookerGames', {})) ?? {}) }
  const game = { ...(games[key] ?? {}) }
  const now = Date.now()
  if (getSettings().autoMatchSource) {
    const own = game.sessionId ? sessions.listSessions().find((s) => s.id === game.sessionId) : undefined
    if (own && sessions.getActiveSession().id !== own.id) await sessions.switchSession(own.id)
    const session = sessions.getActiveSession()
    game.sessionId = session.id
    game.name = session.name
    const windowKey = sourceKey(currentSource)
    if (windowKey && bindings[windowKey] !== session.id) {
      bindings[windowKey] = session.id
      await setSetting('texthookerSourceSessions', { ...bindings })
    }
  }
  game.exe = exe
  game.addedAt ??= now
  game.hookedAt = now
  games[key] = game
  await setSetting('textHookerGames', games)
  return true
}
interface ScanEntry {
  groups?: OcrGroup[] | null
  engine?: string
  id: string
  text: string
  timestamp: number
  source?: SourceName | null
  /** Earlier entries this fuller reading replaced in the history; see history_merge.rs. */
  replaces?: string[]
  /** The session these lines go to (a browser extension tab's; src-tauri/src/browser_bridge.rs). */
  session?: string
}
/**
 * Does `texts` (one reading's lines) say again exactly what the Log's last reading says? The last
 * reading is the newest line and the lines of its scan before it. There is no time limit: a
 * screen can be left alone for many minutes before its mark is misread.
 */
function repeatsLastReading(texts: string[]): boolean {
  const lines = store.readLines()
  const last = lines.at(-1)
  if (!last || !texts.length) return false
  const scan = last.ocr?.scanId
  let first = lines.length - 1
  while (scan && first > 0 && lines[first - 1].ocr?.scanId === scan) first--
  const previous = lines.slice(first).map(store.recordedText)
  return previous.length === texts.length && previous.every((text, i) => text === texts[i])
}
async function ingestHistory(entries: ScanEntry[]): Promise<void> {
  if (!entries.length) return
  // Every new entry is logged before anything is written: a refresh of Auto OCR arrives as one
  // change (`history_add_many`), and writing the session after each of its lines held the rest
  // back, so they came in a line at a time. Lines reach disk before the acknowledgment, as they
  // always have: one whose acknowledgment fails is replayed, and its durable ingest ids keep it
  // from being logged twice.
  const before = seen
  try {
    for (const entry of [...entries].reverse()) await ingestEntry(entry)
  } finally {
    if (seen !== before) {
      await flush()
      await setSetting('texthookerIngestedHistory', seen)
    }
  }
  broadcast()
}
/** One entry of the history, logged unless it was already (`seen`). */
async function ingestEntry(entry: ScanEntry): Promise<void> {
  if (seen.includes(entry.id)) return
  const groups = entry.groups?.filter((group) => group.text?.trim())
  // A fuller reading of text already logged: its fragments' lines give way to it.
  let repeat = false
  if (entry.replaces?.length) {
    for (const line of store.snapshotLines()) {
      const from = line.ingestIds ?? []
      if (from.some((key) => entry.replaces!.some((id) => key === id || key.startsWith(`${id}:group:`))))
        store.deleteLine(line.id)
    }
    // A screen left alone for a while is read again whenever a blinking "next" mark is misread
    // as one more character: that reading is a new line, and the clean reading after it
    // replaces it with the line already above it. With Skip repeats on, it is not shown again.
    const texts = (groups?.length ? groups.map((group) => group.text) : [entry.text])
      .map(preparedText)
      .filter((text): text is string => text !== null)
    repeat = getSettings().dedupeDepth > 0 && repeatsLastReading(texts)
  }
  // Every scan the overlay publishes is logged, whatever the input: it decides what to publish
  // (ui/source-text.ts), a Quick Shot can be taken from any source, and the browser extension's
  // pictures are scans too (src-tauri/src/browser_bridge.rs). A Quick Shot has no source, so it
  // goes to the active session.
  if (!repeat) {
    if (entry.source) await selectSource(entry.source)
    // A browser tab's lines go to its session: the Log opens it, so coming back to Kimochi
    // shows them there, at the end of the Log.
    if (
      entry.session &&
      entry.session !== sessions.getActiveSession().id &&
      sessions.listSessions().some((session) => session.id === entry.session)
    ) {
      await sessions.switchSession(entry.session)
      broadcast()
    }
    if (groups?.length) {
      for (const [index, group] of groups.entries()) {
        await ingestText(group.text, 'ocr', entry.timestamp, `${entry.id}:group:${group.id}`, {
          scanId: entry.id,
          groupId: group.id,
          groupIndex: index,
          groupCount: groups.length,
          engine: entry.engine,
          orientation: group.orientation
        })
      }
    } else await ingestText(entry.text, 'ocr', entry.timestamp, entry.id)
  }
  seen = [...seen.slice(-1999), entry.id]
}
const modules = { sessions, store, notebook, stats, presets, replacements }
const allowed: Record<string, string[]> = {
  sessions: [
    'createSession',
    'ensureSession',
    'switchSession',
    'renameSession',
    'reorderSessions',
    'deleteSession',
    'deleteSessions',
    'clearSessions',
    'sessionSummaries',
    'updateSessionDescription'
  ],
  store: [
    'clearLines',
    'deleteLine',
    'deleteLines',
    'setLineTranslation',
    'setLineTranslationVisible',
    'setLineExplanation',
    'setLineText',
    'addNote'
  ],
  notebook: [
    'createPerson',
    'createPlace',
    'createThing',
    'updateEntry',
    'deleteEntry',
    'addNote',
    'updateNote',
    'deleteNote',
    'attachImage',
    'detachImage'
  ],
  stats: ['resetStats'],
  presets: [
    'applyPreset',
    'saveCurrentAs',
    'saveOverActive',
    'deletePreset',
    'renamePreset',
    'exportActiveToFile',
    'importFromFile'
  ],
  replacements: ['setReplacements', 'addReplacement', 'removeReplacement', 'updateReplacement', 'reorderReplacement']
}
/**
 * One request to the Log (a module's method, or `host` `snapshot` / `ingest`), run in turn with
 * everything else that changes it (`enqueue`), then the new state broadcast. `sessionId`: the
 * session the caller saw, so a notebook or line change meant for another session is refused.
 */
function handle(module: string, method: string, args: unknown[], sessionId?: string): Promise<unknown> {
  return enqueue(async () => {
    let value: unknown
    if (module === 'host' && method === 'snapshot') value = snapshot()
    else if (module === 'host' && method === 'ingest') {
      await ingestText(...(args as Parameters<typeof ingestText>))
      await flush()
    } else {
      if (['notebook', 'store'].includes(module) && sessionId !== sessions.getActiveSession().id)
        throw new Error('Session changed; please retry in the current session')
      if (!allowed[module]?.includes(method)) throw new Error('Unsupported log operation')
      const target = modules[module as keyof typeof modules] as unknown as Record<
        string,
        (...values: unknown[]) => unknown
      >
      if (module === 'notebook' && method === 'attachImage') args[1] = new Blob([new Uint8Array(args[1] as number[])])
      value = await target[method](...args)
      if (module === 'sessions' && ['switchSession', 'createSession'].includes(method) && sourceKey(currentSource)) {
        bindings[sourceKey(currentSource)!] = sessions.getActiveSession().id
        await setSetting('texthookerSourceSessions', { ...bindings })
      }
      await flush()
      pokeSync()
    }
    broadcast()
    return value
  })
}
export function isHostCoreReady(): boolean {
  return coreReady
}
/**
 * Starts the Log host and resolves as soon as sessions and lines are ready to paint,
 * while notebook, presets and event listeners finish hydrating immediately after.
 */
export function startHostForLog(): Promise<void> {
  void startHost().catch(() => undefined)
  return coreStartup!
}
/** What the current session's Notebook entries are written as, for the overlay to find in the
 * text (ui/notebook-terms.js). */
function tellTerms(): void {
  void emit('notebook:terms', { patterns: notebookPatterns(notebook.getNotebook()) })
}
/** One entry as its pop-up card shows it, and the card's size, measured here; null once it is gone. */
async function notebookCard(entryId: string): Promise<unknown> {
  const entry = notebook.getEntry(entryId)
  if (!entry) return null
  const serialized = await notebook.serializeEntryForPopover(entry)
  const { notebookCardSize } = await import('./lib/notebookCardSize')
  return { entry: serialized, ...notebookCardSize(serialized) }
}
export function startHost(): Promise<void> {
  if (!startup) {
    // Register all event listeners in parallel with disk reads instead of serially after them.
    const listenersReady = Promise.all([
      // A tab asks for a session to be made (its first reading, or New session) or renamed.
      listen<{ request: number; op: 'create' | 'rename'; id?: string; name?: string | null }>(
        'browser-session',
        (e) => {
          const { request, op, id, name } = e.payload
          void enqueue(async () => {
            try {
              let session: string
              if (op === 'rename' && id && name) {
                await sessions.renameSession(id, name)
                session = id
              } else {
                await flush()
                session = (await sessions.createSession(name ?? undefined)).id
              }
              pokeSync()
              broadcast()
              await invoke('browser_session_reply', { request, id: session, error: null })
            } catch (error) {
              await invoke('browser_session_reply', { request, id: null, error: String(error) })
            }
          }).catch(reportError)
        }
      ),
      listen<{ id: number; changed: SyncChanged }>('sync:release', (e) => {
        releases.get(e.payload.id)?.(e.payload.changed)
        releases.delete(e.payload.id)
      }),
      listen<{ id: number }>('sync:hold', (e) => {
        void enqueue(async () => {
          await holdForSync(e.payload.id)
          broadcast()
        }).catch(reportError)
      }),
      // Another window's request, over events; the Log's own window calls `handle` directly
      // (bridge.ts `setLocalHost`), in order, without a round trip through native.
      listen<{
        id: string
        module: string
        method: string
        args: unknown[]
        sessionId?: string
      }>('reader:request', (e) => {
        const { id, module, method, args, sessionId } = e.payload
        // One-shot calls (the CLI's `cli-*`, Recent text's `overlay-*`) only wait for
        // `reader:response`; an external panel window uses UUID ids and relies on
        // `reader:snapshot` updates while open.
        if (!id.startsWith('cli-') && !id.startsWith('overlay-')) hasExternalClient = true
        handle(module, method, args, sessionId).then(
          (value) => emit('reader:response', { id, value }),
          (error) => emit('reader:response', { id, error: String(error) })
        )
      }),
      listen('notebook:terms-request', () => tellTerms()),
      listen<{ id: string; entryId: string }>('notebook:card-request', (e) => {
        const { id, entryId } = e.payload
        void notebookCard(entryId)
          .catch(() => null)
          .then((card) => emit('notebook:card', { id, card }))
      }),
      listen<{ source?: SourceName; sessionSource?: SourceName | null }>('state', (e) => {
        // Gaming Mode with the screen chosen: the game being played names the session.
        const source = e.payload.sessionSource ?? e.payload.source
        if (source && sourceKey(source) !== sourceKey(currentSource))
          void enqueue(async () => {
            await selectSource(source)
            broadcast()
          }).catch(reportError)
      }),
      listen<{ phase?: string; exe?: string | null }>('texthook-status', (e) => {
        const { phase, exe } = e.payload
        if (phase !== 'hooked' || !exe) {
          linkedGame = null
          hookedExe = null
          followHistorySource()
          return
        }
        hookedExe = exe
        followHistorySource()
        if (linkedGame === gameKey(exe)) return
        void enqueue(async () => {
          if (await linkHookedGame(exe)) broadcast()
        }).catch(reportError)
      })
    ])

    notebook.subscribeNotebook(tellTerms)
    const manifestReady = Promise.all([
      invoke<ArrayBuffer | number[]>('boot_log_bundle')
        .then(decodeBootBundle)
        .catch(() => null)
        .then(async (bundle) => {
          if (bundle) seedProfileRoot(bundle.profileRoot)
          else await loadProfileRoot()
          return bundle
        }),
      loadSettings(),
      loadLanguage(),
      getSetting<typeof bindings>('texthookerSourceSessions', {}),
      getSetting<typeof seen>('texthookerIngestedHistory', [])
    ]).then(async ([bundle, , , loadedBindings, loadedSeen]) => {
      bindings = { ...loadedBindings }
      seen = loadedSeen
      const manifest = await sessions.loadSessions(bundle?.sessionsJson)
      return manifest.activeId === bundle?.activeSessionId ? bundle : null
    })
    coreStartup = manifestReady.then(async (bundle) => {
      await store.loadLines(bundle?.linesJson)
      setLocalHost(handle)
      broadcast(true)
      coreReady = true
    })
    startup = Promise.all([
      coreStartup,
      listenersReady,
      manifestReady.then((bundle) => notebook.loadNotebook(bundle?.notebookJson)),
      manifestReady.then((bundle) => presets.loadPresets(bundle?.presetsJson)),
      manifestReady.then((bundle) => stats.loadStats(bundle?.statsJson))
    ]).then(async () => {
      // Scans that repeat a line already logged are dropped upstream (the history merge and the
      // automatic scanners remember what they published). Once the log is cleared, or another
      // session's lines are loaded in its place, that line may no longer be there, so they must
      // forget it too, or scanning it again shows nothing.
      store.subscribe((event) => {
        if (event.type === 'clear' || event.type === 'load') void invoke('history_merge_reset').catch(reportError)
      })
      store.onLinesFlushed(pokeSync)
      // The browser extension's session menus follow the sessions (browser_bridge.rs).
      const tellBrowser = (manifest: ReturnType<typeof sessions.getManifest>): void => {
        void invoke('browser_sessions', {
          sessions: manifest.sessions.map(({ id, name }) => ({ id, name })),
          active: manifest.activeId
        }).catch(() => undefined)
      }
      tellBrowser(sessions.getManifest())
      sessions.subscribeSessions(tellBrowser)
      if (typeof window !== 'undefined' && typeof window.addEventListener === 'function')
        window.addEventListener('focus', () => {
          void invoke('sync_local_changed', { reason: 'focus' }).catch(() => undefined)
        })

      let previousInput = getSettings().inputSource
      onSettingsChange((key, value) => {
        if (key === 'superTexthooker') {
          const nextInput = getSettings().inputSource
          if (nextInput !== previousInput) {
            previousInput = nextInput
            if (nextInput === 'ocr')
              void enqueue(async () => {
                await selectSource(currentSource, true)
                broadcast()
              }).catch(reportError)
            // Text hooking back on, for a game that stayed hooked: its lines go to its session
            // again, whatever was read in between.
            if (nextInput === 'hook' && hookedExe) {
              const exe = hookedExe
              linkedGame = null
              void enqueue(async () => {
                if (await linkHookedGame(exe)) broadcast()
              }).catch(reportError)
            }
          }
        }
        if (key === 'scannedTextHistory') void enqueue(() => ingestHistory(value as ScanEntry[])).catch(reportError)
        if (key === 'lastSelectedSource')
          void enqueue(async () => {
            await selectSource(value as SourceName)
            broadcast()
          }).catch(reportError)
      })
      // Read after subscribing so scans during disk I/O aren't missed.
      const [history, source] = await Promise.all([
        getSetting<ScanEntry[]>('scannedTextHistory', []),
        getSetting<SourceName | null>('lastSelectedSource', null)
      ])
      await ingestHistory(history)
      await selectSource(source)
      // subscribeStats immediately publishes the fully hydrated snapshot.
      stats.subscribeStats(() => broadcast())
    })
  }
  return startup
}
function reportError(error: unknown): void {
  void emit('reader:error', { message: String(error) })
}
