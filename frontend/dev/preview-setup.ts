/**
 * DEV-ONLY: installs a fake Tauri runtime so a real window entry renders in plain Chrome.
 *
 * Every `frontend/dev/*.html` page runs `setupPreview()` and only then dynamically imports the real
 * entry (`../entries/*.tsx`), so the mocks are in place before any app module evaluates.
 *
 * URL parameters:
 *   ?window=<label>  panel window label (log, settings, diagnostics, yomitan)
 *   ?tab=<id>        settings tab (general, sources, browser, texthooker, ocr, log, stats, dictionary, anki, assist,
 *                    controls, account)
 *   ?statsapi=on|lan|lankey|taken  Settings → Stats: the local API on (lan: on the network without a key;
 *                    lankey: with one; taken: its port in use)
 *   ?view=notebook   main window: start on the Notebook view (also anki, stats)
 *   ?sidebar=0       main window: sidebar hidden
 *   ?theme=light|dark|system  seeds the `appearance` setting (default: system, i.e. the browser's
 *                    prefers-color-scheme; emulate it in DevTools for CSS that reads the media query)
 *   ?scale=small|medium|large|xlarge  seeds the `interfaceScale` setting
 *   ?input=ocr|clipboard|websocket|hook  main window: the Log's input source (hook: Text hooking
 *                                   on for the chosen game, hooked with its threads; pair it with
 *                                   ?platform=windows. With ocr there, the game's Text hooking box
 *                                   shows with its switch off)
 *   ?agent=offer|downloading|hooked  every game has an Agent script: offered under its Text hooking
 *                    switch (with input=ocr); its first download under way, or the game hooked by
 *                    it (with input=hook), with the Agent script / LunaHook switch
 *   ?textonly=0      main window: Clipboard or WebSocket read over the chosen window (its card's
 *                    Text select), not Text only
 *   ?nosource=1      main window: no window or screen chosen yet (choosing one in Change source
 *                    selects it: the view state follows `commit_source`, `clear_source` and the
 *                    Auto OCR and Show overlay switches)
 *   ?auto=0          Auto OCR starts off (default: on)
 *   ?overlay=1       Show overlay starts on (with input=hook, the Auto align switch shows under it)
 *   ?crop=1          main window: the chosen source has a crop region
 *   ?ankiCrop=1      main window: the chosen source has an Anki crop (the green outline)
 *   ?source=<id>     main window: the chosen demo source (e.g. window:106, a tall one)
 *   ?empty=1         skip demo transcript/notebook seeding (first-run look)
 *   ?lines=0         the Steins;Gate session starts with no lines (its Notebook is kept)
 *   ?ocr=<mode>      the selected OCR engine (e.g. meikiocr, with ?model=downloading)
 *   ?language=<code> the language being learned (a code from ui/languages.ts, e.g. ko, es;
 *                    default ja): Settings → Language, the engine lists, the welcome guide
 *   ?readiness=setup|failed|setup-needed  the dictionary engine plays its setup in steps, or is stuck
 *                    (see previewReadiness)
 *   ?capture=<id>    diagnostics: serve a capture of that demo source (e.g. window:106, the tall
 *                    one, or window:107, the tiny one) to the Preview and Capture test views
 *   ?platform=windows|linux  `platform_capabilities` answers for that OS (default: macOS); on
 *                    linux the source menu offers "Choose in system picker" (`capture_pick_source`)
 *   ?vcredist=<state>  Windows (?platform=windows): the Visual C++ runtimes are missing. With
 *                    ?input=hook, the source panel's notice for a 32-bit game: failed (nothing could
 *                    hook it), hooked (another engine did), still (as failed, and "Check again" never
 *                    finds it); OneOCR and MeikiOCR say so in Settings → OCR
 *   ?session=gamescope  Linux in the Steam Deck's Gaming Mode: the source grid lists Gamescope's
 *                    apps with previews (implies ?platform=linux)
 *   ?account=<state> the Kimochi account (preview-account.ts): signedout (default), linking,
 *                    signedin, full, suspended, multi (two accounts), local (an account on this
 *                    computer, Local in use); Settings → Account (?tab=account). Signed in
 *                    (signedin, full, suspended, multi) means `cloudAccess`: Cloud OCR is offered
 *                    and read-aloud shows; signed out (the default) both are hidden
 *   ?sync=<state>    Sync while signed in: idle (default), offline, error, conflicts
 *   ?server=<mode>   the account's server, switched in Settings → Account (`account_set_server`):
 *                    cloud (default), local, forced (local, pinned by KIMOCHI_SERVER)
 *   ?pick=cancel     the system picker shares nothing (default: a fake portal display after 1.5 s)
 *   ?activity=1      main window: play a scripted run of scans on the Log's activity ticker
 *   ?select=<state>  main window: the Log's selection mode (#277): one (Select just chosen on a
 *                    line), several (three lines and a note of the person's, added for it)
 *   ?ext=<state>     dictionary-engine downloads (preview-extensions.ts): absent (default), downloading,
 *                    paused, failed, verifying, ready; updating, update-failed (after an app update)
 *   ?model=<state>   OCR model downloads (preview-models.ts)
 *   ?anki=<state>    Settings → Anki's AnkiConnect check: connected (default), notrunning, wrongport,
 *                    notanki, keyrequired, keyrejected, blocked, timeout
 *   ?update=<state>  self-updates (preview-updates.ts): none (default), idle, checking, available,
 *                    downloading, ready, failed; the sidebar notice and Settings → About → Updates
 *   ?whatsnew=1      main window: What's new open on load (the sample changelog in preview-updates.ts;
 *                    add ?update=available for the offered release's notes on top)
 *   ?whatsnew=update main window: the first launch after an update (`lastSeenVersion` is an older
 *                    version), so What's new opens on its own once the update status arrives
 *   ?elevation=<state>  main window, Windows (?platform=windows): the chosen source runs as
 *                    administrator, so "Restart as administrator" opens on load (ElevationDialog,
 *                    #216): offer, or declined (pressing Restart answers as if Windows' prompt was
 *                    declined; with offer it waits, as for the prompt)
 *   ?movetoapps=<state>  main and onboarding windows: Kimochi is outside Applications, so "Move
 *                    Kimochi to Applications" opens first (What's new waits): downloads, dmg,
 *                    replace, admin, fail (preview-app-location.ts)
 *
 * Reader pop-up (reader-popup.html):
 *   ?popover=message  show what the parent frame posts instead of the sample (`listenForPopover`)
 *   ?ankicard=<state>  the sample with Add to Anki and audio on each entry: new (default), in (already
 *                    in Anki), checking or adding (Anki never answers), notrunning, failed (Anki
 *                    refuses the note). Click the + to add
 *
 * Onboarding (welcome.html):
 *   ?step=intro|language|permission|accessibility|ocr|engine|dictionaries|dictionary-settings|steam|done|error
 *                    open that step (error: the last step's save failed). Every step stays
 *                    navigable from there
 *   ?permission=denied  macOS Screen Recording not granted yet (default: granted)
 *   ?accessibility=denied  macOS Accessibility not granted yet (default: granted; `none` for
 *                          a platform without it)
 *   ?fullscreen=1       the chosen window is a full-screen app
 *   ?niri=needs|active|nix|old  with ?platform=linux: niri without a shortcuts portal, its config
 *                    not including Kimochi's binds yet (Add to my niri config works), including them,
 *                    kept in the Nix store, or a niri older than 25.11
 *   ?gamemode=1         macOS Game Mode is throttling the overlay (its notice under Show overlay)
 *   ?popup=hachidori|tenten|custom-api|owotan  the dictionary engine already chosen (the setup step
 *                    follows it; custom-api is the Yomitan API wizard)
 *   ?readalong=fullscreen  Settings → Overlay → Game Mode: Read along as the full-screen dictionary
 *   ?steam=<state>   the Steam library (preview-steam.ts): deck, notrunning, fail, pending, added,
 *                    gaming; the welcome guide's Steam step (?step=steam) and Settings → General
 *   ?yapi=<state>    the Yomitan API setup (preview-yomitan-api.ts): flow (default), none,
 *                    official, unknown, kimochi, broken, host, ready, fail; for the wizard in
 *                    onboarding and in Settings → Dictionary (?tab=dictionary&popup=custom-api)
 *   ?dict=fail|none|installed  Jitendex quick setup fails while importing, or Yomitan's backend is not
 *                    reachable, or dictionaries are set up already (default: Install Jitendex
 *                    runs through every stage in about 6 s)
 *   (In the UI studio, `npm run studio`, the JSON it edits also reaches the page: `settings` is
 *   merged over the store above and `popover` replaces the reader pop-up's sample; see
 *   frontend/dev/studio/bridge.ts.)
 *   ?embed=1         embedded in the marketing site's live demo (vite.demo.config.ts builds this page
 *                    into site/public/demo/): the lines the site's game plays are left out of the
 *                    seeded log, the page never moves focus until clicked and never scrolls its
 *                    parent, and it takes `postMessage` commands from the same-origin parent
 *                    (see `listenToEmbedder`)
 */
import { setPreviewIpc } from './preview-ipc'
import { previewHistoryKanji, previewHistoryStats } from './demo-history'
import { mockWindows } from '@tauri-apps/api/mocks'
import { emit, listen } from '@tauri-apps/api/event'
import {
  DICTIONARY_ENGINE_KEY,
  SETTINGS_DEFAULTS,
  dictionaryEngineOf,
  hostEngineOf,
  nextOverlayToggle
} from '@ui/settings'
import { SOUND_NAMES, createSoundPlayer, soundKind, soundKindOn, type SoundName } from '@ui/sounds'
import { DEFAULT_CAPABILITIES_MACOS, type PlatformCapabilities, type VcRedist } from '@ui/capabilities'
import { LANGUAGES } from '@ui/languages'
import { mergeHotkeysWithOverrides } from '../vendor/shared-defaults'
import type { HotkeyOverrides } from '../vendor/shared-types'
import {
  POPOVER_SAMPLE,
  SESSION_IDS,
  SOURCES,
  THUMBNAIL_EDGE,
  appIcon,
  seedFilesystem,
  thumbnailSvg,
  type DemoSource
} from './demo-data'
import { MODEL_HANDLERS, modelControl, onModelSettingSet } from './preview-models'
import { installPreviewControl } from './preview-control'
import { EXTENSION_HANDLERS, extensionControl, startSeededDownloads, watchExtensions } from './preview-extensions'
import { UPDATE_HANDLERS } from './preview-updates'
import { APP_LOCATION_HANDLERS } from './preview-app-location'
import { YOMITAN_API_HANDLERS } from './preview-yomitan-api'
import { ACCOUNT_HANDLERS, PREVIEW_SIGNED_IN } from './preview-account'
import { STEAM_HANDLERS } from './preview-steam'
import { SENTENCE_AUDIO_HANDLERS, demoLineAdded } from './preview-sentence-audio'
import { SCREENSHOT_HANDLERS, SCREENSHOTS_ON, shotOf } from './preview-screenshots'
import { ANKI_CARDS_HANDLERS, addDemoCard } from './preview-anki-cards'
import { DEMO_CONTENT } from './demo-content'
import { HOOK_DEFAULTS, customProcessRecord, gameKey, hookSettings, type HookGames } from '../../ui/hook-games'
import { studioJson } from './studio/bridge'
import type { ExtensionHost } from '../bridge/dictionaryEngine'

export type PreviewPage = 'panel' | 'reader-popup' | 'welcome'

const params = new URLSearchParams(location.search)

/**
 * ?readiness=setup         the dictionary engine sets up in steps once asked about (after its
 *                          download, with ?ext=downloading): starting, its data downloading,
 *                          installing, then ready, as `dictionary-readiness` events
 * ?readiness=failed|setup-needed  stuck there, for the notices
 */
const READINESS = params.get('readiness')
let readinessSeq = 0
/** Each host engine's latest report, once anything other than "ready" has been said about it. */
const readinessNow = new Map<string, Record<string, unknown>>()
const readinessTimers = new Map<string, ReturnType<typeof setTimeout>[]>()

function reportReadiness(engine: string, patch: Record<string, unknown>): Record<string, unknown> {
  const next = { engine, settingsReady: true, message: '', ...patch, seq: ++readinessSeq }
  readinessNow.set(engine, next)
  void emit('dictionary-readiness', next)
  return next
}

const READINESS_STUCK: Record<string, Record<string, unknown>> = {
  failed: {
    phase: 'failed',
    settingsReady: false,
    message: 'The engine could not start: its background page did not answer.'
  },
  'setup-needed': { phase: 'setup-needed', message: 'Open the engine settings to install or import a dictionary.' },
  ready: { phase: 'ready', message: 'Ready.' }
}

