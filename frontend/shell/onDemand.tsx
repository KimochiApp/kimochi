import { useEffect, useState, type ComponentType, type JSX } from 'react'

/**
 * A cold Suspense boundary can keep its fallback on screen for ~300 ms even
 * when a local chunk arrives immediately. For interactive panels render the
 * component as soon as its import settles, sharing it across mounts.
 */
export function onDemand<P extends object>(
  load: () => Promise<{ default: ComponentType<P> }>,
  Loading?: ComponentType<P>,
  preloaded?: () => ComponentType<P> | undefined
): ComponentType<P> & { preload: () => void } {
  let ready: ComponentType<P> | undefined
  let pending: Promise<ComponentType<P>> | undefined
  function request(): Promise<ComponentType<P>> {
    pending ??= load().then(
      (module) => {
        ready = module.default
        return ready
      },
      (error) => {
        pending = undefined
        throw error
      }
    )
    return pending
  }
  function OnDemand(props: P): JSX.Element | null {
    const [View, setView] = useState(() => ready ?? preloaded?.())
    useEffect(() => {
      if (View) return
      let live = true
      void request().then(
        (component) => {
          if (live) setView(() => component)
        },
        (error) => {
          // Propagate to the window error boundary and let a remount retry.
          if (live)
            setView(() => {
              throw error
            })
        }
      )
      return () => {
        live = false
      }
    }, [View])
    return View ? <View {...props} /> : Loading ? <Loading {...props} /> : null
  }
  return Object.assign(OnDemand, {
    preload: () => {
      void request().catch(() => undefined)
    }
  })
}
