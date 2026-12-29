/**
 * Connecting to Fushi: the app on this computer or a Fushi Server, whether it answers, and pairing
 * with it. The same rows in Settings → Dictionary and in onboarding's dictionary step.
 */
import { Fragment, useEffect, useRef, useState, type JSX } from 'react'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import {
  Button,
  Callout,
  ChoiceGroup,
  Dialog,
  DialogContent,
  Input,
  isComposing,
  SettingsRow,
  SettingsSection,
  Spinner,
  StatusDot
} from '@kit'
import {
  FUSHI_APP_ADDRESS,
  FUSHI_SERVER_GUIDE,
  FUSHI_SERVER_UNENHANCED,
  FUSHI_TONE,
  canPair,
  describeFushi,
  fushiAddress,
  fushiAddressProblem,
  fushiCardProblem,
  fushiState,
  fushiVia,
  type FushiState,
  type FushiStatus
} from '@ui/fushi'
import { SETTINGS_DEFAULTS, type FushiVia } from '@ui/settings'
import { fushiForget, fushiPairConfirm, fushiPairStart, useFushiStatus } from '../bridge/fushi'
import { nativeError } from '../bridge/tauri'
import { useSetting } from '../bridge/useSetting'
import { describeUrlRestriction } from '../bridge/yomitan'
import './settings-note.css'
import './yomitan-api-setup.css'

interface Chosen {
  fushiUrl?: string
  fushiVia?: FushiVia
}

export function FushiConnection({
  settings,
  onSave,
  onState
}: {
  settings: Chosen
  onSave: (change: Chosen) => void
  /** Hears each change of state (onboarding's Continue waits for `connected`). */
  onState?: (state: FushiState) => void
}): JSX.Element {
  const via = fushiVia(settings)
  const address = via === 'app' ? FUSHI_APP_ADDRESS : (settings.fushiUrl ?? '')
  const [pairing, setPairing] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const { status, refresh } = useFushiStatus(address, !pairing)
  const state = fushiState(address, status)
  useEffect(() => onState?.(state), [state, onState])

  const cardProblem = fushiCardProblem(state, status, via)
  const enhancing = useCardEnhancement()

  const disconnect = (): void => {
    setError(null)
    fushiForget(address)
      .then(refresh)
      .catch((caught: unknown) => setError(nativeError(caught).message))
  }
  const choose = (next: FushiVia): void => {
    setError(null)
    onSave({ fushiVia: next })
  }

  return (
    <>
      <SettingsSection title="Look words up with" grouped={false}>
        <ChoiceGroup<FushiVia>
          aria-label="Which Fushi to use"
          value={via}
          onValueChange={choose}
          options={[
            {
              value: 'app',
              label: 'Fushi app',
              detail: 'On this computer. Simple to set up, but it has to be open while you play.'
            },
            {
              value: 'server',
              label: 'Fushi Server',
              detail: 'Always on, and shared by your devices. Takes more setup, Anki included.'
            }
          ]}
        />
      </SettingsSection>
      <SettingsSection grouped>
        {via === 'server' && enhancing && (
          <div className="settings-note">
            <Callout tone="warn">{FUSHI_SERVER_UNENHANCED}</Callout>
          </div>
        )}
        {via === 'server' && (
          <AddressRow value={settings.fushiUrl ?? ''} onSave={(fushiUrl) => onSave({ fushiUrl, fushiVia: 'server' })} />
        )}
        <SettingsRow
          label={
            <span className="yomitan-setup-row-label">
              {state === 'checking' ? <Spinner label="Checking" /> : <StatusDot tone={FUSHI_TONE[state]} />}
              Connection
            </span>
          }
          description={describeFushi(state, status, via)}
        >
          {state === 'connected' ? (
            <Button size="sm" onClick={disconnect}>
              Disconnect
            </Button>
          ) : canPair(state) ? (
            <Button size="sm" variant="primary" onClick={() => (setError(null), setPairing(true))}>
              Connect…
            </Button>
          ) : (
            <Button size="sm" disabled={state !== 'unreachable'} onClick={() => void refresh()}>
              Check
            </Button>
          )}
        </SettingsRow>
        {(error ?? cardProblem) && (
          <div className="settings-note">
            <Callout tone={error ? 'danger' : 'warn'}>{error ?? cardProblem}</Callout>
          </div>
        )}
      </SettingsSection>
      <Dialog open={pairing} onOpenChange={setPairing}>
        {pairing && status && (
          <PairDialog
            status={status}
            via={via}
            onDone={() => {
              setPairing(false)
              void refresh()
            }}
          />
        )}
      </Dialog>
    </>
  )
}

/** Whether Settings → Anki → Card enhancement adds anything to the cards Fushi makes. */
function useCardEnhancement(): boolean {
  const [audio] = useSetting('sentenceAudio', SETTINGS_DEFAULTS.sentenceAudio)
  const [screenshot] = useSetting('cardScreenshot', SETTINGS_DEFAULTS.cardScreenshot)
  const [tags] = useSetting('cardTags', SETTINGS_DEFAULTS.cardTags)
  return [audio, screenshot, tags].some((part) => part.enabled)
}

