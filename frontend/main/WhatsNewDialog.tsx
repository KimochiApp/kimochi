/**
 * What's new, in two views of one dialog:
 *
 * - **The tour** (WhatsNewTour.tsx): this release's slides, pictures and videos from the docs
 *   site (ui/whats-new.ts). Opens on the first launch of a new minor/major version (or a patch
 *   with its own tour) via `useWhatsNewOnLaunch` in whatsNewOnLaunch.ts, and from Settings → About → Updates.
 * - **The changelog**: the release history built into this binary (`changelog`, CHANGELOG.md),
 *   newest first. The running version is marked; while no release has been cut yet the Unreleased
 *   section stands in for it (`whatsNewEntries` in ui/changelog.ts). While an update is offered, its
 *   notes from the manifest come first, as "Coming in Kimochi x.y.z". Opened on launch for a patch
 *   update within the same minor line, from Settings, and in the tour's place when this version has
 *   no tour. The tour's footer links to the release's full changelog on GitHub instead.
 */
import { useEffect, useMemo, useState, type JSX, type MouseEvent } from 'react'
import { marked } from 'marked'
import { ArrowLeft, ArrowUpRight, ChevronLeft, ChevronRight, ExternalLink } from 'lucide-react'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import { Button, Callout, Dialog, DialogClose, DialogContent, Spinner } from '@kit'
import { displayHtml } from '@texthooker/lib/html'
import { WHATS_NEW_TITLE, comingTitle, offeredRelease, releaseDate, whatsNewEntries } from '@ui/changelog'
import { NEXT, changelogUrl, releaseTitle, tourFor, type WhatsNewRelease } from '@ui/whats-new'
import { fetchChangelog } from '../bridge/changelog'
import { useUpdateStatus } from '../bridge/updates'
import { WHATS_NEW_RELEASES } from '../bridge/whatsNew'
import { WhatsNewDots, WhatsNewTour } from './WhatsNewTour'
import './whats-new.css'

export const CHANGELOG_TITLE = 'Changelog'

/** Markdown (the changelog's, or the manifest's notes) as sanitised HTML. */
const notesHtml = (markdown: string): string => displayHtml(marked.parse(markdown, { async: false, gfm: true }))

/** A link in the notes opens in the browser; following it would navigate this window away. */
function openLinksOutside(event: MouseEvent<HTMLElement>): void {
  const link = (event.target as HTMLElement).closest('a[href]')
  if (!link) return
  event.preventDefault()
  const href = link.getAttribute('href') ?? ''
  if (/^https?:\/\//i.test(href)) void openUrl(href).catch(() => undefined)
}

function Notes({ markdown }: { markdown: string }): JSX.Element {
  const html = useMemo(() => notesHtml(markdown), [markdown])
  return <div className="whats-new-notes" onClick={openLinksOutside} dangerouslySetInnerHTML={{ __html: html }} />
}

function ChangelogContent({
  releasesUrl,
  onTour,
  title
}: {
  releasesUrl?: string
  onTour?: () => void
  title: string
}): JSX.Element {
  const status = useUpdateStatus()
  const [text, setText] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let live = true
    fetchChangelog()
      .then((loaded) => live && setText(loaded))
      .catch(() => live && setFailed(true))
    return () => {
      live = false
    }
  }, [])

  const currentVersion = status?.currentVersion ?? ''
  const entries = useMemo(() => (text === null ? [] : whatsNewEntries(text, currentVersion)), [text, currentVersion])
  const coming = offeredRelease(status)

  return (
    <DialogContent
      className="whats-new"
      title={title}
      footer={
        <>
          {onTour && (
            <Button size="sm" variant="ghost" className="k-dialog-footer-start" onClick={onTour}>
              <ArrowLeft />
              What&apos;s new
            </Button>
          )}
          {releasesUrl && !onTour && (
            <Button
              size="sm"
              variant="ghost"
              className="k-dialog-footer-start"
              onClick={() => void openUrl(releasesUrl).catch(() => undefined)}
            >
              <ExternalLink />
              Releases on GitHub
            </Button>
          )}
          <DialogClose asChild>
            <Button variant="primary">Close</Button>
          </DialogClose>
        </>
      }
    >
      {coming && (
        <section className="whats-new-release" data-coming="">
          <header className="whats-new-head">
            <h3 className="whats-new-version">{comingTitle(coming.version)}</h3>
          </header>
          <Notes markdown={coming.notes} />
        </section>
      )}
      {entries.map((entry) => {
        const date = releaseDate(entry.date)
        return (
          <section key={entry.version || 'current'} className="whats-new-release">
            <header className="whats-new-head">
              <h3 className="whats-new-version k-num">{entry.version ? `Kimochi ${entry.version}` : 'This version'}</h3>
              {entry.current && entry.version && <span className="whats-new-meta">this version</span>}
              {date && <span className="whats-new-meta whats-new-date k-num">{date}</span>}
            </header>
            {entry.body && <Notes markdown={entry.body} />}
          </section>
        )
      })}
      {text === null && !failed && (
        <div className="whats-new-status">
          <Spinner label="Loading" />
        </div>
      )}
      {failed && <Callout tone="danger">The release notes could not be loaded.</Callout>}
      {text !== null && entries.length === 0 && !coming && (
        <p className="whats-new-status">There are no release notes yet.</p>
      )}
    </DialogContent>
  )
}