/** Starting, the dictionary data downloading, installing, then `end` (failing on the way at `failAt`). */
function playReadiness(
  engine: string,
  {
    end = 'ready',
    failAt,
    delay = 0
  }: { end?: 'ready' | 'failed' | 'setup-needed'; failAt?: number; delay?: number } = {}
): Record<string, unknown> {
  for (const timer of readinessTimers.get(engine) ?? []) clearTimeout(timer)
  const steps: [number, Record<string, unknown>][] = []
  for (let p = 0; p <= 100; p += 5) {
    if (failAt !== undefined && p >= failAt * 100) {
      steps.push([
        1800 + p * 45,
        {
          ...READINESS_STUCK.failed,
          message: `Downloading dictionary data failed at ${p}%: the server closed the connection.`
        }
      ])
      break
    }
    steps.push([1800 + p * 45, { phase: 'downloading', progress: p, message: `Downloading dictionary data: ${p}%` }])
  }
  if (failAt === undefined)
    steps.push([6600, { phase: 'installing', message: 'Installing dictionaries…' }], [8200, READINESS_STUCK[end]])
  readinessTimers.set(
    engine,
    steps.map(([at, patch]) => setTimeout(() => reportReadiness(engine, patch), delay + at))
  )
  return reportReadiness(engine, { phase: 'starting', settingsReady: false, message: 'Starting the dictionary…' })
}

function previewReadiness(engine: string): Record<string, unknown> {
  const known = readinessNow.get(engine)
  if (known) return known
  if (READINESS === 'failed' || READINESS === 'setup-needed') return reportReadiness(engine, READINESS_STUCK[READINESS])
  if (READINESS === 'setup') return playReadiness(engine, { delay: params.get('ext') === 'downloading' ? 5500 : 0 })
  return { engine, phase: 'ready', settingsReady: true, message: 'Ready.', seq: readinessSeq }
}

/** The studio's handle on dictionary readiness (`window.__kimochiPreview.readiness`, preview-control.ts). */
export const readinessControl = {
  phase: (engine: string): string => String(previewReadiness(hostEngineOf(engine as never)).phase),
  play: (engine: string, options?: Parameters<typeof playReadiness>[1]): void =>
    void playReadiness(hostEngineOf(engine as never), options),
  set(engine: string, phase: 'ready' | 'failed' | 'setup-needed'): void {
    const host = hostEngineOf(engine as never)
    for (const timer of readinessTimers.get(host) ?? []) clearTimeout(timer)
    reportReadiness(host, READINESS_STUCK[phase])
  }
}

const PAGE_LABELS: Record<Exclude<PreviewPage, 'panel'>, string> = {
  'reader-popup': 'reader-popup',
  welcome: 'welcome'
}

const EMBED = params.get('embed') === '1'

/**
 * Embedded in the site's demo, the desktop is the site's: its own windows (the game, and the
 * Easter-egg app) come and go as the visitor opens and closes them (`sources` from the parent), so
 * only open ones are offered; the demo's other app windows are left out, the screens stay.
 */
const EGG_SOURCE: DemoSource = {
  id: 'window:900',
  kind: 'window',
  name: 'ありがとう',
  app: 'おまけ',
  hue: 40,
  on_screen: true,
  bounds: { x: 300, y: 200, width: 640, height: 400 }
}
/**
 * `?gamescope=1`: a game upscaled by gamescope (#459), whose window belongs to gamescope and not to
 * the game: it cannot be hooked itself, until gamescope has a Custom hook process (Hook on its Text
 * menu, or Settings → Text Hooker → gamescope, which is listed for it).
 */
const GAMESCOPE_SOURCE: DemoSource = {
  id: 'window:109',
  kind: 'window',
  name: 'gamescope',
  app: 'gamescope',
  hue: 210,
  on_screen: true,
  bounds: { x: 160, y: 90, width: 1280, height: 720 }
}
/** The program behind a window: gamescope's, or the game's own. */
const windowExeOf = (source: DemoSource): string =>
  source.id === GAMESCOPE_SOURCE.id ? '/usr/bin/gamescope' : hookExeOf(source)
/** The games running, for Custom hook process's picker (`texthook_processes`). */
const MOCK_PROCESSES = [
  { pid: 4120, name: 'Game.exe', exe: 'C:/Games/Moonlit Harbor/Game.exe', bits: 32, wine: false },
  { pid: 5230, name: 'lanterns.exe', exe: 'C:/Games/Paper Lanterns/lanterns.exe', bits: 32, wine: false },
  {
    pid: 6011,
    name: 'NightHarbor.exe',
    exe: '/home/reader/.local/share/Steam/steamapps/common/Night Harbor/NightHarbor.exe',
    bits: 64,
    wine: true
  },
  { pid: 7302, name: 'ShaderGlass.exe', exe: 'C:/Tools/ShaderGlass/ShaderGlass.exe', bits: 64, wine: false }
]
const BASE_SOURCES: DemoSource[] = params.get('gamescope') ? [...SOURCES, GAMESCOPE_SOURCE] : SOURCES
const ALL_SOURCES: DemoSource[] = EMBED ? [...BASE_SOURCES, EGG_SOURCE] : BASE_SOURCES
let openWindows: string[] | null = null
function catalog(): DemoSource[] {
  if (!EMBED) return BASE_SOURCES
  return ALL_SOURCES.filter((s) => s.kind === 'display' || (openWindows ?? ['window:101']).includes(s.id))
}

const CURRENT_SOURCE =
  BASE_SOURCES.find((s) => s.id === params.get('source')) ?? SOURCES.find((s) => s.id === 'window:101')!

/** `?capture=<source id>`: a fake last capture of that source; otherwise none yet. */
function demoCapture(): unknown {
  const s = SOURCES.find((x) => x.id === params.get('capture'))
  if (!s) return null
  const { width, height } = s.bounds
  const info = { source_id: s.id, width, height, full_width: width, full_height: height }
  return {
    id: 1,
    url: thumbnailSvg(s.name, s.hue, s.kind, width, height),
    info: { ...info, capturedAt: Date.now() }
  }
}

// ---------------------------------------------------------------- text hooker

const HOOK_THREADS = [
  {
    key: '1:1:503a:0',
    name: 'KiriKiri',
    hookcode: 'HS-8@1A2B3:Game.exe',
    // Embedded in the site's demo, the game's own first line.
    preview: EMBED
      ? (DEMO_CONTENT.lines.find((l) => l.play)?.text ?? '')
      : '今日は猫と一緒に学校へ行きます。青い空と静かな海が好きです。',
    count: 12,
    japanese: true,
    generic: false,
    selected: true
  },
  {
    key: '1:2:4f2b:0',
    name: 'DrawTextW',
    hookcode: 'HQ-24@0:user32.dll:DrawTextW',
    preview: 'ミサキ',
    count: 12,
    japanese: true,
    generic: true,
    selected: false
  },
  {
    key: '1:3:5164:0',
    name: 'DrawTextExW',
    hookcode: 'HQ-24@0:user32.dll:DrawTextExW',
    preview: 'オート　スキップ　セーブ',
    count: 3,
    japanese: true,
    generic: true,
    selected: false
  },
  // Engine noise: listed only under "Show all".
  {
    key: '1:4:61a0:0',
    name: 'GetGlyphOutlineW',
    hookcode: 'HQ-24@0:gdi32.dll:GetGlyphOutlineW',
    preview: 'data/scenario/ch01.ks',
    count: 40,
    japanese: false,
    generic: true,
    selected: false
  }
]
/** `?vcredist=failed|hooked|still`: the Visual C++ runtimes are missing (src-tauri/src/vc_runtime.rs). */
const VC_REDIST = params.get('vcredist')
const vcRedist = (arch: string): VcRedist => ({ arch, url: `https://aka.ms/vs/17/release/vc_redist.${arch}.exe` })
const vcReason = (effect: string, arch: string): string =>
  `${effect} because the Microsoft Visual C++ Redistributable (${arch}) isn't installed on this PC.`

/**
 * `?agent=offer|downloading|hooked`: every game has an Agent script (text_hook/agent), offered
 * while Text hooking is off; its first download under way; the game hooked by it. Add
 * `&custom` to make it one of the reader's own scripts (Settings → Text Hooker → Custom scripts).
 */
const AGENT = params.get('agent')
const AGENT_CUSTOM = params.has('custom')
const AGENT_SCRIPT = AGENT_CUSTOM
  ? {
      file: 'YourGame.js',
      title: 'Unity text',
      platform: 'pc',
      author: 'You',
      version: '1.0',
      download: 0,
      custom: true
    }
  : {
      file: 'NS_0100A3A00CC7E000_CLANNAD_JP.js',
      title: 'CLANNAD',
      platform: 'switch',
      author: 'DC',
      version: '1.0.0',
      download: AGENT === 'offer' ? 29_946_594 : 0,
      collection: 'https://github.com/0xDC00/scripts'
    }
/** The reader's scripts folder (`texthook_custom_scripts`): scripts that run, a helper, and one that can't. */
const CUSTOM_SCRIPTS = {
  dir: String.raw`C:\Users\you\AppData\Roaming\dev.kimochi.app\agent-scripts`,
  scripts: [
    { file: 'YourGame.js', title: 'Unity text', platform: 'pc', matches: ['exe: YourGame.exe'], helper: false },
    { file: 'libShared.js', platform: 'pc', matches: [], helper: true },
    {
      file: 'Unfinished.js',
      title: 'Unfinished',
      platform: 'pc',
      matches: [],
      helper: false,
      error: 'No @exe, @steam, @window or @id line'
    },
    {
      file: 'VNTitle.js',
      title: 'Some VN',
      platform: 'pc',
      matches: ['steam: 1753260', 'window: some vn'],
      helper: false
    }
  ]
}
const AGENT_THREAD = {
  key: '4120:agent',
  name: 'CLANNAD',
  hookcode: 'AGENT:NS_0100A3A00CC7E000_CLANNAD_JP.js',
  preview: '「ねえ、あんた」振り返ると、桜並木の坂の下に女の子がひとり立っていた。',
  count: 7,
  japanese: true,
  generic: false,
  selected: true
}
/** The hooked game of `?input=hook` (Settings → Text Hooker's first game). */
const PRESET_EXE = 'C:/Games/Moonlit Harbor/Game.exe'
/**
 * The game behind a window, as `texthook_targets` names it. Outside the site's demo the preset
 * window is the preset game; elsewhere (and always in the demo, whose game is new to Kimochi) a
 * game of its own, so Text hooking starts off for it.
 */
function hookExeOf(source: DemoSource): string {
  if (!EMBED && source.id === 'window:101') return PRESET_EXE
  const app = source.app ?? source.name
  return `C:/Games/${app}/${app.replace(/[^\w]+/g, '')}.exe`
}
/**
 * Embedded: what the demo's own game starts as once hooked (new to Kimochi, Auto align off), by
 * game key. Kept under every write of `textHookerGames`, so the source panel's own write of its
 * Text hooking switch, racing `texthook_start`, cannot drop it. Auto align off is only how the game
 * starts: it leaves this record once the game is hooked (`texthook_start`), because the visitor
 * turning Auto align on stores nothing (on is the default), and the record would turn it off again.
 */
const embedGames: HookGames = {}
function withEmbedGames(games: HookGames, add?: string): HookGames {
  const next = { ...games }
  for (const [key, base] of Object.entries(embedGames))
    if (next[key] || key === add) next[key] = { ...base, ...next[key] }
  return next
}
/** The window that cannot be hooked (a tiny utility, "part of Windows"), outside the site's demo. */
const UNHOOKABLE = EMBED ? null : 'window:107'
/**
 * The hook session. `?input=hook` starts with the chosen game hooked. In the site's demo otherwise
 * nothing is hooked until the visitor turns Text hooking on (`texthook_start`).
 */
const PRESET_HOOKED = !EMBED || params.get('input') === 'hook'
const HOOK_STATUS: Record<string, unknown> & { threads: typeof HOOK_THREADS } = {
  supported: true,
  phase: PRESET_HOOKED ? 'hooked' : 'idle',
  sourceId: PRESET_HOOKED ? 'window:101' : null,
  exe: PRESET_HOOKED ? (EMBED ? hookExeOf(SOURCES.find((s) => s.id === 'window:101')!) : PRESET_EXE) : null,
  engine: { id: 'luna', name: 'LunaHook', version: '12.1.4.9' },
  selected: HOOK_THREADS[0].key,
  selectedBy: 'auto',
  threads: PRESET_HOOKED ? HOOK_THREADS : []
}
if (VC_REDIST) {
  Object.assign(HOOK_STATUS, { vcRedist: [vcRedist('x86')] })
  if (VC_REDIST !== 'hooked')
    Object.assign(HOOK_STATUS, {
      phase: 'failed',
      threads: [],
      detail: vcReason("Kimochi's game helper can't start", 'x86')
    })
}
if (AGENT === 'downloading' || AGENT === 'hooked') {
  Object.assign(HOOK_STATUS, {
    agent: AGENT_SCRIPT,
    engines: ['agent', 'luna', 'textractor'],
    engine: { id: 'agent', name: 'Agent', version: '17.27.4' },
    ...(AGENT === 'downloading'
      ? { phase: 'downloading', download: { done: 12_400_000, total: 29_946_594 }, selected: null, selectedBy: null }
      : { selected: AGENT_THREAD.key, selectedBy: 'agent' }),
    threads: AGENT === 'hooked' ? [AGENT_THREAD] : []
  })
}

// ---------------------------------------------------------------- settings store

