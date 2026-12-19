/** Settings → General: appearance and interface size for every Kimochi window, sound effects, the Steam library and the welcome guide. Updates are on About. */
import { SteamLibrarySection } from './SteamLibrarySection'
import type { ReactNode } from 'react'
import { Monitor, Moon, Sun } from 'lucide-react'
import { Button, Segmented, SettingsPage, SettingsRow, SettingsSection, SettingsSubgroup, Slider, Switch } from '@kit'
import { updateSettings } from '@texthooker/lib/settings'
import { useController } from '../useController'
import { useReaderSettings } from './readerSettings'
import { NumberField } from './fields'
import { panel } from '../../bridge/tauri'
import { useSetting } from '../../bridge/useSetting'
import { useCapabilities } from '../../bridge/capabilities'
import { INTERFACE_SCALES, type Appearance, type InterfaceScale } from '@ui/settings'
import { playAudio, recordingAudio, setSoundVolume, volumeOf } from '@ui/sounds'

const APPEARANCES = [
  { value: 'system', label: 'System', icon: <Monitor /> },
  { value: 'light', label: 'Light', icon: <Sun /> },
  { value: 'dark', label: 'Dark', icon: <Moon /> }
] as const

const SCALES = (Object.keys(INTERFACE_SCALES) as InterfaceScale[]).map((value) => ({
  value,
  label: INTERFACE_SCALES[value].label.replace('Extra large', 'XL')
}))

