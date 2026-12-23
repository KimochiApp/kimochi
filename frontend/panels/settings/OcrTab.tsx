/**
 * Settings → OCR: the engine chooser (`EngineChooser`: the engines, what each is good for, its
 * model or server), then Auto OCR (the main window's switch, with change detection's tuning
 * behind an Advanced options disclosure). The overlay's settings are on Settings → Overlay
 * (OverlayTab.tsx).
 */
import { useId, useState, type ReactNode } from 'react'
import { ChevronDown } from 'lucide-react'
import { IconButton, Select, SettingsPage, SettingsRow, SettingsSection, SettingsSubgroup, Switch, cn } from '@kit'
import { DEFAULT_AUTO_OCR_SETTINGS } from '../../../ui/autoscan'
import {
  resolveWatcher,
  watcherChoiceApplies,
  watcherOffered,
  WATCHER_ENGINES,
  type Watcher,
  type WatcherChoice
} from '../../../ui/watcher'
import { OCR_MODES, ocrModeInfo, type OcrMode } from '../../bridge/settings'
import { useCapabilities } from '../../bridge/capabilities'
import type { AutoOCRSettings } from '../../vendor/shared-types'
import { useSetting } from '../../bridge/useSetting'
import { useLanguage } from '../../bridge/useLanguage'
import { useViewState } from '../../bridge/state'
import { triggerAction } from '../../bridge/tauri'
import { EngineChooser } from './EngineChooser'
import './ocr-tab.css'

const SETTLE_OPTIONS = [
  { value: '2', label: '2 readings', detail: 'Default' },
  { value: '3', label: '3 readings' },
  { value: '4', label: '4 readings' }
]

const MAX_WAIT_OPTIONS = [
  { value: '2000', label: '2 seconds' },
  { value: '4000', label: '4 seconds', detail: 'Default' },
  { value: '8000', label: '8 seconds' }
]

const MIN_SPACING_OPTIONS = [
  { value: '0', label: 'No limit' },
  { value: '800', label: '0.8 seconds' },
  { value: '1200', label: '1.2 seconds' },
  { value: '3000', label: '3 seconds' }
]

const POLL_OPTIONS = [
  { value: '250', label: '250 ms' },
  { value: '500', label: '500 ms', detail: 'Default' },
  { value: '1000', label: '1 second' },
  { value: '2000', label: '2 seconds' },
  { value: '3000', label: '3 seconds' },
  { value: '5000', label: '5 seconds' }
]

/** What a watcher is called in Settings. */
function watcherName(watcher: Watcher): string {
  return watcher.kind === 'image' ? 'image comparison' : ocrModeInfo(watcher.engine).name
}

/** The Auto OCR row's description: what watches, and what reads. */
function autoOcrDescription(ocrMode: OcrMode, watcher: Watcher): string {
  const reader = OCR_MODES[ocrMode]?.name ?? 'the selected engine'
  if (watcher.kind === 'text' && watcher.because === 'selected') {
    return `${reader} watches for new text and reads it.`
  }
  if (watcher.kind === 'image') {
    return `${reader} reads the screen whenever the picture changes. Download PaddleOCR above to watch for text instead.`
  }
  return `${watcherName(watcher)} watches for new text, then ${reader} reads it.`
}

