/**
 * Settings → Stats: how reading time is counted (moved here from Log & Sessions; the same
 * settings, read by the Log's footer, the Stats tab and the exports), and the local stats API
 * (src-tauri/src/stats_api.rs): a small server, off by default, that other apps can push reading
 * sessions to and read stats from.
 */
import { useEffect, useState, type ReactNode } from 'react'
import { ExternalLink, KeyRound, Monitor, Wifi, X } from 'lucide-react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import {
  Button,
  Callout,
  ChoiceGroup,
  IconButton,
  Input,
  Select,
  SettingsPage,
  SettingsRow,
  SettingsSection,
  SettingsSubgroup,
  Switch
} from '@kit'
import { updateSettings } from '@texthooker/lib/settings'
import { SETTINGS_DEFAULTS, type StatsApiSettings } from '@ui/settings'
import { useSetting } from '../../bridge/useSetting'
import { WithReaderSettings } from './ReaderSettingsProvider'
import { CopyButton } from './CliTab'
import { generateKey, keyProblem } from './statsApiKey'
import { NumberField } from './fields'

export const STATS_API_DOCS_URL = 'https://docs.kimochiapp.com/reference/stats-api/'

/** When a reading day starts (lib/readingTime.ts `readingDay`). */
const DAY_START_OPTIONS = [0, 1, 2, 3, 4, 5, 6].map((hour) => ({
  value: String(hour),
  label: hour === 0 ? 'Midnight' : `${hour} am`
}))

/** `stats_api_status` and the `stats-api:status` event (stats_api.rs `Status`). */
export interface StatsApiStatus {
  running: boolean
  url: string | null
  /** Where other devices reach it, when it listens on the network. */
  lanUrl: string | null
  lan: boolean
  port: number | null
  keySet: boolean
  error: string | null
}

export function StatsTab(): ReactNode {
  return (
    <SettingsPage title="Stats">
      <WithReaderSettings>
        {(settings) => (
          <div className="texthooker">
            <SettingsSection title="Reading time" footnote="Choose the Log footer's stats in the Log's ⋯ menu.">
              <SettingsRow
                label="Max time per line"
                controlId="log-afk"
                description="Longer pauses count only up to this."
              >
                <NumberField
                  id="log-afk"
                  value={settings.afkThresholdSec}
                  min={10}
                  max={600}
                  step={5}
                  fallback={300}
                  onCommit={(v) => void updateSettings({ afkThresholdSec: v })}
                />
              </SettingsRow>
              <SettingsRow
                label="Ignore skipped lines"
                controlId="log-skip-fast"
                description="Lines under a second apart don't count."
              >
                <Switch
                  id="log-skip-fast"
                  checked={settings.skipFastLines}
                  onCheckedChange={(v) => void updateSettings({ skipFastLines: v })}
                />
              </SettingsRow>
              <SettingsRow label="Day starts at" description="Earlier reading counts toward the day before.">
                <Select
                  aria-label="Day starts at"
                  value={String(settings.dayStartHour)}
                  onValueChange={(hour) => void updateSettings({ dayStartHour: Number(hour) })}
                  options={DAY_START_OPTIONS}
                />
              </SettingsRow>
            </SettingsSection>
          </div>
        )}
      </WithReaderSettings>
      <LocalApiSection />
    </SettingsPage>
  )
}

function useStatsApiStatus(): StatsApiStatus | null {
  const [status, setStatus] = useState<StatsApiStatus | null>(null)
  useEffect(() => {
    let alive = true
    invoke<StatsApiStatus>('stats_api_status').then(
      (next) => alive && setStatus(next),
      () => undefined
    )
    const stop = listen<StatsApiStatus>('stats-api:status', (event) => alive && setStatus(event.payload))
    return () => {
      alive = false
      void stop.then((unlisten) => unlisten())
    }
  }, [])
  return status
}

