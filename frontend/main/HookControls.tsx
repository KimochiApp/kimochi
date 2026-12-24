/**
 * Under a game's Text select while it is Hook (SourcePanel.tsx): which of the game's text the Log
 * reads, as one select the height of a row, so switching the Text select never makes the card jump.
 *
 * A hooked game produces several threads (the dialogue, a nameplate, menus, engine noise). The
 * select says where the text comes from, with its latest line beside it: the game's Agent script
 * (green), LunaHook choosing the dialogue automatically (blue: by the thread remembered for this
 * game, or by matching each thread's text against what is on screen), or a thread chosen by hand.
 * Its menu lists those in that order, each on one line: the script with its game and platform,
 * Automatic, then every thread that has carried the language being read with its latest text, so
 * a wrong choice is one click to correct (and is remembered for the game). The rest (engine names,
 * file paths, numbers) are behind "Show all". The menu keeps its rows in place as text arrives
 * (native orders them by when the hooker found them). While the hook starts, downloads, or waits
 * for text, the select says so in place.
 */
import { useState, type ReactNode } from 'react'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import { AlertTriangle, Check, ChevronsUpDown, MessageSquareText, ScrollText, Sparkles } from 'lucide-react'
import {
  Callout,
  Menu,
  MenuCheckboxItem,
  MenuContent,
  MenuItem,
  MenuLabel,
  MenuSeparator,
  MenuTrigger,
  Spinner
} from '@kit'
import {
  texthookRecheckRuntime,
  texthookSelect,
  type AgentScript,
  type HookStatus,
  type HookThread
} from '../bridge/textHook'
import { chooseEngine, currentEngine, megabytes, platformName } from './agentEngine'
import { progressProps, type FieldProgress } from './fieldProgress'
import { SidebarNotice } from './SidebarNotice'
import { VcRedistNotice } from '../components/VcRedistNotice'
import { useLanguage } from '../bridge/useLanguage'
import { useTextLang } from '../bridge/useTextLang'

/** One line of a thread's text, for a menu row. */
const firstLine = (text: string): string => text.replace(/\s+/g, ' ').trim()

function threadLabel(thread: HookThread): string {
  return firstLine(thread.preview) || thread.name
}

/**
 * The game took the hook, but the hooker could not patch some of the code its text may go through,
 * and no dialogue has been found since. Unlike a game that cannot be hooked at all (the session
 * fails), this is often a matter of the game's memory in this run: restarting the game helps. Not
 * for a Unity game whose text Kimochi reads itself: its threads come without the hooker.
 */
function couldNotHook(status: HookStatus): boolean {
  return (
    status.phase === 'hooked' &&
    !status.unityText &&
    !status.threads.some((t) => t.selected) &&
    (status.hookFailures?.length ?? 0) > 0
  )
}

/** A download under way, as the select's fill (like the OCR model's and the Dictionary's). */
function downloadProgress(status: HookStatus): FieldProgress | null {
  const d = status.download
  if (status.phase !== 'downloading' || !d) return null
  const value = d.total > 0 ? Math.min(100, (d.done / d.total) * 100) : 0
  const engine = status.engine?.name ?? 'the hooker'
  // Agent counts both downloading and xz unpacking in `total`, so show percentage rather than
  // doubled megabytes that would contradict the offer's download size.
  const isAgent = status.engine?.id === 'agent'
  return {
    value,
    exact: d.total > 0,
    short: `${Math.floor(value)}%`,
    title:
      d.total > 0
        ? isAgent
          ? `Preparing ${engine}: ${Math.floor(value)}%`
          : `Downloading ${engine}: ${megabytes(d.done)} of ${megabytes(d.total)}`
        : `Downloading ${engine}`
  }
}

/** What the select shows, and whether it is still working on it. */
function shown(status: HookStatus, selected: HookThread | null): { busy: boolean; warn?: boolean; text: string } {
  const engine = status.engine?.name ?? 'the hooker'
  switch (status.phase) {
    case 'starting':
      return { busy: true, text: 'Starting…' }
    case 'downloading': {
      const d = status.download
      const percent = d && d.total > 0 ? Math.floor((d.done / d.total) * 100) : 0
      return { busy: true, text: `Downloading ${engine}… ${percent}%` }
    }
    case 'attaching':
      return { busy: true, text: 'Hooking…' }
    default:
      break
  }
  if (selected) return { busy: false, text: threadLabel(selected) }
  if (status.threads.length === 0)
    return couldNotHook(status)
      ? { busy: false, warn: true, text: 'No text hooked' }
      : { busy: true, text: 'Waiting for text…' }
  // Nothing matched the screen yet: the reader can choose.
  if (status.pickNote) return { busy: false, warn: true, text: 'Choose the text…' }
  return { busy: true, text: 'Finding the dialogue…' }
}