/** Saved when the field is left or Enter is pressed, completed to a full address. */
function AddressRow({ value, onSave }: { value: string; onSave: (value: string) => void }): JSX.Element {
  const [draft, setDraft] = useState(value)
  const [error, setError] = useState<string | null>(null)
  // A change saved elsewhere (another window, Sync) replaces the field.
  const [seen, setSeen] = useState(value)
  if (seen !== value) {
    setSeen(value)
    setDraft(value)
    setError(null)
  }
  const save = (typed: string): void => {
    const next = fushiAddress(typed)
    const problem = next ? (fushiAddressProblem(next) ?? describeUrlRestriction(next)) : null
    setError(problem)
    if (problem) return
    setDraft(next)
    if (next !== value) onSave(next)
  }
  return (
    <>
      <SettingsRow
        stacked
        label="Server address"
        controlId="dictionary-fushi-url"
        description={
          <span className="fushi-address">
            The computer running Fushi Server.{' '}
            <button
              type="button"
              className="k-link"
              onClick={() =>
                void openUrl(FUSHI_SERVER_GUIDE).catch((caught: unknown) =>
                  console.error('Open link failed:', nativeError(caught).message)
                )
              }
            >
              How to set up a server
            </button>
          </span>
        }
      >
        <div className="settings-url fushi-url">
          <Input
            id="dictionary-fushi-url"
            mono
            value={draft}
            spellCheck={false}
            autoComplete="off"
            aria-invalid={error ? true : undefined}
            placeholder="192.168.1.5"
            onChange={(event) => {
              setDraft(event.target.value)
              setError(null)
            }}
            onBlur={(event) => save(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && !isComposing(event)) save(event.currentTarget.value)
            }}
          />
        </div>
      </SettingsRow>
      {error && (
        <div className="settings-note">
          <Callout tone="warn">{error}</Callout>
        </div>
      )}
    </>
  )
}

/** Opening it asks Fushi to connect: approved there, or finished here with the PIN it shows, good for one try. */
function PairDialog({ status, via, onDone }: { status: FushiStatus; via: FushiVia; onDone: () => void }): JSX.Element {
  const [phase, setPhase] = useState<'asking' | 'approve' | 'pin' | 'confirming' | 'failed'>('asking')
  const [pin, setPin] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const done = useRef(onDone)
  useEffect(() => {
    done.current = onDone
  })
  const { address } = status

  useEffect(() => {
    let live = true
    const start = async (): Promise<void> => {
      const needsPin = await fushiPairStart(address)
      if (!live) return
      setPhase(needsPin ? 'pin' : 'approve')
      if (needsPin) return
      await fushiPairConfirm('')
      if (live) done.current()
    }
    start().catch((caught: unknown) => {
      if (!live) return
      setError(nativeError(caught).message)
      setPhase('failed')
    })
    return () => {
      live = false
    }
  }, [address, attempt])
  useEffect(() => {
    if (phase === 'pin') input.current?.focus()
  }, [phase])

  const retry = (): void => {
    setPhase('asking')
    setError(null)
    setPin('')
    setAttempt((n) => n + 1)
  }
  const complete = /^\d{6}$/.test(pin)
  const confirm = (): void => {
    if (!complete || phase !== 'pin') return
    setPhase('confirming')
    fushiPairConfirm(pin)
      .then(onDone)
      .catch((caught: unknown) => {
        setError(nativeError(caught).message)
        setPhase('failed')
      })
  }
  const withPin = phase === 'pin' || phase === 'confirming'

  return (
    <DialogContent
      title={via === 'app' ? 'Connect to the Fushi app' : `Connect to ${status.name ?? 'Fushi'}`}
      description={
        withPin ? 'Fushi is showing a six-digit PIN. Enter it here.' : 'Fushi asks whether to let Kimochi in.'
      }
      footer={
        phase === 'failed' ? (
          <Button variant="primary" onClick={retry}>
            Try again
          </Button>
        ) : withPin ? (
          <Button variant="primary" disabled={!complete || phase !== 'pin'} onClick={confirm}>
            {phase === 'confirming' ? 'Connecting…' : 'Connect'}
          </Button>
        ) : undefined
      }
    >
      <div className="yomitan-setup-body">
        {error ? (
          <Callout tone="danger">{error}</Callout>
        ) : withPin ? (
          <Input
            ref={input}
            mono
            aria-label="PIN"
            inputMode="numeric"
            autoComplete="off"
            placeholder="123456"
            value={pin}
            disabled={phase !== 'pin'}
            onChange={(event) => setPin(event.target.value.replace(/\D/g, '').slice(0, 6))}
            onKeyDown={(event) => {
              if (event.key === 'Enter') confirm()
            }}
          />
        ) : (
          <span className="yomitan-setup-row-label" role="status">
            <Spinner label="Waiting" />
            {phase === 'approve' ? 'Choose “Interconnect only” in Fushi to allow it.' : 'Asking Fushi…'}
          </span>
        )}
        {withPin && via === 'server' && (
          <p className="yomitan-setup-aside">Look on the server’s web page, or in the terminal it runs in.</p>
        )}
        {withPin && via === 'server' && status.fingerprint && (
          <p className="yomitan-setup-aside">
            To be sure it’s your server, compare its certificate fingerprint with the one Fushi shows:{' '}
            <span className="k-mono">
              {status.fingerprint.split(':').map((byte, i) => (
                <Fragment key={i}>
                  {i > 0 && (
                    <>
                      :<wbr />
                    </>
                  )}
                  {byte}
                </Fragment>
              ))}
            </span>
          </p>
        )}
      </div>
    </DialogContent>
  )
}