const settings: Record<string, unknown> = {
  ...structuredClone(SETTINGS_DEFAULTS),
  // The Game Mode notice shows under an overlay that is on.
  ...(params.get('gamemode') === '1' ? { liveOverlayEnabled: true } : {}),
  ...(params.get('statsapi')
    ? {
        statsApi: {
          enabled: true,
          port: 4649,
          lan: params.get('statsapi')?.startsWith('lan') ?? false,
          apiKey: params.get('statsapi') === 'lankey' ? 'q3Vd8xK2mN7pR4tY9wB1cE6fH0jL5sAz' : ''
        }
      }
    : {}),
  superTexthooker: {
    inputSource: params.get('input') ?? 'ocr',
    // `?textonly=0`: Clipboard or WebSocket over the chosen window, with its card.
    ...(params.get('textonly') === '0' ? { textOnly: false } : {}),
    deeplApiKey: 'preview-demo-key',
    fontSizePx: 16,
    // `?anki=wrongport`: an address AnkiConnect is not on (it is on the default one).
    ...(params.get('anki') === 'wrongport' ? { ankiConnectUrl: 'http://127.0.0.1:8770' } : {})
  },
  nativeWindowPinned: { log: true },
  texthookerSourceSessions: { [DEMO_CONTENT.app.toLowerCase()]: SESSION_IDS.steinsGate },
  // Settings → Text Hooker: the hooked game, with a few settings of its own, and one hooked before.
  textHookerGames: {
    // gamescope (`?gamescope=1`), for its Custom hook process in Settings → Text Hooker.
    ...(params.get('gamescope')
      ? { '/usr/bin/gamescope': { exe: '/usr/bin/gamescope', addedAt: Date.now() - 86_400_000 } }
      : {}),
    'c:/games/moonlit harbor/game.exe': {
      exe: PRESET_EXE,
      sessionId: SESSION_IDS.steinsGate,
      name: 'Moonlit Harbor',
      addedAt: Date.now() - 9 * 86_400_000,
      hookedAt: Date.now(),
      flushMs: 500,
      opacity: 0.85,
      hookCodes: ['HS-8@4A2F0:Game.exe'],
      replacements: [{ find: '^\\s+', replace: '', regex: true }],
      box: { x: 0.1, y: 0.7, width: 0.8 }
    },
    'c:/games/paper lanterns/lanterns.exe': {
      exe: 'C:/Games/Paper Lanterns/lanterns.exe',
      sessionId: SESSION_IDS.ace,
      addedAt: Date.now() - 30 * 86_400_000,
      hookedAt: Date.now() - 3 * 86_400_000,
      speakerNames: false
    }
  },
  texthookerIngestedHistory: [],
  lastSelectedSource: {
    type: 'window',
    name: CURRENT_SOURCE.name,
    appName: CURRENT_SOURCE.app,
    sourceId: CURRENT_SOURCE.id
  },
  settingsActiveTab: params.get('tab') ?? 'general',
  // `?whatsnew=update`: an older version was last seen, as after an update (the mock runs 0.1.0).
  ...(params.get('whatsnew') === 'update' ? { lastSeenVersion: '0.0.2' } : {}),
  // `?popup=hachidori` stands in for a stored engine (the store is in memory, so a reload resets it).
  ...(params.get('popup') ? { yomitanSettings: { popupType: params.get('popup'), customApiUrl: '' } } : {}),
  // `?readalong=fullscreen`: Settings → Overlay → Game Mode's full-screen dictionary chosen.
  ...(params.get('readalong') === 'fullscreen' ? { gameModeSettings: { dictionaryView: 'fullscreen' } } : {}),
  mainSidebarOpen: params.get('sidebar') !== '0',
  ...(params.get('theme') ? { appearance: params.get('theme') } : {}),
  ...(params.get('scale') ? { interfaceScale: params.get('scale') } : {}),
  // The marketing demo reads as the app does on a desktop: MeikiOCR (what its Log lines say they
  // were read with) and the overlay on.
  ...(params.get('embed') === '1' ? { ocrMode: 'meikiocr', liveOverlayEnabled: true } : {}),
  ...(params.get('ocr') ? { ocrMode: params.get('ocr') } : {}),
  ...(params.get('language') ? { language: params.get('language') } : {}),
  ...(params.get('overlay') === '1' ? { liveOverlayEnabled: true } : {}),
  // In the UI studio (frontend/dev/studio/): any stored setting, edited there as JSON.
  ...studioJson<Record<string, unknown>>('settings')
}
;(globalThis as Record<string, unknown>).__previewSettings = settings

function publish(key: string, value: unknown): void {
  settings[key] = value
  void emit('settings:changed', { key, value })
  if (key === 'statsApi') void emit('stats-api:status', statsApiStatus())
}

/**
 * The local stats API's status (stats_api.rs) as the `statsApi` setting would make it; `?statsapi=taken`
 * shows the port in use.
 */
function statsApiStatus(): Record<string, unknown> {
  const api = { enabled: false, port: 4649, lan: false, apiKey: '', ...(settings.statsApi as object | undefined) }
  const off = {
    running: false,
    url: null,
    lanUrl: null,
    lan: api.lan,
    port: null,
    keySet: Boolean(api.apiKey),
    error: null
  }
  if (!api.enabled) return off
  if (params.get('statsapi') === 'taken')
    return {
      ...off,
      port: api.port,
      error: `Port ${api.port} is already in use by another program. Choose another port.`
    }
  return {
    running: true,
    url: `http://127.0.0.1:${api.port}`,
    lanUrl: api.lan ? `http://192.168.1.23:${api.port}` : null,
    lan: api.lan,
    port: api.port,
    keySet: Boolean(api.apiKey),
    error: null
  }
}

// ---------------------------------------------------------------- anki

/** `?anki=`: what Settings → Anki's connection check finds (default: connected). */
function previewAnkiStatus(url: string): Record<string, unknown> {
  const suggestion = 'http://127.0.0.1:8765'
  switch (params.get('anki')) {
    case 'notrunning':
      return { state: 'notRunning', url, suggestion: null }
    case 'wrongport':
      return { state: 'notRunning', url, suggestion }
    case 'notanki':
      return { state: 'notAnkiConnect', url, detail: 'HTTP 404', suggestion: null }
    case 'keyrequired':
      return { state: 'keyRequired', url }
    case 'keyrejected':
      return { state: 'keyRejected', url }
    case 'blocked':
      return { state: 'blocked', url, status: 403 }
    case 'timeout':
      return { state: 'timeout', url }
    default:
      return { state: 'connected', url, version: 6, latencyMs: 12, keyRequired: false }
  }
}

// ---------------------------------------------------------------- reader pop-up's Anki card

/** `?ankicard=`: the reader pop-up's Add to Anki state (unset: the sample has no Anki). */
const ANKI_CARD = params.get('ankicard')

/** The sample pop-up, with an Anki deck and an audio clip per entry under `?ankicard=`. */
function previewPopover(): typeof POPOVER_SAMPLE | Record<string, unknown> {
  if (!ANKI_CARD) return POPOVER_SAMPLE
  const audioMedia = POPOVER_SAMPLE.entries.map((_, i) => ({
    ankiFilename: `preview_audio_${i}.mp3`,
    contentBase64: 'AAAA'
  }))
  return {
    ...POPOVER_SAMPLE,
    entries: POPOVER_SAMPLE.entries.map((entry, i) => ({ ...entry, audio: `[sound:preview_audio_${i}.mp3]` })),
    audioMedia,
    ankiConfig: {
      ankiConnectUrl: 'http://127.0.0.1:8765',
      deck: 'Mining',
      model: 'Lapis',
      modelFields: ['Expression', 'ExpressionReading', 'MainDefinition', 'Sentence', 'ExpressionAudio'],
      mappings: [
        { ankiField: 'Expression', mappingType: 'marker', marker: 'expression' },
        { ankiField: 'ExpressionReading', mappingType: 'marker', marker: 'reading' },
        { ankiField: 'MainDefinition', mappingType: 'marker', marker: 'glossary' },
        { ankiField: 'Sentence', mappingType: 'sentence' },
        { ankiField: 'ExpressionAudio', mappingType: 'marker', marker: 'audio' }
      ],
      tags: ['kimochi']
    }
  }
}

/** What Anki answers the pop-up's check (`find`), add (`store`, `add`) and open (`browse`) with. */
function popupAnki(step: 'find' | 'store' | 'add' | 'browse'): unknown {
  const never = new Promise<never>(() => {})
  switch (ANKI_CARD) {
    case 'in':
      return step === 'find' ? [7] : step === 'add' ? 7 : null
    case 'checking':
      return step === 'find' ? never : null
    case 'adding':
      return step === 'find' ? [] : step === 'add' ? never : null
    case 'notrunning':
      throw 'anki: AnkiConnect is not answering at http://127.0.0.1:8765/. Is Anki open?'
    case 'failed':
      if (step === 'add') throw 'anki: cannot create note because it is empty'
      return step === 'find' ? [] : null
    default:
      return step === 'find' ? [] : step === 'add' ? 1 : null
  }
}

// ---------------------------------------------------------------- platform

/** `?platform=`: macOS by default; Windows and Linux shaped as their backends will report. */
function previewCapabilities(): PlatformCapabilities {
  // `?screenai=missing`: no browser has Screen AI, so it waits on Google's download.
  const screenai: PlatformCapabilities['ocrEngines']['screenai'] =
    params.get('screenai') === 'missing'
      ? {
          available: false,
          selectable: true,
          model: 'absent',
          reason:
            'Screen AI is not on this computer yet. Download it from Google, or let Google Chrome fetch it (chrome://components, Screen AI, Check for update).'
        }
      : { available: true, accelerator: 'cpu', version: '153.7', source: 'Google Chrome' }
  // PaddleOCR reads Han, kana, Latin and Greek (not Vietnamese's full set), as native reports it.
  const paddleScripts = new Set(['Jpan', 'Hans', 'Hant', 'Latn', 'Grek'])
  const ppocr: PlatformCapabilities['ocrEngines']['ppocr'] = {
    ...DEFAULT_CAPABILITIES_MACOS.ocrEngines.ppocr,
    languages: LANGUAGES.filter((l) => l.code !== 'vi' && l.scripts.every((s) => paddleScripts.has(s))).map(
      (l) => l.code
    )
  }
  const mac: PlatformCapabilities = {
    ...DEFAULT_CAPABILITIES_MACOS,
    keys: { ...DEFAULT_CAPABILITIES_MACOS.keys, mouseButtons: 'available', lookupButtons: 'consumed' },
    ocrEngines: { ...DEFAULT_CAPABILITIES_MACOS.ocrEngines, screenai, ppocr },
    osVersion: '15.5',
    arch: 'aarch64',
    capture: {
      ...DEFAULT_CAPABILITIES_MACOS.capture,
      authorization: params.get('permission') === 'denied' ? 'denied' : 'granted'
    },
    ownPids: [4242]
  }
  // Gamescope is the Steam Deck's Gaming Mode, so a Linux session.
  const gamescope = params.get('session') === 'gamescope'
  const platform = gamescope ? 'linux' : params.get('platform')
  if (platform === 'windows') {
    return {
      ...mac,
      os: 'windows',
      osVersion: '10.0.26100',
      arch: 'x86_64',
      keys: {
        primaryModifier: 'ctrl',
        labels: 'words',
        superName: 'Win',
        mouseButtons: 'available',
        lookupButtons: 'consumed'
      },
      capture: {
        authorization: 'notRequired',
        canOpenSettings: false,
        restartAfterGrant: false,
        pickerRequired: false,
        windowCapture: true,
        excludesOwnWindows: true
      },
      overlay: { passive: true, inputRegions: 'native', nonActivating: true, nativeHoverWorkaround: false },
      input: { globalShortcuts: true },
      ocrEngines: {
        googlelens: { available: true },
        cloud: { available: true },
        meikiocr: VC_REDIST
          ? { available: false, reason: vcReason("This engine can't load", 'x64'), vcRedist: vcRedist('x64') }
          : { available: true, accelerator: 'directml' },
        mangaocr: { available: false, reason: 'Not available on Windows yet' },
        ppocr: { available: true, accelerator: 'directml' },
        screenai,
        vocr: { available: true, accelerator: 'cpu' },
        livetext: { available: false, reason: 'Apple Live Text is available on macOS only.' },
        oneocr: VC_REDIST
          ? {
              available: false,
              selectable: true,
              reason: vcReason("OneOCR can't start", 'x64'),
              vcRedist: vcRedist('x64')
            }
          : { available: true }
      },
      ownAppNames: ['Kimochi', 'kimochi.exe']
    }
  }
  if (platform === 'linux') {
    return {
      ...mac,
      os: 'linux',
      osVersion: '6.8',
      arch: 'x86_64',
      session: { backend: 'wayland', compositor: 'gnome', layerShell: false },
      keys: {
        primaryModifier: 'ctrl',
        labels: 'words',
        superName: 'Super',
        mouseButtons: 'unsupported',
        lookupButtons: 'unsupported'
      },
      capture: {
        authorization: 'promptOnSelect',
        canOpenSettings: false,
        restartAfterGrant: false,
        pickerRequired: true,
        windowCapture: false,
        excludesOwnWindows: false
      },
      sources: {
        catalog: false,
        thumbnails: false,
        icons: false,
        followWindowBounds: false,
        foregroundTracking: false
      },
      // Gamescope lists its apps itself, with previews, and needs no portal picker.
      ...(gamescope
        ? {
            session: { backend: 'x11', compositor: 'gamescope', layerShell: false },
            capture: {
              authorization: 'notRequired',
              canOpenSettings: false,
              restartAfterGrant: false,
              pickerRequired: false,
              windowCapture: true,
              excludesOwnWindows: true
            },
            sources: {
              catalog: true,
              thumbnails: true,
              icons: true,
              followWindowBounds: false,
              foregroundTracking: true
            }
          }
        : {}),
      overlay: { passive: false, inputRegions: 'wholeWindowOnly', nonActivating: false, nativeHoverWorkaround: false },
      input: { globalShortcuts: false },
      ocrEngines: {
        googlelens: { available: true },
        cloud: { available: true },
        meikiocr: { available: true, accelerator: 'cpu' },
        mangaocr: { available: true, accelerator: 'cpu' },
        ppocr: { available: true, accelerator: 'cpu' },
        screenai,
        vocr: { available: true, accelerator: 'cpu' },
        livetext: { available: false, reason: 'Apple Live Text is available on macOS only.' },
        oneocr: { available: false, reason: 'OneOCR is available on Windows only.' }
      },
      ownAppNames: ['kimochi'],
      tray: false
    }
  }
  return mac
}