/** The preview's `?wnrelease=<slug>` (the studio's release picker): show that release's tour. */
const PREVIEW_RELEASE = new URLSearchParams(location.search).get('wnrelease')
const PREVIEW_SLIDE = Number(new URLSearchParams(location.search).get('wnslide') ?? 0) || 0

function TourContent({ release, currentVersion }: { release: WhatsNewRelease; currentVersion: string }): JSX.Element {
  const [index, setIndex] = useState(() => Math.min(PREVIEW_SLIDE, release.slides.length - 1))
  const last = index >= release.slides.length - 1
  const changelogSlug = release.slug === NEXT ? NEXT : PREVIEW_RELEASE ? release.slug : currentVersion || release.slug
  const changelog = changelogUrl(changelogSlug)
  return (
    <DialogContent
      className="whats-new wn-dialog"
      title={releaseTitle(release, currentVersion)}
      actions={
        <a
          className="wn-changelog-link"
          href={changelog}
          onClick={(event) => {
            event.preventDefault()
            void openUrl(changelog).catch(() => undefined)
          }}
        >
          Full changelog
          <ArrowUpRight />
        </a>
      }
      footer={
        <>
          <div className="wn-footer-start">
            {index > 0 && (
              <Button variant="secondary" onClick={() => setIndex(index - 1)}>
                <ChevronLeft />
                Previous
              </Button>
            )}
          </div>
          <WhatsNewDots release={release} index={index} onIndex={setIndex} />
          <div className="wn-footer-end">
            {last ? (
              <DialogClose asChild>
                <Button variant="secondary">Done</Button>
              </DialogClose>
            ) : (
              <Button variant="secondary" onClick={() => setIndex(index + 1)}>
                Next
                <ChevronRight />
              </Button>
            )}
          </div>
        </>
      }
    >
      <WhatsNewTour release={release} index={index} onIndex={setIndex} />
    </DialogContent>
  )
}

export type WhatsNewView = 'tour' | 'changelog'

function WhatsNewContent({
  releasesUrl,
  initialView
}: {
  releasesUrl?: string
  initialView: WhatsNewView
}): JSX.Element {
  const currentVersion = useUpdateStatus()?.currentVersion ?? ''
  const tour = useMemo(() => {
    if (PREVIEW_RELEASE) return WHATS_NEW_RELEASES.find((r) => r.slug === PREVIEW_RELEASE) ?? null
    return tourFor(WHATS_NEW_RELEASES, currentVersion)
  }, [currentVersion])
  const [view, setView] = useState<WhatsNewView>(initialView)
  if (view === 'tour' && tour) return <TourContent release={tour} currentVersion={currentVersion} />
  // From the tour, the changelog leads back to it; opened on its own (or with no tour), it is the
  // whole dialog.
  return (
    <ChangelogContent
      releasesUrl={releasesUrl}
      onTour={tour && initialView === 'tour' ? () => setView('tour') : undefined}
      title={initialView === 'changelog' || tour ? CHANGELOG_TITLE : WHATS_NEW_TITLE}
    />
  )
}

/**
 * What's new: the tour when this version has one (else the changelog), or the changelog itself
 * with `view="changelog"`.
 */
export function WhatsNewDialog({
  open,
  onOpenChange,
  releasesUrl,
  view = 'tour'
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The GitHub releases page, for a quiet link in the footer. */
  releasesUrl?: string
  view?: WhatsNewView
}): JSX.Element {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      {open && <WhatsNewContent releasesUrl={releasesUrl} initialView={view} />}
    </Dialog>
  )
}
