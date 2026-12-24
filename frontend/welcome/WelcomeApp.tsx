/**
 * The onboarding window: Kimochi's own panel chrome (the same title bar as the main window), one
 * step at a time above a persistent action bar.
 *
 *   intro → the language being learned → Screen Recording permission (macOS) → Accessibility (macOS)
 *   → capture border (Windows, when Settings keeps it on) → GNOME extension (GNOME on Wayland)
 *   → OCR engine → dictionary engine (choose + download) → that engine's setup
 *   → Steam library (a Steam Deck / SteamOS in Desktop Mode) → done
 *
 * Steps are hash routes, so a reload (switching dictionary engine reloads every reader window,
 * this one included) lands back on the same step. The bar holds Back on the left with the step
 * dots, and the step's own actions on the right (`StepActions`).
 */
import { useEffect, useLayoutEffect, useRef, useState, type JSX } from 'react'
import { Link, Navigate, Route, Routes, useLocation, useNavigate } from 'react-router'
import { ChevronLeft, ExternalLink } from 'lucide-react'
import { Button, Callout, StatusDot } from '@kit'
import {
  accessibilityStatus,
  captureBorderStatus,
  onEvent,
  openCaptureBorderSettings,
  openScreenCapturePreferences,
  requestAccessibility,
  type CaptureBorder
} from '../bridge/tauri'
import type { PanelStateEvent } from '../bridge/types'
import { useCapabilities } from '../bridge/capabilities'
import { useExtensionStatus } from '../bridge/extensions'
import { isApiEngine, useDictionaryEngine } from '../bridge/dictionaryEngine'
import { downloadEngineFor } from '@ui/extension-download'
import { offersSteamStep, useSteamLibrary } from '../bridge/steamLibrary'
import DictionarySettingsPanel from '../panels/DictionarySettingsPanel'
import { EngineChooser } from '../panels/settings/EngineChooser'
import macOSScreenPerms from './assets/howto-screen-macos.png'
import CaptureBorderArt, { BorderSettingsArt } from './CaptureBorderArt'
import DictionarySetup, { DictionaryPractice } from './DictionarySetup'
import EngineSetup from './EngineSetup'
import GnomeExtensionStep from './GnomeExtensionStep'
import { GNOME_ROUTE, useGnomeEligible, useGnomeExtension } from './gnomeExtension'
import IntroStep from './IntroStep'
import LanguageStep from './LanguageStep'
import { useLanguage } from '../bridge/useLanguage'
import { AccessibilityWhy, ScreenRecordingWhy } from './PermissionWhy'
import SteamLibraryStep from './SteamLibraryStep'
import { STEAM_ROUTE } from './steamRoute'
import KimochiLogo from '../components/KimochiLogo'
import { MoveToApplicationsDialog } from '../components/MoveToApplicationsDialog'
import { useAppLocation } from '../bridge/appLocation'
import Step from './Step'
import { StepActions } from './StepActions'
import { StepActionsSlot } from './stepActionsSlot'
import { useCaptureStep, useHasScreenRecordingPermission } from './useHasScreenRecordingPermission'
import { completeOnboarding } from './welcome-actions'
import style from './WelcomeApp.module.css'

type StepId =
  | 'intro'
  | 'language'
  | 'capture'
  | 'accessibility'
  | 'border'
  | 'gnome'
  | 'ocr'
  | 'engine'
  | 'dictionaries'
  | 'steam'
  | 'done'

const STEP_OF: Record<string, StepId> = {
  '/': 'intro',
  '/language': 'language',
  '/screen-recording-permission': 'capture',
  '/accessibility': 'accessibility',
  '/capture-border': 'border',
  [GNOME_ROUTE]: 'gnome',
  '/ocr': 'ocr',
  '/engine': 'engine',
  '/dictionaries': 'dictionaries',
  '/dictionary-settings': 'dictionaries',
  [STEAM_ROUTE]: 'steam',
  '/done': 'done',
  '/main': 'done'
}

/**
 * Whether the dictionary the setting names can be used: its download is ready (the Yomitan API
 * and Fushi have none). Null until native answers (and on a backend without engine downloads).
 */
function useDictionaryReady(): boolean | null {
  const [engine] = useDictionaryEngine()
  const status = useExtensionStatus(downloadEngineFor(engine))
  if (isApiEngine(engine)) return true
  return status ? status.state === 'ready' : null
}