function LocalApiSection(): ReactNode {
  const [stored, save] = useSetting<StatsApiSettings>('statsApi', SETTINGS_DEFAULTS.statsApi)
  const api = { ...SETTINGS_DEFAULTS.statsApi, ...stored }
  const status = useStatsApiStatus()
  const [keyDraft, setKeyDraft] = useState(api.apiKey)
  const [keyError, setKeyError] = useState<string | null>(null)
  const [seenKey, setSeenKey] = useState(api.apiKey)
  // The stored key changed elsewhere (another window, the command line): show it.
  if (seenKey !== api.apiKey) {
    setSeenKey(api.apiKey)
    setKeyDraft(api.apiKey)
    setKeyError(null)
  }
  const update = (patch: Partial<StatsApiSettings>): void => void save({ ...api, ...patch })
  const saveKey = (raw: string): void => {
    const key = raw.trim()
    const problem = keyProblem(key)
    setKeyError(problem)
    if (!problem && key !== api.apiKey) update({ apiKey: key })
  }
  const address = status?.lan ? status.lanUrl : status?.url
  const noKeyOnLan = api.lan && !api.apiKey

  return (
    <SettingsSection title="Local API" description="For apps that add reading sessions or show your stats.">
      <SettingsRow
        label="Let other apps send and read stats"
        controlId="stats-api-enabled"
        description="Runs a small server on this computer."
      >
        <Switch id="stats-api-enabled" checked={api.enabled} onCheckedChange={(enabled) => update({ enabled })} />
      </SettingsRow>
      {api.enabled && (
        <SettingsSubgroup>
          {status?.error ? (
            <div className="settings-note">
              <Callout tone="danger">{status.error}</Callout>
            </div>
          ) : status?.running && address ? (
            <SettingsRow label="Address" description="Running.">
              <code className="cli-command">{address}</code>
              <CopyButton text={address} />
            </SettingsRow>
          ) : null}
          <SettingsRow label="Port" controlId="stats-api-port" description="1024 to 65535. Default: 4649.">
            <NumberField
              id="stats-api-port"
              value={api.port}
              min={1024}
              max={65535}
              step={1}
              fallback={4649}
              onCommit={(port) => update({ port })}
            />
          </SettingsRow>
          <SettingsRow label="Who can connect" stacked>
            <ChoiceGroup<'local' | 'lan'>
              className="settings-choice-wide"
              aria-label="Who can connect"
              value={api.lan ? 'lan' : 'local'}
              onValueChange={(choice) => update({ lan: choice === 'lan' })}
              options={[
                {
                  value: 'local',
                  icon: <Monitor />,
                  label: 'This computer only',
                  detail: 'Only apps running here.'
                },
                {
                  value: 'lan',
                  icon: <Wifi />,
                  label: 'Devices on my network',
                  detail: 'Phones, tablets and other computers too.'
                }
              ]}
            />
          </SettingsRow>
          {api.lan && (
            <div className="settings-note">
              <Callout tone={noKeyOnLan ? 'danger' : 'warn'}>
                {noKeyOnLan
                  ? 'Anyone on your network can read and add to your stats. Set a key to stop that.'
                  : 'Devices on your network can connect with the key.'}
              </Callout>
            </div>
          )}
          <SettingsRow
            label="API key"
            controlId="stats-api-key"
            description="Optional. Apps send it as Authorization: Bearer <key>."
          >
            <Input
              id="stats-api-key"
              type="password"
              mono
              autoComplete="off"
              className="settings-field"
              value={keyDraft}
              aria-invalid={keyError ? true : undefined}
              onChange={(e) => {
                setKeyDraft(e.target.value)
                setKeyError(null)
              }}
              onBlur={(e) => saveKey(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') saveKey(e.currentTarget.value)
              }}
              placeholder="None"
            />
            {api.apiKey && <CopyButton text={api.apiKey} />}
            {api.apiKey && (
              <IconButton label="Remove the key" size="sm" onClick={() => update({ apiKey: '' })}>
                <X />
              </IconButton>
            )}
            <Button size="sm" onClick={() => update({ apiKey: generateKey() })}>
              <KeyRound /> {api.apiKey ? 'New key' : 'Generate'}
            </Button>
          </SettingsRow>
          {keyError && (
            <div className="settings-note">
              <Callout tone="danger">{keyError}</Callout>
            </div>
          )}
        </SettingsSubgroup>
      )}
      <SettingsRow label="API reference" description="docs.kimochiapp.com">
        <IconButton
          label="Open the stats API reference"
          size="sm"
          onClick={() => void openUrl(STATS_API_DOCS_URL).catch(() => undefined)}
        >
          <ExternalLink />
        </IconButton>
      </SettingsRow>
    </SettingsSection>
  )
}