/**
 * A signed-in `?account=`: Kimochi cloud, as native reports it (the token itself never leaves
 * Rust).
 */
function withCloudAccess(capabilities: PlatformCapabilities): PlatformCapabilities {
  if (PREVIEW_SIGNED_IN) return { ...capabilities, cloudAccess: true }
  return {
    ...capabilities,
    cloudAccess: false,
    ocrEngines: {
      ...capabilities.ocrEngines,
      cloud: {
        available: false,
        reason: 'Sign in to a Kimochi account (Settings → Account) to use Kimochi cloud OCR.'
      }
    }
  }
}

const CAPABILITIES = withXxHotkey(withNiri(withCloudAccess(previewCapabilities())))

/**
 * `?xxhotkey=1` (with `?platform=linux`): niri binding through xx-hotkey-v1, where Settings records
 * any key and the compositor refused one (Quick Shot on a bare A, `XX_HOTKEY_KEYS`).
 */
function withXxHotkey(capabilities: PlatformCapabilities): PlatformCapabilities {
  if (!params.get('xxhotkey') || capabilities.os !== 'linux') return capabilities
  return {
    ...capabilities,
    session: { backend: 'wayland', compositor: 'niri', layerShell: true },
    keys: { ...capabilities.keys, anyKey: true },
    input: {
      globalShortcuts: true,
      globalShortcutBackend: 'xx-hotkey',
      globalShortcutReport: {
        backend: 'xx-hotkey',
        pending: false,
        registered: ['triggerScan', 'openControllerMenu', 'menuPause', 'menuRecentText'],
        failed: [
          {
            name: 'quickShot',
            accelerator: 'A',
            error: 'Ctrl, Alt or Super is required for keys that produce text',
            compositor: true,
            reason: 'denied',
            message: 'Ctrl, Alt or Super is required for keys that produce text'
          }
        ],
        handedOn: []
      }
    }
  }
}

/** The bindings `?xxhotkey=1` starts from: Pause and a media key, and a refused bare A. */
const XX_HOTKEY_KEYS: HotkeyOverrides = params.get('xxhotkey')
  ? {
      quickShot: { accelerator: 'A' },
      menuPause: { accelerator: 'Pause', enabled: true },
      menuRecentText: { accelerator: 'MediaPause', enabled: true }
    }
  : {}

/** `?niri=` (with `?platform=linux`): niri's global shortcuts through Kimochi's binds file. */
function withNiri(capabilities: PlatformCapabilities): PlatformCapabilities {
  const state = params.get('niri')
  if (!state || capabilities.os !== 'linux') return capabilities
  return {
    ...capabilities,
    session: { backend: 'wayland', compositor: 'niri', layerShell: true },
    input: {
      globalShortcuts: state === 'active',
      globalShortcutBackend: 'niri',
      globalShortcutReport: {
        backend: 'niri',
        pending: false,
        registered: ['triggerScan', 'openControllerMenu'],
        failed: [],
        niri: niriSetup(state === 'active' ? 'active' : state === 'old' ? 'unsupported' : 'needsSetup')
      }
    }
  }
}

function niriSetup(
  status: 'active' | 'needsSetup' | 'unsupported'
): NonNullable<NonNullable<PlatformCapabilities['input']['globalShortcutReport']>['niri']> {
  return {
    status,
    includeLine: status === 'unsupported' ? 'include "kimochi.kdl"' : 'include optional=true "kimochi.kdl"',
    nixIncludeLine: 'include optional=true "~/.config/niri/kimochi.kdl"',
    config: '/home/you/.config/niri/config.kdl',
    binds: '/home/you/.config/niri/kimochi.kdl',
    blocked: status === 'active' ? null : params.get('niri') === 'nix' ? 'nix' : null
  }
}

// ---------------------------------------------------------------- view state

/** What the switches and the source menu change; `pushState` sends the new view to the page. */
const live = {
  revision: 1,
  source: params.get('nosource') === '1' ? null : CURRENT_SOURCE,
  autoOcr: params.get('auto') !== '0',
  // `?overlay=0`: Show overlay off (the site's guided demo has the visitor turn it on).
  textOverlayVisible: params.get('overlay') !== '0'
}
let pageLabel = 'log'

function pushState(): void {
  live.revision += 1
  void emit('state', viewState(pageLabel))
  tellEmbedderState()
}

/** Embedded: the view the site's demo follows: the source, its switches and the Log's input. */
function tellEmbedderState(): void {
  const input = (settings.superTexthooker as { inputSource?: string } | undefined)?.inputSource ?? 'ocr'
  const games = (settings.textHookerGames as HookGames | undefined) ?? {}
  const exe = String(HOOK_STATUS.exe ?? '')
  const autoAlign = hookSettings(HOOK_DEFAULTS, games[gameKey(exe)] ?? null).autoAlign
  tellEmbedder({
    type: 'state',
    sourceId: live.source?.id ?? null,
    autoOcr: live.autoOcr,
    overlay: live.textOverlayVisible,
    input,
    hookPhase: HOOK_STATUS.phase,
    autoAlign
  })
}

/** The hook's status, to the page (the Log follows `texthook-status`) and to the site's demo. */
function pushHookStatus(): void {
  void emit('texthook-status', { ...HOOK_STATUS })
  tellEmbedderState()
}

/** Embedded: tell the site's demo something (`{kimochiDemoEvent: 1, type, …}`). */
function tellEmbedder(message: Record<string, unknown>): void {
  if (EMBED) parent.postMessage({ kimochiDemoEvent: 1, ...message }, location.origin)
}

/** The window the chosen source was, kept while it is closed so it comes back when reopened. */
let closedSource: DemoSource | null = null

/** The parent's desktop changed: a window opened or closed. */
function setOpenWindows(ids: string[]): void {
  openWindows = ids
  if (live.source?.kind === 'window' && !ids.includes(live.source.id)) {
    closedSource = live.source
    live.source = null
    pushState()
  } else if (!live.source && closedSource && ids.includes(closedSource.id)) {
    live.source = closedSource
    closedSource = null
    pushState()
  }
}

function viewState(label: string): Record<string, unknown> {
  const source = live.source
  return {
    revision: live.revision,
    status: 'Ready',
    scan: null,
    logs: [],
    regions: {},
    sourceFocus: { focused: true, present: true, held: false },
    overlayThrottled: params.get('gamemode') === '1',
    origin: CURRENT_SOURCE.bounds,
    interactive: false,
    dictionary: false,
    dismiss: 0,
    source: source && {
      sourceId: source.id,
      type: source.kind === 'display' ? 'screen' : 'window',
      name: source.name,
      appName: source.app,
      icon: source.app ? appIcon(source.app) : undefined
    },
    crop:
      params.get('crop') === '1'
        ? {
            x: 40,
            y: CURRENT_SOURCE.bounds.height - 140,
            width: CURRENT_SOURCE.bounds.width - 80,
            height: 116,
            reference_width: CURRENT_SOURCE.bounds.width,
            reference_height: CURRENT_SOURCE.bounds.height
          }
        : null,
    cropEnabled: params.get('crop') === '1',
    ankiCrop:
      params.get('ankiCrop') === '1'
        ? {
            x: Math.round(CURRENT_SOURCE.bounds.width * 0.1),
            y: Math.round(CURRENT_SOURCE.bounds.height * 0.08),
            width: Math.round(CURRENT_SOURCE.bounds.width * 0.8),
            height: Math.round(CURRENT_SOURCE.bounds.height * 0.6),
            reference_width: CURRENT_SOURCE.bounds.width,
            reference_height: CURRENT_SOURCE.bounds.height
          }
        : null,
    isScanning: false,
    autoOcrEnabled: live.autoOcr,
    overlayVisible: true,
    textOverlayVisible: live.textOverlayVisible,
    debugOverlayVisible: label === 'diagnostics',
    permission: 'granted',
    frontmostApp: CURRENT_SOURCE.app,
    action: null
  }
}

const DISPLAYS = [
  {
    id: 1,
    source_id: 'macos:display:1',
    bounds: { x: 0, y: 0, width: 1512, height: 982 },
    workArea: { x: 0, y: 25, width: 1512, height: 957 },
    scaleFactor: 2
  },
  {
    id: 2,
    source_id: 'macos:display:2',
    bounds: { x: 1512, y: 0, width: 2560, height: 1440 },
    workArea: { x: 1512, y: 25, width: 2560, height: 1415 },
    scaleFactor: 1
  }
]

let liveMini = false
/** Settings → About's verbose logging switch, for this preview. */
let previewVerbose = false

function panelInfo(label: string): Record<string, unknown> {
  return {
    label,
    mini: label === 'log' && liveMini,
    native: { level: 3, opaque: false, ignores_mouse: false },
    bounds: { x: 200, y: 120, width: innerWidth, height: innerHeight },
    scale: devicePixelRatio,
    pinned: label === 'log' || label === 'welcome',
    focused: true,
    resizable: true
  }
}

// ---------------------------------------------------------------- demo stops (?embed=1)

/**
 * Embedded, what the demo cannot really do stops at the site's "Try the real thing" window (its
 * offer to download) instead of half-working: `{kimochiDemoEvent: 1, type: 'unavailable', feature}`.
 * Only the visitor's own clicks and keys are stopped, never the demo's script or the page's own
 * background calls.
 *
 * New features need no entry here to stay safe: a command this file does not mock, or a setting
 * outside `DEMO_SETTINGS`, that the visitor's click reaches is stopped the same way. The lists below
 * are for what IS mocked (for the UI preview pages) but means nothing on the site.
 */
const DEMO_STOPPED_COMMANDS: Record<string, string> = {
  open_source_picker: 'The system picker',
  capture_pick_source: 'The system picker',
  dictionary_engine_apply: 'Switching dictionaries',
  hotkeys_save: 'Shortcuts',
  open_screen_capture_preferences: 'Screen recording',
  request_accessibility: 'Accessibility',
  model_download_start: 'Downloading OCR models',
  extension_download_start: 'Downloading dictionaries',
  install_yomitan_native_host: 'The Yomitan API',
  account_link_start: 'Kimochi accounts',
  account_open_web: 'Kimochi accounts',
  sync_now: 'Sync',
  update_check: 'Updates',
  anki_add_note: 'Adding cards to Anki',
  anki_gui_browse: 'Anki',
  deepl_translate: 'Translation',
  cloud_translate: 'Translation',
  explain_run: 'Explanations',
  tts_speak: 'Read aloud',
  vndb_search_vns: 'VNDB'
}

/** `trigger_action` names that need a real screen: the region editor, scans on demand. */
const DEMO_STOPPED_ACTIONS: Record<string, string> = {
  setCropArea: 'Choosing a scan area',
  setAnkiCropArea: 'Choosing the Anki crop area',
  selectAndScan: 'Scanning a selected area',
  quickShot: 'Quick Shot',
  triggerScan: 'Scanning on demand',
  toggleDebugOverlay: 'Diagnostics'
}

/** Settings the demo shows the effect of; any other the visitor changes is stopped. */
const DEMO_SETTINGS = new Set([
  'appearance',
  'interfaceScale',
  'mainSidebarOpen',
  'mainSidebarWidth',
  'liveOverlayEnabled',
  'lastSelectedSource',
  'settingsActiveTab',
  'superTexthooker',
  'sourceProfiles',
  'texthookerSourceSessions',
  'texthookerIngestedHistory',
  // Text hooking, Auto align and the other per-game switches in the source panel.
  'textHookerGames'
])

/** What a stopped setting is called on the site, for the ones the demo's own controls reach. */
const DEMO_SETTING_LABELS: Record<string, string> = {
  ocrMode: 'Switching OCR models',
  yomitanSettings: 'Switching dictionaries',
  overlayClickThrough: 'Overlay click-through',
  overlayHoverLookup: 'Look up on hover',
  textOverlayGrouping: 'Grouping text into regions',
  sentenceAudio: 'Changing sentence audio'
}

/** When the visitor last pressed or typed in this page (trusted events only). */
let lastGesture = -Infinity
const byVisitor = (): boolean => performance.now() - lastGesture < 2000

function demoStop(feature: string): null {
  tellEmbedder({ type: 'unavailable', feature })
  return null
}