/** Where the hooked text comes from, as the select shows it. */
type HookChoice = 'agent' | 'automatic' | 'thread'

export function HookControls({
  status,
  agent = null,
  onManage
}: {
  status: HookStatus
  /** The game's Agent script, known before the session is (from its window). */
  agent?: AgentScript | null
  onManage: () => void
}): ReactNode {
  const failed = status.phase === 'failed' || status.phase === 'ended'
  const missing = status.vcRedist ?? []
  return (
    <>
      {missing.length > 0 && (
        <VcRedistNotice
          className="src-notice sb-notice"
          missing={missing}
          onRecheck={async () => ((await texthookRecheckRuntime()).vcRedist ?? []).length > 0}
        >
          {failed
            ? "Kimochi can't hook this game: this PC is missing a Microsoft component it needs."
            : 'Some of this game may not be hooked, such as its voices: this PC is missing a Microsoft component Kimochi needs.'}
        </VcRedistNotice>
      )}
      {failed && status.detail && !missing.length && (
        <SidebarNotice
          action={status.helpUrl ? 'How to update Wine' : 'Open Text Hooker settings'}
          onAction={() => {
            const url = status.helpUrl
            if (url) void openUrl(url).catch(() => undefined)
            else onManage()
          }}
        >
          {status.detail}
        </SidebarNotice>
      )}
      {couldNotHook(status) && (
        <Callout tone="warn" className="src-notice">
          <span title={status.hookFailures?.join('\n')}>
            Kimochi reached the game but couldn&apos;t hook some of its text. If the dialogue doesn&apos;t show up,
            restart the game while Kimochi is open.
          </span>
        </Callout>
      )}
      {status.fallback && status.phase === 'hooked' && !missing.length && (
        <div className="src-hook-status">
          <AlertTriangle aria-hidden />
          <span>
            {status.fallback}. Using {status.engine?.name ?? 'another hooker'}.
          </span>
        </div>
      )}
      <HookSelect status={status} agent={status.agent ?? agent} />
    </>
  )
}

/** The select's colour tile: green for the Agent script, blue for Automatic, plain for a thread. */
function HookTile({ choice }: { choice: HookChoice }): ReactNode {
  return (
    <span className="src-hook-tile" data-kind={choice} aria-hidden>
      {choice === 'agent' ? <ScrollText /> : choice === 'automatic' ? <Sparkles /> : <MessageSquareText />}
    </span>
  )
}

