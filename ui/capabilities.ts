/**
 * What this machine can do: the `platform_capabilities` command's payload
 * (CROSS_PLATFORM_PLAN §3.3), shared by the overlay and the React panels.
 *
 * Native is the only source of platform truth. The default below is used only
 * while it is unknown or when the running backend predates the command, and it
 * is today's macOS behaviour, so an older build loses nothing. The single place
 * that still sniffs the user agent is `fallbackCapabilities`, and only to pick
 * key labels and the OS name for a backend that cannot say.
 */

import type { LookupButtonSupport } from './lookup-key.js'

export type PlatformOs = 'macos' | 'windows' | 'linux'
export type OcrEngineKey =
  | 'googlelens'
  | 'cloud'
  | 'meikiocr'
  | 'mangaocr'
  | 'ppocr'
  | 'screenai'
  | 'vocr'
  | 'livetext'
  | 'oneocr'

/** `globalShortcutReport` (Linux Wayland): what the shortcut backend bound. */
export interface GlobalShortcutReport {
  backend?: string
  pending?: boolean
  registered?: string[]
  failed?: GlobalShortcutFailure[]
  /**
   * `xx-hotkey` only: the shortcuts the compositor never answered for, with why; the next backend
   * bound them, or they are in `failed`. (What it refused is in `failed`, never handed on.)
   */
  handedOn?: { name: string; accelerator?: string | null; error?: string }[]
  /** niri without a working shortcuts portal: Kimochi's binds file and whether niri reads it. */
  niri?: NiriShortcutSetup
}

/** A shortcut that isn't bound, and why. */
export interface GlobalShortcutFailure {
  name: string
  accelerator?: string | null
  error?: string
  /**
   * The compositor refused it through `xx-hotkey-v1` (`reason`): `denied`, `revoked` since, or
   * `unnamed` (no keysym Kimochi knows). `message` is the compositor's own, maybe empty.
   */
  compositor?: boolean
  reason?: 'denied' | 'revoked' | 'unnamed'
  message?: string
}

/** `globalShortcutReport.niri` (`platform/linux/shortcuts/niri.rs` `setup`). */
export interface NiriShortcutSetup {
  /** `active`: niri's config includes Kimochi's binds. `unsupported`: niri older than 25.11. */
  status: 'active' | 'needsSetup' | 'unsupported'
  /** The line that includes them, e.g. `include optional=true "kimochi.kdl"`. */
  includeLine: string
  /** The same line for a config kept in the Nix store, spelled from home. */
  nixIncludeLine: string
  /** niri's config file, and Kimochi's binds file. */
  config: string
  binds: string
  /** Why Kimochi won't add the line itself: no config, it's in the Nix store, or read-only. */
  blocked?: 'missing' | 'nix' | 'notFile' | 'readOnly' | null
}

/** A Visual C++ Redistributable this Windows PC lacks (src-tauri/src/vc_runtime.rs), and its download. */
export interface VcRedist {
  /** `x86`, `x64` or `ARM64`. */
  arch: string
  /** Microsoft's link to the installer. */
  url: string
}

export interface OcrEngineCapability {
  available: boolean
  /** A supported engine whose externally supplied runtime still needs setup. */
  selectable?: boolean
  accelerator?: 'coreml' | 'directml' | 'metal' | 'cuda' | 'cpu'
  reason?: string | null
  /** Windows: the runtime whose absence is the `reason`. */
  vcRedist?: VcRedist
  /**
   * Present when the engine's downloadable models are what keeps it from scanning
   * ("Downloading model… 32%" is then the `reason`). Choosing the engine asks to download them.
   */
  model?: 'absent' | 'downloading' | 'paused' | 'failed' | 'verifying' | null
  /** Screen AI: the version of the copy in use ("153.7"). */
  version?: string
  /**
   * Screen AI: where the copy in use came from: `downloaded` (Kimochi's), `shared` (owocr's
   * ~/.config/screen_ai) or a browser's name ("Google Chrome").
   */
  source?: string
  /**
   * The languages (codes from `ui/languages.ts`) this engine can read; absent means every
   * language. The pickers leave an engine out when it cannot read the language being learned
   * (`engineListed` in `ui/ocr-engines.ts`).
   */
  languages?: readonly string[]
}

/** Whether an engine can read a language: true unless its capability lists languages without it. */
export function engineReadsLanguage(capability: OcrEngineCapability | undefined, code: string): boolean {
  const languages = capability?.languages
  return !Array.isArray(languages) || languages.includes(code)
}

/** The engines that read only Japanese, for a backend that does not say (they are trained on it). */
const JAPANESE_ONLY: readonly string[] = Object.freeze(['ja'])

export type CaptureAuthorization = 'granted' | 'denied' | 'notRequired' | 'promptOnSelect' | 'unsupported'