/**
 * Accessibility, where the platform has it (macOS): `granted`, `needed`, or `none` (no such
 * permission here, or not known yet). Polled while `watch`, so the step updates once the reader
 * turns Kimochi on in System Settings.
 */
function useAccessibility(watch: boolean): 'granted' | 'needed' | 'none' {
  const [status, setStatus] = useState<boolean | null>(null)
  useEffect(() => {
    let alive = true
    const check = (): void => {
      void accessibilityStatus()
        .then((next) => alive && setStatus(next))
        .catch(() => alive && setStatus(null))
    }
    check()
    const timer = watch ? setInterval(check, 2000) : undefined
    return () => {
      alive = false
      clearInterval(timer)
    }
  }, [watch])
  return status === null ? 'none' : status ? 'granted' : 'needed'
}

/**
 * The yellow border Windows draws around a captured window (Windows only, else null): `denied`
 * while Settings → Privacy & security → Screenshot borders keeps it on for Kimochi. Polled while
 * `watch`, so the step updates once the reader turns the switches on.
 */
function useCaptureBorder(watch: boolean): CaptureBorder | null {
  const windows = useCapabilities().os === 'windows'
  const [status, setStatus] = useState<CaptureBorder | null>(null)
  useEffect(() => {
    if (!windows) return
    let alive = true
    const check = (): void => {
      void captureBorderStatus()
        .then((next) => alive && setStatus(next))
        .catch(() => alive && setStatus(null))
    }
    check()
    const timer = watch ? setInterval(check, 2000) : undefined
    return () => {
      alive = false
      clearInterval(timer)
    }
  }, [windows, watch])
  return windows ? status : null
}

/**
 * The flow for this computer: the capture, Accessibility, capture border and GNOME extension steps only where
 * something needs doing.
 */
function useFlow(pathname: string): {
  steps: StepId[]
  captureRoute: string | null
  accessibilityRoute: string | null
  borderRoute: string | null
  gnomeRoute: string | null
  back: string | null
} {
  const captureStep = useCaptureStep()
  const accessibility = useAccessibility(pathname === '/accessibility')
  const border = useCaptureBorder(pathname === '/capture-border')
  const gaming = useCapabilities().session?.compositor?.toLowerCase() === 'gamescope'
  const dictionaryReady = useDictionaryReady()
  const steam = useSteamLibrary().offered
  // Only a permission needs a step: where the system asks what to share (a portal picker), the
  // source is chosen from the sidebar once the app is open.
  const captureRoute = !gaming && captureStep === 'permission' ? '/screen-recording-permission' : null
  const current = STEP_OF[pathname]
  const accessibilityRoute = !gaming && accessibility === 'needed' ? '/accessibility' : null
  const borderRoute = border === 'denied' ? '/capture-border' : null
  // Until its status is known the step stays in, so the intro never skips it by mistake.
  const [gnome] = useGnomeExtension(false)
  const gnomeRoute = useGnomeEligible() && !gaming && gnome?.available !== true ? GNOME_ROUTE : null
  const steps: StepId[] = [
    'intro',
    'language',
    ...(captureRoute || current === 'capture' ? (['capture'] as const) : []),
    ...(accessibilityRoute || current === 'accessibility' ? (['accessibility'] as const) : []),
    ...(borderRoute || current === 'border' ? (['border'] as const) : []),
    ...(gnomeRoute || current === 'gnome' ? (['gnome'] as const) : []),
    'ocr',
    'engine',
    'dictionaries',
    ...(steam ? (['steam'] as const) : []),
    'done'
  ]
  const BACK: Record<string, string> = {
    '/language': '/',
    '/screen-recording-permission': '/language',
    '/accessibility': captureRoute ?? '/language',
    '/capture-border': accessibilityRoute ?? captureRoute ?? '/language',
    [GNOME_ROUTE]: borderRoute ?? accessibilityRoute ?? captureRoute ?? '/language',
    '/ocr': gnomeRoute ?? borderRoute ?? accessibilityRoute ?? captureRoute ?? '/language',
    '/engine': '/ocr',
    '/dictionaries': '/engine',
    '/dictionary-settings': '/dictionaries',
    // A skipped engine has no setup step to go back to.
    [STEAM_ROUTE]: dictionaryReady === false ? '/engine' : '/dictionaries',
    '/done': steam ? STEAM_ROUTE : dictionaryReady === false ? '/engine' : '/dictionaries'
  }
  return { steps, captureRoute, accessibilityRoute, borderRoute, gnomeRoute, back: BACK[pathname] ?? null }
}

