/**
 * Connecting to a Fushi server: its address, whether it answers, and pairing with the PIN it
 * shows, or the Fushi app's API with its key. The same rows in Settings → Dictionary and in onboarding's dictionary step.
 */
import { Fragment, useEffect, useRef, useState, type JSX } from 'react'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import { Button, Callout, Dialog, DialogContent, Input, isComposing, SettingsRow, Spinner, StatusDot } from '@kit'
import {
  FUSHI_APP_ADDRESS,
  FUSHI_SERVER_GUIDE,
  FUSHI_TONE,
  canPair,
  describeFushi,
  fushiAddress,
  fushiAddressProblem,
  fushiCardProblem,
  fushiState,
  type FushiState,
  type FushiStatus
} from '@ui/fushi'
import { fushiConnectApp, fushiForget, fushiPairConfirm, fushiPairStart, useFushiStatus } from '../bridge/fushi'
import { nativeError } from '../bridge/tauri'
import { describeUrlRestriction } from '../bridge/yomitan'
import './yomitan-api-setup.css'

export function FushiConnection({
  address,
  onSave,
  onState
}: {
  address: string
  onSave: (address: string) => void
  /** Hears each change of state (onboarding's Continue waits for `connected`). */
  onState?: (state: FushiState) => void
}): JSX.Element {
  const [pairing, setPairing] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const { status, refresh } = useFushiStatus(address, !pairing)
  const state = fushiState(address, status)
  useEffect(() => onState?.(state), [state, onState])

  const cardProblem = fushiCardProblem(state, status)

  const attempt = (action: Promise<unknown>): void => {
    setError(null)
    action.then(refresh).catch((caught: unknown) => setError(nativeError(caught).message))
  }
  const connect = (): void => {
    // The app asks for nothing when it has no key set.
    if (status?.kind === 'app' && !status.keyNeeded) attempt(fushiConnectApp(address, ''))
    else {
      setError(null)
      setPairing(true)
    }
  }

  const onDone = (): void => {
    setPairing(false)
    void refresh()
  }

  return (
    <>
      <AddressRow value={address} onSave={onSave} />
      <SettingsRow
        label={
          <span className="yomitan-setup-row-label">
            {state === 'checking' ? <Spinner label="Checking" /> : <StatusDot tone={FUSHI_TONE[state]} />}
            Connection
          </span>
        }
        description={describeFushi(state, status)}
      >
        {state === 'connected' ? (
          <Button size="sm" onClick={() => attempt(fushiForget())}>
            Disconnect
          </Button>
        ) : canPair(state) ? (
          <Button size="sm" variant="primary" onClick={connect}>
            Connect…
          </Button>
        ) : (
          <Button size="sm" disabled={state !== 'unreachable'} onClick={() => void refresh()}>
            Check
          </Button>
        )}
      </SettingsRow>
      {error && (
        <div className="settings-note">
          <Callout tone="danger">{error}</Callout>
        </div>
      )}
      {cardProblem && (
        <div className="settings-note">
          <Callout tone="warn">
            <span className="fushi-address">
              {cardProblem} Or use the Fushi app on this computer: turn on <b>Fushi API server</b> in its settings, then{' '}
              <button type="button" className="k-link" onClick={() => onSave(FUSHI_APP_ADDRESS)}>
                switch to the app
              </button>
              .
            </span>
          </Callout>
        </div>
      )}
      <Dialog open={pairing} onOpenChange={setPairing}>
        {pairing &&
          status &&
          (status.kind === 'app' ? <KeyDialog {...{ status, onDone }} /> : <PairDialog {...{ status, onDone }} />)}
      </Dialog>
    </>
  )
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
            The computer running Fushi Server. For the Fushi app on this computer, turn on <b>Fushi API server</b> in
            its settings and enter <span className="k-mono">127.0.0.1:19633</span>.{' '}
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

/** The Fushi app's API key, for an app that has one. */
function KeyDialog({ status, onDone }: { status: FushiStatus; onDone: () => void }): JSX.Element {
  const [key, setKey] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const ready = key.trim() !== '' && !busy
  const connect = (): void => {
    if (!ready) return
    setBusy(true)
    setError(null)
    fushiConnectApp(status.address, key)
      .then(onDone)
      .catch((caught: unknown) => {
        setError(nativeError(caught).message)
        setBusy(false)
      })
  }
  return (
    <DialogContent
      title="Connect to the Fushi app"
      description="Enter the Fushi API key from the app’s settings, under Fushi API server."
      footer={
        <Button variant="primary" disabled={!ready} onClick={connect}>
          {busy ? 'Connecting…' : 'Connect'}
        </Button>
      }
    >
      <div className="yomitan-setup-body">
        <Input
          autoFocus
          type="password"
          mono
          aria-label="Fushi API key"
          autoComplete="off"
          value={key}
          disabled={busy}
          aria-invalid={error ? true : undefined}
          onChange={(event) => {
            setKey(event.target.value)
            setError(null)
          }}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !isComposing(event)) connect()
          }}
        />
        {error && <Callout tone="danger">{error}</Callout>}
      </div>
    </DialogContent>
  )
}

/** Opening it asks the server for a PIN; a PIN is good for one try. */
function PairDialog({ status, onDone }: { status: FushiStatus; onDone: () => void }): JSX.Element {
  const [phase, setPhase] = useState<'asking' | 'ready' | 'confirming' | 'failed'>('asking')
  const [pin, setPin] = useState('')
  const [error, setError] = useState<string | null>(null)
  const input = useRef<HTMLInputElement>(null)
  const { address } = status

  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    let live = true
    fushiPairStart(address)
      .then(() => {
        if (!live) return
        setPhase('ready')
        input.current?.focus()
      })
      .catch((caught: unknown) => {
        if (!live) return
        setError(nativeError(caught).message)
        setPhase('failed')
      })
    return () => {
      live = false
    }
  }, [address, attempt])

  const retry = (): void => {
    setPhase('asking')
    setError(null)
    setPin('')
    setAttempt((n) => n + 1)
  }
  const complete = /^\d{6}$/.test(pin)
  const confirm = (): void => {
    if (!complete || phase !== 'ready') return
    setPhase('confirming')
    fushiPairConfirm(pin)
      .then(onDone)
      .catch((caught: unknown) => {
        setError(nativeError(caught).message)
        setPhase('failed')
      })
  }

  return (
    <DialogContent
      title={`Connect to ${status.name ?? 'Fushi'}`}
      description="Your Fushi server is showing a six-digit PIN. Enter it here."
      footer={
        phase === 'failed' ? (
          <Button variant="primary" onClick={retry}>
            Get a new PIN
          </Button>
        ) : (
          <Button variant="primary" disabled={!complete || phase !== 'ready'} onClick={confirm}>
            {phase === 'confirming' ? 'Connecting…' : 'Connect'}
          </Button>
        )
      }
    >
      <div className="yomitan-setup-body">
        {error ? (
          <Callout tone="danger">{error}</Callout>
        ) : (
          <Input
            ref={input}
            mono
            aria-label="PIN"
            inputMode="numeric"
            autoComplete="off"
            placeholder="123456"
            value={pin}
            disabled={phase !== 'ready'}
            onChange={(event) => setPin(event.target.value.replace(/\D/g, '').slice(0, 6))}
            onKeyDown={(event) => {
              if (event.key === 'Enter') confirm()
            }}
          />
        )}
        <p className="yomitan-setup-aside">
          Look in the terminal running Fushi Server, on its web page, or in the Fushi app on that computer.
        </p>
        {status.fingerprint && (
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
