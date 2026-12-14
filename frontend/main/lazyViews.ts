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

/**
 * Runs `work` once the window is idle after native deferred startup (`boot.rs` `finish_setup()`
 * at T+300ms) has settled, avoiding WebKit/CPU contention during boot; returns a cancel for an
 * effect's cleanup.
 */
export function whenIdle(work: () => void, delayMs = 2500, timeout = 1500): () => void {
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

/** Drip-feeds every lazy view's chunk one at a time so preloading never stalls the main thread. */
export function preloadViews(): void {
  const views = Object.keys(LOADERS) as LazyView[]
  const step = (index: number): void => {
    if (index >= views.length) return
    void loadView(views[index]).catch(() => undefined)
    if (index + 1 < views.length) setTimeout(() => step(index + 1), 200)
  }
  step(0)
}
