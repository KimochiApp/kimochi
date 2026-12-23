/**
 * Settings → Overlay: what Kimochi draws over your source and how it behaves (overlay mode,
 * grouping, the furigana and language filters, click-through, hiding it from recordings), how it
 * looks (`OverlayLook`, and the dictionary pop-up's opacity, `DictionaryOpacityRow`), the Text Hooker's card as it looks over
 * a game, set in Settings → Text Hooker (`TextHookerCardSection`, Windows and Linux), the radial menu
 * (`RadialMenuSection`, as in Shortcuts & Controls), and Game Mode, how Read along shows the dictionary
 * (`GameModeSection`), and Read along's control bar (`ReadAlongBarSection`). Choosing the OCR engine and Auto OCR are on Settings → OCR.
 */
import type { ReactNode } from 'react'
import { SettingsPage, SettingsRow, SettingsSection, Switch } from '@kit'
import { isGamingMode, useCapabilities } from '../../bridge/capabilities'
import type { TextOverlayGroupingSettings } from '../../vendor/shared-types'
import { useSetting } from '../../bridge/useSetting'
import { clickThroughLocked } from '@ui/settings'
import { JapaneseFilterRow } from './JapaneseFilterRow'
import { OverlayLook } from './OverlayLook'
import { SmallTextFilter } from './SmallTextFilter'
import { GameModeSection } from './GameModeSection'
import { ReadAlongBarSection } from './ReadAlongBarSection'
import { TextHookerCardSection } from './TextHookerCardSection'
import { GamePauseRow } from './GamePauseRow'
import { GameCursorRow } from './GameCursorRow'
import { PopupFocusRow } from './PopupFocusRow'
import { DictionaryOpacityRow } from './DictionaryOpacityRow'
import { RadialMenuSection } from './RadialMenuSection'
import { HoverLookupRow } from './HoverLookupRow'

export function OverlayTab(): ReactNode {
  const [liveOverlayEnabled, setLiveOverlayEnabled] = useSetting<boolean>('liveOverlayEnabled', false)
  // Gaming Mode always draws the overlay (ui/overlay.js `overlayTextOn`): nothing to switch.
  const gaming = isGamingMode(useCapabilities())
  const [excludeFromCapture, setExcludeFromCapture] = useSetting<boolean>('excludeOverlayFromCapture', true)
  const [clickThrough, setClickThrough] = useSetting<boolean>('overlayClickThrough', true)
  // Text drawn Transparent always lets clicks through (ui/settings.ts `clickThroughLocked`).
  const [overlayStyle] = useSetting<unknown>('overlayStyle', null)
  const locked = clickThroughLocked(overlayStyle, 'words')
  const cardLocked = clickThroughLocked(overlayStyle, 'card')
  const [matchOutline, setMatchOutline] = useSetting<boolean>('overlayMatchOutline', true)
  const [notebookUnderlines, setNotebookUnderlines] = useSetting<boolean>('overlayNotebookUnderlines', true)
  const [textOverlayGrouping, setTextOverlayGrouping] = useSetting<TextOverlayGroupingSettings>('textOverlayGrouping', {
    enabled: false,
    proximityThreshold: 50,
    filterSmallText: true,
    filterSmallTextThreshold: 0.75
  })
  const filterSmallText = textOverlayGrouping.filterSmallText ?? true

  return (
    <SettingsPage title="Overlay" description="What Kimochi draws over your source.">
      <SettingsSection title="Overlay">
        {!gaming && (
          <SettingsRow
            label="Overlay enabled"
            controlId="ocr-live-overlay"
            description="Look up words right on your source."
          >
            <Switch
              id="ocr-live-overlay"
              checked={liveOverlayEnabled}
              onCheckedChange={(checked) => void setLiveOverlayEnabled(checked)}
            />
          </SettingsRow>
        )}
        <SettingsRow label="Group text into regions" controlId="ocr-grouping" description="One box for nearby lines.">
          <Switch
            id="ocr-grouping"
            checked={textOverlayGrouping.enabled}
            onCheckedChange={(enabled) => void setTextOverlayGrouping({ ...textOverlayGrouping, enabled })}
          />
        </SettingsRow>
        <HoverLookupRow />
        <SmallTextFilter
          enabled={filterSmallText}
          threshold={textOverlayGrouping.filterSmallTextThreshold ?? 0.75}
          onEnabledChange={(checked) =>
            void setTextOverlayGrouping({ ...textOverlayGrouping, filterSmallText: checked })
          }
          onThresholdChange={(value) =>
            void setTextOverlayGrouping({ ...textOverlayGrouping, filterSmallTextThreshold: value })
          }
        />
        <SettingsRow
          label="Click through text to the game"
          controlId="ocr-click-through"
          disabled={locked}
          description={
            locked
              ? 'Always on while Hover card appearance is Transparent. Hold Shift to look words up.'
              : (clickThrough
                  ? 'Hold Shift to look words up or click them.'
                  : 'Scanned text takes your clicks. Hold Shift to look words up.') +
                (cardLocked ? ' The Text Hooker’s card lets clicks through while Transparent.' : '')
          }
        >
          <Switch
            id="ocr-click-through"
            checked={clickThrough || locked}
            disabled={locked}
            onCheckedChange={(checked) => void setClickThrough(checked)}
          />
        </SettingsRow>
        <SettingsRow
          label="Exclude overlay from screen recording"
          controlId="ocr-exclude-capture"
          description="So Kimochi doesn't read its own text."
        >
          <Switch
            id="ocr-exclude-capture"
            checked={excludeFromCapture}
            onCheckedChange={(checked) => void setExcludeFromCapture(checked)}
          />
        </SettingsRow>
        <GamePauseRow />
        <GameCursorRow />
        <PopupFocusRow />
        <JapaneseFilterRow />
      </SettingsSection>

      <SettingsSection title="Overlay appearance">
        <OverlayLook />
        <SettingsRow
          label="Underline Notebook entries"
          controlId="ocr-notebook-underlines"
          description="Shows a line under Notebook entries in the overlay."
        >
          <Switch
            id="ocr-notebook-underlines"
            checked={notebookUnderlines !== false}
            onCheckedChange={(checked) => void setNotebookUnderlines(checked)}
          />
        </SettingsRow>
        {(locked || cardLocked) && (
          <SettingsRow
            label="Outline the word being looked up"
            controlId="ocr-match-outline"
            description="Only for Transparent."
          >
            <Switch
              id="ocr-match-outline"
              checked={matchOutline !== false}
              onCheckedChange={(checked) => void setMatchOutline(checked)}
            />
          </SettingsRow>
        )}
        <DictionaryOpacityRow />
      </SettingsSection>

      <TextHookerCardSection />

      <RadialMenuSection withShortcut />

      <GameModeSection />

      <ReadAlongBarSection />
    </SettingsPage>
  )
}
