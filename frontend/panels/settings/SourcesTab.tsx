/**
 * Settings → Sources: where the Log's lines come from, how sessions follow the source, and where
 * OCR scans are also sent. The same input choice is the main window's source menu.
 */
import { useEffect, useState, type ReactNode } from 'react'
import { Camera, Check, Clipboard, ExternalLink, Globe, Radio } from 'lucide-react'
import * as ToggleGroup from '@radix-ui/react-toggle-group'
import { Button, Input, Select, SettingsPage, SettingsRow, SettingsSection, StatusDot, Switch } from '@kit'
import { updateSettings } from '@texthooker/lib/settings'
import type { Settings } from '@texthooker/lib/types'
import { accessibilityStatus, openScreenCapturePreferences, requestAccessibility } from '../../bridge/tauri'
import { useCapabilities } from '../../bridge/capabilities'
import { useHasScreenRecordingPermission } from '../../welcome/useHasScreenRecordingPermission'
import { WithReaderSettings } from './ReaderSettingsProvider'
import { OutputSections } from './OutputSections'
import { showSettingsTab } from './showSettingsTab'
import { openTextHookerSettings } from '../../main/hookGames'

type InputSource = Settings['inputSource']
/**
 * The texthooker's inputs. A window or screen is read with OCR, from inside a game (`hook`), or
 * with Clipboard or WebSocket over it, as the Text select under its card in the sidebar says;
 * Clipboard and WebSocket here are Text only, with no window. Quick Shot is not a source: it has
 * its own button and shortcut, whatever the source.
 */
type Mode = Exclude<InputSource, 'hook'>

/** The choice this page shows for the Log's input. */
function modeOf(settings: Settings): Mode {
  if (settings.inputSource === 'hook') return 'ocr'
  if ((settings.inputSource === 'clipboard' || settings.inputSource === 'websocket') && settings.textOnly === false)
    return 'ocr'
  return settings.inputSource
}

const INPUT_SOURCES = [
  {
    value: 'ocr',
    label: 'Window or screen',
    icon: <Camera />,
    detail:
      'Reads the window or screen chosen in the source menu: with OCR, from inside a game with Hook, or with Clipboard or WebSocket over it.'
  },
  {
    value: 'clipboard',
    label: 'Clipboard (text only)',
    icon: <Clipboard />,
    detail: 'Picks up text copied to the clipboard, e.g. by a text hooker. No window.'
  },
  {
    value: 'websocket',
    label: 'WebSocket (text only)',
    icon: <Radio />,
    detail: 'Receives plain-text messages from a text source on your network. No window.'
  },
  {
    value: 'browser',
    label: 'Browser',
    icon: <Globe />,
    detail: 'Reads an area, the visible tab or a picture you pick with the Kimochi browser extension.'
  }
] as const satisfies readonly {
  value: Mode
  label: string
  icon: ReactNode
  detail: string
}[]

const CLIPBOARD_POLL = [
  { value: '100', label: '100 ms' },
  { value: '200', label: '200 ms' },
  { value: '500', label: '500 ms' },
  { value: '1000', label: '1 s' }
]

/** A permission's state: Allowed, or a way to allow it. */
function PermissionStatus({ granted, onAllow }: { granted: boolean; onAllow: () => void }): ReactNode {
  return granted ? (
    <span className="settings-status">
      <StatusDot tone="ok" />
      Allowed
    </span>
  ) : (
    <Button size="sm" variant="secondary" onClick={onAllow}>
      Allow
      <ExternalLink />
    </Button>
  )
}

/**
 * The macOS permissions onboarding asks for (Screen Recording, Accessibility), in case one was
 * skipped or later turned off. Nothing on platforms without them: `accessibility_status` is null
 * there.
 */
function MacPermissionsSection(): ReactNode {
  const [accessibility, setAccessibility] = useState<boolean | null>(null)
  const { authorization, restartAfterGrant } = useCapabilities().capture
  const screenRecording = useHasScreenRecordingPermission(accessibility !== null)
  useEffect(() => {
    let alive = true
    const check = (): void => {
      void accessibilityStatus()
        .then((next) => alive && setAccessibility(next))
        .catch(() => undefined)
    }
    check()
    // Granted in System Settings while this page is open: follow it.
    const timer = setInterval(check, 2000)
    return () => {
      alive = false
      clearInterval(timer)
    }
  }, [])
  if (accessibility === null) return null
  const recordingGranted = screenRecording || authorization === 'granted'
  return (
    <SettingsSection title="macOS permissions">
      <SettingsRow
        label="Screen Recording"
        description={
          !recordingGranted && restartAfterGrant
            ? 'Lets Kimochi read the window or screen you choose. Restart Kimochi after allowing.'
            : 'Lets Kimochi read the window or screen you choose.'
        }
      >
        <PermissionStatus
          granted={recordingGranted}
          onAllow={() => void openScreenCapturePreferences().catch(() => undefined)}
        />
      </SettingsRow>
      <SettingsRow label="Accessibility" description="Lets Kimochi bring your source's window to the front.">
        <PermissionStatus granted={accessibility} onAllow={() => void requestAccessibility().catch(() => undefined)} />
      </SettingsRow>
    </SettingsSection>
  )
}

