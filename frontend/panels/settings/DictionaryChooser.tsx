/**
 * Settings → Dictionary → Engine: a list of the dictionary engines beside a panel about one of
 * them, in the shape of the OCR engine chooser (`EngineChooser.tsx`), whose class names and
 * keyboard model it shares.
 *
 * - The VIEWED engine is the one the panel describes (highlighted in the list, and the listbox's
 *   selected option). Clicking a row, or moving to it with the keyboard, only views it: its
 *   description, pop-up picture, download and settings, with nothing changed.
 * - The ACTIVE engine is the one lookups use (`yomitanSettings.popupType`). Its row carries a
 *   green check (announced as "In use", and `aria-current`), and its panel says "Active". An
 *   engine is made active only from its panel's header, "Use <name>"; it is shown as active from
 *   the click, not from the saved setting, so the panel does not flash the button back during the
 *   write. Choosing is the caller's (`onChoose`): it saves, mirrors and reloads the reader
 *   windows, and for the Yomitan API opens its setup wizard.
 *
 * The viewed engine starts as, and follows, the active one. The list is one tab stop: the arrow
 * keys and Home/End move the highlight and the panel with it; Enter and Space on a row only view
 * it. Tab moves on to the panel, whose button chooses; once used, focus goes back to the row.
 *
 * No engine is bundled: each is downloaded from its pinned upstream release when first chosen
 * (EXTENSION_DOWNLOADS.md). A viewed engine that is not downloaded offers its download in place
 * of "Use <name>" ("Download · 15 MB", or "Use when downloaded" for one under way); the caller
 * asks first, downloads, and switches only once the download is ready (`pending` is the engine
 * waiting for its download, "Switching when ready"). The download's progress block sits in the
 * panel, and the overflow menu removes a downloaded engine that is not in use. After an app update
 * moved an engine's pin, its new release downloads in the background while the earlier one stays
 * in use; that update has its own progress block ("Updating to …").
 *
 * An engine that cannot read the language being learned (10ten reads Japanese only, Hachidori the
 * languages it has packs for: `DICTIONARY_ENGINES[…].languages`) stays listed, faded with "Japanese
 * only" (or "No Cantonese"), and its panel's "Use" is disabled with the reason. When the setting
 * names such an engine, Yomitan is in use in its place (`effectiveDictionaryEngine`), and a note
 * under the frame says so. An engine this computer cannot run (`notOn`: OwOtan on Linux) is shown
 * the same way, "Not on Linux".
 *
 * Each row leads with the engine's picture (`DictionaryEngineIcon`). Copy comes from
 * `DICTIONARY_ENGINES` in `ui/settings.ts`; the pop-up picture beside the description from
 * frontend/assets/dictionary-previews/ (`DictionaryPreview`). The decisions are
 * `ui/engine-chooser.ts`.
 */