// ---------------------------------------------------------------- capture

function ScreenPermissionScreen({ next }: { next: string }): JSX.Element {
  const hasPermission = useHasScreenRecordingPermission()
  const { restartAfterGrant } = useCapabilities().capture
  return (
    <Step
      title="Allow screen recording"
      lede={
        <>
          Kimochi reads the text in the window you choose. Turn Kimochi on in Screen &amp; System Audio Recording.
          <ScreenRecordingWhy restartAfterGrant={restartAfterGrant} />
        </>
      }
    >
      <img
        className={style.screenshot}
        src={macOSScreenPerms}
        alt="System Settings, with the switch beside Kimochi"
        width={828}
        height={582}
      />
      <p className={style.status} role="status">
        <StatusDot tone={hasPermission ? 'ok' : 'warn'} />
        {hasPermission ? 'Screen recording is allowed.' : 'Not allowed yet.'}
      </p>
      <StepActions>
        {hasPermission ? (
          <Button variant="primary" asChild>
            <Link to={next}>Continue</Link>
          </Button>
        ) : (
          <>
            <Button variant="ghost" asChild>
              <Link to={next}>Skip for now</Link>
            </Button>
            <Button variant="primary" onClick={() => void openScreenCapturePreferences()}>
              Open System Settings
              <ExternalLink />
            </Button>
          </>
        )}
      </StepActions>
    </Step>
  )
}

/**
 * Accessibility (macOS): what lets a click on the source bring that exact window forward,
 * including a game in full screen on a Space of its own. Optional; without it Kimochi brings
 * the application forward instead.
 */
function AccessibilityScreen({ next }: { next: string }): JSX.Element {
  const granted = useAccessibility(true) === 'granted'
  return (
    <Step
      title="Allow Accessibility"
      lede={
        <>
          Lets Kimochi bring your source’s exact window to the front, even in full screen. Turn Kimochi on in
          Accessibility.
          <AccessibilityWhy />
        </>
      }
    >
      {/* The same System Settings list as Screen Recording's, so the same picture. */}
      <img
        className={style.screenshot}
        src={macOSScreenPerms}
        alt="System Settings, with the switch beside Kimochi"
        width={828}
        height={582}
      />
      <p className={style.status} role="status">
        <StatusDot tone={granted ? 'ok' : 'warn'} />
        {granted ? 'Accessibility is allowed.' : 'Not allowed yet.'}
      </p>
      <StepActions>
        {granted ? (
          <Button variant="primary" asChild>
            <Link to={next}>Continue</Link>
          </Button>
        ) : (
          <>
            <Button variant="ghost" asChild>
              <Link to={next}>Skip for now</Link>
            </Button>
            <Button variant="primary" onClick={() => void requestAccessibility().catch(() => undefined)}>
              Open System Settings
              <ExternalLink />
            </Button>
          </>
        )}
      </StepActions>
    </Step>
  )
}

/**
 * The capture border (Windows): while Kimochi captures a window, Windows draws a yellow border
 * around it unless Settings → Privacy & security → Screenshot borders lets apps turn it off.
 * Optional; Kimochi reads the same either way.
 */
function CaptureBorderScreen({ next }: { next: string }): JSX.Element {
  const hidden = useCaptureBorder(true) === 'hidden'
  return (
    <Step
      title="Hide the yellow border"
      lede="This is optional. When Kimochi scans a window, Windows puts a yellow border around it."
    >
      <CaptureBorderArt hidden={hidden} />
      <p className={style.lede}>
        To turn it off,{' '}
        <button
          type="button"
          className={`${style.link} ${style.inlineButton}`}
          onClick={() => void openCaptureBorderSettings().catch(() => undefined)}
        >
          open Screenshot borders in Windows Settings
        </button>{' '}
        and turn on both switches.
      </p>
      <BorderSettingsArt />
      <StepActions>
        <Button variant="primary" asChild>
          <Link to={next}>Continue</Link>
        </Button>
      </StepActions>
    </Step>
  )
}

// ---------------------------------------------------------------- OCR

function OcrScreen(): JSX.Element {
  return (
    <Step
      title="How should Kimochi read text?"
      lede="Online engines send each capture over the internet. Results vary by game."
    >
      <EngineChooser />
      <StepActions>
        <Button variant="primary" asChild>
          <Link to="/engine">Continue</Link>
        </Button>
      </StepActions>
    </Step>
  )
}

// ---------------------------------------------------------------- dictionary management

