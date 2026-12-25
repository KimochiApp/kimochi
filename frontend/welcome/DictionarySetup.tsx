import { useEffect, useState, type JSX, type ReactNode } from 'react'
import { Link, useNavigate } from 'react-router'
import { Check, Clock, Download, ExternalLink, Library } from 'lucide-react'
import { Badge, Button, Callout, SettingsSection, Spinner, StatusDot, type Tone } from '@kit'
import { nativeError } from '../bridge/tauri'
import {
  DICTIONARY_ENGINES,
  openDictionarySettings,
  useDictionaryEngine,
  type DictionaryEngine
} from '../bridge/dictionaryEngine'
import { resolveYomitanApiUrl } from '@ui/yomitan-api-setup'
import { aDictionaryFor, sampleWord } from '@ui/sample-words'
import type { Language } from '@ui/languages'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import { useLanguage } from '../bridge/useLanguage'
import { useSetting } from '../bridge/useSetting'
import type { YomitanSettings } from '../vendor/shared-types'
import { radioTarget } from '@ui/radio-navigation'
import { YomitanApiWizard } from '../components/YomitanApiSetup'
import { FushiConnection } from '../components/FushiConnection'
import type { FushiState } from '@ui/fushi'
import Step from './Step'
import { StepActions } from './StepActions'
import { STEAM_ROUTE } from './steamRoute'
import { DictionaryReadiness } from '../components/DictionaryReadiness'
import { useDictionaryReadiness } from '../bridge/dictionaryReadiness'
import { usePendingSwitch } from '../bridge/dictionarySwitch'
import { useExtensionControls, type ExtensionControls } from '../bridge/extensions'
import { downloadEngineFor } from '@ui/extension-download'
import { ModelDownload } from '../panels/settings/ModelDownload'
import style from './WelcomeApp.module.css'

type Job = {
  id: string
  stage: string
  title?: string
  error?: string
  entries?: number
  progress?: { index?: number; count?: number }
}
type CatalogItem = { id: string; title: string; description: string }
/** An installed dictionary, and whether the current profile looks words up with it. */
type Installed = { title: string; importSuccess?: boolean; enabled?: boolean }

async function request<T>(params: object): Promise<T> {
  const host = (
    window as unknown as {
      __extensionHost?: { toBackend: (message: object) => Promise<T> }
    }
  ).__extensionHost
  if (!host)
    throw Error('Dictionary setup is unavailable. Open dictionary settings or retry after Kimochi finishes starting.')
  return host.toBackend({ action: '__setupDictionaries', params })
}

/** Yomitan's list of dictionaries by language, for a language with no quick setup here. */
export const YOMITAN_DICTIONARIES_URL = 'https://yomitan.wiki/dictionaries/'

/** Where the guide goes after the dictionary step. */
const NEXT = STEAM_ROUTE

/**
 * Onboarding's dictionary step. Yomitan's quick setup (Jitendex) only applies to Yomitan inside Kimochi;
 * the Yomitan API gets its setup wizard (the helper, the browser setting, the connection); the
 * other engines bring their own first-run (Hachidori offers dictionaries, 10ten downloads its
 * own), so for them this explains that and opens their settings. DICTIONARY_ENGINES.md §8.
 */
export default function DictionarySetup(): JSX.Element {
  const [engine] = useDictionaryEngine()
  // The engine chosen on the step before may still be downloading in the background ("Use when
  // downloaded"): its setup needs it running, so this step waits for it, or is passed.
  const pending = usePendingSwitch()
  const target = pending ?? engine
  const download = useExtensionControls(downloadEngineFor(target))
  if (download.status && download.status.state !== 'ready')
    return <WaitingForEngine engine={target} controls={download} />
  if (engine === 'yomitan') return <YomitanSetup />
  if (engine === 'custom-api') return <YomitanApiSetup />
  if (engine === 'fushi') return <FushiSetup />
  return <OtherEngineSetup engine={engine} />
}

/**
 * The chosen engine is still downloading: its progress, and Continue. Native switches to it once
 * it is ready, which reloads this window onto this step, now with the engine's setup.
 */