/** The demo's stop for this call, or null to let it through. */
function stoppedFeature(cmd: string, args: Args, mocked: boolean): string | null {
  if (!byVisitor()) return null
  if (cmd in DEMO_STOPPED_COMMANDS) return DEMO_STOPPED_COMMANDS[cmd]
  if (cmd === 'trigger_action') return DEMO_STOPPED_ACTIONS[String(args?.name)] ?? null
  // Clearing a crop area: the demo's sources have none.
  if (cmd === 'commit_source' && args?.keepCrop === false) return 'Choosing a scan area'
  if (cmd === 'commit_anki_crop') return 'Choosing the Anki crop area'
  if (cmd === 'panel' && args?.action === 'show' && args?.label !== 'log') return 'That window'
  if (cmd === 'settings_set' && !DEMO_SETTINGS.has(String(args?.key)))
    return DEMO_SETTING_LABELS[String(args?.key)] ?? 'Changing that setting'
  // Something new the demo knows nothing about.
  if (!mocked && !cmd.startsWith('plugin:')) return 'That'
  return null
}

function installDemoStops(): void {
  const mark = (event: Event): void => {
    if (event.isTrusted) lastGesture = performance.now()
  }
  addEventListener('pointerdown', mark, { capture: true })
  addEventListener('keydown', mark, { capture: true })
  ;(window as unknown as { __kimochiDemoStop: (feature: string) => boolean }).__kimochiDemoStop = (feature) => {
    demoStop(feature)
    return true
  }
  // A visitor's earlier engine switch is undone by `syncDictionaryEngine`, as on every load.
}

// ---------------------------------------------------------------- IPC

type Args = Record<string, unknown> | undefined
type Handler = (args: Args, label: string) => unknown

const ok = (): null => null
const note = (what: string, detail: unknown): null => {
  console.info(`[preview] ${what}`, detail)
  return null
}

/**
 * `?popover=message`: the reader pop-up shows what its parent frame posts instead of the sample,
 * as `{ type: 'kimochi-preview-popover', theme: 'light' | 'dark', payload }` (a `popover:show`
 * payload). The dictionary preview scene (frontend/dev/dictionary-preview.html) feeds it one Yomitan API
 * answer this way. It is told `{ type: 'kimochi-preview-popover-ready' }` once listening.
 */
function listenForPopover(): void {
  window.addEventListener('message', (event: MessageEvent) => {
    const data = event.data as { type?: string; theme?: string; payload?: unknown } | null
    // The controller driving the card (the overlay stage).
    if (data?.type === 'kimochi-preview-popover-control') return void emit('popover:control', data.payload)
    if (data?.type !== 'kimochi-preview-popover') return
    void emit('popover:theme', data.theme === 'dark' ? 'dark' : 'light').then(() => emit('popover:show', data.payload))
  })
  // The notebook card's "Notebook →" asks the main window to open the entry, then hides the pop-up;
  // embedded, both go to the page that opened this one (`showEmbeddedPopover`).
  void listen<{ entryId: string }>('notebook:edit-request', ({ payload }) =>
    window.parent.postMessage({ type: 'kimochi-preview-popover-notebook', entryId: payload.entryId }, location.origin)
  )
  window.parent.postMessage({ type: 'kimochi-preview-popover-ready' }, '*')
}

/** Every command the React windows call, with a plausible response. */
/** Settings → Command line: not installed until Install is clicked. */
const cliCommand = (installed: boolean): Record<string, unknown> => ({
  installed,
  builtIn: false,
  stale: false,
  path:
    CAPABILITIES.os === 'windows'
      ? 'C:\\Users\\you\\AppData\\Local\\dev.kimochi.app\\bin\\kimochi.exe'
      : '/usr/local/bin/kimochi',
  target: '/Applications/Kimochi.app/Contents/MacOS/kimochi',
  onPath: true,
  note: null
})
let gnomeInstalled = false
let cliInstalled = false

/** The last switch the pending-switch mock made. */
let lastSwitch: { engine: string; at: number } | null = null

function switchPending(engine: string): void {
  const yomitan = (settings.yomitanSettings as Record<string, unknown> | undefined) ?? {}
  publish('yomitanSettings', { ...yomitan, popupType: engine === 'yomitan' ? 'builtin' : engine })
  publish('dictionaryEnginePending', null)
  lastSwitch = { engine, at: Date.now() }
  void emit('dictionary-switch', lastSwitch)
}

watchExtensions((status) => {
  if (settings.dictionaryEnginePending !== status.engine) return
  if (status.state === 'ready') switchPending(status.engine)
  else if (status.state === 'absent') publish('dictionaryEnginePending', null)
})