export interface PlatformCapabilities {
  os: PlatformOs
  osVersion: string
  arch: string
  session?: {
    backend: 'x11' | 'wayland'
    compositor?: string
    layerShell: boolean
    /** Whether the compositor really offers layer-shell to this process (`layerShell` is a guess from its name). */
    nativeLayerShell?: boolean
    /** Running in Kimochi's Flatpak, where Hyprland hides layer-shell (no overlay). */
    flatpak?: boolean
  } | null
  keys: {
    primaryModifier: 'meta' | 'ctrl'
    labels: 'symbols' | 'words'
    superName: 'Command' | 'Win' | 'Super'
    /**
     * Whether a mouse button (middle, back, forward) can be an action shortcut: `available` on
     * Windows, on macOS once Accessibility is allowed (`needsAccessibility` until then), and
     * `unsupported` elsewhere. Absent from older backends, which could not.
     */
    mouseButtons: 'available' | 'needsAccessibility' | 'unsupported'
    /**
     * Whether a mouse button can be the overlay's lookup key, and what its click does
     * (`LookupButtonSupport` in ui/lookup-key.ts). Absent from older backends, which could not.
     */
    lookupButtons?: LookupButtonSupport
    /**
     * Whether Settings records any key for an action shortcut, for the compositor to take or
     * refuse (Linux Wayland with `xx-hotkey-v1`), instead of only the keys every backend can bind.
     * Absent from older backends, which could not.
     */
    anyKey?: boolean
  }
  capture: {
    authorization: CaptureAuthorization
    canOpenSettings: boolean
    restartAfterGrant: boolean
    pickerRequired: boolean
    windowCapture: boolean
    excludesOwnWindows: boolean
  }
  sources: {
    catalog: boolean
    thumbnails: boolean
    icons: boolean
    followWindowBounds: boolean
    foregroundTracking: boolean
    /** Whether a window source can be brought to the front; absent means it can (Linux says). */
    activateWindow?: boolean
    /**
     * Linux Wayland: sources come from the compositor's own capture API and name their windows
     * (`wayland:` ids), so nothing is picked in the system picker or linked by hand.
     */
    nativeWindows?: boolean
  }
  overlay: {
    passive: boolean
    inputRegions: 'poll' | 'native' | 'wholeWindowOnly'
    nonActivating: boolean
    nativeHoverWorkaround: boolean
    /** Linux: whether the pointer poll reads the lookup key, so the words are gated by it. */
    shiftGate?: boolean
    /** Linux: where that key comes from: `x11`, `xwayland` (KDE Plasma; any modifier) or
     * `portal` (Hyprland; Shift only). */
    shiftSource?: 'x11' | 'xwayland' | 'portal' | null
    /** KDE Plasma with nothing reporting Shift: the overlay's text looks up on hover. */
    lookupOnHover?: boolean
  }
  input: {
    globalShortcuts: boolean
    /** Linux: `x11`, `portal`, `gnome-shell` or `niri` (`platform/linux/shortcuts`). */
    globalShortcutBackend?: string
    globalShortcutRemediation?: string | null
    /** Linux Wayland: what the shortcut backend bound (null on X11). */
    globalShortcutReport?: GlobalShortcutReport | null
  }
  ocrEngines: Record<OcrEngineKey, OcrEngineCapability>
  /**
   * Whether Kimochi cloud is usable here, which means a Kimochi account is signed in
   * (Settings → Account). Only this boolean reaches the webviews, never the token. Without it
   * Kimochi cloud OCR is not offered and read-aloud (text to speech) is hidden. Re-sent on
   * sign-in and sign-out.
   */
  cloudAccess: boolean
  /** The existing `observer_status` payload. */
  observer: unknown
  ownPids: number[]
  ownAppNames: string[]
  tray: boolean
  gamepad: boolean
}

/** The application names Kimochi's own windows have reported as frontmost on macOS. */
export const DEFAULT_OWN_APP_NAMES: readonly string[] = ['Kimochi', 'Kimochi Next', 'Kimochi Next POC']

/**
 * macOS as the app behaves today, for a backend without `platform_capabilities`.
 *
 * Screen Recording is unknowable from here and is reported as `denied`, which is
 * what the panels assumed before the command existed; the live `permission_status`
 * poll then decides it.
 */
