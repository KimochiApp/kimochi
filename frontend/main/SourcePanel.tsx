/**
 * The sidebar's Source: one card that says where the Log's text comes from, a menu to change it,
 * and under it what applies to that source.
 *
 * Nothing chosen yet is a dashed card. The menu offers a Window or screen (a submenu of every
 * window and display, as thumbnails) and Browser, then Text only: Clipboard and WebSocket with no
 * window. Once a window or screen is chosen the card shows it live (a fresh frame every few seconds,
 * crossfaded in) with its regions marked; clicking the picture brings a window to the front, and
 * the card's foot holds Crop area and Change source. Under them, in the card, the Text select
 * says how the source is read (ui/source-text.ts):
 *
 * - OCR reads its pixels.
 * - Hook reads a game from inside it (Windows games, also through Proton or Wine): exact, and as
 *   soon as it appears. A row under the select chooses which of the game's text (HookControls.tsx).
 * - Clipboard and WebSocket take lines another tool sends, shown in a row under the select.
 *
 * The last three are reliable text: the overlay shows each line in a card over the source, and OCR
 * only places it (Auto align) and, with OCR other text, reads the rest of the screen. Each source
 * keeps its own choice. Turning Hook off leaves the game hooked (native just stops passing its
 * text on), so turning it back on, or coming back to the game from another source, is instant.
 *
 * Under the card: Scan (Force rescan while OCR runs on its own), Quick Shot (always there,
 * whatever the source), and Options: the overlay and its quick settings, what OCR does, Auto game
 * pause and Enhance Anki cards.
 *
 * Where the system chooses what is shared (`capture.pickerRequired`), "Window or screen" opens the
 * system picker instead of the grid, and the card is followed by the picker's progress, or by a
 * "Choose in system picker" button again once the shared source has closed.
 */
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import {
  Aperture,
  AppWindow,
  ArrowLeftRight,
  ArrowUpRight,
  Check,
  ChevronRight,
  ChevronsUpDown,
  CirclePause,
  Clipboard,
  Crop,
  Eye,
  FileText,
  Globe,
  ImageIcon,
  Info,
  Monitor,
  Palette,
  Plug,
  Plus,
  Radio,
  RefreshCw,
  RotateCcw,
  ScanText,
  ScreenShare,
  ScrollText,
  Settings,
  SlidersHorizontal,
  Sparkles,
  SquareDashed,
  X
} from 'lucide-react'
import * as MenuPrimitive from '@radix-ui/react-dropdown-menu'
import { browserRescan, useBrowserBridge, type BrowserBridgeStatus } from '../bridge/browserBridge'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  Button,
  Callout,
  Menu,
  MenuContent,
  MenuItem,
  MenuLabel,
  MenuSeparator,
  MenuSub,
  MenuSubContent,
  MenuTrigger,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Spinner,
  Switch,
  Tooltip
} from '@kit'
import { SourceGrid, SystemPickerButton, type CatalogSource } from './SourceGrid'
import { HookControls } from './HookControls'
import { HookProcessDialog } from './HookProcessDialog'
import {
  texthookStart,
  texthookStatus,
  texthookStop,
  texthookTargets,
  useHookStatus,
  type HookTarget
} from '../bridge/textHook'
import {
  customProcess,
  customProcessRecord,
  exeTitle,
  gameKey,
  hookSettings,
  openTextHookerSettings,
  textHookOn,
  updateHookGame,
  useHookDefaults,
  useHookGames,
  windowGameTitle,
  withHookProcess
} from './hookGames'
import { invoke } from '@tauri-apps/api/core'
import { bestWatcher, resolveWatcher, type WatcherChoice } from '../../ui/watcher'
import type { OcrMode } from '../bridge/settings'
import type { AutoOCRSettings } from '../vendor/shared-types'
import { getSettings, onSettingsChange, updateSettings } from '@texthooker/lib/settings'
import type { InputSource } from '@texthooker/input-source'
import { useExternalLine } from '@texthooker/lib/externalLine'
import { SourceIcon } from '../components/SourceIcon'
import {
  clickThroughLocked,
  isOverlayTextVisible,
  SETTINGS_DEFAULTS,
  type CardScreenshotSettings,
  type CardTagsSettings,
  type SentenceAudioSettings
} from '../../ui/settings'
import { DEFAULT_GROUPING, type GroupingSettings } from '../../ui/annotations'
import { sourceCardKey, type TextMode } from '../../ui/source-text'
import { useSetting } from '../bridge/useSetting'
import { useViewState } from '../bridge/state'
import { useHotkeys } from '../bridge/useHotkeys'
import {
  nativeError,
  onEvent,
  openSettings,
  sourceWindowState,
  startSystemPick,
  triggerAction,
  useSystemPick,
  type SettingsTabName,
  type SourceWindowState
} from '../bridge/tauri'
import type { NativeCrop } from '../bridge/types'
import { formatAccelerator, keyPlatformOf } from '../panels/settings/accelerator'
import { showAnkiTab } from '../panels/settings/ankiPageTab'
import { showSettingsTab } from '../panels/settings/showSettingsTab'
import { isGamingMode, useCapabilities } from '../bridge/capabilities'
import { GnomeExtensionNotice } from './GnomeExtensionNotice'
import { flatpakOverlayBlocked } from '../bridge/flatpakLimits'
import { GnomeWindowLink } from './GnomeWindowLink'
import { HyprlandWindowLink } from './HyprlandWindowLink'
import { LinuxSourceCrop } from './LinuxSourceCrop'
import { useHookPlacement } from './hookPlacement'
import { storedProfile, useReaderInput, useSourceText, updateSourceProfile } from './sourceText'
import type { ControllerWiring } from '../panels/useController'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import { keepShape } from '@ui/preview-shape'
import { useLanguage } from '../bridge/useLanguage'
import { useTextLang } from '../bridge/useTextLang'
import { refusalText, useGamePause, useGamePauseNotice } from '../bridge/gamePause'
import { AlignLockMark } from '../components/AlignLockMark'

type Controller = ControllerWiring['props']

/** Apple's guide to Game Mode, which says how to turn it off. */
const GAME_MODE_HELP = 'https://support.apple.com/en-us/105118'

/** How often the live preview asks for a new frame, and how soon it retries after `busy:`. */
const REFRESH_MS = 2500
const BUSY_RETRY_MS = 900
/** The crossfade; matches `.src-frame`'s opacity transition. */
const FADE_MS = 700

const WINDOW_TYPE = {
  label: 'Window or screen',
  icon: <AppWindow />,
  detail: 'Read text from an app, a game or a whole display.'
}
const BROWSER_TYPE = {
  label: 'Browser',
  icon: <Globe />,
  detail: 'Read pictures on web pages with the Kimochi extension.'
}
/** Text only: lines another tool sends, with no window to read or draw over. */
const TEXT_ONLY_TYPES = [
  {
    mode: 'clipboard',
    label: 'Clipboard',
    icon: <Clipboard />,
    detail: 'Pick up text copied by a text hooker.'
  },
  {
    mode: 'websocket',
    label: 'WebSocket',
    icon: <Radio />,
    detail: 'Receive lines from a text source on your network.'
  }
] as const satisfies readonly { mode: InputSource; label: string; icon: ReactNode; detail: string }[]

/** The Text select's choices: each a coloured tile (like the engines'), its name and what it does. */
const TEXT_MODE_INFO: Record<TextMode, { name: string; tagline: string }> = {
  ocr: { name: 'OCR', tagline: 'Read text straight from the screen' },
  hook: { name: 'Hook', tagline: 'Read live dialogue directly from the game' },
  clipboard: { name: 'Clipboard', tagline: 'Read text copied to your clipboard' },
  websocket: { name: 'WebSocket', tagline: 'Stream text from a WebSocket server' }
}
const TEXT_MODE_LIST: readonly TextMode[] = ['ocr', 'hook', 'clipboard', 'websocket']

/** The Browser card's line: the page being read, or what is missing. */
function browserDetail(status: BrowserBridgeStatus): string {
  if (!status.enabled) return 'Turned off in Settings → Sources'
  if (status.error) return 'Can’t listen for the extension'
  if (!status.connected) return 'Waiting for the extension'
  if (status.page?.title) return status.page.title
  return `Connected to ${status.browsers?.[0] ?? 'your browser'}: pick a picture`
}

/** The Log's input, and changing it (with Clipboard and WebSocket Text only or over the window). */
function useInputSource(): [InputSource, boolean | undefined, (next: InputSource, textOnly?: boolean) => void] {
  const { input, textOnly } = useReaderInput()
  const choose = (next: InputSource, nextTextOnly?: boolean): void => {
    const patch: { inputSource?: InputSource; textOnly?: boolean } = {}
    if (next !== input) patch.inputSource = next
    if (nextTextOnly !== undefined && nextTextOnly !== textOnly) patch.textOnly = nextTextOnly
    if (Object.keys(patch).length) void updateSettings(patch)
  }
  return [input, textOnly, choose]
}

/** The Text select's tile for a mode: OCR indigo, Hook violet, Clipboard teal, WebSocket amber. */
function TextModeTile({ mode, agent = false }: { mode: TextMode; agent?: boolean }): ReactNode {
  return (
    <span className="engine-icon src-text-tile" data-mode={mode} aria-hidden>
      {mode === 'ocr' ? (
        <ScanText />
      ) : mode === 'hook' ? (
        agent ? (
          <ScrollText />
        ) : (
          <Plug />
        )
      ) : mode === 'clipboard' ? (
        <Clipboard />
      ) : (
        <Radio />
      )}
    </span>
  )
}

