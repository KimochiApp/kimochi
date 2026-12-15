/**
 * The main window's lazy views (the Notebook, the Anki cards and Stats). They stay out of the startup
 * bundle, but are fetched as soon as the window has shown its first content and gone idle, so
 * opening their tab later renders at once instead of behind a loading state.
 */
import type { NotebookPanel } from '@texthooker/components/NotebookPanel'
import type { AnkiPanel } from './AnkiPanel'
import type { StatsPanel } from './stats/StatsPanel'

interface Views {
  notebook: typeof NotebookPanel
  anki: typeof AnkiPanel
  stats: typeof StatsPanel
}
export type LazyView = keyof Views
type ViewModule<V extends LazyView> = Promise<{ default: Views[V] }>

const LOADERS: { [V in LazyView]: () => ViewModule<V> } = {
  notebook: () => import('@texthooker/components/NotebookPanel').then((m) => ({ default: m.NotebookPanel })),
  anki: () => import('./AnkiPanel').then((m) => ({ default: m.AnkiPanel })),
  stats: () => import('./stats/StatsPanel').then((m) => ({ default: m.StatsPanel }))
}

// One request per view, shared by `lazy` and the preload; and the views that have arrived.
const pending: { [V in LazyView]?: ViewModule<V> } = {}
const loaded: Partial<Views> = {}

/** A view that has already arrived, to render without suspending; otherwise undefined. */
export function loadedView<V extends LazyView>(view: V): Views[V] | undefined {
  return loaded[view]
}

/** A view's module, fetched once (a failed fetch is retried by the next call). */
export function loadView<V extends LazyView>(view: V): ViewModule<V> {
  let module = pending[view] as ViewModule<V> | undefined
  if (!module) {
    module = (LOADERS[view] as () => ViewModule<V>)()
    module.then(
      (m) => {
        loaded[view] = m.default
      },
      () => {
        delete pending[view]
      }
    )
    ;(pending as Record<V, ViewModule<V>>)[view] = module
  }
  return module
}

/** Called after the first paint. Give the window a quiet moment before warming the tabs. */
export function whenIdle(work: () => void, delayMs = 100, timeout = 500): () => void {
  let idleId = 0
  let cancelled = false
  const timerId = setTimeout(() => {
    if (cancelled) return
    // WebKit (macOS, Linux) has no requestIdleCallback.
    if (typeof requestIdleCallback === 'function') {
      idleId = requestIdleCallback(work, { timeout })
    } else {
      work()
    }
  }, delayMs)
  return () => {
    cancelled = true
    clearTimeout(timerId)
    if (idleId && typeof cancelIdleCallback === 'function') cancelIdleCallback(idleId)
  }
}

/** Space the imports out so one idle callback never starts every chunk at once. */
export function preloadViews(extras: Array<() => void>): void {
  const views = Object.keys(LOADERS) as LazyView[]
  const work = views.map((view) => () => {
    void loadView(view).catch(() => undefined)
  })
  work.push(...extras)
  const step = (): void => {
    work.shift()?.()
    if (work.length) setTimeout(step, 50)
  }
  step()
}