function HookSelect({ status, agent }: { status: HookStatus; agent: AgentScript | null }): ReactNode {
  const selected = status.threads.find((thread) => thread.selected) ?? null
  const failed = status.phase === 'failed' || status.phase === 'ended'
  const view = shown(status, selected)
  const [showAll, setShowAll] = useState(false)
  // `japanese`: some of the thread's text has read as the language being read.
  const [language] = useLanguage()
  // The hooked line is the learner's text.
  const textLang = useTextLang()
  const listed = showAll ? status.threads : status.threads.filter((thread) => thread.japanese || thread.selected)
  const hidden = status.threads.length - status.threads.filter((thread) => thread.japanese || thread.selected).length
  const engine = status.phase === 'idle' ? (agent ? 'agent' : 'luna') : currentEngine(status)
  const manual = status.selectedBy === 'manual' && selected !== null
  const choice: HookChoice = manual ? 'thread' : engine === 'agent' && agent ? 'agent' : 'automatic'
  // An Agent script that only runs where LunaHook can't (an emulated console game): no LunaHook.
  const luna = !status.engines || status.engines.includes('luna') || status.phase === 'idle'
  const how =
    status.selectedBy === 'saved'
      ? 'Remembered for this game'
      : status.selectedBy === 'auto'
        ? 'Matched to screen'
        : status.pickNote
          ? status.pickUnread
            ? "Can't read the screen"
            : 'Nothing matches the screen yet'
          : 'Matched to screen'
  const download = downloadProgress(status)
  const preview = selected ? threadLabel(selected) : null
  const pick = (next: HookChoice, key: string | null = null): void => {
    if (next === 'agent' || next === 'automatic') {
      const wanted = next === 'agent' ? 'agent' : 'luna'
      if (currentEngine(status) !== wanted) chooseEngine(status, wanted)
    }
    if (next === 'thread' || status.selectedBy === 'manual') void texthookSelect(key).catch(() => {})
  }
  return (
    <Menu>
      <MenuTrigger asChild disabled={failed || (status.threads.length === 0 && !agent)}>
        <button
          type="button"
          className="k-select-trigger sb-select src-hook-trigger"
          aria-label="Hooked text"
          data-kind={choice}
          title={status.pickNote ?? undefined}
          {...progressProps(download)}
        >
          {view.busy ? (
            <Spinner label={view.text} />
          ) : view.warn ? (
            <AlertTriangle className="src-hook-warn" aria-hidden />
          ) : (
            <HookTile choice={choice} />
          )}
          <span className="src-hook-trigger-body">
            {choice !== 'thread' && (
              <span className="src-hook-trigger-title">
                {choice === 'agent' ? (agent?.custom ? 'Your Script' : 'Agent Script') : 'Automatic'}
              </span>
            )}
            <span
              className={choice === 'thread' ? 'src-hook-trigger-title' : 'src-hook-trigger-preview'}
              lang={preview ? textLang : undefined}
            >
              {preview ?? view.text}
            </span>
          </span>
          <ChevronsUpDown className="k-select-trigger-icon" aria-hidden />
        </button>
      </MenuTrigger>
      <MenuContent align="start" className="src-hook-menu">
        {agent && (
          <>
            <MenuLabel>{agent.custom ? 'Your Agent Script' : 'Agent Script'}</MenuLabel>
            <MenuItem
              className="src-hook-line"
              icon={<ScrollText className="src-hook-line-icon" data-kind="agent" aria-hidden />}
              onSelect={() => pick('agent')}
            >
              <span className="src-hook-line-text" lang={textLang}>
                {engine === 'agent' && preview ? preview : agent.title}
              </span>
              <span className="src-hook-line-end">
                {engine === 'agent' && preview && <span className="src-hook-line-meta">{agent.title}</span>}
                <span className="src-hook-platform">{platformName(agent.platform)}</span>
                {agent.download > 0 && (
                  <span className="src-hook-line-meta k-num" title="Downloaded the first time (Frida and the scripts)">
                    {megabytes(agent.download)}
                  </span>
                )}
                {choice === 'agent' && <Check className="src-hook-check" aria-hidden />}
              </span>
            </MenuItem>
          </>
        )}
        {luna && (
          <>
            {agent && <MenuSeparator />}
            <MenuLabel>LunaHook</MenuLabel>
            <MenuItem
              className="src-hook-line"
              icon={<Sparkles className="src-hook-line-icon" data-kind="automatic" aria-hidden />}
              onSelect={() => pick('automatic')}
            >
              <span className="src-hook-line-label">Automatic</span>
              <span className="src-hook-line-preview" lang={textLang}>
                {engine === 'luna' && !manual && preview ? preview : ''}
              </span>
              <span className="src-hook-line-end">
                <span className="src-hook-line-meta">{how}</span>
                {choice === 'automatic' && <Check className="src-hook-check" aria-hidden />}
              </span>
            </MenuItem>
          </>
        )}
        {listed.length > 0 && (
          <>
            <MenuSeparator />
            <MenuLabel>Detected text</MenuLabel>
            {listed.map((thread) => (
              <MenuItem
                key={thread.key}
                className="src-hook-line"
                title={thread.hookcode}
                onSelect={() => pick('thread', thread.key)}
              >
                <span className="src-hook-line-text" lang={textLang}>
                  {threadLabel(thread)}
                </span>
                <span className="src-hook-line-end">
                  <span className="src-hook-line-meta">{thread.name}</span>
                  {manual && thread.selected && <Check className="src-hook-check" aria-hidden />}
                </span>
              </MenuItem>
            ))}
          </>
        )}
        {hidden > 0 && (
          <>
            <MenuSeparator />
            <MenuCheckboxItem
              checked={showAll}
              // Stays open: the reader is looking through the list.
              onSelect={(event) => event.preventDefault()}
              onCheckedChange={(checked) => setShowAll(checked === true)}
            >
              Show all ({hidden} without {language.name})
            </MenuCheckboxItem>
          </>
        )}
      </MenuContent>
    </Menu>
  )
}
