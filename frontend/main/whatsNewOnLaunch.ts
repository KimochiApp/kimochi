/**
 * When the main window opens What's new on its own: once, on the first launch of a new version
 * (WhatsNewDialog.tsx shows it). COMMANDS.md → App updates.
 */
import { useEffect, useState } from 'react'
import { launchAnnouncement } from '@ui/changelog'
import { hasOwnTour } from '@ui/whats-new'
import { getSetting, setSetting } from '../bridge/settings'
import { useUpdateStatus } from '../bridge/updates'
import { WHATS_NEW_RELEASES } from '../bridge/whatsNew'
import type { WhatsNewView } from './WhatsNewDialog'

/** The setting that holds the version What's new was last shown (or silently recorded) for. */
const LAST_SEEN = 'lastSeenVersion'

/**
 * The version this window has already decided about, for this process. Module scope rather than
 * a ref: StrictMode runs effects twice, and the status can arrive (and change) many times; the
 * setting is read and written once per version either way.
 */
let decidedFor: string | null = null

/**
 * The main window's "after an update" rule, against the `lastSeenVersion` setting:
 * unset (a fresh install) → record the running version silently; a patch within the same minor
 * line without its own tour → open the Changelog once and record it; a new minor/major version
 * (or a patch with its own tour) → open What's new once and record it; the same → nothing. The
 * running version comes from the update status, which arrives asynchronously (and never on a
 * backend without self-updates).
 *
 * `hold` keeps the decision back, without recording anything: while it is not yet known where the
 * app runs from, and for the whole run when the "Move to Applications" offer comes first
 * (MoveToApplicationsDialog.tsx). What's new then opens on the next launch, from Applications.
 *
 * `?whatsnew=1` (the browser preview) opens the dialog on load.
 */
export function useWhatsNewOnLaunch(hold = false): [WhatsNewView | null, () => void] {
  const [view, setView] = useState<WhatsNewView | null>(() =>
    new URLSearchParams(location.search).get('whatsnew') === '1' ? 'tour' : null
  )
  const currentVersion = useUpdateStatus()?.currentVersion ?? null
  useEffect(() => {
    if (hold || !currentVersion || decidedFor === currentVersion) return
    decidedFor = currentVersion
    // No cleanup that cancels: under StrictMode the first run's cleanup comes before the second
    // run, which the guard skips, so cancelling would lose the decision. setView on a component
    // that has since unmounted is a no-op.
    getSetting<unknown>(LAST_SEEN, null)
      .then((seen) => {
        const decision = launchAnnouncement(seen, currentVersion, {
          hasOwnTour: hasOwnTour(WHATS_NEW_RELEASES, currentVersion)
        })
        if (decision === 'none') return
        if (decision === 'tour' || decision === 'changelog') setView(decision)
        return setSetting(LAST_SEEN, currentVersion)
      })
      .catch((error) => console.error('[whats-new] lastSeenVersion:', error))
  }, [currentVersion, hold])
  return [view, () => setView(null)]
}