/** Yomitan's own dictionary settings inside the guide, for imports and backups. */
function DictionarySettingsScreen(): JSX.Element {
  return (
    <section className={style.embedded} aria-label="Import or manage dictionaries">
      <DictionarySettingsPanel />
      <StepActions>
        <Button variant="primary" asChild>
          <Link to="/dictionaries">Done</Link>
        </Button>
      </StepActions>
    </section>
  )
}

// ---------------------------------------------------------------- done

/** Said on the last step when onboarding goes on without a dictionary (the engine step skipped). */
function NoDictionaryWarning(): JSX.Element | null {
  const ready = useDictionaryReady()
  if (ready !== false) return null
  return (
    <Callout tone="warn">
      No dictionary is set up, so nothing will look words up yet. Choose and download one in Settings → Dictionary.
    </Callout>
  )
}

/**
 * A Steam Deck / SteamOS in Desktop Mode: where to read from here. Said once the guide knows
 * whether Kimochi is in the Steam library (added on the Steam step, or before).
 */
function DeckNextSteps(): JSX.Element | null {
  const { status, offered } = useSteamLibrary()
  if (!status?.supported || !(status.steamDeck || status.steamOs) || status.gamingMode) return null
  if (status.added)
    return (
      <p className={style.text}>
        You can use Kimochi here in Desktop Mode now, or return to Gaming Mode: Kimochi is in your Steam library.
      </p>
    )
  if (!offered && !offersSteamStep(status)) return null
  return (
    <p className={style.text}>
      You can use Kimochi here in Desktop Mode now. To read in Gaming Mode, add Kimochi to your Steam library from
      Settings → General.
    </p>
  )
}

function DoneScreen(): JSX.Element {
  const capabilities = useCapabilities()
  const [language] = useLanguage()
  const gaming = capabilities.os === 'linux' && capabilities.session?.compositor?.toLowerCase() === 'gamescope'
  return (
    <Step
      title={
        <span className={style.doneTitle}>
          <KimochiLogo size={40} />
          You&apos;re ready to read
        </span>
      }
    >
      <NoDictionaryWarning />
      <ol className={style.loop}>
        <li>
          <strong>Choose and crop.</strong>{' '}
          {gaming
            ? 'Set a crop around the dialogue to skip menus and other text.'
            : 'Pick a window or screen in the sidebar, then crop the area with the text.'}
        </li>
        <li>
          <strong>Scan.</strong> Kimochi recognises the {language.name} and adds each line to the Log.
        </li>
        <li>
          <strong>Look up.</strong> Hold Shift and hover a word, or use controller reading navigation, to see its
          meaning. Press B to go back.
        </li>
      </ol>
      <DeckNextSteps />
      <DictionaryPractice />
      <StepActions>
        <Button variant="primary" asChild>
          <Link to="/main">Finish</Link>
        </Button>
      </StepActions>
    </Step>
  )
}

function CompleteOnboarding(): JSX.Element {
  const [error, setError] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    let active = true
    void completeOnboarding().catch((caught: unknown) => {
      if (active) setError(caught instanceof Error ? caught.message : String(caught))
    })
    return () => {
      active = false
    }
  }, [attempt])
  return (
    <Step title={error ? 'Couldn’t finish setup' : 'Opening Kimochi…'}>
      {error ? (
        <Callout tone="danger">{error}</Callout>
      ) : (
        <p className={style.status} role="status">
          Saving your setup and opening the main window…
        </p>
      )}
      <StepActions>
        {error && (
          <Button key="back" variant="ghost" asChild>
            <Link to="/done">Back to setup</Link>
          </Button>
        )}
        {(error || attempt > 0) && (
          <Button
            key="retry"
            variant="primary"
            // Retain keyboard focus while retrying; activation is ignored until it fails.
            aria-disabled={!error}
            aria-busy={!error}
            onClick={() => {
              if (!error) return
              setError(null)
              setAttempt((n) => n + 1)
            }}
          >
            {error ? 'Try again' : 'Trying again…'}
          </Button>
        )}
      </StepActions>
    </Step>
  )
}

// ---------------------------------------------------------------- window

function StepDots({ steps, current }: { steps: StepId[]; current: StepId | undefined }): JSX.Element | null {
  const index = current ? steps.indexOf(current) : -1
  if (index < 0) return null
  return (
    <span className={style.dots} role="img" aria-label={`Step ${index + 1} of ${steps.length}`}>
      {steps.map((step, i) => (
        <span key={step} data-state={i < index ? 'done' : i === index ? 'current' : undefined} />
      ))}
    </span>
  )
}