const HANDLERS: Record<string, Handler> = {
  ...MODEL_HANDLERS,
  ...EXTENSION_HANDLERS,
  ...UPDATE_HANDLERS,
  ...APP_LOCATION_HANDLERS,
  ...YOMITAN_API_HANDLERS,
  ...ACCOUNT_HANDLERS,
  ...STEAM_HANDLERS,
  ...SENTENCE_AUDIO_HANDLERS,
  ...SCREENSHOT_HANDLERS,
  ...ANKI_CARDS_HANDLERS,
  // settings
  settings_get: (a) => settings[String(a?.key)] ?? null,
  settings_set: (a) => {
    if (a?.key === 'hasCompletedOnboarding' && params.get('step') === 'error')
      throw 'io: the settings file is read-only (preview)'
    const value = EMBED && a?.key === 'textHookerGames' ? withEmbedGames((a.value as HookGames | null) ?? {}) : a?.value
    publish(String(a?.key), value)
    onModelSettingSet(String(a?.key), value)
    if (a?.key === 'textHookerGames') tellEmbedderState()
    return null
  },
  settings_all: () => ({ ...settings }),
  // The pending dictionary switch (dictionary_switch.rs): recorded, its download started, and
  // made once the download is ready (`watchExtensions` below).
  dictionary_switch_state: () => ({ pending: settings.dictionaryEnginePending ?? null, switched: lastSwitch }),
  dictionary_switch_queue: (a) => {
    const engine = typeof a?.engine === 'string' ? a.engine : null
    publish('dictionaryEnginePending', engine)
    if (engine) {
      const status = EXTENSION_HANDLERS.extension_status({ engine }) as { state?: string } | undefined
      if (status?.state === 'ready') switchPending(engine)
      else EXTENSION_HANDLERS.extension_download_start({ engine })
    }
    return { pending: settings.dictionaryEnginePending ?? null, switched: lastSwitch }
  },
  reader_settings_patch: (a) => {
    const current = (settings.superTexthooker as Record<string, unknown>) ?? {}
    publish('superTexthooker', { ...current, ...((a?.patch as object) ?? {}) })
    tellEmbedderState()
  },

  // state
  snapshot: (_a, label) => viewState(label),
  system_state: () => ({ frontmostApp: CURRENT_SOURCE.app, displays: DISPLAYS, awake: true }),
  desktop: () => DISPLAYS.map((d) => d.bounds),
  displays: () => DISPLAYS,
  platform_capabilities: () => CAPABILITIES,
  // "Pause the game while reading" (Settings → Overlay, the sidebar's Auto game pause): supported,
  // nothing paused.
  game_pause_status: () => {
    const enabled = settings.pauseGameWhileReading === true
    return {
      capability: { supported: true, backend: 'preview' },
      enabled,
      status: { enabled, phase: 'idle', holds: [], processes: 0 }
    }
  },
  game_pause_resume_all: () => ({ running: false, recovered: [] }),
  // "Keep the mouse cursor visible in games" (Settings → Overlay): supported, nothing loaded yet.
  game_cursor_status: () => ({ supported: true, active: null, error: null }),
  // Settings → Browser Extension.
  browser_bridge_status: () => ({ enabled: true, listening: true, port: 27640, connected: 1, browsers: ['Chrome'] }),
  browser_extension_folder: () => '/Users/you/Library/Application Support/com.kimochi.app/browser-extension',
  // The welcome guide's GNOME step (?platform=linux): set up on Set up, live after a login.
  gnome_overlay: (args) => {
    const { operation } = args as { operation: string }
    if (operation === 'install') {
      gnomeInstalled = true
      return { installed: true, live: false, needsLogin: true }
    }
    return { available: false, installed: gnomeInstalled, current: gnomeInstalled, enabled: gnomeInstalled }
  },
  // Settings → Shortcuts & Controls on niri (?niri=…): the line goes in, and the shortcuts are active.
  niri_shortcuts: (args) => {
    const report = CAPABILITIES.input.globalShortcutReport
    if (!report?.niri) throw 'not applicable: niri runs on Linux only'
    if ((args as { operation: string }).operation === 'append') {
      if (report.niri.blocked === 'nix')
        throw 'invalid: Your niri config is in the Nix store. Add the line to its source instead.'
      report.niri = niriSetup('active')
      CAPABILITIES.input.globalShortcuts = true
      void emit('platform-capabilities', CAPABILITIES)
    }
    return report.niri
  },
  stats_api_status: () => statsApiStatus(),
  cli_status: () => cliCommand(cliInstalled),
  cli_install: () => cliCommand((cliInstalled = true)),
  cli_uninstall: () => cliCommand((cliInstalled = false)),
  tts_speak: () => {
    if (!CAPABILITIES.cloudAccess)
      throw 'native: Read aloud runs on Kimochi cloud. Sign in from Settings → Account to use it.'
    throw 'native: text to speech is not available in the browser preview'
  },

  // panels
  panel: (a) => {
    console.info(`[preview] panel(${String(a?.label)}, ${String(a?.action)})`)
    const action = String(a?.action)
    if (action === 'mini' || action === 'expand') liveMini = action === 'mini'
    // Embedded, the site's desktop sizes, hides and shows the window.
    if (['mini', 'expand', 'minimize', 'hide'].includes(action)) tellEmbedder({ type: 'window', action })
    return panelInfo(String(a?.label))
  },
  panel_drag: (a) => {
    console.info(`[preview] panel_drag(${String(a?.label)})`)
    embedDrag?.()
    return panelInfo(String(a?.label))
  },
  panel_content_height: ok,
  // Settings → About → Debug info.
  debug_report: () => ({
    generatedAt: new Date().toISOString(),
    app: { version: '0.2.0', commit: null, build: 'debug', tauri: '2', webview: 'preview' },
    os: { name: 'macos', version: '26.0', arch: 'aarch64', session: null },
    hardware: { cpu: 'Apple M2', cores: 8, memoryBytes: 17179869184, gpus: ['Apple M2'] },
    displays: [
      {
        id: 1,
        source_id: 'display:1',
        bounds: { x: 0, y: 0, width: 1512, height: 982 },
        work_area: {},
        scale_factor: 2
      }
    ],
    capture: { authorization: 'granted', windowCapture: true, excludesOwnWindows: true },
    ocr: { selected: 'meikiocr', engines: { meikiocr: { available: true } }, models: [], cloudAccess: false },
    dictionary: { selected: 'yomitan', downloads: [] },
    session: { sourceKind: 'window', autoOcr: false, status: 'Idle' },
    settings: { ocrMode: 'meikiocr' },
    windows: [{ label: 'settings', visible: true, minimized: false, focused: true }],
    verboseLogging: previewVerbose,
    recentEvents: []
  }),
  debug_verbose_set: (a) => {
    if (typeof a?.enabled === 'boolean') previewVerbose = a.enabled
    return previewVerbose
  },
  debug_bundle_save: () => ({ saved: true, path: '~/Downloads/kimochi-debug-preview.zip' }),
  save_default_path: (a) => `~/Downloads/${String(a?.name ?? '')}`,
  bug_report_send: async (a) => {
    await new Promise((resolve) => setTimeout(resolve, 900))
    return { id: (a?.report as { kind?: string } | undefined)?.kind === 'feature' ? 'KF-PREV1EW' : 'KB-PREV1EW' }
  },
  panel_pointer: () => null,
  panel_cursor: ok,
  view_flags: ok,

  // sources / capture
  enumerate: () =>
    catalog().map((s) => ({
      id: s.id,
      kind: s.kind,
      name: s.name,
      app: s.app,
      icon: s.icon,
      bounds: s.bounds,
      on_screen: s.on_screen
    })),
  // Text hooking (src-tauri/src/text_hook): every window but one tiny utility can be hooked, each
  // with its game's exe, which the source panel's Text hooking switch is kept by (embedded in the
  // site's demo, every one: its game may be the only window offered).
  texthook_targets: (a) =>
    Object.fromEntries(
      ((a?.sourceIds as string[] | undefined) ?? []).map((id) => {
        const source = ALL_SOURCES.find((s) => s.id === id)
        // The window's program's Custom hook process (text_hook/through.rs), when it has one on.
        const app = source && source.kind === 'window' ? windowExeOf(source) : null
        const custom = app ? customProcessRecord((settings.textHookerGames as HookGames | undefined) ?? {}, app) : null
        const process = custom?.[1].hookProcess?.trim()
        if (app && process) {
          const exe =
            MOCK_PROCESSES.find((p) => p.name.toLowerCase() === process.toLowerCase())?.exe ?? `C:/Games/${process}`
          return [id, { hookable: true, bits: 64, exe, via: { app: app.split('/').pop(), auto: false } }]
        }
        if (id === GAMESCOPE_SOURCE.id)
          return [
            id,
            { hookable: false, reason: 'Text hooking works with Windows games in Wine or Proton; this is a Linux app.' }
          ]
        return [
          id,
          !source || source.kind === 'display' || id === UNHOOKABLE
            ? { hookable: false, reason: 'this is part of Windows' }
            : { hookable: true, bits: 32, exe: hookExeOf(source), ...(AGENT ? { agent: AGENT_SCRIPT } : {}) }
        ]
      })
    ),
  // Custom hook process: the games running, and the chosen window's program.
  texthook_processes: (a) => {
    const source = ALL_SOURCES.find((s) => s.id === a?.sourceId)
    const windowExe = source ? windowExeOf(source) : null
    return { window: windowExe?.split('/').pop() ?? null, windowExe, processes: MOCK_PROCESSES }
  },
  texthook_status: () => HOOK_STATUS,
  // Installed by now, unless `?vcredist=still`.
  texthook_recheck_runtime: async () => {
    await new Promise((done) => setTimeout(done, 700))
    if (VC_REDIST !== 'still') {
      Object.assign(HOOK_STATUS, { vcRedist: [], phase: 'hooked', detail: null, threads: HOOK_THREADS })
      pushHookStatus()
    }
    return HOOK_STATUS
  },
  texthook_custom_scripts: () => CUSTOM_SCRIPTS,
  texthook_game: () => ({ thread: 'HS-4@1A2B3:Game.exe' }),
  texthook_game_icon: (a) =>
    appIcon(
      String(a?.exe ?? '')
        .split(/[\\/]/)
        .pop()!
        .replace(/\.exe$/i, '')
    ),
  texthook_forget: () => null,
  texthook_insert: () => null,
  // Switching between the game's Agent script and LunaHook: hooked again at once.
  texthook_engine: (a) => {
    const agent = a?.engine === 'agent'
    Object.assign(HOOK_STATUS, {
      phase: 'hooked',
      engines: agent ? ['agent', 'luna', 'textractor'] : ['luna', 'textractor', 'agent'],
      engine: agent
        ? { id: 'agent', name: 'Agent', version: '17.27.4' }
        : { id: 'luna', name: 'LunaHook', version: '12.1.4.9' },
      selected: agent ? AGENT_THREAD.key : HOOK_THREADS[0].key,
      selectedBy: agent ? 'agent' : 'auto',
      threads: agent ? [AGENT_THREAD] : HOOK_THREADS.map((t) => ({ ...t, selected: t.key === HOOK_THREADS[0].key }))
    })
    pushHookStatus()
    return HOOK_STATUS
  },
  texthook_start: (a) => {
    // Hooking another window (the site's demo hooks its own game, once its Text hooking switch is
    // turned on): that window's game.
    const source = ALL_SOURCES.find((s) => s.id === a?.sourceId)
    if (source && (source.id !== HOOK_STATUS.sourceId || HOOK_STATUS.phase === 'idle')) {
      HOOK_STATUS.sourceId = source.id
      const exe = hookExeOf(source)
      HOOK_STATUS.exe = exe
      if (EMBED) {
        // The site's demo: the game is new to Kimochi, with Auto align off for the visitor to turn
        // on (its Text hooking switch, just saved, is kept), and hooking takes a moment
        // (attaching, then the threads), as it does for real.
        const app = source.app ?? source.name
        const key = gameKey(exe)
        embedGames[key] ??= { exe, name: app, sessionId: SESSION_IDS.steinsGate, addedAt: Date.now(), autoAlign: false }
        embedGames[key].hookedAt = Date.now()
        publish('textHookerGames', withEmbedGames((settings.textHookerGames as HookGames | undefined) ?? {}, key))
        HOOK_STATUS.phase = 'attaching'
        HOOK_STATUS.threads = []
        setTimeout(() => {
          if (HOOK_STATUS.sourceId !== source.id || HOOK_STATUS.phase !== 'attaching') return
          // Hooked: the game's record again, past any write that raced the first one.
          embedGames[key].hookedAt = Date.now()
          publish('textHookerGames', withEmbedGames((settings.textHookerGames as HookGames | undefined) ?? {}, key))
          // From here Auto align is the visitor's: the stored game has it off, and their switch decides.
          delete embedGames[key].autoAlign
          HOOK_STATUS.phase = 'hooked'
          HOOK_STATUS.threads = HOOK_THREADS.map((t) => ({ ...t, selected: t.key === HOOK_STATUS.selected }))
          pushHookStatus()
        }, 1800)
      } else {
        HOOK_STATUS.phase = 'hooked'
        HOOK_STATUS.threads = HOOK_THREADS.map((t) => ({ ...t, selected: t.key === HOOK_STATUS.selected }))
      }
      setTimeout(pushHookStatus, 0)
    }
    setTimeout(tellEmbedderState, 0)
    return { ...HOOK_STATUS }
  },
  // Clearing the source lets the game go: the next Text hooking switch on hooks it afresh.
  texthook_stop: () => {
    Object.assign(HOOK_STATUS, { phase: 'idle', sourceId: null, exe: null, threads: [] })
    setTimeout(pushHookStatus, 0)
    return { ...HOOK_STATUS }
  },
  texthook_select: (a) => {
    const key = (a?.key as string | null) ?? null
    HOOK_STATUS.selected = key ?? HOOK_THREADS[0].key
    HOOK_STATUS.selectedBy = key ? 'manual' : 'auto'
    HOOK_STATUS.threads = HOOK_THREADS.map((t) => ({ ...t, selected: t.key === HOOK_STATUS.selected }))
    return HOOK_STATUS
  },
  source_catalog: () =>
    catalog().map((s) => ({ id: s.id, kind: s.kind, name: s.name, app: s.app, icon: s.icon, space: s.space })),
  source_thumbnail: (a) => {
    const s = ALL_SOURCES.find((x) => x.id === a?.sourceId)
    if (!s) return { url: '' }
    const { width, height } = s.bounds
    const scale = Math.min(1, THUMBNAIL_EDGE / Math.max(width, height))
    return { url: thumbnailSvg(s.name, s.hue, s.kind, width, height, scale) }
  },
  // Fixed thumbnail per source so preview captures and docs screenshots stay deterministic.
  source_live_thumbnail: (a) => {
    const s = ALL_SOURCES.find((x) => x.id === a?.sourceId) ?? CURRENT_SOURCE
    const { width, height } = s.bounds
    return { url: thumbnailSvg(s.name, s.hue, s.kind, width, height, 0.5), width, height }
  },
  source_preview: (a) => {
    const s = ALL_SOURCES.find((x) => x.id === a?.sourceId) ?? CURRENT_SOURCE
    const { width, height } = s.bounds
    return { url: thumbnailSvg(s.name, s.hue, s.kind, width, height), width, height }
  },
  source_icon: (a) => ({ icon: appIcon(a?.appName as string) }),
  commit_source: (a) => {
    const chosen = ALL_SOURCES.find((x) => x.id === a?.sourceId)
    if (chosen) {
      live.source = chosen
      closedSource = null
      publish('lastSelectedSource', {
        type: chosen.kind === 'display' ? 'screen' : 'window',
        name: chosen.name,
        appName: chosen.app,
        sourceId: chosen.id
      })
      pushState()
    }
    return { sourceId: a?.sourceId ?? null, crop: null, key: '' }
  },
  commit_anki_crop: (a) => ({ sourceId: a?.sourceId ?? null, crop: a?.crop ?? null, key: '' }),
  // ?elevation=offer|declined: the chosen source runs as administrator (ElevationDialog, #216).
  source_elevation: () => {
    const state = params.get('elevation')
    const offer = state === 'offer' || state === 'declined'
    return {
      sourceId: offer ? 'windows:window:0x2A0F4:7316' : (live.source ?? null),
      kind: 'window',
      name: offer ? 'Genshin Impact' : '',
      app: offer ? 'GenshinImpact' : '',
      rights: offer ? 'elevated' : 'same',
      selfElevated: false,
      skipped: false,
      offer
    }
  },
  // The real command quits once the administrator copy runs; here it waits as for the prompt, or
  // answers as a declined prompt with ?elevation=declined.
  relaunch_elevated: () =>
    params.get('elevation') === 'declined'
      ? new Promise((_, reject) =>
          setTimeout(() => reject(new Error('cancelled: Windows did not give Kimochi administrator rights')), 600)
        )
      : new Promise(() => undefined),
  clear_source: () => {
    live.source = null
    closedSource = null
    publish('lastSelectedSource', null)
    pushState()
    return { sourceId: null, previous: null }
  },
  activate_source: (a) => {
    tellEmbedder({ type: 'activate', sourceId: a?.sourceId ?? null })
    return note('activate_source', a?.sourceId)
  },
  select_source: ok,
  selected_source: () => ({ sourceId: CURRENT_SOURCE.id }),
  open_source_picker: ok,
  // The system picker (a Wayland portal): the dialog takes as long as the user does.
  capture_pick_source: () =>
    new Promise((resolve) =>
      setTimeout(
        () =>
          resolve(
            params.get('pick') === 'cancel'
              ? {
                  picked: false,
                  reason: 'cancelled',
                  message: 'Nothing was shared. The system picker was closed, timed out or could not open; try again.'
                }
              : {
                  picked: true,
                  source: {
                    id: 'portal:display:57',
                    kind: 'display',
                    name: 'Built-in display',
                    app: null,
                    bounds: { x: 0, y: 0, width: 1512, height: 982 },
                    on_screen: true,
                    icon: null
                  },
                  selection: { sourceId: 'portal:display:57', crop: null, key: 'Built-in display' }
                }
          ),
        1500
      )
    ),
  permission: () => true,
  permission_status: () => (params.get('permission') === 'denied' ? 'denied' : 'granted'),
  accessibility_status: () =>
    params.get('accessibility') === 'none' ? null : params.get('accessibility') !== 'denied',
  request_accessibility: () => false,
  capture_border_status: () => params.get('border') ?? 'unsupported',
  open_capture_border_settings: () => undefined,
  source_window_state: () =>
    params.get('nosource') === '1'
      ? null
      : {
          sourceId: CURRENT_SOURCE.id,
          fullscreen: params.get('fullscreen') === '1',
          onScreen: true,
          settling: false
        },
  capture_preview: () => ({ frame: demoCapture(), error: null }),
  capture_frame: () => demoCapture(),
  scan: () => null,
  clear: ok,
  activity_post: (a) => {
    void emit('activity', { text: a?.text, tone: a?.tone ?? 'info', key: a?.key ?? null, at: Date.now() })
    return null
  },

  // actions
  trigger_action: (a) => {
    if (a?.name === 'toggleAutoOcr') {
      live.autoOcr = !live.autoOcr
      pushState()
    } else if (a?.name === 'toggleTextOverlay') {
      const next = nextOverlayToggle({
        liveOverlayEnabled: Boolean(settings.liveOverlayEnabled),
        textOverlayVisible: live.textOverlayVisible
      })
      if (next.liveOverlayEnabled !== settings.liveOverlayEnabled)
        publish('liveOverlayEnabled', next.liveOverlayEnabled)
      live.textOverlayVisible = next.textOverlayVisible
      pushState()
    }
    return note('trigger_action', a?.name)
  },
  app_quit: () => {
    tellEmbedder({ type: 'window', action: 'close' })
    return null
  },
  dictionary: ok,
  texthooker_send: ok,
  open_screen_capture_preferences: ok,
  history_add: ok,
  // The Stats tab, and ?empty=1's first-run look.
  reading_history_stats: (a) =>
    params.get('empty') === '1' ? { sessions: [], buckets: [] } : previewHistoryStats(a as never),
  reading_history_kanji: (a) =>
    params.get('empty') === '1' ? { distinct: 0, fresh: 0, top: [] } : previewHistoryKanji(a as never),
  history_delete: ok,
  history_clear: ok,
  history_merge_reset: ok,

  // hotkeys
  hotkeys_load: () => mergeHotkeysWithOverrides(XX_HOTKEY_KEYS),
  hotkeys_save: ok,
  hotkeys_reapply: () => ({ registered: [], failed: [] }),
  hotkeys_suspend: ok,

  // reader / popover
  show_popover: (a) => {
    if (params.get('embed') === '1' && a?.kind === 'notebook') showEmbeddedPopover(a)
    return note('show_popover', a)
  },
  hide_popover: () => {
    hideEmbeddedPopover()
    if (params.get('popover') === 'message')
      window.parent.postMessage({ type: 'kimochi-preview-popover-hide' }, location.origin)
    return null
  },
  reader_popup_ready: () => {
    if (params.get('popover') === 'message') {
      listenForPopover()
      return null
    }
    setTimeout(() => {
      const dark = matchMedia('(prefers-color-scheme: dark)').matches
      void emit('popover:theme', dark ? 'dark' : 'light')
      void emit('popover:show', studioJson('popover') ?? previewPopover())
    }, 0)
    return null
  },
  reader_popup_focus: ok,
  reader_popup_play_pcm: () => false,
  reader_popup_stop_audio: ok,
  reader_notebook_ack: () => true,

  // dictionary
  yomitan_probe: () => 12,
  yomitan_request: () => null,
  // A stand-in parser: any run of Japanese starts a two-character word, so Shift-scanning inside
  // the reader pop-up opens nested cards in the preview.
  yomitan_tokenize: (a) => {
    const text = String((a?.body as { text?: string } | undefined)?.text ?? '')
    const word = /^[\u3040-\u30ff\u4e00-\u9fff]{1,2}/.exec(text)?.[0]
    return word ? [{ content: [[{ text: word, headwords: [] }]] }] : []
  },
  yomitan_ankifields: (a) => ({
    fields: POPOVER_SAMPLE.entries
      .slice(1)
      .map((entry) => ({ ...entry, expression: String(a?.text ?? ''), reading: '' })),
    audioMedia: [],
    dictionaryMedia: []
  }),
  yomitan_dictionary_media: () => [],
  yomitan_dictionary_info: () => null,
  yomitan_display_options: () => null,
  // Native reloads the reader windows; there are none to reload in the preview.
  dictionary_engine_apply: () => note('dictionary_engine_apply', null),
  // The preview's dictionary answers from these mocks, so whichever engine is asked about is up,
  // unless ?readiness= plays a setup (previewReadiness below).
  dictionary_runtime_status: (a) => previewReadiness((a?.engine as string) ?? 'yomitan'),
  // Built-in Yomitan's profiles as the overlay publishes them (ui/yomitan-profiles.ts), for the
  // account in use (?account=), so Settings → Account shows them with a signed-in account too.
  yomitan_profiles: () => ({
    account: (ACCOUNT_HANDLERS.profile_current(undefined) as { key: string | null }).key ?? 'local',
    profiles: [
      { name: 'Default', language: 'ja' },
      { name: 'Korean', language: 'ko' }
    ],
    current: params.get('language') === 'ko' ? 1 : 0,
    link: null
  }),

  // anki
  anki_probe: () => 18,
  anki_deck_names: () => ['Default', 'Mining', 'Japanese::VN'],
  anki_model_names: () => ['Basic', 'Lapis', 'Kiku'],
  anki_model_field_names: (a) =>
    a?.modelName === 'Basic'
      ? ['Front', 'Back']
      : ['Expression', 'ExpressionReading', 'MainDefinition', 'Sentence', 'ExpressionAudio', 'Picture'],
  // Detect's searches: Lapis notes, most of them in Mining. Anything else (the pop-up's "In Anki"
  // check) finds nothing.
  anki_find_notes: (a) => {
    const query = String(a?.query ?? '')
    if (ANKI_CARD && query.startsWith('"deck:')) return popupAnki('find')
    if (!query.startsWith('"note:Lapis"')) return query.startsWith('"note:Kiku"') ? [9] : []
    const deck = /"deck:([^"]*)"/.exec(query)?.[1]
    return deck === undefined ? [1, 2, 3, 4] : deck === 'Mining' ? [1, 2, 3] : deck === 'Japanese::VN' ? [4] : []
  },
  anki_store_media_file: () => (ANKI_CARD ? popupAnki('store') : 'preview.mp3'),
  anki_add_note: () => (ANKI_CARD ? popupAnki('add') : 1),
  anki_gui_browse: (a) => (ANKI_CARD ? popupAnki('browse') : note('anki_gui_browse', a)),
  anki_connect_status: (a) => previewAnkiStatus((a?.url as string | null) ?? 'http://127.0.0.1:8765'),
  anki_connect_relay: () => ({ status: 200, body: '{"result":6,"error":null}' }),

  // translate / explain / vndb
  deepl_translate: () => '(Preview) Machine translation would appear here.',
  explain_run: ok,
  explain_cancel: ok,
  vndb_search_vns: () => ({ results: [], more: false }),
  vndb_characters_by_vn: () => ({ results: [], more: false }),
  vndb_fetch_image: () => ({ base64: '', mime: 'image/png' })
}