export function GeneralTab(): ReactNode {
  const [appearance, setAppearance] = useSetting<Appearance>('appearance', 'system')
  const [scale, setScale] = useSetting<InterfaceScale>('interfaceScale', 'medium')
  const [soundEffects, setSoundEffects] = useSetting<boolean>('soundEffects', true)
  const [scanSounds, setScanSounds] = useSetting<boolean>('soundEffectsScans', true)
  const [clickSounds, setClickSounds] = useSetting<boolean>('soundEffectsClicks', true)
  const [soundVolume, saveSoundVolume] = useSetting<number>('soundEffectsVolume', 0.5)
  // Sentence audio records what the computer plays: no sound effect plays meanwhile.
  const [sentenceAudio] = useSetting<unknown>('sentenceAudio', null)
  const recording = recordingAudio(sentenceAudio)
  const volume = Math.round(volumeOf(soundVolume) * 100)
  const [pinOverFullscreen, setPinOverFullscreen] = useSetting<boolean>('pinOverFullscreen', true)
  const [autoMini, setAutoMini] = useSetting<boolean>('autoMiniMode', false)
  const [hintsDismissed, setHintsDismissed] = useSetting<boolean>('overlayHintsDismissed', false)
  const { props: controller } = useController()
  const { capture } = useCapabilities()
  // Screen recording is a step only where it is granted in the system's settings.
  const grantsCapture = capture.authorization === 'granted' || capture.authorization === 'denied'

  return (
    <SettingsPage title="General" description="How Kimochi looks.">
      <SettingsSection title="Appearance">
        <SettingsRow
          label="Theme"
          description={appearance === 'system' ? 'Follows your system setting.' : `Always ${appearance}.`}
        >
          <Segmented
            aria-label="Theme"
            value={appearance}
            onValueChange={(value) => void setAppearance(value)}
            options={APPEARANCES}
          />
        </SettingsRow>
        <SettingsRow label="Interface size" description="Scales text, spacing and controls in every window.">
          <Segmented
            aria-label="Interface size"
            value={scale}
            onValueChange={(value) => void setScale(value)}
            options={SCALES}
          />
        </SettingsRow>
        <LogTextSizeRow />
      </SettingsSection>
      <SettingsSection title="Full-screen games">
        <SettingsRow
          label="Pin over full-screen games"
          controlId="general-pin-fullscreen"
          description="Keep Kimochi on top when the captured app goes full screen."
        >
          <Switch
            id="general-pin-fullscreen"
            checked={pinOverFullscreen}
            onCheckedChange={(checked) => void setPinOverFullscreen(checked)}
          />
        </SettingsRow>
        {pinOverFullscreen && (
          <SettingsSubgroup>
            <SettingsRow label="Switch to mini mode when games go full screen" controlId="general-auto-mini">
              <Switch
                id="general-auto-mini"
                checked={autoMini}
                onCheckedChange={(checked) => void setAutoMini(checked)}
              />
            </SettingsRow>
          </SettingsSubgroup>
        )}
      </SettingsSection>
      <SettingsSection title="Sound">
        <SettingsRow
          label="Sound effects"
          controlId="general-sound-effects"
          description={
            recording
              ? 'Off while Sentence Audio records (Settings → Anki), so they stay out of its clips.'
              : 'Turns every sound on or off.'
          }
        >
          <Switch
            id="general-sound-effects"
            checked={soundEffects && !recording}
            disabled={recording}
            onCheckedChange={(checked) => void setSoundEffects(checked)}
          />
        </SettingsRow>
        {soundEffects && !recording && (
          <SettingsSubgroup>
            <SettingsRow
              label="Scan sounds"
              controlId="general-sound-scans"
              description="When a scan starts, adds lines to the Log or fails."
            >
              <Switch
                id="general-sound-scans"
                checked={scanSounds}
                onCheckedChange={(checked) => void setScanSounds(checked)}
              />
            </SettingsRow>
            <SettingsRow
              label="Click sounds"
              controlId="general-sound-clicks"
              description="When you click buttons, switches and menus."
            >
              <Switch
                id="general-sound-clicks"
                checked={clickSounds}
                onCheckedChange={(checked) => void setClickSounds(checked)}
              />
            </SettingsRow>
            <SettingsRow label="Volume">
              <div className="settings-slider">
                <Slider
                  aria-label="Sound effects volume"
                  value={[volume]}
                  min={0}
                  max={100}
                  step={5}
                  onValueChange={(values) => void saveSoundVolume(values[0] / 100)}
                  // Heard at the new level once it is let go (with click sounds on).
                  onValueCommit={(values) => {
                    setSoundVolume(values[0] / 100)
                    if (clickSounds !== false) playAudio('click')
                  }}
                />
                <span className="settings-slider-value k-num">{volume}%</span>
              </div>
            </SettingsRow>
          </SettingsSubgroup>
        )}
      </SettingsSection>
      <SettingsSection title="Diagnostics">
        <SettingsRow
          label="Debug overlay"
          controlId="general-debug"
          description="Marks the scanned text boxes over the source and opens the Diagnostics window."
        >
          <Switch
            id="general-debug"
            checked={controller.showDebugOverlay}
            onCheckedChange={() => controller.onToggleDebugOverlay()}
          />
        </SettingsRow>
      </SettingsSection>
      <SteamLibrarySection />
      <SettingsSection title="Help">
        <SettingsRow
          label="Welcome guide"
          description={
            grantsCapture
              ? 'The first-run walkthrough: capture permission, OCR, dictionaries and reading basics.'
              : 'The first-run walkthrough: OCR, dictionaries and reading basics.'
          }
        >
          <Button size="sm" onClick={() => void panel('welcome', 'show').catch(() => undefined)}>
            Open
          </Button>
        </SettingsRow>
        <SettingsRow
          label="Overlay hints"
          description="The bar under the overlay's text that says how to look words up."
        >
          <Button size="sm" disabled={!hintsDismissed} onClick={() => void setHintsDismissed(false)}>
            {hintsDismissed ? 'Show again' : 'Showing'}
          </Button>
        </SettingsRow>
      </SettingsSection>
    </SettingsPage>
  )
}

/** The Log's text size, the same setting as Settings → Log & Sessions → Reading → Text size. */
function LogTextSizeRow(): ReactNode {
  const { settings } = useReaderSettings()
  if (!settings) return null
  return (
    <SettingsRow label="Log text size" controlId="general-log-font-size" description="In pixels, 12 to 48.">
      <NumberField
        id="general-log-font-size"
        value={settings.fontSizePx}
        min={12}
        max={48}
        step={1}
        fallback={22}
        onCommit={(v) => void updateSettings({ fontSizePx: v })}
      />
    </SettingsRow>
  )
}