export function SourcesTab(): ReactNode {
  // Text hooking reads Windows games: on Windows, and on Linux through Proton or Wine.
  const os = useCapabilities().os
  const hookable = os === 'windows' || os === 'linux' || os === 'macos'
  const choose = (next: Mode, settings: Settings): void => {
    // A window already read with Hook, Clipboard or WebSocket keeps that.
    if (next === 'ocr' && modeOf(settings) === 'ocr') return
    void updateSettings({
      inputSource: next,
      ...(next === 'clipboard' || next === 'websocket' ? { textOnly: true } : {})
    })
  }
  return (
    <SettingsPage title="Sources" description="Choose where Kimochi gets its text.">
      <WithReaderSettings>
        {(settings) => {
          const mode = modeOf(settings)
          return (
            <div className="texthooker">
              <SettingsSection title="Input">
                <ToggleGroup.Root
                  type="single"
                  value={mode}
                  onValueChange={(value) => value && choose(value as Mode, settings)}
                  className="input-source-list"
                  aria-label="Input"
                >
                  {INPUT_SOURCES.map((option) => (
                    <ToggleGroup.Item key={option.value} value={option.value} className="input-source-row">
                      <span className="input-source-icon" aria-hidden>
                        {option.icon}
                      </span>
                      <span className="input-source-text">
                        <span className="input-source-label">{option.label}</span>
                        <span className="input-source-detail">{option.detail}</span>
                      </span>
                      {mode === option.value ? <Check className="input-source-check" aria-hidden /> : null}
                    </ToggleGroup.Item>
                  ))}
                </ToggleGroup.Root>
                {settings.inputSource === 'clipboard' ? (
                  <SettingsRow label="Poll interval" description="How often the clipboard is checked.">
                    <Select
                      aria-label="Poll interval"
                      value={String(settings.clipboardPollMs)}
                      onValueChange={(v) => void updateSettings({ clipboardPollMs: Number(v) })}
                      options={CLIPBOARD_POLL}
                    />
                  </SettingsRow>
                ) : null}
                {mode === 'ocr' && hookable ? (
                  <SettingsRow
                    label="Text hooking"
                    description="Turn it on for a game under its card in the sidebar. Here: the defaults for every game, and each game's own settings."
                  >
                    <Button size="sm" onClick={() => void openTextHookerSettings()}>
                      Open
                    </Button>
                  </SettingsRow>
                ) : null}
                {settings.inputSource === 'browser' ? (
                  <SettingsRow label="Browser extension" description="Install it and check its connection.">
                    <Button size="sm" onClick={() => showSettingsTab('browser')}>
                      Open
                    </Button>
                  </SettingsRow>
                ) : null}
                {settings.inputSource === 'websocket' ? (
                  <SettingsRow
                    label="WebSocket URL"
                    controlId="sources-ws-url"
                    description="Used by WebSocket, text only or over a window."
                  >
                    <Input
                      id="sources-ws-url"
                      type="url"
                      mono
                      className="settings-field"
                      value={settings.websocketUrl}
                      onChange={(event) => void updateSettings({ websocketUrl: event.target.value })}
                      placeholder="ws://localhost:6677"
                    />
                  </SettingsRow>
                ) : null}
              </SettingsSection>

              <SettingsSection title="Sessions">
                <SettingsRow
                  label="Auto switch sessions by window name"
                  controlId="sources-auto-match"
                  description="Loads the session that matches the source window's name."
                >
                  <Switch
                    id="sources-auto-match"
                    checked={settings.autoMatchSource}
                    onCheckedChange={(value) => void updateSettings({ autoMatchSource: value })}
                  />
                </SettingsRow>
              </SettingsSection>
            </div>
          )
        }}
      </WithReaderSettings>
      <MacPermissionsSection />
      <OutputSections />
    </SettingsPage>
  )
}