export function OcrTab(): ReactNode {
  const [autoOCRSettings, setAutoOCRSettings] = useSetting<AutoOCRSettings>(
    'autoOCRSettings',
    DEFAULT_AUTO_OCR_SETTINGS
  )
  const [ocrMode] = useSetting<OcrMode>('ocrMode', 'googlelens')
  const engines = useCapabilities().ocrEngines
  const watcherChoice: WatcherChoice = autoOCRSettings.watcher ?? 'auto'
  // Watchers that cannot read the language being learned are passed over (ui/watcher.ts).
  const [language] = useLanguage()
  const watcher = resolveWatcher(ocrMode, engines, watcherChoice, language.code)
  const best = resolveWatcher(ocrMode, engines, 'auto', language.code)
  const watcherOptions = [
    { value: 'auto', label: 'Automatic', detail: watcherName(best) },
    ...WATCHER_ENGINES.filter((engine) => watcherOffered(engines, engine, language.code)).map((engine) => ({
      value: engine,
      label: ocrModeInfo(engine).name
    })),
    { value: 'image', label: 'Image comparison', detail: 'Any change of picture' }
  ]
  // Auto OCR is the overlay's live flag, the same one the main window's Auto OCR row flips.
  const autoOcrEnabled = Boolean(useViewState().state.autoOcrEnabled)
  const [advancedOpen, setAdvancedOpen] = useState(false)
  const advancedPanel = useId()

  const updateAutoOCR = (patch: Partial<AutoOCRSettings>): void =>
    void setAutoOCRSettings({ ...autoOCRSettings, ...patch })

  return (
    <SettingsPage title="OCR" description="Which engine reads the screen, and when.">
      <SettingsSection title="Engine" grouped={false}>
        <EngineChooser />
      </SettingsSection>

      <SettingsSection title="Auto OCR">
        <SettingsRow label="Auto OCR" controlId="ocr-auto" description={autoOcrDescription(ocrMode, watcher)}>
          <Switch
            id="ocr-auto"
            checked={autoOcrEnabled}
            onCheckedChange={(checked) => {
              if (checked !== autoOcrEnabled) void triggerAction('toggleAutoOcr').catch(() => undefined)
            }}
          />
        </SettingsRow>
        <SettingsRow label="Advanced options" controlId="ocr-auto-advanced">
          <IconButton
            id="ocr-auto-advanced"
            label={advancedOpen ? 'Hide advanced options' : 'Advanced options'}
            size="sm"
            className={cn('ocr-disclosure', advancedOpen && 'ocr-disclosure-open')}
            aria-expanded={advancedOpen}
            aria-controls={advancedPanel}
            onClick={() => setAdvancedOpen(!advancedOpen)}
          >
            <ChevronDown />
          </IconButton>
        </SettingsRow>
        {advancedOpen && (
          <SettingsSubgroup>
            <div id={advancedPanel}>
              {watcherChoiceApplies(ocrMode, engines, language.code) && (
                <SettingsRow label="Watch the screen with" description="Notices new text to read.">
                  <Select
                    aria-label="Watch the screen with"
                    value={watcherOptions.some((o) => o.value === watcherChoice) ? watcherChoice : 'auto'}
                    onValueChange={(value) => updateAutoOCR({ watcher: value as WatcherChoice })}
                    options={watcherOptions}
                  />
                </SettingsRow>
              )}
              <SettingsRow
                label="Adaptive polling"
                controlId="ocr-adaptive"
                description="Checks more often while text is moving."
              >
                <Switch
                  id="ocr-adaptive"
                  checked={autoOCRSettings.adaptivePollingEnabled}
                  onCheckedChange={(checked) => updateAutoOCR({ adaptivePollingEnabled: checked })}
                />
              </SettingsRow>
              <SettingsRow label="Settle after" description="Identical readings in a row before text is read.">
                <Select
                  aria-label="Settle after"
                  value={autoOCRSettings.stableObservations.toString()}
                  onValueChange={(value) => updateAutoOCR({ stableObservations: parseInt(value, 10) })}
                  options={SETTLE_OPTIONS}
                />
              </SettingsRow>
              <SettingsRow label="Give up waiting after" description="Then reads text that is still animating.">
                <Select
                  aria-label="Give up waiting after"
                  value={autoOCRSettings.maxCandidateAgeMs.toString()}
                  onValueChange={(value) => updateAutoOCR({ maxCandidateAgeMs: parseInt(value, 10) })}
                  options={MAX_WAIT_OPTIONS}
                />
              </SettingsRow>
              <SettingsRow
                label="Minimum time between requests"
                description="For online engines. Only the latest line is kept."
              >
                <Select
                  aria-label="Minimum time between requests"
                  value={autoOCRSettings.minRequestSpacingMs.toString()}
                  onValueChange={(value) => updateAutoOCR({ minRequestSpacingMs: parseInt(value, 10) })}
                  options={MIN_SPACING_OPTIONS}
                />
              </SettingsRow>
              <SettingsRow label="Base poll interval" description="How often to check for screen changes.">
                <Select
                  aria-label="Base poll interval"
                  value={autoOCRSettings.pollInterval.toString()}
                  onValueChange={(value) => updateAutoOCR({ pollInterval: parseInt(value, 10) })}
                  options={POLL_OPTIONS}
                />
              </SettingsRow>
            </div>
          </SettingsSubgroup>
        )}
      </SettingsSection>
    </SettingsPage>
  )
}
