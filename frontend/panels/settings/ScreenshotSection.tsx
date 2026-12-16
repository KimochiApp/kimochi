/**
 * Settings → Anki → Card enhancement → Screenshot: new cards get the screenshot of the scan their
 * sentence was read in (`cardScreenshot`; src-tauri/src/screenshots.rs). The whole source, or its
 * Anki crop area when the source has one (set from the source's Crop area menu in the main
 * window), without the black bars around a game that doesn't fill it (`cropBars`), at the size and
 * compression of `quality`. The Picture field is found in Anki when it is turned on.
 */
import { useEffect, useState, type ReactNode } from 'react'
import { Info } from 'lucide-react'
import { Callout, SettingsRow, SettingsSection, StepSlider, Switch, type StepOption } from '@kit'
import { SETTINGS_DEFAULTS, type CardScreenshotSettings, type ScreenshotQuality } from '@ui/settings'
import { screenshotStatus } from '@texthooker/lib/screenshots'
import { useSetting } from '../../bridge/useSetting'
import { FieldInput } from './SentenceAudioSection'
import { useFieldDetection } from './fieldDetection'
import { detectPictureField } from './sentenceAudioField'

const DEFAULTS = SETTINGS_DEFAULTS.cardScreenshot

/** The quality scale, with what each step saves (`Quality` in src-tauri/src/screenshots.rs). */
const QUALITIES: readonly (StepOption<ScreenshotQuality> & { description: string })[] = [
  { value: 'low', label: 'Low', description: 'Smallest files, up to 960 pixels wide.' },
  { value: 'standard', label: 'Standard', description: 'Small files, up to 1280 pixels wide.' },
  { value: 'high', label: 'High', description: 'Sharp, up to 1920 pixels wide.' },
  { value: 'higher', label: 'Higher', description: 'Larger files, up to 2560 pixels wide.' },
  {
    value: 'highest',
    label: 'Highest',
    description: 'Largest files, up to 2560 pixels wide, with the least compression.'
  }
]

/** The last card's screenshot, when it failed, checked every few seconds while the section shows. */
function useLastFailure(enabled: boolean): string | null {
  const [failure, setFailure] = useState<string | null>(null)
  useEffect(() => {
    if (!enabled) return
    let live = true
    const check = (): void => {
      screenshotStatus().then(
        (status) => live && setFailure(status.last && !status.last.ok ? status.last.message : null),
        () => {}
      )
    }
    check()
    const timer = window.setInterval(check, 3000)
    return () => {
      live = false
      window.clearInterval(timer)
    }
  }, [enabled])
  return enabled ? failure : null
}

export function ScreenshotSection(): ReactNode {
  const [stored, save] = useSetting<CardScreenshotSettings>('cardScreenshot', DEFAULTS)
  const config = { ...DEFAULTS, ...stored }
  const update = (patch: Partial<CardScreenshotSettings>): void => {
    void save({ ...config, ...patch })
  }
  // A value this build doesn't know is the default, as the native side reads it.
  const step = (value: ScreenshotQuality) => QUALITIES.find((q) => q.value === value)
  const quality = step(config.quality) ?? step(DEFAULTS.quality)!
  const detection = useFieldDetection(config.enabled, detectPictureField)
  const failure = useLastFailure(config.enabled)

  return (
    <SettingsSection>
      <SettingsRow
        label="Enhance with screenshot"
        controlId="card-screenshot-enabled"
        description="Adds a screenshot of your source, taken when the line was scanned, to every new card you make."
      >
        <Switch
          id="card-screenshot-enabled"
          checked={config.enabled}
          onCheckedChange={(enabled) => {
            update({ enabled })
            if (enabled) detection.run()
          }}
        />
      </SettingsRow>
      {config.enabled && (
        <>
          <div className="settings-note">
            <Callout icon={<Info />}>
              <span>
                Cards get your whole source. To send only part of it, open the source&apos;s <strong>Crop area</strong>{' '}
                menu in the main window and choose <strong>Set Anki crop area</strong>.
              </span>
            </Callout>
          </div>
          {failure && (
            <div className="settings-note">
              <Callout tone="warn">The last card got no screenshot: {failure}</Callout>
            </div>
          )}
          <SettingsRow
            label="Picture field"
            controlId="card-screenshot-field"
            description="The field in your note that gets the screenshot."
          >
            <FieldInput
              id="card-screenshot-field"
              value={config.field}
              placeholder={DEFAULTS.field}
              onSave={(field) => update({ field })}
            />
          </SettingsRow>
          {detection.note && (
            <div className="settings-note">
              <Callout tone="warn">{detection.note}</Callout>
            </div>
          )}
          <SettingsRow
            label="Crop black bars"
            controlId="card-screenshot-crop-bars"
            description="Cuts the black bars above, below or beside a game that doesn't fill your screen, such as a 4:3 or 3DS game. Dark scenes are left alone."
          >
            <Switch
              id="card-screenshot-crop-bars"
              checked={config.cropBars}
              onCheckedChange={(cropBars) => update({ cropBars })}
            />
          </SettingsRow>
          <SettingsRow
            label="Screenshot quality"
            description={`${quality.description} Applies from your next scan.`}
            stacked
          >
            <StepSlider
              aria-label="Screenshot quality"
              value={quality.value}
              onValueChange={(value) => update({ quality: value })}
              options={QUALITIES}
            />
          </SettingsRow>
        </>
      )}
    </SettingsSection>
  )
}