function WaitingForEngine({
  engine,
  controls
}: {
  engine: DictionaryEngine
  controls: ExtensionControls
}): JSX.Element {
  const navigate = useNavigate()
  const name = DICTIONARY_ENGINES[engine].name
  return (
    <Step
      title={`Set up ${name}`}
      lede={`${name} isn’t downloaded yet. Its setup appears here as soon as it’s ready, or you can carry on now and set it up later in Settings → Dictionary.`}
    >
      {/* Continue is this step's one primary action. */}
      <ModelDownload controls={controls} emphasis={false} label="Download" />
      <StepActions>
        <Button variant="primary" onClick={() => void navigate(NEXT)}>
          Continue
        </Button>
      </StepActions>
    </Step>
  )
}

type OtherEngine = Exclude<DictionaryEngine, 'yomitan' | 'custom-api' | 'fushi'>

const ENGINE_SETUP: Record<OtherEngine, string> = {
  hachidori:
    'Hachidori offers a set of recommended dictionaries the first time its settings open, and imports Yomitan dictionaries and MDict files you already have.',
  tenten:
    '10ten works straight away with its bundled word dictionary, and downloads the full JMdict, kanji and names dictionaries in the background.',
  owotan:
    'OwOtan keeps its own dictionaries, separate from Yomitan’s. Import Yomitan dictionaries in its settings: they import quickly and take less disk space.'
}

/** The Yomitan API: its setup wizard, whose buttons go in the bar. Skippable at every step. */
function YomitanApiSetup(): JSX.Element {
  const navigate = useNavigate()
  const [, settings] = useDictionaryEngine()
  return (
    <Step
      title="Connect Yomitan in your browser"
      lede="Look words up with the Yomitan in your browser, using its dictionaries and settings."
    >
      <YomitanApiWizard
        url={resolveYomitanApiUrl(settings.customApiUrl)}
        Actions={StepActions}
        onFinish={() => void navigate(NEXT)}
        finishLabel="Continue"
        onSkip={() => void navigate(NEXT)}
      />
    </Step>
  )
}

/** Fushi, once downloaded: its server's address and pairing, then whether it has dictionaries. Skippable. */
function FushiSetup(): JSX.Element {
  const navigate = useNavigate()
  const [settings, setSettings] = useSetting<YomitanSettings>('yomitanSettings', {
    popupType: 'fushi',
    customApiUrl: ''
  })
  const [state, setState] = useState<FushiState>('unset')
  const ready = useDictionaryReadiness('fushi').phase === 'ready' && state === 'connected'
  return (
    <Step title="Connect to Fushi" lede="Look words up with the dictionaries on your Fushi server.">
      <SettingsSection title="Fushi server" grouped>
        <FushiConnection
          address={settings.fushiUrl ?? ''}
          onSave={(fushiUrl) => void setSettings({ ...settings, fushiUrl })}
          onState={setState}
        />
      </SettingsSection>
      {state === 'connected' && <DictionaryReadiness engine="fushi" />}
      <StepActions>
        {!ready && (
          <Button asChild>
            <Link to={NEXT}>Set up later</Link>
          </Button>
        )}
        <Button variant="primary" disabled={!ready} onClick={() => void navigate(NEXT)}>
          Continue
        </Button>
      </StepActions>
    </Step>
  )
}

/**
 * Hachidori in another language: its recommended dictionaries are Japanese, so the language's
 * profile (ui/hachidori-languages.ts) starts empty and its own dictionaries are imported.
 */
const hachidoriLanguageSetup = (language: Language): string =>
  `Hachidori keeps ${language.name} apart from Japanese, with its own dictionaries and settings. Import ${aDictionaryFor(language.name)} in its settings: a Yomitan dictionary or an MDict file.`

function OtherEngineSetup({ engine }: { engine: OtherEngine }): JSX.Element {
  const name = DICTIONARY_ENGINES[engine].name
  const [language] = useLanguage()
  const setup =
    engine === 'hachidori' && language.code !== 'ja' ? hachidoriLanguageSetup(language) : ENGINE_SETUP[engine]
  const runtime = useDictionaryReadiness(engine)
  const navigate = useNavigate()
  const [error, setError] = useState<string | null>(null)
  const open = (): void => {
    setError(null)
    openDictionarySettings().catch((caught: unknown) => setError(nativeError(caught).message))
  }
  return (
    <Step title={`Set up ${name}`} lede={`Kimochi looks words up with ${name}.`}>
      <div className={style.block}>
        <p className={style.text}>{setup}</p>
        <DictionaryReadiness engine={engine} />
        {runtime.settingsReady && (
          <div>
            <Button onClick={open}>
              <ExternalLink />
              Open {name} settings
            </Button>
          </div>
        )}
      </div>
      {error && <Callout tone="danger">{error}</Callout>}
      <StepActions>
        {runtime.phase !== 'ready' && (
          <Button asChild>
            <Link to={NEXT}>Set up later</Link>
          </Button>
        )}
        <Button variant="primary" disabled={runtime.phase !== 'ready'} onClick={() => void navigate(NEXT)}>
          Continue
        </Button>
      </StepActions>
    </Step>
  )
}

