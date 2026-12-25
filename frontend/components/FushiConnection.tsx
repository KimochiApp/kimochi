/**
 * Connecting to a Fushi server: its address, whether it answers, and pairing with the PIN it
 * shows. The same rows in Settings → Dictionary and in onboarding's dictionary step.
 */
import { Fragment, useEffect, useRef, useState, type JSX } from 'react'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import { Button, Callout, Dialog, DialogContent, Input, isComposing, SettingsRow, Spinner, StatusDot } from '@kit'
import {
  FUSHI_SERVER_GUIDE,
  FUSHI_TONE,
  canPair,
  describeFushi,
  fushiAddress,
  fushiAddressProblem,
  fushiState,
  type FushiState,
  type FushiStatus
} from '@ui/fushi'
import { fushiForget, fushiPairConfirm, fushiPairStart, useFushiStatus } from '../bridge/fushi'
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

  const disconnect = (): void => {
    setError(null)
    fushiForget()
      .then(refresh)
      .catch((caught: unknown) => setError(nativeError(caught).message))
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
          <Button size="sm" onClick={disconnect}>
            Disconnect
          </Button>
        ) : canPair(state) ? (
          <Button size="sm" variant="primary" onClick={() => setPairing(true)}>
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
      <Dialog open={pairing} onOpenChange={setPairing}>
        {pairing && status && (
          <PairDialog
            status={status}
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
            The computer running Fushi Server, or a Fushi app that’s sharing its library.{' '}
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