const warned = new Set<string>()

function installIpc(label: string): void {
  setPreviewIpc((cmd, args) => {
    const handler = HANDLERS[cmd]
    if (EMBED) {
      const feature = stoppedFeature(cmd, args as Args, Boolean(handler))
      if (feature) {
        // A stopped setting snaps back to what it was, once `useSetting` listens again (it
        // ignores changes for 100 ms after its own write).
        if (cmd === 'settings_set') {
          const key = String((args as Args)?.key)
          setTimeout(() => publish(key, settings[key]), 150)
        }
        return demoStop(feature)
      }
    }
    if (handler) return handler(args as Args, label)
    if (cmd === 'plugin:window|is_visible') return true
    if (cmd === 'plugin:window|is_focused') return true
    if (cmd === 'plugin:window|scale_factor') return devicePixelRatio
    if (cmd.startsWith('plugin:')) return null
    if (!warned.has(cmd)) {
      warned.add(cmd)
      console.warn(`[preview] unmocked command "${cmd}" resolved null`, args)
    }
    return null
  })
}

// ---------------------------------------------------------------- activity script

/** Set once an embedding page drives the activity ticker itself. */
let scriptStopped = false

/** `?activity=1`: what the overlay and native post during a few scans, on a loop. */
/**
 * `?select=`: the Log in selection mode, once its lines are in (lib/logSelection.ts). `several`
 * writes a note of the person's at the end first, so a note is among what is selected.
 */
async function previewSelection(state: 'one' | 'several'): Promise<void> {
  const ready = (): boolean => Boolean(document.querySelector('.log-lines [data-line-id]'))
  for (let tries = 0; !ready() && tries < 100; tries++) await new Promise((resolve) => setTimeout(resolve, 100))
  if (!ready()) return
  const [{ addNote, snapshotLines }, selection] = await Promise.all([
    import('../texthooker/lib/store'),
    import('../texthooker/lib/logSelection')
  ])
  if (state === 'several') await addNote('Menu screen junk from here down: delete it.')
  const lines = snapshotLines()
  const last = lines.at(-1)
  if (!last) return
  if (state === 'one') return selection.startSelecting(lines.at(-3) ?? last)
  selection.startSelecting(lines.at(-6) ?? last)
  let next = selection.currentSelection()
  for (const line of [lines.at(-4), lines.at(-3), last])
    if (line) next = selection.toggle(next, selection.lineKey(line))
  selection.setSelection(next)
}

function playActivity(): void {
  type Step = [delayMs: number, text: string, tone: string, key?: string]
  const steps: Step[] = [
    [1200, 'Auto-scan on', 'info', 'auto-scan'],
    [1500, 'Scanning…', 'busy', 'scan'],
    [400, 'Recognising with MeikiOCR…', 'busy', 'scan'],
    [900, 'Added 2 lines', 'ok', 'scan'],
    [2500, 'Scanning…', 'busy', 'scan'],
    [700, 'Same text as before, not added', 'info', 'scan'],
    [2500, 'Scanning…', 'busy', 'scan'],
    [600, 'Nothing recognised', 'warn', 'scan'],
    [1500, 'Scanning…', 'busy', 'scan'],
    [600, 'Nothing recognised', 'warn', 'scan'],
    [2000, 'Downloading Manga OCR model… 12%', 'busy', 'model:mangaocr'],
    [1000, 'Downloading Manga OCR model… 47%', 'busy', 'model:mangaocr'],
    [1000, 'Downloading Manga OCR model… 88%', 'busy', 'model:mangaocr'],
    [1000, 'Manga OCR model ready', 'ok', 'model:mangaocr'],
    [2500, 'Scanning…', 'busy', 'scan'],
    [800, 'OCR failed: OCR HTTP 429: quota exceeded', 'error', 'scan']
  ]
  let index = 0
  const next = (): void => {
    const [delay, text, tone, key] = steps[index++ % steps.length]
    setTimeout(() => {
      if (scriptStopped) return
      void emit('activity', { text, tone, key: key ?? null, at: Date.now() })
      next()
    }, delay)
  }
  next()
}

// ---------------------------------------------------------------- embedding (?embed=1)

/** A command from the embedding page (site/src/demo/). */
type EmbedMessage =
  | { kimochiDemo: 1; type: 'scan'; engine?: string }
  | { kimochiDemo: 1; type: 'line'; text: string; engine?: string }
  | { kimochiDemo: 1; type: 'hook-line'; text: string }
  | { kimochiDemo: 1; type: 'theme'; value: 'light' | 'dark' }
  | { kimochiDemo: 1; type: 'interactive'; value: boolean }
  | { kimochiDemo: 1; type: 'sidebar'; value: boolean }
  | { kimochiDemo: 1; type: 'sources'; open: string[] }
  | { kimochiDemo: 1; type: 'sound'; name: string }
  | { kimochiDemo: 1; type: 'muted'; value: boolean }
  | { kimochiDemo: 1; type: 'anki-card'; term: string; reading: string | null }

let embedScan = 0

/**
 * The app's sounds, played in this page: the overlay's chime when a scan's lines reach the Log
 * (the app's overlay is not here to ring it), and `sound` from the parent for the demo's scripted
 * clicks on its own desktop. The sound settings apply, as in the app.
 */
const embedSound = createSoundPlayer({
  enabled: (name) => soundKindOn(settings, soundKind(name)),
  volume: () => settings.soundEffectsVolume
})

/**
 * Muted while the demo is out of sight (`muted` from the parent): every sound this page would play,
 * the app's own click sounds included, is skipped at `play()` rather than per caller, so a sound
 * added later is muted too. The same sound starting again within `DOUBLE_MS` is dropped as well:
 * however two paths come to play it (a scripted click and the control's own sound, a replay
 * racing the old page), the demo never doubles one up.
 */
let embedMuted = false
const DOUBLE_MS = 120
function muteMedia(): void {
  const play = HTMLMediaElement.prototype.play
  const lastStart = new Map<string, number>()
  HTMLMediaElement.prototype.play = function (this: HTMLMediaElement) {
    if (embedMuted) return Promise.resolve()
    const now = performance.now()
    const key = this.currentSrc || this.src
    if (now - (lastStart.get(key) ?? -Infinity) < DOUBLE_MS) return Promise.resolve()
    lastStart.set(key, now)
    return play.call(this)
  }
}

/**
 * Embedded, a title-bar drag (`panel_drag`) is the embedding page's to perform: it moves the
 * iframe like a window. The drag is reported in screen coordinates, which stay put while the
 * iframe moves under the pointer: `{kimochiDemoEvent: 1, type: 'drag', phase, x, y}`.
 */
let embedDrag: (() => void) | null = null

/**
 * Commands from the same-origin parent: `scan` shows a scan starting on the activity ticker, `line`
 * ingests a recognised line exactly as an OCR scan does (through the texthooker host, so the Log
 * appends, counts and tokenizes it), `theme` switches the appearance setting without a reload, and
 * `interactive` lets the page take focus (a click inside the page does the same).
 */
function listenToEmbedder(): void {
  let interactive = false
  // No focus moves until the visitor clicks in the page (or the parent says so), and never a
  // scrollIntoView that reaches the parent page.
  let pressed: { x: number; y: number } | null = null
  addEventListener(
    'pointerdown',
    (event) => {
      interactive = true
      pressed = { x: event.screenX, y: event.screenY }
      // The visitor's own click (the demo's scripted pointer dispatches untrusted events).
      if (event.isTrusted) tellEmbedder({ type: 'interact' })
    },
    { capture: true }
  )
  const tell = (phase: 'start' | 'move' | 'end', x: number, y: number): void =>
    parent.postMessage({ kimochiDemoEvent: 1, type: 'drag', phase, x, y }, location.origin)
  embedDrag = () => {
    if (!pressed) return
    tell('start', pressed.x, pressed.y)
    // A press that began in this page keeps sending it the pointer, even outside the iframe.
    const move = (event: MouseEvent): void => tell('move', event.screenX, event.screenY)
    const up = (event: MouseEvent): void => {
      removeEventListener('mousemove', move)
      tell('end', event.screenX, event.screenY)
    }
    addEventListener('mousemove', move)
    addEventListener('mouseup', up, { once: true })
  }
  const focus = HTMLElement.prototype.focus
  HTMLElement.prototype.focus = function (this: HTMLElement, options?: FocusOptions) {
    if (interactive) focus.call(this, { ...options, preventScroll: true })
  }
  Element.prototype.scrollIntoView = function (this: Element) {
    for (let el = this.parentElement; el; el = el.parentElement) {
      if (el.scrollHeight <= el.clientHeight + 1) continue
      const overflow = getComputedStyle(el).overflowY
      if (overflow !== 'auto' && overflow !== 'scroll') continue
      const box = this.getBoundingClientRect()
      const port = el.getBoundingClientRect()
      if (box.top < port.top) el.scrollTop += box.top - port.top
      else if (box.bottom > port.bottom) el.scrollTop += box.bottom - port.bottom
      return
    }
  }
  addEventListener('message', (event: MessageEvent<EmbedMessage>) => {
    if (event.origin !== location.origin || event.data?.kimochiDemo !== 1) return
    const message = event.data
    const engine = 'engine' in message && message.engine ? message.engine : 'MeikiOCR'
    if (message.type === 'scan') {
      scriptStopped = true
      void emit('activity', { text: 'Scanning…', tone: 'busy', key: 'scan', at: Date.now() })
      setTimeout(
        () => void emit('activity', { text: `Recognising with ${engine}…`, tone: 'busy', key: 'scan', at: Date.now() }),
        350
      )
    } else if (message.type === 'line') {
      scriptStopped = true
      const scanId = `embed-${++embedScan}`
      // OCR lines skip the host's text dedupe (native dedupes scans), so a looping demo keeps adding.
      const ocr = {
        scanId,
        groupId: `${scanId}:0`,
        groupIndex: 0,
        groupCount: 1,
        engine: 'meikiocr',
        orientation: 'horizontal'
      }
      void emit('reader:request', {
        id: scanId,
        module: 'host',
        method: 'ingest',
        args: [message.text, 'ocr', Date.now(), scanId, ocr]
      })
      demoLineAdded(
        message.text,
        scanId,
        emit,
        SCREENSHOTS_ON ? (scan, at, texts) => shotOf(scan, at, texts, embedScan) : null
      )
      void emit('activity', { text: 'Added 1 line', tone: 'ok', key: 'scan', at: Date.now() })
      // An automatic scan's lines: the chime the overlay plays for them (`outcomeSound`).
      embedSound('scan-done', { auto: true })
    } else if (message.type === 'hook-line') {
      // A hooked game's line, as native sends it (src-tauri/src/text_hook): no scan, it just arrives.
      scriptStopped = true
      void emit('texthook-line', {
        text: message.text,
        key: HOOK_STATUS.selected,
        at: Date.now(),
        id: `embed-hook-${++embedScan}`
      })
      // The thread's preview is the line it just read (the Text hooking box's hooked text select).
      HOOK_STATUS.threads = HOOK_STATUS.threads.map((t) =>
        t.key === HOOK_STATUS.selected ? { ...t, preview: message.text, count: t.count + 1 } : t
      )
      pushHookStatus()
    } else if (message.type === 'theme') {
      publish('appearance', message.value)
    } else if (message.type === 'interactive') {
      interactive = message.value
    } else if (message.type === 'sidebar') {
      publish('mainSidebarOpen', message.value)
    } else if (message.type === 'sources') {
      setOpenWindows(message.open)
    } else if (message.type === 'muted') {
      embedMuted = message.value
    } else if (message.type === 'anki-card') {
      const changed = addDemoCard(message.term, message.reading)
      if (changed) void emit('anki-cards:changed', changed)
    } else if (message.type === 'sound') {
      if ((SOUND_NAMES as readonly string[]).includes(message.name)) embedSound(message.name as SoundName)
    }
  })
}