function TextModeLabel({
  mode,
  agent = false,
  detail
}: {
  mode: TextMode
  agent?: boolean
  /** After the name, quieter (the closed menu's Hook: the process hooked, when not the window's). */
  detail?: { text: string; title: string } | null
}): ReactNode {
  return (
    <span className="sb-engine-option">
      <TextModeTile mode={mode} agent={agent} />
      <span className="sb-engine-option-name">{TEXT_MODE_INFO[mode].name}</span>
      {detail && (
        <span className="src-text-detail" title={detail.title}>
          {detail.text}
        </span>
      )}
    </span>
  )
}

/**
 * Clipboard's or WebSocket's row under the Text select: the newest line it brought in, in a box
 * the height of the Hook select's, so switching between them never moves the card. WebSocket's
 * has a cog for its address (Settings → Sources, the same as Text only's).
 */
function ExternalLineBox({ source }: { source: 'clipboard' | 'websocket' }): ReactNode {
  const line = useExternalLine(source)
  const textLang = useTextLang()
  return (
    <div className="src-line-box" data-empty={line ? undefined : ''}>
      <TextModeTile mode={source} />
      <span className="src-line-box-text" lang={line ? textLang : undefined} title={line ?? undefined}>
        {line ?? (source === 'clipboard' ? 'Waiting for clipboard text…' : 'Waiting for WebSocket text…')}
      </span>
      {source === 'websocket' && (
        <button
          type="button"
          className="src-line-box-cog"
          aria-label="WebSocket settings"
          title="WebSocket settings"
          onClick={() => openSettingsTab('sources')}
        >
          <Settings aria-hidden />
        </button>
      )}
    </div>
  )
}

/** One setting in the Overlay options pop-over: its name and what it does, and its control. */
function OverlayOption({
  label,
  description,
  controlId,
  disabled,
  lock,
  children
}: {
  label: string
  description: string
  controlId?: string
  disabled?: boolean
  lock?: ReactNode
  children: ReactNode
}): ReactNode {
  return (
    <div className="src-pop-row" data-disabled={disabled ? '' : undefined}>
      <div className="src-pop-row-text">
        <label className="src-pop-row-label" htmlFor={controlId}>
          <span>{label}</span>
          {lock}
        </label>
        <span className="src-pop-row-desc">{description}</span>
      </div>
      <div className="src-pop-row-control">{children}</div>
    </div>
  )
}

/**
 * The overlay's quick settings, under the Overlay switch while it is on: Auto align (beside
 * reliable text), its style, grouping OCR's text into regions (OCR), and whether clicks go through
 * to the game, with the way to the rest of Settings → Overlay.
 */
function OverlayOptions({ reliable, cardKey }: { reliable: boolean; cardKey: string | null }): ReactNode {
  const [open, setOpen] = useState(false)
  const capabilities = useCapabilities()
  const placement = useHookPlacement(reliable ? cardKey : null)
  const [style] = useSetting<unknown>('overlayStyle', null)
  const [storedClickThrough, setClickThrough] = useSetting<boolean>('overlayClickThrough', true)
  const [storedGrouping, setGrouping] = useSetting<GroupingSettings>('textOverlayGrouping', DEFAULT_GROUPING)
  const [hoverLookup, setHoverLookup] = useSetting<boolean>('overlayHoverLookup', false)
  const grouping = { ...DEFAULT_GROUPING, ...storedGrouping }
  const clickLocked = clickThroughLocked(style, 'words')
  const clickThrough = storedClickThrough !== false || clickLocked
  const wayland = capabilities.os === 'linux' && capabilities.session?.backend === 'wayland'
  const hoverForced = wayland && capabilities.overlay.lookupOnHover === true
  const showHoverLookup =
    !isGamingMode(capabilities) && (!wayland || hoverForced || capabilities.overlay.shiftGate === true)
  const toSettings = (): void => {
    setOpen(false)
    openSettingsTab('overlay')
  }
  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button type="button" className="k-row src-row src-row-sub src-overlay-options" data-open={open || undefined}>
          <SlidersHorizontal aria-hidden />
          <span className="k-row-label src-overlay-options-label">Overlay options</span>
          <ChevronRight className="src-overlay-options-chevron" aria-hidden />
        </button>
      </PopoverTrigger>
      <PopoverContent
        side="right"
        align="start"
        sideOffset={10}
        className="src-pop"
        onOpenAutoFocus={(event) => event.preventDefault()}
      >
        <div className="src-pop-head">Overlay options</div>
        <div className="src-pop-body">
          {reliable && placement && (
            <OverlayOption
              label="Auto align"
              controlId="src-pop-auto-align"
              disabled={placement.locked}
              lock={placement.locked ? <AlignLockMark className="src-lock" /> : undefined}
              description={
                placement.locked
                  ? 'Always on while the card is Transparent.'
                  : 'Lines the card up with the game’s text. Off, drag it by its top edge and resize it by its corner.'
              }
            >
              <Switch
                id="src-pop-auto-align"
                size="sm"
                checked={placement.on}
                disabled={placement.locked}
                onCheckedChange={() => placement.toggle()}
              />
            </OverlayOption>
          )}
          <OverlayOption label="Style" description="Change the look of the overlay.">
            <Button size="sm" variant="secondary" onClick={toSettings}>
              <Palette aria-hidden />
              Change…
            </Button>
          </OverlayOption>
          {!reliable && (
            <OverlayOption
              label="Group text into regions"
              controlId="src-pop-group"
              description="Nearby lines share one box instead of a box each."
            >
              <Switch
                id="src-pop-group"
                size="sm"
                checked={grouping.enabled}
                onCheckedChange={(enabled) => void setGrouping({ ...grouping, enabled })}
              />
            </OverlayOption>
          )}
          {showHoverLookup && (
            <OverlayOption
              label="Look up on hover"
              controlId="src-pop-hover-lookup"
              disabled={hoverForced}
              description={
                hoverForced
                  ? 'Always on here: this desktop doesn’t report Shift to the overlay.'
                  : 'Rest the pointer on a word to look it up, no key needed.'
              }
            >
              <Switch
                id="src-pop-hover-lookup"
                size="sm"
                checked={hoverForced || hoverLookup}
                disabled={hoverForced}
                onCheckedChange={(checked) => void setHoverLookup(checked)}
              />
            </OverlayOption>
          )}
          <OverlayOption
            label="Click through to game"
            controlId="src-pop-click-through"
            disabled={clickLocked}
            lock={clickLocked ? <AlignLockMark className="src-lock" /> : undefined}
            description={
              clickLocked
                ? 'Always on while the text is Transparent. Hold the lookup key to look words up.'
                : 'Clicks pass straight through to the game. Hold the lookup key to use the overlay.'
            }
          >
            <Switch
              id="src-pop-click-through"
              size="sm"
              checked={clickThrough}
              disabled={clickLocked}
              onCheckedChange={(checked) => void setClickThrough(checked)}
            />
          </OverlayOption>
        </div>
        <div className="src-pop-foot">
          <Button size="sm" variant="secondary" className="src-pop-foot-btn" onClick={toSettings}>
            All overlay settings
            <ArrowUpRight aria-hidden />
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  )
}

/** A switch drawn inside a row; the row itself is the control. */
function SwitchMark({ on }: { on: boolean }): ReactNode {
  const state = on ? 'checked' : 'unchecked'
  return (
    <span className="k-switch k-switch-sm src-switch" data-state={state} aria-hidden>
      <span className="k-switch-thumb" data-state={state} />
    </span>
  )
}

/**
 * One switch row under the scan button: its icon, its name, a faint info mark whose tooltip says
 * what it does, the switch, and a cog that opens its page in Settings. The row holds three
 * controls, so it is not a button: the switch is a transparent button under the whole row
 * (`src-row-hit`), and the info mark and the cog are buttons above it.
 */
function SourceRow({
  icon,
  label,
  checked,
  disabled,
  title,
  info,
  caution,
  lock,
  settingsLabel,
  sub,
  onToggle,
  onSettings
}: {
  icon: ReactNode
  label: string
  checked: boolean
  disabled?: boolean
  title?: string
  info: ReactNode
  /** A catch in this mode: an amber pip on the info mark, and this line in its tooltip. */
  caution?: ReactNode
  /** Why the switch is held as it is (a mark with its own tooltip), after the info mark. */
  lock?: ReactNode
  settingsLabel?: string
  /** A sub-option of the row above it, indented under it. */
  sub?: boolean
  onToggle: () => void
  /** Its page in Settings, behind a cog at the row's end; none for a sub-option. */
  onSettings?: () => void
}): ReactNode {
  return (
    <div
      className={sub ? 'k-row src-row src-row-layered src-row-sub' : 'k-row src-row src-row-layered'}
      data-disabled={disabled ? '' : undefined}
      title={title}
    >
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        disabled={disabled}
        className="src-row-hit"
        onClick={onToggle}
      />
      {icon}
      <span className="k-row-label src-row-label-fit">{label}</span>
      <Tooltip
        className="src-info-tip"
        side="bottom"
        delayDuration={150}
        content={
          <>
            <p>{info}</p>
            {caution && <p className="src-info-caution">{caution}</p>}
          </>
        }
      >
        <button
          type="button"
          className="src-info"
          data-caution={caution ? '' : undefined}
          aria-label={`What ${label} does`}
        >
          <Info aria-hidden />
        </button>
      </Tooltip>
      {lock}
      <span className="src-row-fill" />
      <SwitchMark on={checked} />
      {onSettings && (
        <button
          type="button"
          className="src-row-cog"
          aria-label={settingsLabel}
          title={settingsLabel}
          onClick={onSettings}
        >
          <Settings aria-hidden />
        </button>
      )}
    </div>
  )
}