import { useId, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { Check, Download, Ellipsis, ExternalLink, Trash2 } from 'lucide-react'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import {
  Badge,
  Button,
  Callout,
  ConfirmDialog,
  IconButton,
  Menu,
  MenuContent,
  MenuItem,
  MenuTrigger,
  Tooltip
} from '@kit'
import {
  DICTIONARY_ENGINES,
  dictionaryEngineLanguageHint,
  dictionaryEngineLanguageReason,
  dictionaryEngineRunsOn,
  isApiEngine,
  type DictionaryEngine
} from '../../bridge/dictionaryEngine'
import { useLanguage } from '../../bridge/useLanguage'
import { useExtensionControls, useExtensionStatus, type ExtensionControls } from '../../bridge/extensions'
import {
  canRemoveExtension,
  downloadButtonLabel,
  downloadEngineFor,
  removePrompt,
  updateActions,
  updateDownload,
  updateLine,
  type ExtensionEngine
} from '@ui/extension-download'
import { dictionaryUseAction, listKeyTarget, activateLabel } from '@ui/engine-chooser'
import { ModelDownload } from './ModelDownload'
import { InUseCheck } from './EngineChooser'
import { DictionaryPreview } from '../../components/DictionaryPreview'
import { DictionaryEngineIcon, DictionaryRunsIcon } from '../../components/EngineIcon'
import { ExperimentalBadge } from '../../components/ExperimentalBadge'
import './engine-chooser.css'
import './dictionary-chooser.css'
import { useDictionaryReadiness } from '../../bridge/dictionaryReadiness'

const ENGINES = Object.keys(DICTIONARY_ENGINES) as DictionaryEngine[]

function DictionaryItem({
  engine,
  id,
  viewed,
  inUse,
  recommended,
  unsupported,
  onView
}: {
  engine: DictionaryEngine
  id: string
  /** Why it cannot be used for the language being learned, or null. */
  unsupported: string | null
  /** The panel shows this engine: the listbox's selected option. */
  viewed: boolean
  /** Lookups use this engine (or the pick being saved): the check mark. */
  inUse: boolean
  /** Badged "Recommended" (onboarding's step). */
  recommended: boolean
  onView: () => void
}): ReactNode {
  const info = DICTIONARY_ENGINES[engine]
  const status = useExtensionStatus(downloadEngineFor(engine))
  const missing = status !== null && status.state !== 'ready'
  const [language] = useLanguage()
  return (
    <div
      id={id}
      role="option"
      aria-selected={viewed}
      aria-current={inUse ? 'true' : undefined}
      tabIndex={viewed ? 0 : -1}
      className="engine-item"
      data-viewed={viewed ? '' : undefined}
      data-in-use={inUse ? '' : undefined}
      data-unavailable={unsupported ? '' : undefined}
      // Focus views (the arrow keys, a click); nothing here makes the engine active.
      onFocus={onView}
      onClick={(event) => event.currentTarget.focus()}
    >
      <DictionaryEngineIcon engine={engine} className="engine-item-icon" />
      <span className="engine-item-text">
        <span className="engine-item-name">
          {info.name}
          <DictionaryRunsIcon engine={engine} />
          {missing && (
            <span className="engine-runs" title="Not downloaded yet">
              <Download aria-label="Not downloaded yet" />
            </span>
          )}
        </span>
        <span className="engine-item-tagline">{info.tagline}</span>
        {unsupported && (
          <Tooltip content={unsupported}>
            <span className="engine-item-hint" data-tone="muted">
              {dictionaryEngineLanguageHint(engine, language.code)}
            </span>
          </Tooltip>
        )}
        {recommended && !unsupported && (
          <Badge tone="accent" className="engine-item-badge">
            Recommended
          </Badge>
        )}
        {info.experimental && <ExperimentalBadge className="engine-item-badge" />}
      </span>
      {inUse && <InUseCheck />}
    </div>
  )
}

/** "Remove Hachidori?", from the panel's overflow menu. */
function RemoveEngineDialog({
  controls,
  open,
  onOpenChange
}: {
  controls: ExtensionControls
  open: boolean
  onOpenChange: (open: boolean) => void
}): ReactNode {
  const { status, run } = controls
  const [last, setLast] = useState(status)
  if (status && status !== last) setLast(status)
  const shown = status ?? last
  const prompt = shown ? removePrompt(shown) : null
  return (
    <ConfirmDialog
      open={open && shown !== null}
      onOpenChange={onOpenChange}
      title={prompt?.title ?? ''}
      description={prompt?.description}
      confirmLabel="Remove"
      tone="danger"
      onConfirm={() => {
        onOpenChange(false)
        run('delete')
      }}
    />
  )
}

function DictionaryDetail({
  engine,
  id,
  inUse,
  pending,
  selectedDownload,
  unsupported,
  onUse,
  children
}: {
  engine: DictionaryEngine
  id: string
  inUse: boolean
  /** Why it cannot be used for the language being learned, or null. */
  unsupported: string | null
  /** A switch to this engine is waiting for its download. */
  pending: boolean
  /** The download the saved engine needs (none for the Yomitan API and Fushi): it cannot be removed from here. */
  selectedDownload: ExtensionEngine | null
  onUse: () => void
  children: ReactNode
}): ReactNode {
  const info = DICTIONARY_ENGINES[engine]
  const headingId = `${id}-heading`
  const runtime = useDictionaryReadiness(engine)
  const needs = downloadEngineFor(engine)
  const download = useExtensionControls(needs)
  const status = download.status
  // Unknown (an older backend, the preview) counts as ready: nothing to download then.
  const ready = status === null || status.state === 'ready'
  const action = dictionaryUseAction({ inUse, pending, download: status?.state ?? null, reads: !unsupported })
  const reasonId = `${id}-reason`
  const [confirmRemove, setConfirmRemove] = useState(false)
  const update = updateDownload(status)
  const version = status?.update?.from || status?.version || info.version
  const removable = canRemoveExtension(status) && needs !== selectedDownload && download.pending === null
  const showMenu = !isApiEngine(engine) && status !== null && status.source !== 'development'
  return (
    <section id={id} className="engine-detail" aria-labelledby={headingId}>
      <header className="engine-detail-header">
        <h3 id={headingId} className="k-heading engine-detail-name">
          {info.name}
          <DictionaryRunsIcon engine={engine} />
          {info.experimental && <ExperimentalBadge />}
        </h3>
        {action === 'active' ? (
          <Badge tone={runtime.view.badge.tone}>{runtime.view.badge.label}</Badge>
        ) : action === 'pending' ? (
          <Badge>Switching when ready</Badge>
        ) : action === 'use' || action === 'unavailable' ? (
          <Button
            size="sm"
            variant="primary"
            disabled={action === 'unavailable'}
            aria-describedby={action === 'unavailable' ? reasonId : undefined}
            onClick={onUse}
          >
            {activateLabel(info.name)}
          </Button>
        ) : (
          <Button size="sm" variant="primary" onClick={onUse}>
            <Download aria-hidden />
            {action === 'download' ? downloadButtonLabel(status) : 'Use when downloaded'}
          </Button>
        )}
        {showMenu && (
          <Menu>
            <Tooltip content="More">
              <MenuTrigger asChild>
                <IconButton label={`More ${info.name} actions`} size="sm">
                  <Ellipsis />
                </IconButton>
              </MenuTrigger>
            </Tooltip>
            <MenuContent align="end">
              <MenuItem icon={<Trash2 />} tone="danger" disabled={!removable} onSelect={() => setConfirmRemove(true)}>
                {needs === selectedDownload && canRemoveExtension(status)
                  ? 'Remove downloaded engine… (switch to another engine first)'
                  : 'Remove downloaded engine…'}
              </MenuItem>
            </MenuContent>
          </Menu>
        )}
      </header>
      {/* The pop-up's picture is a thumbnail beside the words (it opens full size), so the
          panel's download progress stays in view. */}
      <div className="dictionary-detail-intro">
        <div className="dictionary-detail-words">
          <p className="engine-detail-description">{info.description}</p>
          <ul className="engine-strengths">
            {info.strengths.map((strength) => (
              <li key={strength}>
                <Check aria-hidden />
                <span>{strength}</span>
              </li>
            ))}
          </ul>
        </div>
        <DictionaryPreview engine={engine} />
      </div>
      <p className="k-description">{info.requirements}</p>
      {unsupported && (
        <Callout tone="warn" id={reasonId}>
          {unsupported}{' '}
          {dictionaryEngineRunsOn(engine)
            ? 'Yomitan and the Yomitan API work with every language.'
            : 'Yomitan has the same pop-up, settings and Anki mining.'}
        </Callout>
      )}
      <p className="dictionary-detail-meta k-num">
        {/* The release in use: during an app update's background download, still the earlier one. */}
        {version && <span>Version {version}</span>}
        <span>{info.licence}</span>
        <button
          type="button"
          className="k-link dictionary-detail-upstream"
          onClick={() =>
            void openUrl(info.upstream).catch((error: unknown) => console.error('Open upstream page failed:', error))
          }
        >
          {info.upstreamLabel ?? 'Upstream'}
          <ExternalLink aria-hidden />
        </button>
      </p>
      <div className="engine-detail-settings">
        {/* While it is not downloaded (or a download is under way), its progress and actions. */}
        {status && (!ready || pending) && (
          <ModelDownload controls={download} emphasis={inUse || pending} label="Download" />
        )}
        {/* An app update's new release, downloading while the earlier one stays in use. */}
        {status && update && (
          <ModelDownload
            controls={{ ...download, status: update }}
            emphasis={false}
            label="Update"
            line={updateLine(status)}
            actions={updateActions(status)}
            labelFor={(action) => (action === 'download' ? 'Update' : null)}
          />
        )}
        {children}
      </div>
      <RemoveEngineDialog controls={download} open={confirmRemove} onOpenChange={setConfirmRemove} />
    </section>
  )
}

export function DictionaryChooser({
  active,
  pending = null,
  onChoose,
  renderSettings,
  status,
  recommended = null,
  chosen = null
}: {
  /** The engine shown as chosen: the caller's pick, ahead of the saved setting. */
  active: DictionaryEngine
  /** The engine the setting names, when the language has Yomitan stand in for it. */
  chosen?: DictionaryEngine | null
  /** An engine whose switch waits for its download. */
  pending?: DictionaryEngine | null
  onChoose: (engine: DictionaryEngine) => void
  /** The viewed engine's own settings, under the panel's hairline. */
  renderSettings: (engine: DictionaryEngine, inUse: boolean) => ReactNode
  /** A line under the frame: the reload note, or an error. */
  status?: ReactNode
  /** An engine to badge "Recommended" in the list. */
  recommended?: DictionaryEngine | null
}): ReactNode {
  const baseId = useId()
  const listRef = useRef<HTMLDivElement>(null)
  const [language] = useLanguage()
  const unsupported = (engine: DictionaryEngine): string | null => dictionaryEngineLanguageReason(engine, language.code)
  const standIn = chosen && chosen !== active && unsupported(chosen) ? chosen : null

  // The viewed engine follows the active one whenever that changes (including the first load).
  const [viewed, setViewed] = useState<DictionaryEngine>(active)
  const [followed, setFollowed] = useState<DictionaryEngine>(active)
  if (followed !== active) {
    setFollowed(active)
    setViewed(active)
  }

  const itemId = (engine: DictionaryEngine): string => `${baseId}-dictionary-${engine}`
  const detailId = `${baseId}-detail`

  const focusEngine = (engine: DictionaryEngine): void => {
    listRef.current?.querySelector<HTMLElement>(`#${CSS.escape(itemId(engine))}`)?.focus()
  }

  // "Use <name>" (or its download): the only way an engine becomes active here.
  const use = (engine: DictionaryEngine): void => {
    if (engine === active) return
    // The button gives way to "Active" (or a dialog), so the keyboard goes back to the engine's
    // row rather than falling to the page; a dialog hands focus back there too.
    focusEngine(engine)
    onChoose(engine)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>): void => {
    // Enter and Space only view the row, which is viewed already; Space must not scroll the page.
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault()
      return
    }
    const next = listKeyTarget(event.key, ENGINES.indexOf(viewed), ENGINES.length)
    if (next === null) return
    event.preventDefault()
    focusEngine(ENGINES[next])
  }

  return (
    <div className="engine-chooser">
      <div className="engine-chooser-frame">
        <div
          ref={listRef}
          role="listbox"
          aria-label="Dictionary engine"
          aria-controls={detailId}
          className="engine-list"
          onKeyDown={onKeyDown}
        >
          {ENGINES.map((engine) => (
            <DictionaryItem
              key={engine}
              engine={engine}
              id={itemId(engine)}
              viewed={engine === viewed}
              inUse={engine === active}
              recommended={engine === recommended}
              unsupported={unsupported(engine)}
              onView={() => setViewed(engine)}
            />
          ))}
        </div>
        <DictionaryDetail
          key={viewed}
          engine={viewed}
          id={detailId}
          inUse={viewed === active}
          pending={viewed === pending}
          selectedDownload={downloadEngineFor(active)}
          unsupported={unsupported(viewed)}
          onUse={() => use(viewed)}
        >
          {renderSettings(viewed, viewed === active)}
        </DictionaryDetail>
      </div>
      {standIn && (
        <div className="dictionary-chooser-status">
          <Callout tone="neutral">
            {dictionaryEngineRunsOn(standIn) ? (
              <>
                {DICTIONARY_ENGINES[standIn].name} doesn’t read {language.name}, so {DICTIONARY_ENGINES[active].name} is
                used until you switch to a language it reads.
              </>
            ) : (
              <>
                {DICTIONARY_ENGINES[standIn].name} doesn’t run on this system yet, so {DICTIONARY_ENGINES[active].name}{' '}
                is used instead.
              </>
            )}
          </Callout>
        </div>
      )}
      {status && <div className="dictionary-chooser-status">{status}</div>}
    </div>
  )
}