export default function WelcomeApp(): JSX.Element {
  const navigate = useNavigate()
  const { pathname } = useLocation()
  const { steps, captureRoute, accessibilityRoute, borderRoute, gnomeRoute, back } = useFlow(pathname)
  const afterBorder = gnomeRoute ?? '/ocr'
  const afterAccessibility = borderRoute ?? afterBorder
  const afterCapture = accessibilityRoute ?? afterAccessibility
  const [slot, setSlot] = useState<HTMLDivElement | null>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const pageRef = useRef<HTMLDivElement>(null)
  const gaming = useCapabilities().session?.compositor?.toLowerCase() === 'gamescope'
  // Outside Applications (macOS) the Screen Recording step cannot work: the move comes first.
  const appLocation = useAppLocation()

  // Routes replace the step, but keep the scrolling surface and footer. Start each step at
  // its heading so keyboard and screen-reader users do not remain on a removed action (or Back).
  // Only navigation does this: download progress and other updates must not steal focus.
  useLayoutEffect(() => {
    contentRef.current?.scrollTo({ top: 0, left: 0, behavior: 'instant' })
    const page = pageRef.current
    const heading = page?.querySelector<HTMLElement>('[data-welcome-heading]')
    ;(heading ?? page)?.focus({ preventScroll: true })
  }, [pathname])

  // Closing the guide only hides its window, so reopening it (Settings → General) would otherwise
  // land on whatever step it was closed at. A hidden → visible transition starts over from the
  // intro; a reload (an engine switch reloads every reader window) sees no transition and keeps
  // its step.
  useEffect(() => {
    let visible: boolean | null = null
    let unlisten: (() => void) | undefined
    let active = true
    onEvent<PanelStateEvent>('panel:state', (payload) => {
      if (payload?.label !== 'welcome') return
      if (visible === false && payload.visible) void navigate('/', { replace: true })
      visible = Boolean(payload.visible)
    })
      .then((stop) => {
        if (active) unlisten = stop
        else stop()
      })
      .catch(() => undefined)
    return () => {
      active = false
      unlisten?.()
    }
  }, [navigate])

  return (
    <StepActionsSlot.Provider value={slot}>
      <div className={style.window}>
        <div ref={contentRef} className={style.content} data-step={STEP_OF[pathname] ?? 'other'}>
          <div key={pathname} ref={pageRef} className={style.page} tabIndex={-1} aria-label="Setup step">
            <Routes>
              <Route index element={<IntroStep next="/language" />} />
              <Route
                path="/language"
                element={<LanguageStep next={gaming ? '/ocr' : (captureRoute ?? afterCapture)} />}
              />
              <Route path="/screen-recording-permission" element={<ScreenPermissionScreen next={afterCapture} />} />
              <Route path="/accessibility" element={<AccessibilityScreen next={afterAccessibility} />} />
              <Route path="/capture-border" element={<CaptureBorderScreen next={afterBorder} />} />
              <Route path={GNOME_ROUTE} element={<GnomeExtensionStep next="/ocr" />} />
              {/* The system picker step is gone: a reload there carries on to the OCR step. */}
              <Route path="/system-picker" element={<Navigate to="/ocr" replace />} />
              <Route path="/ocr" element={<OcrScreen />} />
              <Route path="/engine" element={<EngineSetup />} />
              <Route path="/dictionaries" element={<DictionarySetup />} />
              <Route path="/dictionary-settings" element={<DictionarySettingsScreen />} />
              <Route path={STEAM_ROUTE} element={<SteamLibraryStep />} />
              {/* The practice step became part of the last one. */}
              <Route path="/practice" element={<Navigate to="/done" replace />} />
              <Route path="/done" element={<DoneScreen />} />
              <Route path="/main" element={<CompleteOnboarding />} />
              <Route path="*" element={<Navigate to="/" replace />} />
            </Routes>
          </div>
        </div>
        <footer className={style.bar}>
          <div className={style.barLead}>
            {back && (
              <Button variant="ghost" asChild className={style.back}>
                <Link to={back}>
                  <ChevronLeft />
                  Back
                </Link>
              </Button>
            )}
            <StepDots steps={steps} current={STEP_OF[pathname]} />
          </div>
          <div ref={setSlot} className={style.barActions} />
        </footer>
      </div>
      <MoveToApplicationsDialog location={appLocation} />
    </StepActionsSlot.Provider>
  )
}