/** Shows Settings on `tab`, through the shared setting so this window's Settings follows at once. */
function openSettingsTab(tab: SettingsTabName): void {
  showSettingsTab(tab)
  void openSettings()
}

/**
 * Auto game pause, in Options: the sidebar's switch for Settings → Overlay → "Pause the
 * game while reading" (src-tauri/src/game_pause), where its cog leads. Hidden where pausing isn't
 * supported.
 */
function GamePauseRow(): ReactNode {
  const [enabled, setEnabled] = useSetting<boolean>('pauseGameWhileReading', false)
  const info = useGamePause()
  if (!info?.capability.supported) return null
  return (
    <SourceRow
      icon={<CirclePause aria-hidden />}
      label="Auto game pause"
      checked={enabled}
      info="Kimochi tries to pause your game while you look up words or use the radial menu."
      settingsLabel="Game pause settings"
      onToggle={() => void setEnabled(!enabled)}
      onSettings={() => openSettingsTab('overlay')}
    />
  )
}

/**
 * Enhance Anki cards, the last of Options (and the only one for Browser and Text only): one switch for
 * every card enhancement in Settings → Anki → Card enhancement, where its cog leads. On while any
 * of them is; turning it off turns them all off, and on turns them all on. When only some are on,
 * the info mark says which are off. Text only has no window, so there it also says no screenshot
 * is taken.
 */
function EnhanceCardsRow({ textOnly }: { textOnly?: boolean }): ReactNode {
  const [storedAudio, saveAudio] = useSetting<SentenceAudioSettings>('sentenceAudio', SETTINGS_DEFAULTS.sentenceAudio)
  const [storedShot, saveShot] = useSetting<CardScreenshotSettings>('cardScreenshot', SETTINGS_DEFAULTS.cardScreenshot)
  const [storedTags, saveTags] = useSetting<CardTagsSettings>('cardTags', SETTINGS_DEFAULTS.cardTags)
  const audio = { ...SETTINGS_DEFAULTS.sentenceAudio, ...storedAudio }
  const shot = { ...SETTINGS_DEFAULTS.cardScreenshot, ...storedShot }
  const tags = { ...SETTINGS_DEFAULTS.cardTags, ...storedTags }
  const parts = [
    { name: 'Sentence audio', on: audio.enabled },
    { name: 'Screenshot', on: shot.enabled },
    { name: 'Tags', on: tags.enabled }
  ]
  const anyOn = parts.some((p) => p.on)
  const off = parts.filter((p) => !p.on).map((p) => p.name)
  const cautions = [
    anyOn && off.length > 0 ? `Off in Card enhancement: ${off.join(', ')}.` : null,
    textOnly && shot.enabled ? 'Text only has no window to take a screenshot of.' : null
  ].filter(Boolean)
  return (
    <SourceRow
      icon={<Sparkles aria-hidden />}
      label="Enhance Anki cards"
      checked={anyOn}
      info="Adds the line's audio, a screenshot of your source and tags to new Anki cards. Sound effects are muted while sentence audio is on."
      caution={cautions.length > 0 ? cautions.join(' ') : undefined}
      settingsLabel="Card enhancement settings"
      onToggle={() => {
        const on = !anyOn
        void saveAudio({ ...audio, enabled: on })
        void saveShot({ ...shot, enabled: on })
        void saveTags({ ...tags, enabled: on })
        if (on) {
          void import('../panels/settings/sentenceAudioField')
            .then(({ detectAudioField, detectPictureField }) => {
              void detectAudioField()
              void detectPictureField()
            })
            .catch(() => undefined)
        }
      }}
      onSettings={() => {
        showAnkiTab('enhance')
        openSettingsTab('anki')
      }}
    />
  )
}

/**
 * Whether the game behind a window can be hooked, and its exe; null until known. A window shared
 * through the Wayland portal names no process until Kimochi links it to its window (KWin,
 * Hyprland), after its first frames, so it is asked about again until then. Recognised emulator
 * windows are also polled while no Agent script has matched yet so booting a game inside an
 * already-selected emulator pops up the Agent offer automatically.
 */