// ---------------------------------------------------------------- WebSocket input (?embed=1)

/**
 * A visitor who picks WebSocket in the site's demo has no texthooker to connect to, and a retrying
 * socket would only put an error on the page: sockets to other hosts open at once and stay silent.
 * The page's own host (Vite's dev connection) still gets a real one.
 */
function quietWebSockets(): void {
  const Real = window.WebSocket
  class QuietSocket extends EventTarget {
    readyState = 1
    url: string
    onopen: ((event: Event) => void) | null = null
    onmessage: ((event: MessageEvent) => void) | null = null
    onerror: ((event: Event) => void) | null = null
    onclose: ((event: CloseEvent) => void) | null = null
    constructor(url: string) {
      super()
      this.url = url
      setTimeout(() => this.onopen?.(new Event('open')), 50)
    }
    send(): void {}
    close(): void {
      this.readyState = 3
    }
  }
  window.WebSocket = function (url: string | URL, protocols?: string | string[]) {
    if (new URL(String(url), location.href).host === location.host) return new Real(url, protocols)
    return new QuietSocket(String(url))
  } as unknown as typeof WebSocket
}

// ---------------------------------------------------------------- notebook pop-up (?embed=1)

/**
 * The app opens a notebook chip's card in its own pop-up window (`show_popover`). Embedded there
 * is no such window, so the real pop-up page (reader-popup.html, which shows what its parent posts)
 * opens in an iframe beside the pointer, inside this page. A click elsewhere or Escape closes it.
 */
let popoverFrame: HTMLIFrameElement | null = null
/** The last pop-up's window, kept after it closes: it hides itself before asking for the notebook. */
let popoverWindow: Window | null = null
let lastPointer = { x: 0, y: 0 }
addEventListener('pointerdown', (event) => (lastPointer = { x: event.clientX, y: event.clientY }), { capture: true })

function hideEmbeddedPopover(): void {
  popoverFrame?.remove()
  popoverFrame = null
}

/** The pop-up page's transparent margin around its card, for the card's shadow (popover.css). */
const POPOVER_PAD = 16

function showEmbeddedPopover(a: Record<string, unknown>): void {
  hideEmbeddedPopover()
  const width = Math.min(Number(a.width) || 360, innerWidth - 16)
  const height = Math.min(Number(a.height) || 320, innerHeight - 16)
  const left = Math.max(8, Math.min(lastPointer.x - width / 2, innerWidth - width - 8))
  const below = lastPointer.y + 14
  const top = below + height <= innerHeight - 8 ? below : Math.max(8, lastPointer.y - height - 14)
  const theme = document.documentElement.classList.contains('dark') ? 'dark' : 'light'
  const frame = document.createElement('iframe')
  frame.src = `reader-popup.html?popover=message&empty=1&theme=${theme}`
  frame.title = 'Notebook entry'
  // Sized and placed like the app's pop-up window: the card, plus a transparent margin for its own
  // border and shadow. The frame's colour scheme matches the page inside, or Chrome paints it opaque.
  Object.assign(frame.style, {
    position: 'fixed',
    left: `${left - POPOVER_PAD}px`,
    top: `${top - POPOVER_PAD}px`,
    width: `${width + POPOVER_PAD * 2}px`,
    height: `${height + POPOVER_PAD * 2}px`,
    border: '0',
    background: 'transparent',
    zIndex: '2147483647',
    colorScheme: theme
  })
  const payload = { kind: 'notebook', entry: a.notebookEntry, sentence: a.sentence ?? null }
  const onReady = (event: MessageEvent): void => {
    if (event.source !== frame.contentWindow || event.data?.type !== 'kimochi-preview-popover-ready') return
    removeEventListener('message', onReady)
    frame.contentWindow?.postMessage({ type: 'kimochi-preview-popover', theme, payload }, location.origin)
  }
  addEventListener('message', onReady)
  document.body.append(frame)
  popoverFrame = frame
  popoverWindow = frame.contentWindow
}

addEventListener('pointerdown', (event) => {
  if (popoverFrame && !(event.target as Element | null)?.closest?.('.notebook-chip')) hideEmbeddedPopover()
})
addEventListener('message', (event: MessageEvent) => {
  if (!popoverWindow || event.source !== popoverWindow) return
  if (event.data?.type === 'kimochi-preview-popover-hide') hideEmbeddedPopover()
  if (event.data?.type === 'kimochi-preview-popover-notebook') {
    hideEmbeddedPopover()
    // What the app's pop-up sends the main window: open the Notebook on this entry.
    void emit('notebook:edit-request', { entryId: event.data.entryId })
  }
})
addEventListener('keydown', (event) => {
  if (event.key === 'Escape') hideEmbeddedPopover()
})

// ---------------------------------------------------------------- dictionary relay stub

// `preloadPanelDictionary` imports `/ui/panel-yomitan.js` for Yomitan; vite.preview.config.ts
// serves a stub there. The engine a window hosts comes from the mirror in this origin's storage,
// which outlives the preview's settings (in memory, reset by every load): after trying Hachidori in
// the preview's Settings, a reloaded Log looked for native's Hachidori host while the setting was
// back to Built-in Yomitan, and said "The Hachidori host did not load in this window." So the mirror
// follows this load's setting, and for Hachidori or 10ten a ready host that looks nothing up stands
// in for native's, as the Yomitan stub does.
function syncDictionaryEngine(): void {
  const engine = hostEngineOf(
    dictionaryEngineOf((settings.yomitanSettings as { popupType?: unknown } | undefined)?.popupType)
  )
  try {
    localStorage.setItem(DICTIONARY_ENGINE_KEY, engine)
  } catch {
    // Storage blocked: nothing is mirrored, so windows host Yomitan.
    return
  }
  if (engine !== 'hachidori' && engine !== 'tenten') return
  const target = window as unknown as {
    __kimochiExtensionHost?: ExtensionHost
    __kimochiExtensionOrigins?: Record<string, string>
  }
  if (target.__kimochiExtensionHost) return
  // The Dictionary settings window frames `${origin}/settings.html`: vite.preview.config.ts serves
  // a note there in place of the engine's own page.
  target.__kimochiExtensionOrigins = { [engine]: `${location.origin}/dev/extension/${engine}` }
  const ok = { ready: true }
  target.__kimochiExtensionHost = {
    engine,
    start: async () => ok,
    setEnabled: () => undefined,
    observePopup: () => () => undefined,
    lookupRange: async () => false,
    popupControl: () => undefined,
    dismiss: () => undefined,
    isPopupVisible: () => false,
    openOptionsPage: () => undefined,
    ready: Promise.resolve(ok),
    pendingNavigate: null
  }
}

// ---------------------------------------------------------------- onboarding (welcome.html)

const WELCOME_ROUTES: Record<string, string> = {
  intro: '/',
  language: '/language',
  permission: '/screen-recording-permission',
  accessibility: '/accessibility',
  border: '/capture-border',
  ocr: '/ocr',
  engine: '/engine',
  dictionaries: '/dictionaries',
  'dictionary-settings': '/dictionary-settings',
  steam: '/steam',
  done: '/done',
  error: '/main'
}

/** The stages Yomitan's quick setup (`ui/setup-dictionaries.js`) reports, with a fake clock. */
function installDictionarySetup(): void {
  if (params.get('dict') === 'none') return
  const fail = params.get('dict') === 'fail'
  // `?dict=installed`: dictionaries already set up, as on a second run through the guide.
  const installed = params.get('dict') === 'installed'
  let started = 0
  const job = (): Record<string, unknown> => {
    const t = Date.now() - started
    if (t < 1500) return { id: 'job-1', stage: 'downloading' }
    if (t < 4500 || fail) {
      if (fail && t >= 2500)
        return { id: 'job-1', stage: 'failed', error: 'Dictionary import failed: the archive is incomplete (preview).' }
      return {
        id: 'job-1',
        stage: 'importing',
        progress: { index: Math.min(12, Math.round((t - 1500) / 250)), count: 12 }
      }
    }
    if (t < 5200) return { id: 'job-1', stage: 'verifying' }
    if (t < 5800) return { id: 'job-1', stage: 'enabling' }
    return { id: 'job-1', stage: 'complete', title: 'Jitendex.org [2026-10-01]', entries: 287_431 }
  }
  ;(window as unknown as { __extensionHost: unknown }).__extensionHost = {
    toBackend: async ({ params: request }: { params: { command: string } }) => {
      switch (request.command) {
        case 'catalog':
          return {
            catalog: [
              {
                id: 'jitendex',
                title: 'Jitendex',
                description:
                  'Japanese–English definitions. Downloads on demand; nothing is installed without your choice.'
              }
            ],
            dictionaries: installed
              ? [
                  { title: 'Jitendex.org [2026-10-01]', importSuccess: true, enabled: true },
                  { title: 'JMnedict [2026-09-14]', importSuccess: true, enabled: true },
                  { title: 'KANJIDIC [2026-09-14]', importSuccess: true, enabled: false }
                ]
              : []
          }
        case 'start':
          started = Date.now()
          return { id: 'job-1' }
        case 'status':
          return job()
        case 'practice':
          return { text: '日本語', matches: 12 }
        default:
          return null
      }
    }
  }
}

function setupWelcome(): void {
  const route = WELCOME_ROUTES[params.get('step') ?? '']
  if (route) history.replaceState(null, '', `${location.pathname}${location.search}#${route}`)
  installDictionarySetup()
}

// ---------------------------------------------------------------- entry point

export async function setupPreview(page: PreviewPage): Promise<string> {
  const label = page === 'panel' ? (params.get('window') ?? 'log') : PAGE_LABELS[page]
  pageLabel = label
  mockWindows(label, 'log', 'settings', 'diagnostics', 'sync-log')
  installIpc(label)
  startSeededDownloads()
  installPreviewControl({
    model: modelControl,
    extension: extensionControl,
    readiness: readinessControl,
    setSetting: (key, value) => void HANDLERS.settings_set({ key, value }, label),
    setting: (key) => settings[key]
  })
  document.documentElement.dataset.preview = label
  // What native's platform prelude says before any page runs (platform::platform_prelude): Gaming
  // Mode's layout and its larger scale are decided from it at boot.
  if (params.get('session') === 'gamescope')
    (window as { __KIMOCHI_PLATFORM__?: Record<string, unknown> }).__KIMOCHI_PLATFORM__ = {
      os: 'linux',
      debug: true,
      gamescope: true
    }
  if (page === 'welcome') setupWelcome()

  const embed = params.get('embed') === '1'
  if (embed) {
    listenToEmbedder()
    muteMedia()
    installDemoStops()
    quietWebSockets()
    // Keep on top means nothing on a page.
    const style = document.createElement('style')
    style.textContent =
      'button[aria-label="Keep on top"], button[aria-label="Unpin window"] { display: none !important; }'
    document.head.append(style)
    tellEmbedderState()
  }
  syncDictionaryEngine()
  if (params.get('empty') !== '1') await seedFilesystem({ omitPlayed: embed, noLines: params.get('lines') === '0' })
  if (params.get('activity') === '1') playActivity()
  const select = params.get('select')
  if (page === 'panel' && (select === 'one' || select === 'several')) void previewSelection(select)

  // The Log window is the texthooker host (sole owner of session files). Every other window that
  // reads reader data is a client of it over events, so run a host in-page for those windows.
  // Started late, as in the app, where the Log is another window: a page must render (and wait)
  // before the host's first snapshot arrives.
  if (page === 'panel' && label === 'settings') {
    setTimeout(() => {
      void import('../texthooker/host').then(({ startHost }) => startHost())
    }, 600)
  }
  return label
}
