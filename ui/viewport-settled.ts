/**
 * Waiting for the overlay's page to have its new size.
 *
 * In Gaming Mode on a 4K TV the overlay's window changes size and page zoom together when it takes
 * the controller (src-tauri/src/platform/linux/gamescope.rs, `claim`). The two land a few frames
 * apart, and a pop-up placed in between is placed on a page of another size.
 */

/** What the page measures once it has settled, CSS pixels: its window, and its viewport. */
export interface SettledPage {
  window: number
  viewport: number
}

export interface PageView {
  readonly outerWidth: number
  readonly innerWidth: number
}

export function hasSettled(view: PageView, page: SettledPage): boolean {
  return Math.abs(view.outerWidth - page.window) < 2 && Math.abs(view.innerWidth - page.viewport) < 2
}

/**
 * Resolve once `view` has settled at `page`, or after `limit` ms: a page that never says so must
 * not keep the reader out of the menu. Returns whether it settled.
 */
export async function viewportSettled(
  view: PageView,
  page: SettledPage | null | undefined,
  limit = 400,
  wait: (ms: number) => Promise<void> = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
): Promise<boolean> {
  if (!page) return true
  const step = 8
  for (let waited = 0; !hasSettled(view, page); waited += step) {
    if (waited >= limit) return false
    await wait(step)
  }
  return true
}