export const DEFAULT_CAPABILITIES_MACOS: PlatformCapabilities = Object.freeze({
  os: 'macos',
  osVersion: '',
  arch: '',
  session: null,
  keys: {
    primaryModifier: 'meta',
    labels: 'symbols',
    superName: 'Command',
    mouseButtons: 'unsupported',
    lookupButtons: 'unsupported'
  },
  capture: {
    authorization: 'denied',
    canOpenSettings: true,
    restartAfterGrant: true,
    pickerRequired: false,
    windowCapture: true,
    excludesOwnWindows: true
  },
  sources: {
    catalog: true,
    thumbnails: true,
    icons: true,
    followWindowBounds: true,
    foregroundTracking: true
  },
  overlay: {
    passive: true,
    inputRegions: 'poll',
    nonActivating: true,
    nativeHoverWorkaround: true
  },
  input: {
    globalShortcuts: true
  },
  ocrEngines: {
    googlelens: { available: true },
    cloud: { available: true },
    meikiocr: { available: true, languages: JAPANESE_ONLY },
    mangaocr: { available: true, languages: JAPANESE_ONLY },
    ppocr: { available: true },
    // Native says whether a copy was found; nothing is assumed (fields merge over this default).
    screenai: { available: false },
    vocr: { available: true, languages: JAPANESE_ONLY },
    livetext: { available: true },
    oneocr: { available: false, reason: 'OneOCR is available on Windows only.' }
  },
  cloudAccess: false,
  observer: null,
  ownPids: [],
  ownAppNames: [...DEFAULT_OWN_APP_NAMES],
  tray: true,
  gamepad: true
}) as PlatformCapabilities

/**
 * The default for this machine when native cannot say: macOS, except that a
 * Windows or Linux user agent gets its own OS name and Ctrl-based keys.
 */
export function fallbackCapabilities(
  nav: { platform?: string; userAgent?: string } | undefined = typeof navigator === 'undefined' ? undefined : navigator
): PlatformCapabilities {
  const hint = `${nav?.platform ?? ''} ${nav?.userAgent ?? ''}`
  if (!hint.trim() || /Mac|iPhone|iPad|iPod/i.test(hint)) return DEFAULT_CAPABILITIES_MACOS
  const windows = /Win/i.test(hint)
  return {
    ...DEFAULT_CAPABILITIES_MACOS,
    os: windows ? 'windows' : 'linux',
    keys: {
      primaryModifier: 'ctrl',
      labels: 'words',
      superName: windows ? 'Win' : 'Super',
      mouseButtons: 'unsupported',
      lookupButtons: 'unsupported'
    },
    // Native leaves Live Text out here, so the macOS default would stand and Auto OCR would
    // pick it as the watcher for Google Lens or Manga OCR (ui/watcher.ts).
    ocrEngines: {
      ...DEFAULT_CAPABILITIES_MACOS.ocrEngines,
      livetext: { available: false, reason: 'Apple Live Text is available on macOS only.' }
    }
  }
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  !!value && typeof value === 'object' && !Array.isArray(value)

/**
 * A payload from native laid over the default, section by section, so a backend
 * that omits a field (or a whole section) still yields a complete object.
 * Anything that is not an object yields the default itself.
 */
export function normalizeCapabilities(
  raw: unknown,
  base: PlatformCapabilities = fallbackCapabilities()
): PlatformCapabilities {
  if (!isRecord(raw)) return base
  const section = <K extends keyof PlatformCapabilities>(key: K): PlatformCapabilities[K] =>
    (isRecord(raw[key]) ? { ...(base[key] as object), ...(raw[key] as object) } : base[key]) as PlatformCapabilities[K]
  const input = section('input')
  const engines = { ...base.ocrEngines }
  if (isRecord(raw.ocrEngines)) {
    for (const key of Object.keys(engines) as OcrEngineKey[]) {
      const engine = raw.ocrEngines[key]
      if (isRecord(engine))
        engines[key] = {
          ...engines[key],
          ...(engine as Partial<OcrEngineCapability>)
        }
    }
  }
  const os = raw.os === 'macos' || raw.os === 'windows' || raw.os === 'linux' ? raw.os : base.os
  const names = Array.isArray(raw.ownAppNames)
    ? raw.ownAppNames.filter((name): name is string => typeof name === 'string')
    : base.ownAppNames
  const pids = Array.isArray(raw.ownPids)
    ? raw.ownPids.filter((pid): pid is number => Number.isInteger(pid))
    : base.ownPids
  return {
    ...base,
    os,
    osVersion: typeof raw.osVersion === 'string' ? raw.osVersion : base.osVersion,
    arch: typeof raw.arch === 'string' ? raw.arch : base.arch,
    session: isRecord(raw.session) ? (raw.session as PlatformCapabilities['session']) : (base.session ?? null),
    keys: section('keys'),
    capture: section('capture'),
    sources: section('sources'),
    overlay: section('overlay'),
    input,
    ocrEngines: engines,
    cloudAccess: typeof raw.cloudAccess === 'boolean' ? raw.cloudAccess : base.cloudAccess,
    observer: 'observer' in raw ? raw.observer : base.observer,
    ownPids: pids,
    ownAppNames: names.length ? names : base.ownAppNames,
    tray: typeof raw.tray === 'boolean' ? raw.tray : base.tray,
    gamepad: typeof raw.gamepad === 'boolean' ? raw.gamepad : base.gamepad
  }
}