/** The job's line: what it is doing, in words. */
function jobLine(job: Job): { tone: Tone; text: string } {
  if (job.stage === 'complete')
    return {
      tone: 'ok',
      text: `${job.title ?? 'The dictionary'} is installed and enabled (${job.entries?.toLocaleString() ?? 0} entries).`
    }
  if (job.stage === 'failed') return { tone: 'danger', text: 'Setup did not finish.' }
  const stage = job.stage.charAt(0).toUpperCase() + job.stage.slice(1)
  return { tone: 'accent', text: `${stage}… It carries on in the background if you continue.` }
}

function YomitanSetup(): JSX.Element {
  // Japanese has a quick setup (Jitendex); another language imports its own in Yomitan's settings.
  const [language] = useLanguage()
  return <YomitanLanguageSetup key={language.code} language={language} />
}

function YomitanLanguageSetup({ language }: { language: Language }): JSX.Element {
  const navigate = useNavigate()
  const japanese = language.code === 'ja'
  const [job, setJob] = useState<Job | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [catalog, setCatalog] = useState<CatalogItem[]>([])
  const [catalogError, setCatalogError] = useState<string | null>(null)
  const [catalogAttempt, setCatalogAttempt] = useState(0)
  // What is installed already (null while it is asked): someone going through the guide again,
  // or who imported before reaching this step, is not offered a dictionary they do not need.
  const [installed, setInstalled] = useState<Installed[] | null>(null)
  useEffect(() => {
    let active = true
    void request<{ catalog: CatalogItem[]; dictionaries?: Installed[]; job?: Job | null }>({
      command: 'catalog',
      language: language.code
    })
      .then((result) => {
        if (!active) return
        // The quick setup is Japanese's alone (an older backend may not filter it).
        setCatalog(japanese ? result.catalog : [])
        setInstalled((result.dictionaries ?? []).filter((item) => item.importSuccess !== false))
        // The setup runs in the overlay's backend and outlives this step: one started before the
        // step was left (or the window hidden or reloaded) carries on here with its progress.
        if (result.job) setJob((current) => current ?? result.job ?? null)
      })
      .catch((caught) => {
        if (active) setCatalogError(nativeError(caught).message)
      })
    return () => {
      active = false
    }
  }, [language.code, japanese, catalogAttempt])
  const [starting, setStarting] = useState(false)
  // Which way to add a dictionary. Choosing a card only selects it, as on the guide's other steps;
  // the bar's primary button acts on it (installs, opens dictionary settings, or moves on).
  const [choice, setChoice] = useState<string | null>(null)
  useEffect(() => {
    if (!job || ['complete', 'failed'].includes(job.stage)) return
    let active = true
    const timer = setInterval(() => {
      void request<Job>({ command: 'status', id: job.id })
        .then((next) => {
          if (active) {
            setJob(next)
            setError(null)
          }
        })
        .catch((caught) => {
          if (active) setError(String(caught))
        })
    }, 1000)
    return () => {
      active = false
      clearInterval(timer)
    }
  }, [job])
  const start = async (dictionaryId: string): Promise<void> => {
    setStarting(true)
    setError(null)
    try {
      const result = await request<{ id: string }>({ command: 'start', dictionaryId })
      setJob({ ...result, stage: 'starting' })
    } catch (caught) {
      setError(String(caught))
    } finally {
      setStarting(false)
    }
  }
  const busy = starting || (job !== null && !['complete', 'failed'].includes(job.stage))
  const done = job?.stage === 'complete'
  const ready = installed?.filter((item) => item.enabled) ?? []
  // Offered only once the check is back and found nothing to look words up with (or a setup
  // started here is under way or finished, to keep its progress in place).
  const offer = installed !== null && (ready.length === 0 || job !== null)
  const line = job ? jobLine(job) : null
  const count = job?.progress?.count ?? 0
  // The recommended dictionary until another card is chosen.
  const selected = choice ?? (catalog[0] ? `install:${catalog[0].id}` : japanese ? LATER : OWN)
  const installing = catalog.find((item) => selected === `install:${item.id}`)
  const primary: { label: string; act: () => void; disabled?: boolean } = catalogError
    ? {
        label: 'Retry dictionary check',
        act: () => {
          setCatalogError(null)
          setCatalogAttempt((attempt) => attempt + 1)
        }
      }
    : installed === null
      ? { label: 'Checking dictionaries…', act: () => {}, disabled: true }
      : !offer
        ? { label: 'Continue', act: () => void navigate(NEXT) }
        : selected === OWN
          ? { label: 'Open dictionary settings', act: () => void navigate('/dictionary-settings') }
          : installing && !busy && !done
            ? { label: `Install ${installing.title}`, act: () => void start(installing.id), disabled: starting }
            : { label: busy ? 'Continue while installing' : 'Continue', act: () => void navigate(NEXT) }
  return (
    <Step
      title={offer || installed === null ? 'Set up Yomitan' : 'Your dictionaries are ready'}
      lede={
        offer || installed === null
          ? japanese
            ? 'Yomitan needs at least one dictionary. Choose how to add one.'
            : `Yomitan needs ${aDictionaryFor(language.name)}. Import one in Yomitan’s settings.`
          : 'Yomitan already has dictionaries. You can add or change them in Settings → Dictionary.'
      }
    >
      {installed === null && !catalogError && (
        <p className="k-description" role="status">
          Checking your dictionaries…
        </p>
      )}
      {catalogError && (
        <Callout tone="danger">
          <span>Couldn’t check your dictionaries. Retry when Yomitan has finished starting, or set up later.</span>
          <details className={style.errorDetails}>
            <summary>Error details</summary>
            <p className="k-selectable">{catalogError}</p>
          </details>
          <Button asChild size="sm">
            <Link to="/dictionary-settings">Open dictionary settings</Link>
          </Button>
        </Callout>
      )}
      {!offer && ready.length > 0 && (
        <div className={style.block}>
          <p className={style.status}>
            <StatusDot tone="ok" />
            {ready.length === 1 ? '1 dictionary is' : `${ready.length} dictionaries are`} enabled in your current
            profile.
          </p>
          <ul className={style.dictionaries}>
            {ready.map((item) => (
              <li key={item.title}>{item.title}</li>
            ))}
          </ul>
        </div>
      )}
      {offer && ready.length === 0 && (installed?.length ?? 0) > 0 && (
        <Callout tone="warn">
          {installed?.length === 1 ? 'A dictionary is' : `${installed?.length} dictionaries are`} installed, but none is
          enabled in your current profile. Enable one in Yomitan’s settings, or install one here.
        </Callout>
      )}
      {offer && (
        <div
          className={style.options}
          role="radiogroup"
          aria-label="How to add a dictionary"
          onKeyDown={(event) => {
            const radios = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="radio"]'))
            const index = radios.indexOf(event.target as HTMLButtonElement)
            if (index < 0) return
            const next = radioTarget(event.key, index, radios.length)
            if (next === null) return
            event.preventDefault()
            radios[next].focus()
            radios[next].click()
          }}
        >
          {catalog.map((item) => {
            const thisJob = job && done ? 'done' : busy ? 'busy' : null
            const value = `install:${item.id}`
            return (
              <ChoiceCard
                key={item.id}
                selected={selected === value}
                onSelect={() => setChoice(value)}
                recommended
                icon={thisJob === 'busy' ? <Spinner /> : thisJob === 'done' ? <Check /> : <Download />}
                title={
                  thisJob === 'done'
                    ? `${item.title} installed`
                    : thisJob === 'busy'
                      ? `Installing ${item.title}…`
                      : `Install ${item.title}`
                }
                detail="Japanese–English definitions, downloaded and imported."
                badge={!thisJob && <Badge tone="accent">Recommended</Badge>}
              />
            )
          })}
          <ChoiceCard
            selected={selected === OWN}
            onSelect={() => setChoice(OWN)}
            icon={<Library />}
            title={japanese ? 'Choose your own' : `Import ${aDictionaryFor(language.name)}`}
            detail={
              japanese
                ? 'Import dictionaries or a Yomitan backup in Yomitan’s settings.'
                : 'Download one from Yomitan’s dictionary list, then import it in Yomitan’s settings.'
            }
          />
          <ChoiceCard
            selected={selected === LATER}
            onSelect={() => setChoice(LATER)}
            icon={<Clock />}
            title="Do it later"
            detail="Add a dictionary later in Settings → Dictionary."
          />
        </div>
      )}
      {offer && !japanese && (
        <p className={style.aside}>
          <button
            type="button"
            className={`${style.inlineButton} ${style.link}`}
            onClick={() => void openUrl(YOMITAN_DICTIONARIES_URL).catch((caught: unknown) => setError(String(caught)))}
          >
            Yomitan’s dictionary list
          </button>{' '}
          has dictionaries for many languages.
        </p>
      )}
      {line && (
        <div className={style.job}>
          <p className={style.status} role="status">
            <StatusDot tone={line.tone} />
            {line.text}
          </p>
          {job?.stage === 'importing' && count > 0 && (
            <progress
              className={style.progress}
              aria-label="Dictionary import progress"
              value={job.progress?.index ?? 0}
              max={count}
            />
          )}
        </div>
      )}
      {(error || job?.error) && <Callout tone="danger">{error || job?.error}</Callout>}
      {!offer && installed !== null && (
        <p className={style.aside}>
          Want more?{' '}
          <Link to="/dictionary-settings" className={style.link}>
            Import or manage dictionaries
          </Link>
        </p>
      )}
      <StepActions>
        {installed === null && (
          <Button variant="ghost" asChild>
            <Link to={NEXT}>Set up later</Link>
          </Button>
        )}
        <Button variant="primary" disabled={primary.disabled} onClick={primary.act}>
          {primary.label}
        </Button>
      </StepActions>
    </Step>
  )
}