function useHookTarget(
  sourceId: string | null,
  sourceName: string | null,
  agentScriptsOn: boolean,
  languageCode: string,
  /** Changes when an app's custom hook process does: asked again then. */
  links: string
): HookTarget | null {
  const [found, setFound] = useState<{ id: string; target: HookTarget } | null>(null)
  useEffect(() => {
    if (!sourceId) return
    let live = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const look = (): void => {
      void texthookTargets([sourceId])
        .then((targets) => {
          if (!live) return
          const target = targets[sourceId] ?? { hookable: false }
          setFound((was) =>
            was?.id === sourceId && JSON.stringify(was.target) === JSON.stringify(target)
              ? was
              : { id: sourceId, target }
          )
          const pollPortal = !target.hookable && sourceId.startsWith('portal:window:')
          const pollEmulator = agentScriptsOn && Boolean(target.emulator) && !target.agent
          if (pollPortal || pollEmulator) timer = setTimeout(look, 3000)
        })
        .catch(() => {})
    }
    look()
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [sourceId, sourceName, agentScriptsOn, languageCode, links])
  return found && found.id === sourceId ? found.target : null
}

/** A hook session at work on its game (or on its way to it). */
const HOOK_ACTIVE = ['starting', 'downloading', 'attaching', 'hooked']

// ---------------------------------------------------------------------------- live preview

type PreviewReply =
  | { unchanged: true; token: string }
  | { unchanged?: false; url: string | null; width: number; height: number; token?: string }

interface Frame {
  id: number
  url: string
  ready: boolean
}

/**
 * The last frame of each source, kept for the life of the window: going to Settings and back
 * remounts the card, which then starts from this picture instead of an empty, shimmering well.
 */
const lastFrames = new Map<string, { url: string; size: { width: number; height: number } }>()

/**
 * The chosen source, refreshed every few seconds while the window is visible. Each new frame is
 * stacked over the last and faded in; the old one goes once the fade ends. A failed or busy capture
 * keeps the last frame, so the card never flashes empty.
 */
function useLiveFrames(
  sourceId: string,
  onStale?: (message: string | null) => void
): {
  frames: Frame[]
  size: { width: number; height: number } | null
  onLoad: (id: number) => void
} {
  const [frames, setFrames] = useState<Frame[]>(() => {
    const last = lastFrames.get(sourceId)
    return last ? [{ id: 0, url: last.url, ready: true }] : []
  })
  const [size, setSize] = useState<{ width: number; height: number } | null>(
    () => lastFrames.get(sourceId)?.size ?? null
  )
  const next = useRef(1)
  const staleRef = useRef(onStale)
  useEffect(() => {
    staleRef.current = onStale
  })

  useEffect(() => {
    // Each mount starts with a full frame, even if another sidebar has read this source.
    let lastToken: string | undefined
    let pending = false
    let alive = true
    let timer: ReturnType<typeof setTimeout> | undefined

    const schedule = (ms: number): void => {
      clearTimeout(timer)
      timer = setTimeout(() => void tick(), ms)
    }
    const tick = async (): Promise<void> => {
      if (!alive || pending) return
      // A hidden window shows nothing; resumed by the visibility listener below.
      if (document.visibilityState !== 'visible') return
      pending = true
      try {
        // WebView2 can keep reporting "visible" after the native window is hidden.
        // Keep a cheap wake-up check, rather than capturing an invisible preview forever.
        if (!(await getCurrentWindow().isVisible())) {
          if (alive) schedule(REFRESH_MS)
          return
        }
        if (!alive) return
        const frame = await invoke<PreviewReply>('source_live_thumbnail', { sourceId, lastToken })
        if (!alive) return
        staleRef.current?.(null)
        if (frame.unchanged) {
          schedule(REFRESH_MS)
          return
        }
        const url = frame.url
        if (url) {
          lastToken = frame.token
          setSize((current) => {
            const shape = keepShape(current, frame)
            lastFrames.set(sourceId, { url, size: shape })
            return shape
          })
          setFrames((current) =>
            current.at(-1)?.url === url ? current : [...current.slice(-1), { id: next.current++, url, ready: false }]
          )
        }
        schedule(REFRESH_MS)
      } catch (error) {
        if (!alive) return
        const { message, pickAgain } = nativeError(error)
        // A system-picker source that closed comes back only through the picker.
        if (pickAgain) staleRef.current?.(message)
        schedule(message.startsWith('busy:') ? BUSY_RETRY_MS : REFRESH_MS * 2)
      } finally {
        pending = false
      }
    }
    const onVisibility = (): void => {
      if (document.visibilityState === 'visible') schedule(0)
      else clearTimeout(timer)
    }
    document.addEventListener('visibilitychange', onVisibility)
    void tick()
    return () => {
      alive = false
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [sourceId])

  const drop = (id: number): void =>
    setFrames((current) => {
      const index = current.findIndex((frame) => frame.id === id)
      return index > 0 ? current.slice(index) : current
    })

  return {
    frames,
    size,
    // A data URL can finish loading before the frame is first painted, which would skip the
    // fade; wait for two paints at opacity 0 first. Once it is fully in, drop what is under it.
    onLoad: (id) =>
      requestAnimationFrame(() =>
        requestAnimationFrame(() => {
          setFrames((current) => current.map((frame) => (frame.id === id ? { ...frame, ready: true } : frame)))
          setTimeout(() => drop(id), FADE_MS + 50)
        })
      )
  }
}

/**
 * The selected window's geometry and visibility. Asked once on mount, since the card is
 * remounted coming back from Settings, then followed through source-bounds events.
 */
function useSourceWindowState(sourceId: string): SourceWindowState | null {
  const [state, setState] = useState<SourceWindowState | null>(null)
  useEffect(() => {
    let alive = true
    void sourceWindowState()
      .then((next) => alive && setState(next))
      .catch(() => undefined)
    const off = onEvent<SourceWindowState>('source-bounds', (next) => alive && setState(next))
    return () => {
      alive = false
      void off.then((unlisten) => unlisten())
    }
  }, [sourceId])
  return state?.sourceId === sourceId ? state : null
}

function useFullScreen(sourceId: string): boolean {
  return Boolean(useSourceWindowState(sourceId)?.fullscreen)
}

/** A crop as percentages of its reference frame, for positioning over the preview. */
function cropBox(crop: NativeCrop | null): CSSProperties | null {
  return crop && crop.reference_width > 0 && crop.reference_height > 0
    ? {
        left: `${(crop.x / crop.reference_width) * 100}%`,
        top: `${(crop.y / crop.reference_height) * 100}%`,
        width: `${(crop.width / crop.reference_width) * 100}%`,
        height: `${(crop.height / crop.reference_height) * 100}%`
      }
    : null
}

function LivePreview({
  sourceId,
  crop,
  ankiCrop = null,
  live,
  placeholder,
  hint,
  onStale
}: {
  sourceId: string
  crop: NativeCrop | null
  /** The part that goes on Anki cards: a green outline, nothing dimmed. */
  ankiCrop?: NativeCrop | null
  live: boolean
  placeholder: ReactNode
  /** Shown over the picture while the card is hovered. */
  hint?: ReactNode
  /** Why the source must be chosen in the system picker again, or null once it reads again. */
  onStale?: (message: string | null) => void
}): ReactNode {
  const { frames, size, onLoad } = useLiveFrames(sourceId, onStale)
  const ratio = size ? size.width / size.height : 16 / 9
  // The well follows the frame's shape within limits; the frame sits inside it, fitted, with
  // room around it — a tall window stands in the middle of a wide well.
  const boxRatio = Math.min(Math.max(ratio, 1.3), 2.4)
  const region = cropBox(crop)
  const ankiRegion = cropBox(ankiCrop)

  return (
    <span className="src-shot" style={{ aspectRatio: boxRatio }}>
      <span className="src-stage" style={{ '--src-ratio': ratio } as CSSProperties}>
        {frames.map((frame) => (
          <img
            key={frame.id}
            className="src-frame"
            src={frame.url}
            alt=""
            draggable={false}
            data-ready={frame.ready || undefined}
            onLoad={() => onLoad(frame.id)}
          />
        ))}
        {region && <span className="src-region" style={region} />}
        {ankiRegion && <span className="src-region src-region-anki" style={ankiRegion} />}
      </span>
      {frames.length === 0 && <span className="src-shot-wait">{placeholder}</span>}
      {hint}
      {live && (
        <span className="src-live">
          <span className="src-live-dot" />
          Auto
        </span>
      )}
    </span>
  )
}

// ---------------------------------------------------------------------------- cards

function CardHead({
  icon,
  title,
  detail,
  chevron = true
}: {
  icon: ReactNode
  title: ReactNode
  detail?: ReactNode
  chevron?: boolean
}): ReactNode {
  return (
    <span className="src-head">
      <span className="src-head-icon">{icon}</span>
      <span className="src-head-text">
        <span className="src-head-title">{title}</span>
        {detail && <span className="src-head-detail">{detail}</span>}
      </span>
      {chevron && <ChevronsUpDown className="src-head-chevron" />}
    </span>
  )
}

/** One source type in the Change source menu: an icon tile, its name and what it does. */
function TypeBody({
  type,
  selected,
  sub
}: {
  type: { label: string; icon: ReactNode; detail: string }
  selected: boolean
  sub?: boolean
}): ReactNode {
  return (
    <>
      <span className="src-type-icon">{type.icon}</span>
      <span className="src-type-text">
        <span className="src-type-label">{type.label}</span>
        <span className="src-type-detail">{type.detail}</span>
      </span>
      {selected && <Check className="src-type-check" />}
      {sub && <ChevronRight className="src-type-chevron" />}
    </>
  )
}

/** What the source menu marks as chosen. */
type Chosen = 'window' | 'browser' | 'clipboard' | 'websocket' | null

/**
 * The source menu (Choose a source, Change source): a Window or screen, which opens the grid of
 * windows and displays (or with `pickerRequired` the system picker), and Browser; then Text only,
 * Clipboard and WebSocket with no window. Quick Shot is not a source: it has its own button.
 */
function SourceMenuContent({
  chosen,
  currentId,
  gridOpen,
  pickerRequired,
  linuxPortal,
  onGridOpen,
  onChooseType,
  onChooseSource,
  onSystemPick,
  onLinkWindow,
  onClearSource,
  onOpenSettings
}: {
  chosen: Chosen
  currentId: string | null
  gridOpen: boolean
  pickerRequired: boolean
  linuxPortal: boolean
  onGridOpen: (open: boolean) => void
  onChooseType: (mode: 'browser' | 'clipboard' | 'websocket') => void
  onChooseSource: (source: CatalogSource | string) => void
  onSystemPick: () => void
  onLinkWindow?: () => void
  /** Present while a source is chosen. */
  onClearSource?: () => void
  onOpenSettings: () => void
}): ReactNode {
  return (
    <MenuContent align="start" className="src-menu">
      {linuxPortal ? (
        <MenuSub>
          <MenuPrimitive.SubTrigger className="src-type">
            <TypeBody type={WINDOW_TYPE} selected={chosen === 'window'} sub />
          </MenuPrimitive.SubTrigger>
          <MenuSubContent>
            <MenuItem
              icon={<ScreenShare />}
              disabled={!currentId}
              onSelect={() => currentId && onChooseSource(currentId)}
            >
              Use Current Source
            </MenuItem>
            <MenuItem icon={<Plus />} onSelect={onSystemPick}>
              Choose New Source…
            </MenuItem>
            {onLinkWindow && (
              <>
                <MenuSeparator />
                <MenuItem icon={<AppWindow />} onSelect={onLinkWindow}>
                  Relink window overlay…
                </MenuItem>
              </>
            )}
          </MenuSubContent>
        </MenuSub>
      ) : pickerRequired ? (
        <MenuPrimitive.Item className="src-type" onSelect={onSystemPick}>
          <TypeBody
            type={{ ...WINDOW_TYPE, icon: <ScreenShare />, detail: "Opens your desktop's picker." }}
            selected={chosen === 'window'}
          />
        </MenuPrimitive.Item>
      ) : (
        <MenuSub open={gridOpen} onOpenChange={onGridOpen}>
          <MenuPrimitive.SubTrigger className="src-type">
            <TypeBody type={WINDOW_TYPE} selected={chosen === 'window'} sub />
          </MenuPrimitive.SubTrigger>
          <MenuSubContent className="src-grid-menu">
            <SourceGrid currentId={currentId} onChoose={(source) => onChooseSource(source)} />
          </MenuSubContent>
        </MenuSub>
      )}
      <MenuPrimitive.Item className="src-type" onSelect={() => onChooseType('browser')}>
        <TypeBody type={BROWSER_TYPE} selected={chosen === 'browser'} />
      </MenuPrimitive.Item>
      <MenuSeparator />
      <MenuLabel>Text only</MenuLabel>
      {TEXT_ONLY_TYPES.map((type) => (
        <MenuPrimitive.Item key={type.mode} className="src-type" onSelect={() => onChooseType(type.mode)}>
          <TypeBody type={type} selected={chosen === type.mode} />
        </MenuPrimitive.Item>
      ))}
      <MenuSeparator />
      {onClearSource && (
        <MenuItem icon={<X />} onSelect={onClearSource}>
          Clear source
        </MenuItem>
      )}
      <MenuItem icon={<Settings />} onSelect={onOpenSettings}>
        Source settings
      </MenuItem>
    </MenuContent>
  )
}

/** Requests from elsewhere (the tray, a shortcut) to open the menu on the window grid. */
let handledChooseRequest = 0
/**
 * The reader cleared a Text Hooker source: Hook automatically waits until the app next starts,
 * or until they choose a game to hook themselves.
 */
let autoHookPaused = false

// ---------------------------------------------------------------------------- panel

/**
 * Which part of the Source to draw: all of it (the sidebar), or the card and the controls under it
 * separately, for a layout that puts them in columns of their own (Gaming Mode's Source view). The
 * live preview runs only where the card is drawn.
 */
export type SourceParts = 'all' | 'card' | 'controls'

export function SourcePanel({
  controller,
  onOpenSettings,
  chooseRequest = 0,
  mini = false,
  onChooseSource,
  parts = 'all'
}: {
  controller: Controller
  onOpenSettings: () => void
  /** Bumped to open the menu on the window grid. */
  chooseRequest?: number
  mini?: boolean
  onChooseSource?: () => void
  parts?: SourceParts
}): ReactNode {
  const [input, textOnly, choose] = useInputSource()
  const [open, setOpen] = useState(false)
  const [gridOpen, setGridOpen] = useState(false)
  // A request is handled once, even if the sidebar is remounted after it.
  const [seenRequest, setSeenRequest] = useState(() => handledChooseRequest)
  if (chooseRequest > seenRequest) {
    setSeenRequest(chooseRequest)
    setOpen(true)
    setGridOpen(true)
  }
  useEffect(() => {
    handledChooseRequest = Math.max(handledChooseRequest, seenRequest)
  }, [seenRequest])
  const [hotkeys] = useHotkeys()
  const capabilities = useCapabilities()
  const gaming = isGamingMode(capabilities)
  const keyPlatform = keyPlatformOf(capabilities)
  const pickerRequired = capabilities.capture.pickerRequired
  const systemPick = useSystemPick()
  // Why the shared source must be chosen in the system picker again, as of which pick: a new
  // pick replaces the source, so what was said about the old one no longer applies.
  const [staleNote, setStaleNote] = useState<{ seq: number; message: string } | null>(null)
  const stale = staleNote?.seq === systemPick.seq ? staleNote.message : null
  const onStale = (message: string | null): void => setStaleNote(message ? { seq: systemPick.seq, message } : null)
  // A pick selects natively; here it only switches the Log to reading the window or screen.
  const chooseRef = useRef(choose)
  useEffect(() => {
    chooseRef.current = choose
  })
  const handledPick = useRef(systemPick.seq)
  useEffect(() => {
    if (systemPick.seq === handledPick.current) return
    handledPick.current = systemPick.seq
    chooseRef.current('ocr')
  }, [systemPick.seq])
  const { state } = useViewState()
  const [gamePauseNotice, dismissGamePauseNotice] = useGamePauseNotice()
  const browser = useBrowserBridge()
  const [websocketUrl, setWebsocketUrl] = useState(() => getSettings().websocketUrl)
  useEffect(() => onSettingsChange((next) => setWebsocketUrl(next.websocketUrl)), [])

  const source = controller.currentSource
  const text = useSourceText(source ?? null)
  const fullScreen = useFullScreen(source?.type === 'window' ? source.sourceId : '')
  // Clipboard and WebSocket over a window read the window too: its card, with the Text select.
  const external = input === 'clipboard' || input === 'websocket'
  const windowMode = input === 'ocr' || input === 'hook' || (external && textOnly === false)
  // A window or screen that has not been picked yet reads as no source at all.
  const empty = windowMode && !source
  const hook = useHookStatus()
  // Windows games, natively or (on Linux) through Proton or Wine.
  const hookAvailable = capabilities.os === 'windows' || capabilities.os === 'linux' || capabilities.os === 'macos'
  // The OCR that matches hooked text to the screen: the Auto OCR watcher, else the best one here.
  const [ocrMode] = useSetting<OcrMode>('ocrMode', 'googlelens')
  const [autoOcr] = useSetting<AutoOCRSettings | null>('autoOCRSettings', null)
  const [language] = useLanguage()
  const watcher = resolveWatcher(
    ocrMode,
    capabilities.ocrEngines,
    (autoOcr?.watcher ?? 'auto') as WatcherChoice,
    language.code
  )
  const hookObserver = watcher.kind === 'text' ? watcher.engine : bestWatcher(capabilities.ocrEngines, language.code)
  // The source the menu just started hooking, so the restore below does not start it again.
  const startedHook = useRef<string | null>(null)
  const startHook = (sourceId: string): void => {
    startedHook.current = sourceId
    void texthookStart(sourceId, hookObserver).catch(() => {})
  }
  const [agentScriptsOn] = useSetting<boolean>('textHookerAgentScripts', true)
  const [customScriptsOn] = useSetting<boolean>('textHookerCustomScripts', false)
  // The chosen window's game, when it can be hooked: Hook is offered for it. An app's custom hook
  // process changes which game that is, so those are asked about too.
  const hookGames = useHookGames()
  const hookLinks = Object.entries(hookGames)
    .filter(([, game]) => customProcess(game))
    .map(([key, game]) => `${key}>${customProcess(game)}`)
    .join('|')
  const hookTarget = useHookTarget(
    hookAvailable && source?.type === 'window' ? source.sourceId : null,
    source?.type === 'window' ? (source.name ?? null) : null,
    agentScriptsOn !== false || customScriptsOn === true,
    language.code,
    hookLinks
  )
  // Custom hook process: the game a window shows when it is not the window's own (gamescope,
  // ShaderGlass), chosen from those running, kept on the window's program's record.
  // `'why'`: opened by Hook on a window that cannot be hooked, so the picker says why first.
  const [pickingProcess, setPickingProcess] = useState<false | 'why' | 'list'>(false)
  const [textMenuOpen, setTextMenuOpen] = useState(false)
  // A Text Hooker source restored at launch (or changed from elsewhere) is hooked again: a window
  // shared through the portal once it is linked to its game's window (`useHookTarget`).
  const hookSourceId = input === 'hook' && source?.type === 'window' ? source.sourceId : null
  const hookReady = !hookSourceId?.startsWith('portal:window:') || Boolean(hookTarget?.hookable)
  useEffect(() => {
    if (!hookSourceId || !hookAvailable || !hookReady || startedHook.current === hookSourceId) return
    let live = true
    // Asked afresh: a reloaded window must not restart a session that is already running.
    void texthookStatus()
      .then((current) => {
        if (!live || (current.sourceId === hookSourceId && current.phase !== 'idle')) return
        return texthookStart(hookSourceId, hookObserver)
      })
      .catch(() => {})
    return () => {
      live = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once per source, not per observer change
  }, [hookSourceId, hookAvailable, hookReady])
  // Hook automatically: while the Text Hooker is the input, a game hooked before whose settings
  // say so is hooked as soon as its window is open. With nothing hooked, any such window open now;
  // with a game hooked, only a window opened since (the newest game takes over: one hook at a
  // time, as the native session is). Each window is tried once, so a game that cannot be hooked
  // is not tried over and over. Paused once the reader clears the source (`autoHookPaused`).
  const [hookDefaults] = useHookDefaults()
  const autoGames = Object.entries(hookGames)
    .filter(([, game]) => hookSettings(hookDefaults, game).autoHook && game.textHook !== false)
    .map(([key]) => key)
    .join('|')
  const hookBusy = HOOK_ACTIVE.includes(hook.phase)
  const triedAuto = useRef(new Set<string>())
  /** Every window the last look saw, so a window opened since is told apart. Null before a look. */
  const seenWindows = useRef<Set<string> | null>(null)
  const chooseHookRef = useRef<(sourceId: string) => void>(() => undefined)
  useEffect(() => {
    chooseHookRef.current = (sourceId: string): void => {
      choose('hook')
      controller.onSelectSource(sourceId)
      startHook(sourceId)
    }
  })
  useEffect(() => {
    if (input !== 'hook' || !hookAvailable || !autoGames) return
    const wanted = new Set(autoGames.split('|'))
    let live = true
    const look = async (): Promise<void> => {
      const catalog = await invoke<{ id: string; kind: string }[]>('source_catalog', { quiet: true })
      if (!live) return
      const open = catalog.filter((s) => s.kind !== 'display' && s.kind !== 'screen')
      const seen = seenWindows.current
      seenWindows.current = new Set(open.map((s) => s.id))
      if (autoHookPaused) return
      const windows = open.filter(
        (s) =>
          !triedAuto.current.has(s.id) && s.id !== hookSourceId && (!hookBusy || (seen !== null && !seen.has(s.id)))
      )
      if (!windows.length) return
      const targets = await texthookTargets(windows.map((s) => s.id))
      const found = windows.find((s) => {
        const target = targets[s.id]
        return target?.hookable && target.exe && wanted.has(gameKey(target.exe))
      })
      if (!live || !found) return
      triedAuto.current.add(found.id)
      chooseHookRef.current(found.id)
    }
    // Not at once: a source restored at launch is hooked again by the effect above first.
    const timer = setInterval(() => void look().catch(() => {}), 3000)
    return () => {
      live = false
      clearInterval(timer)
    }
  }, [input, hookAvailable, hookBusy, autoGames, hookSourceId])
  const hookExe = hookTarget?.hookable ? (hookTarget.exe ?? null) : input === 'hook' ? (hook.exe ?? null) : null
  // A game's window title is its name in Settings → Text Hooker until the reader names it, kept up
  // to date while the window is the source (a game Kimochi knows only: hooked before, or now).
  const titleExe = source?.type === 'window' && hookTarget?.hookable ? (hookTarget.exe ?? null) : null
  const windowTitle = titleExe ? windowGameTitle(source?.name, source?.appName) : null
  const knownGame = titleExe ? hookGames[gameKey(titleExe)] : undefined
  useEffect(() => {
    if (!titleExe || !windowTitle || !knownGame || knownGame.title === windowTitle) return
    void updateHookGame(titleExe, (game) => ({
      ...game,
      title: windowTitle
    })).catch(() => {})
  }, [titleExe, windowTitle, knownGame])
  /**
   * Makes sure the game behind `sourceId` is hooked. A session already on it is kept: one paused
   * while Text hooking was off, or while another source was chosen, carries on as it was.
   */
  const ensureHook = (sourceId: string, engine?: 'agent' | 'luna'): void => {
    autoHookPaused = false
    startedHook.current = sourceId
    void texthookStatus()
      .then((current) => {
        const sameEngine = !engine || current.engines?.[0] === engine
        if (current.sourceId === sourceId && HOOK_ACTIVE.includes(current.phase) && sameEngine) return
        return texthookStart(sourceId, hookObserver, engine)
      })
      .catch(() => {})
  }
  /** Hooks the game behind `sourceId` afresh: its custom hook process changed. */
  const rehook = (sourceId: string): void => {
    autoHookPaused = false
    startedHook.current = sourceId
    void texthookStart(sourceId, hookObserver).catch(() => {})
  }
  /**
   * Chooses a window or screen, read as it was last time: the Text choice kept for it, else Hook
   * for a game's window with Text hooking on for its game, else OCR.
   */
  const chooseWindow = async (chosen: CatalogSource | string): Promise<void> => {
    const sourceId = typeof chosen === 'string' ? chosen : chosen.id
    const described =
      typeof chosen === 'string'
        ? sourceId === source?.sourceId
          ? source
          : null
        : { type: chosen.kind, name: chosen.name, appName: chosen.app }
    const kept = described ? (await storedProfile(described).catch(() => null))?.text : undefined
    let hookIt = false
    if (hookAvailable && (kept === undefined || kept === 'hook')) {
      const found = await texthookTargets([sourceId])
        .then((targets) => targets[sourceId])
        .catch(() => undefined)
      hookIt = Boolean(found?.hookable && found.exe && (kept === 'hook' || textHookOn(hookGames[gameKey(found.exe)])))
    }
    if (hookIt) choose('hook')
    else if (kept === 'clipboard' || kept === 'websocket') choose(kept, false)
    else choose('ocr')
    controller.onSelectSource(sourceId)
    if (hookIt) ensureHook(sourceId)
  }
  // A window shared through the portal is known to be a game only once it is linked, after it
  // was chosen: Hook then comes on as `chooseWindow` would have, if it is on for the game.
  const lateHookExe =
    hookTarget?.hookable && source?.sourceId.startsWith('portal:window:') ? (hookTarget.exe ?? null) : null
  const lateHookOn = lateHookExe !== null && textHookOn(hookGames[gameKey(lateHookExe)])
  const lateHooked = useRef<string | null>(null)
  useEffect(() => {
    if (!source || input !== 'ocr' || !lateHookOn || lateHooked.current === source.sourceId) return
    lateHooked.current = source.sourceId
    choose('hook')
    ensureHook(source.sourceId)
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once per linked source
  }, [source?.sourceId, input, lateHookOn])
  /**
   * The Text select: kept for the source (and Hook for its game, which hooks it again by itself
   * next time), and the Log's input follows at once. Leaving Hook keeps the game hooked, quietly.
   */
  const chooseText = async (next: TextMode): Promise<void> => {
    if (!source) return
    if (text.key) await updateSourceProfile(text.key, { text: next }).catch(() => {})
    if (hookExe) {
      const exe = hookExe
      // Kept before the input changes: the Log links the game's session when it does (host.ts),
      // writing the games back, and must see the switch as it is now.
      await updateHookGame(exe, (game) => ({ ...game, exe: game.exe ?? exe, textHook: next === 'hook' })).catch(
        () => {}
      )
    }
    if (next === 'hook') {
      if (!hookExe) return
      choose('hook')
      ensureHook(source.sourceId, hookTarget?.agent ? 'agent' : undefined)
      return
    }
    if (next === 'ocr') choose('ocr')
    else choose(next, false)
  }
  /** Clearing the source: the game is let go, and nothing is hooked on its own until the next launch. */
  const clearSource = (): void => {
    if (input === 'hook') autoHookPaused = true
    if (hook.phase !== 'idle') void texthookStop().catch(() => {})
    // Text only Clipboard or WebSocket has no window: clearing it reads OCR again (nothing chosen).
    if (!windowMode) choose('ocr')
    controller.onClearSource()
  }
  // Gaming Mode has no keyboard to press it on: Scan is in the game menu there.
  const keyOf = (name: 'triggerScan' | 'quickShot'): string | null =>
    hotkeys[name]?.enabled && !gaming ? formatAccelerator(hotkeys[name].accelerator, keyPlatform) : null
  const scanKey = keyOf('triggerScan')
  const quickShotKey = keyOf('quickShot')
  const overlayOn = isOverlayTextVisible(controller.isOverlayModeEnabled, controller.isTextOverlayVisible)
  const crop = state.crop ?? null
  const ankiCrop = state.ankiCrop ?? null
  const mode = windowMode && source ? (text.mode ?? 'ocr') : null
  const reliable = mode !== null && mode !== 'ocr'
  // The card's settings beside reliable text: the hooked game's, or the source's own.
  const cardKey = mode === 'hook' ? (hook.exe ?? hookExe) : reliable ? sourceCardKey(text.key ?? 'unknown') : null
  const otherText = reliable && text.profile.otherText
  // OCR at work on its own: Scan is then Force rescan.
  const autoRunning = mode === 'ocr' ? controller.isAutoOCREnabled : otherText && text.profile.otherTextAuto

  const sourceTitle = !source
    ? ''
    : source.type === 'screen'
      ? source.name || 'Screen'
      : source.appName || source.name || 'Window'
  const closeMenu = (): void => {
    setOpen(false)
    setGridOpen(false)
  }
  const chosen: Chosen = windowMode
    ? source
      ? 'window'
      : null
    : input === 'browser'
      ? 'browser'
      : external
        ? input
        : null
  const menu = (
    <SourceMenuContent
      chosen={chosen}
      currentId={source?.sourceId ?? null}
      gridOpen={gridOpen}
      onGridOpen={setGridOpen}
      onChooseType={(next) => {
        // The window and its hooked game are kept natively, for coming back to them.
        closeMenu()
        choose(next, next === 'browser' ? undefined : true)
      }}
      pickerRequired={pickerRequired}
      linuxPortal={capabilities.os === 'linux' && pickerRequired}
      onLinkWindow={
        window.__KIMOCHI_PLATFORM__?.os === 'linux' &&
        capabilities.session?.backend === 'wayland' &&
        ['GNOME', 'Hyprland', 'KDE', 'niri'].includes(capabilities.session.compositor ?? '') &&
        capabilities.overlay.passive &&
        input === 'ocr' &&
        source?.sourceId?.startsWith('portal:window:')
          ? () => {
              closeMenu()
              window.dispatchEvent(new Event('kimochi-link-window'))
            }
          : undefined
      }
      onChooseSource={(next) => {
        closeMenu()
        void chooseWindow(next)
      }}
      onSystemPick={() => {
        closeMenu()
        void startSystemPick()
      }}
      onClearSource={
        chosen
          ? () => {
              closeMenu()
              clearSource()
            }
          : undefined
      }
      onOpenSettings={() => {
        closeMenu()
        onOpenSettings()
      }}
    />
  )
  const onMenuOpen = (next: boolean): void => {
    if (mini && next) {
      onChooseSource?.()
      return
    }
    setOpen(next)
    if (!next) setGridOpen(false)
  }

  // The Text select and the row under it, at the foot of a window's or screen's card.
  const agentOnly = Boolean(hookTarget?.agent) && !hookTarget?.agent?.platform?.startsWith('pc')
  const hookReason = !hookAvailable
    ? 'Games can’t be hooked on this system'
    : source?.type === 'screen'
      ? 'A whole screen can’t be hooked: choose the game’s window'
      : hookTarget === null
        ? 'Checking whether this window can be hooked…'
        : !hookTarget.hookable
          ? (hookTarget.reason ?? 'This window can’t be hooked')
          : null
  // A window that cannot be hooked itself may show a game running in a process of its own
  // (gamescope, ShaderGlass): Hook then asks which (Custom hook process).
  const pickProcess = hookAvailable && source?.type === 'window' && hookTarget !== null && !hookTarget.hookable
  const customRecord =
    hookTarget?.via && !hookTarget.via.auto ? customProcessRecord(hookGames, hookTarget.via.app) : null
  const hookDetail =
    mode === 'hook' && hookTarget?.via && hookTarget.exe
      ? { text: exeTitle(hookTarget.exe), title: `${hookTarget.exe}, in ${hookTarget.via.app}’s window` }
      : null
  /** The process chosen in the picker becomes the window's program's custom hook process, hooked. */
  const chooseProcess = async (
    process: { name: string },
    app: { name: string | null; exe: string | null }
  ): Promise<void> => {
    if (!source) return
    const appExe = app.exe ?? app.name
    if (!appExe) throw new Error('Kimochi could not find this window’s program.')
    await updateHookGame(appExe, (game) => withHookProcess(game, appExe, process.name, Date.now()))
    if (text.key) await updateSourceProfile(text.key, { text: 'hook' }).catch(() => {})
    choose('hook')
    rehook(source.sourceId)
  }
  /** Back to the window's own process; a window that cannot be hooked itself is read with OCR. */
  const resetProcess = async (): Promise<void> => {
    if (!source || !customRecord) return
    const [key, game] = customRecord
    await updateHookGame(game.exe ?? key, (g) => ({ ...g, customHookProcess: false })).catch(() => {})
    const own = await texthookTargets([source.sourceId])
      .then((targets) => targets[source.sourceId])
      .catch(() => undefined)
    if (own?.hookable) rehook(source.sourceId)
    else void chooseText('ocr')
  }
  const textSection =
    mode && source && !mini ? (
      <div className="src-text">
        <Menu open={textMenuOpen} onOpenChange={setTextMenuOpen}>
          <MenuTrigger asChild>
            <button
              type="button"
              aria-label="Text"
              className="k-select-trigger sb-select sb-engine-select src-text-select"
            >
              <TextModeLabel mode={mode} agent={agentOnly} detail={hookDetail} />
              <ChevronsUpDown className="k-select-trigger-icon" />
            </button>
          </MenuTrigger>
          <MenuContent align="start" className="sb-engine-menu src-text-menu">
            {TEXT_MODE_LIST.map((option) => {
              const label = <TextModeLabel mode={option} agent={option === 'hook' && agentOnly} />
              if (option === 'hook' && mode === 'hook')
                // Hooking: which process, and the game's hook settings.
                return (
                  <MenuSub key={option}>
                    <MenuPrimitive.SubTrigger
                      className="k-menu-item k-menu-item-described k-menu-sub-trigger"
                      data-checked=""
                    >
                      <span className="k-menu-item-label">
                        {label}
                        <span className="k-menu-item-description">{TEXT_MODE_INFO[option].tagline}</span>
                      </span>
                      <span className="k-menu-item-check">
                        <Check />
                      </span>
                      <ChevronRight className="k-menu-sub-chevron" />
                    </MenuPrimitive.SubTrigger>
                    <MenuSubContent>
                      {source.type === 'window' && (
                        <MenuItem icon={<AppWindow />} onSelect={() => setPickingProcess('list')}>
                          Choose process…
                        </MenuItem>
                      )}
                      {customRecord && (
                        <MenuItem icon={<RotateCcw />} onSelect={() => void resetProcess()}>
                          Reset process
                        </MenuItem>
                      )}
                      {source.type === 'window' && <MenuSeparator />}
                      <MenuItem icon={<Settings />} onSelect={() => void openTextHookerSettings(hookExe)}>
                        Hook settings
                      </MenuItem>
                    </MenuSubContent>
                  </MenuSub>
                )
              const picks = option === 'hook' && pickProcess
              const disabled = option === 'hook' && hookReason !== null && !picks
              return (
                <MenuPrimitive.Item
                  key={option}
                  className="k-menu-item k-menu-item-described"
                  disabled={disabled}
                  onSelect={() => {
                    if (picks) setPickingProcess('why')
                    else if (option !== mode) void chooseText(option)
                  }}
                >
                  <span className="k-menu-item-label">
                    {label}
                    <span className="k-menu-item-description">
                      {option === 'hook' && hookReason !== null ? hookReason : TEXT_MODE_INFO[option].tagline}
                    </span>
                  </span>
                  {option === mode && (
                    <span className="k-menu-item-check">
                      <Check />
                    </span>
                  )}
                </MenuPrimitive.Item>
              )
            })}
          </MenuContent>
        </Menu>
        {mode === 'hook' && (
          <HookControls
            // Until the session is on this game (it was just turned on), it is starting.
            status={
              hook.sourceId === source.sourceId ? hook : { ...hook, phase: 'starting', threads: [], detail: null }
            }
            agent={hookTarget?.agent ?? null}
            onManage={() => void openTextHookerSettings(hookExe)}
          />
        )}
        {(mode === 'clipboard' || mode === 'websocket') && <ExternalLineBox source={mode} />}
        <HookProcessDialog
          open={pickingProcess !== false}
          onOpenChange={(open) => setPickingProcess(open ? 'list' : false)}
          sourceId={source.sourceId}
          appLabel={source.appName || source.name || null}
          reason={pickingProcess === 'why' ? hookReason : null}
          onChoose={chooseProcess}
        />
      </div>
    ) : null

  let card: ReactNode
  if (empty || (!windowMode && !external && input !== 'browser')) {
    card = (
      <button type="button" className="src-card src-empty" aria-label="Choose a source">
        <span className="src-empty-plus">
          <Plus />
        </span>
        <span className="src-empty-title">Choose a source</span>
        <span className="src-empty-detail">A game, an app, a screen, or text only…</span>
      </button>
    )
  } else if (windowMode && source) {
    const isScreen = source.type === 'screen'
    const title = sourceTitle
    const detail = isScreen
      ? 'Whole screen'
      : fullScreen
        ? 'Full screen'
        : source.name && source.name !== title
          ? source.name
          : 'Window'
    // Gaming Mode shows one app at a time: while Kimochi is in front, its screen is Kimochi.
    const screenOnly = isScreen && gaming
    // A shared Wayland window outside GNOME is anonymous: nothing can bring it forward.
    const activatable = !isScreen && capabilities.sources.activateWindow !== false
    const preview = screenOnly ? (
      <CardHead icon={<Monitor />} title={title} detail="Reads whatever is in front" chevron={false} />
    ) : (
      <>
        <LivePreview
          // A new source starts from a clean slate rather than fading from the old one.
          key={source.sourceId}
          sourceId={source.sourceId}
          crop={crop}
          ankiCrop={ankiCrop}
          live={mode === 'ocr' ? controller.isAutoOCREnabled : reliable}
          placeholder={isScreen ? <Monitor /> : <SourceIcon source={source} />}
          onStale={pickerRequired ? onStale : undefined}
          hint={
            !activatable ? undefined : (
              <span className="src-front" aria-hidden>
                <ArrowUpRight />
                {gaming ? 'Switch to it' : fullScreen ? 'Go to full screen' : 'Bring to front'}
              </span>
            )
          }
        />
        <CardHead
          icon={isScreen ? <Monitor /> : <SourceIcon source={source} />}
          title={title}
          detail={detail}
          chevron={false}
        />
      </>
    )
    // The card is the source: clicking a window brings it forward (it may be behind others).
    // Its foot holds what changes it: the regions, the source itself, and how its text is read.
    card = (
      <div className="src-card src-card-live">
        {mini ? (
          <button
            type="button"
            className="src-card-body"
            onClick={onChooseSource}
            aria-label={`Source: ${title}. Change source`}
          >
            <CardHead icon={isScreen ? <Monitor /> : <SourceIcon source={source} />} title={title} />
          </button>
        ) : !activatable || gaming ? (
          // Gaming Mode: Gamescope only really hands the game input when Steam switches to it, so
          // the card does not pretend to; the Source view says how to switch instead.
          <div className="src-card-body">{preview}</div>
        ) : (
          <button
            type="button"
            className="src-card-body"
            aria-label={fullScreen ? `Go to ${title} in full screen` : `Bring ${title} to the front`}
            onClick={() => controller.onActivateSource()}
            onMouseEnter={() => controller.onSourceHover(true)}
            onMouseLeave={() => controller.onSourceHover(false)}
          >
            {preview}
          </button>
        )}
        {/* Over the picture's top-right corner, shown while the pointer is on the card. A sibling of
            the body, not inside it: the body is itself a button. */}
        {!mini && (
          <button
            type="button"
            className="src-clear"
            aria-label="Clear source"
            title="Clear source"
            onClick={clearSource}
          >
            <X />
          </button>
        )}
        <div className="src-actions">
          <Menu>
            <MenuTrigger asChild>
              <button
                type="button"
                className="src-action"
                aria-label="Crop area"
                data-on={crop || ankiCrop ? '' : undefined}
              >
                <Crop />
                <span className="src-action-label src-action-long">Crop area</span>
                <span className="src-action-label src-action-short">Crop</span>
              </button>
            </MenuTrigger>
            <MenuContent align="start" className="src-crop-menu">
              <MenuItem
                icon={<SquareDashed />}
                disabled={!controller.hasSource}
                onSelect={() => controller.onEditCropArea()}
              >
                {crop ? 'Change OCR crop area…' : 'Set OCR crop area…'}
              </MenuItem>
              <MenuItem
                icon={<ImageIcon />}
                disabled={!controller.hasSource}
                onSelect={() => controller.onEditAnkiCropArea()}
              >
                {ankiCrop ? 'Change Anki crop area…' : 'Set Anki crop area…'}
              </MenuItem>
              {(crop || ankiCrop) && <MenuSeparator />}
              {crop && (
                <MenuItem icon={<X />} onSelect={() => controller.onClearCrop()}>
                  Clear OCR crop area
                </MenuItem>
              )}
              {ankiCrop && (
                <MenuItem icon={<X />} onSelect={() => controller.onClearAnkiCrop()}>
                  Clear Anki crop area
                </MenuItem>
              )}
            </MenuContent>
          </Menu>
          <Menu open={open} onOpenChange={onMenuOpen}>
            <MenuTrigger asChild>
              <button type="button" className="src-action" aria-label="Change source">
                <ArrowLeftRight />
                <span className="src-action-label src-action-long">Change source</span>
                <span className="src-action-label src-action-short">Source</span>
              </button>
            </MenuTrigger>
            {menu}
          </Menu>
        </div>
        {textSection}
      </div>
    )
  } else {
    const type =
      input === 'browser' ? BROWSER_TYPE : (TEXT_ONLY_TYPES.find((entry) => entry.mode === input) ?? BROWSER_TYPE)
    const detail =
      input === 'browser'
        ? browserDetail(browser)
        : input === 'clipboard'
          ? 'Text only · watching for copied text'
          : 'Text only · ' + websocketUrl
    card = (
      <button type="button" className="src-card src-card-plain" aria-label={`Source: ${type.label}. Change source`}>
        <CardHead icon={type.icon} title={type.label} detail={detail} />
      </button>
    )
  }

  const scanDisabled = !controller.hasSource || controller.isScanning

  const scanButton = (
    <Button
      // While OCR reads on its own, this (and the shortcut) is Force rescan: it clears what was read
      // and starts the loop over, a way out when it is stuck (ui/overlay.js).
      variant="primary"
      className="src-scan"
      // The scan has its own start sound (ui/sounds.ts), so no click on top of it.
      data-sound="none"
      disabled={scanDisabled}
      onClick={() => controller.onTriggerScan()}
    >
      {controller.isScanning ? <Spinner /> : <ScanText />}
      <span className="src-scan-label">
        {controller.isScanning ? 'Scanning…' : autoRunning ? 'Force rescan' : 'Scan'}
      </span>
      {scanKey && !controller.isScanning && <kbd className="src-scan-key">{scanKey}</kbd>}
    </Button>
  )
  // Quick Shot: draw an area anywhere and read it, whatever the source. Not in Gaming Mode, where
  // there is no pointer to draw with over the game.
  const quickShotButton = gaming ? null : (
    <Button
      variant="secondary"
      className="src-scan src-quick-shot"
      data-sound="none"
      title="Draw an area anywhere on screen and read it"
      onClick={() => void triggerAction('quickShot').catch(() => undefined)}
    >
      <Aperture />
      <span className="src-scan-label">Quick Shot</span>
      {quickShotKey && <kbd className="src-scan-key">{quickShotKey}</kbd>}
    </Button>
  )

  // Game Mode throttles the overlay only over a full-screen game, and only on macOS; the overlay
  // measures it, and the notice is held to that case here too.
  const gameModeNotice =
    capabilities.os === 'macos' && fullScreen && overlayOn && state.overlayThrottled ? (
      <Callout tone="warn" className="src-notice">
        <span>
          <strong>Game Mode is on.</strong> The overlay will be throttled by macOS until you turn it off.
        </span>
        <button
          type="button"
          className="k-link src-notice-link"
          onClick={() => void openUrl(GAME_MODE_HELP).catch(() => undefined)}
        >
          How to turn off Game Mode
        </button>
      </Callout>
    ) : null

  // A game that could not be paused ("Pause the game while reading"): said once per game.
  const gamePauseNoticeView = gamePauseNotice ? (
    <Callout tone="neutral" className="src-notice">
      <span>
        <strong>{gamePauseNotice.title ?? 'This game'} keeps running while you read.</strong>{' '}
        {refusalText(gamePauseNotice.kind)}
      </span>
      <button type="button" className="k-link src-notice-link" onClick={dismissGamePauseNotice}>
        OK
      </button>
    </Callout>
  ) : null

  const windowState = useSourceWindowState(source?.type === 'window' ? source.sourceId : '')
  const nativeWindowUntracked =
    capabilities.sources.nativeWindows &&
    source?.type === 'window' &&
    (windowState?.geometryAvailable === undefined
      ? !capabilities.sources.followWindowBounds
      : !windowState.geometryAvailable)
  const overlayUnavailable =
    nativeWindowUntracked ||
    (capabilities.os === 'linux' && capabilities.session?.backend === 'wayland' && !capabilities.overlay.passive)
  // Portal windows may be anonymous; native windows may have identity but no position (Niri).
  // A screen needs no window tracking.
  const windowUntracked =
    mode !== null &&
    overlayOn &&
    capabilities.overlay.passive &&
    !gaming &&
    (nativeWindowUntracked ||
      (!capabilities.sources.followWindowBounds && (source?.sourceId?.startsWith('portal:window:') ?? false)))
  // Some desktops (Hyprland) hide layer-shell from sandboxed apps: in the Flatpak there, no overlay.
  const sandboxNotice =
    overlayUnavailable && !gaming && mode !== null && flatpakOverlayBlocked(capabilities) ? (
      <Callout tone="neutral" className="src-notice">
        <span>
          <strong>No overlay in the Flatpak on {capabilities.session?.compositor || 'this desktop'}.</strong> It
          doesn&rsquo;t let sandboxed apps draw over other windows, so pop-ups over the game and Quick Shot need the
          AppImage. Scanning and the Log work here.
        </span>
      </Callout>
    ) : null
  const untrackedNotice = windowUntracked ? (
    <Callout tone="warn" className="src-notice">
      <span>
        <strong>The overlay can&rsquo;t follow a window on this desktop.</strong> Choose a whole screen to use the
        overlay. Window capture and words in the Log still work.
      </span>
    </Callout>
  ) : null
  // Gaming Mode always draws the overlay (ui/overlay.js `overlayTextOn`): no switch for it.
  const overlayRows = gaming ? null : (
    <>
      <SourceRow
        icon={<Eye aria-hidden />}
        label={overlayUnavailable ? 'Overlay unavailable' : 'Overlay'}
        checked={!overlayUnavailable && overlayOn}
        disabled={overlayUnavailable}
        title={
          nativeWindowUntracked
            ? 'This desktop does not report window positions. Choose a screen to use the overlay.'
            : overlayUnavailable
              ? flatpakOverlayBlocked(capabilities)
                ? 'This desktop doesn’t give apps in a Flatpak the layer-shell overlay. Use the AppImage for the overlay, pop-ups over the game and Quick Shot.'
                : 'Native overlay is unavailable on this desktop.'
              : undefined
        }
        info={
          reliable
            ? 'Draws the text over your game in a card; point at a word to look it up.'
            : 'Draws the scanned text over your source; point at a word to look it up.'
        }
        settingsLabel="Overlay settings"
        onToggle={() => controller.onToggleTextOverlayVisibility()}
        onSettings={() => openSettingsTab('overlay')}
      />
      {overlayOn && !overlayUnavailable && <OverlayOptions reliable={reliable} cardKey={cardKey} />}
    </>
  )
  // What OCR does: reads the source (OCR), or beside reliable text reads the rest of the screen.
  const ocrRows =
    mode === 'ocr' ? (
      <SourceRow
        icon={<RefreshCw aria-hidden />}
        label="Auto OCR"
        checked={controller.isAutoOCREnabled}
        info="Scans automatically when the text on your source changes."
        settingsLabel="Auto OCR settings"
        onToggle={() => controller.onToggleAutoOCR()}
        onSettings={() => openSettingsTab('ocr')}
      />
    ) : reliable ? (
      <>
        <SourceRow
          icon={<ScanText aria-hidden />}
          label="OCR other text"
          checked={text.profile.otherText}
          info="Also reads menus, names, choices and the HUD around the main text with OCR, so you can look them up on the overlay too."
          settingsLabel="OCR settings"
          onToggle={() => text.update({ otherText: !text.profile.otherText })}
          onSettings={() => openSettingsTab('ocr')}
        />
        {text.profile.otherText && (
          <>
            <SourceRow
              sub
              icon={<RefreshCw aria-hidden />}
              label="Auto OCR"
              checked={text.profile.otherTextAuto}
              info={`Reads the other text again whenever the screen changes. Off, it is read when you press Scan${scanKey ? ` (${scanKey})` : ''}.`}
              onToggle={() => text.update({ otherTextAuto: !text.profile.otherTextAuto })}
            />
            <SourceRow
              sub
              icon={<FileText aria-hidden />}
              label="Show in log"
              checked={text.profile.otherTextInLog}
              info="Menus, character names, HUD elements and other scanned text also appear in the Log alongside the main dialogue, each once."
              onToggle={() => text.update({ otherTextInLog: !text.profile.otherTextInLog })}
            />
          </>
        )}
      </>
    ) : null
  const notices = (
    <>
      {gameModeNotice}
      {gamePauseNoticeView}
      {untrackedNotice}
      {sandboxNotice}
      {overlayUnavailable && !gaming && mode !== null && <GnomeExtensionNotice />}
    </>
  )
  const options = (rows: ReactNode): ReactNode => (
    <div className="src-options">
      <div className="sb-label">Options</div>
      <div className="src-rows">{rows}</div>
      {notices}
    </div>
  )

  const cardPart = (
    <>
      {windowMode && source ? (
        card
      ) : (
        <Menu open={open} onOpenChange={onMenuOpen}>
          <MenuTrigger asChild>{card}</MenuTrigger>
          {menu}
        </Menu>
      )}

      {pickerRequired && windowMode && (systemPick.waiting || systemPick.error || stale || !source) && (
        <SystemPickerButton message={stale} />
      )}
    </>
  )
  if (parts === 'card') return <div className="src-panel">{cardPart}</div>

  return (
    <div className="src-panel">
      {parts === 'all' && cardPart}

      {mode !== null && (
        <div className="src-controls">
          <div className="src-buttons">
            {scanButton}
            {quickShotButton}
          </div>
          {!mini &&
            options(
              <>
                {overlayRows}
                {ocrRows}
                <GamePauseRow />
                <EnhanceCardsRow />
              </>
            )}
        </div>
      )}

      {mode !== null && input === 'ocr' && <GnomeWindowLink key={source?.sourceId} sourceId={source?.sourceId} />}
      {mode !== null && input === 'ocr' && (
        <HyprlandWindowLink key={`hypr-${source?.sourceId}`} sourceId={source?.sourceId} />
      )}
      <LinuxSourceCrop
        enabled={
          window.__KIMOCHI_PLATFORM__?.os === 'linux' &&
          capabilities.session?.backend === 'wayland' &&
          !(capabilities.session as { nativeLayerShell?: boolean }).nativeLayerShell
        }
      />
      {input === 'browser' && (
        <div className="src-controls">
          <div className="src-buttons">
            <Button
              variant="primary"
              className="src-scan"
              data-sound="none"
              disabled={!browser.connected || browser.reading}
              title={
                browser.connected
                  ? 'Read the picture on the page again'
                  : 'Pick a picture with the Kimochi extension first'
              }
              onClick={() => void browserRescan().catch(() => undefined)}
            >
              {browser.reading ? <Spinner /> : <ScanText />}
              <span className="src-scan-label">{browser.reading ? 'Reading…' : 'Read again'}</span>
              {scanKey && !browser.reading && <kbd className="src-scan-key">{scanKey}</kbd>}
            </Button>
            {quickShotButton}
          </div>
          {/* Auto (reading the picture again when it changes) is the extension's own switch. */}
          {!mini && options(<EnhanceCardsRow />)}
        </div>
      )}
      {mode === null && input !== 'browser' && (
        <div className="src-controls">
          {quickShotButton && <div className="src-buttons">{quickShotButton}</div>}
          {!mini && external && options(<EnhanceCardsRow textOnly />)}
        </div>
      )}
    </div>
  )
}