const OWN = 'own'
const LATER = 'later'

/** One way to add a dictionary: a radio card that only selects (`k-choice`, on when chosen). */
function ChoiceCard({
  selected,
  onSelect,
  recommended = false,
  icon,
  title,
  detail,
  badge
}: {
  selected: boolean
  onSelect: () => void
  recommended?: boolean
  icon: JSX.Element
  title: string
  detail: string
  badge?: ReactNode
}): JSX.Element {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      tabIndex={selected ? 0 : -1}
      className={`k-choice ${style.option}`}
      data-recommended={recommended ? '' : undefined}
      data-state={selected ? 'on' : undefined}
      onClick={onSelect}
    >
      <span className={style.optionIcon}>{icon}</span>
      <span className={style.optionTitle}>{title}</span>
      <span className={style.optionDetail}>{detail}</span>
      {badge}
    </button>
  )
}

export function DictionaryPractice(): JSX.Element {
  const [engine] = useDictionaryEngine()
  // The check asks Yomitan's backend directly; the other engines are tried by hovering text.
  if (engine !== 'yomitan') return <></>
  return <YomitanPractice />
}

function YomitanPractice(): JSX.Element {
  const [language] = useLanguage()
  const word = sampleWord(language.code)
  // A language with no sample word gets no practice lookup.
  return word ? <YomitanPracticeWord word={word} lang={language.code} languageName={language.name} /> : <></>
}

function YomitanPracticeWord({
  word,
  lang,
  languageName
}: {
  word: string
  lang: string
  languageName: string
}): JSX.Element {
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null)
  const [pending, setPending] = useState(false)
  async function check(): Promise<void> {
    setPending(true)
    try {
      const found = await request<{ text: string; matches: number }>({ command: 'practice', text: word })
      setResult(
        found.matches > 0
          ? { ok: true, text: `${found.text}: ${found.matches} dictionary results found.` }
          : {
              ok: false,
              text: `No definitions found yet. Finish importing and enable ${aDictionaryFor(languageName)} in dictionary settings.`
            }
      )
    } catch (error) {
      setResult({ ok: false, text: String(error) })
    } finally {
      setPending(false)
    }
  }
  return (
    <div className={style.practice}>
      <Button disabled={pending} onClick={() => void check()}>
        {pending ? (
          'Checking…'
        ) : (
          <>
            Test a lookup of <span lang={lang}>{word}</span>
          </>
        )}
      </Button>
      {result && (
        <p className={style.status} role="status">
          <StatusDot tone={result.ok ? 'ok' : 'warn'} />
          {result.text}
        </p>
      )}
    </div>
  )
}
