/**
 * Settings → Anki → Card enhancement → Bold the word: the word a card was mined from, bold in its
 * sentence field (`cardBoldWord`; frontend/texthooker/lib/boldWord.ts). Only the occurrence that
 * was looked up, as it appears in the sentence. Kimochi writes the sentence only for cards its own
 * pop-up adds (the Yomitan API); built-in Yomitan and Hachidori fill their notes themselves, so
 * with one of them chosen a note says how their own field template bolds it.
 */
import type { ReactNode } from 'react'
import { Callout, SettingsRow, SettingsSection, Switch } from '@kit'
import { ANKI_ROUTE } from '@ui/anki-connect'
import { SETTINGS_DEFAULTS } from '@ui/settings'
import { DICTIONARY_ENGINES, useDictionaryEngine } from '../../bridge/dictionaryEngine'
import { useSetting } from '../../bridge/useSetting'

export function BoldWordSection(): ReactNode {
  const [stored, save] = useSetting<boolean>('cardBoldWord', SETTINGS_DEFAULTS.cardBoldWord)
  const enabled = stored !== false
  const [engine] = useDictionaryEngine()
  const ownNotes = ANKI_ROUTE[engine] === 'engine' || ANKI_ROUTE[engine] === 'server'
  // Yomitan's field markers, which OwOtan keeps.
  const yomitanTemplates = engine === 'yomitan' || engine === 'owotan'

  return (
    <SettingsSection>
      <SettingsRow label="Bold the word" controlId="card-bold-word" description="In the card's sentence.">
        <Switch id="card-bold-word" checked={enabled} onCheckedChange={(on) => void save(on)} />
      </SettingsRow>
      {enabled && ownNotes && (
        <div className="settings-note">
          <Callout>
            <span>
              Only for cards from the Yomitan API pop-up.{' '}
              {yomitanTemplates ? (
                <>
                  For {DICTIONARY_ENGINES[engine].name}, set the sentence field to{' '}
                  <code>{'{cloze-prefix}<b>{cloze-body}</b>{cloze-suffix}'}</code> in its Anki settings.
                </>
              ) : (
                <>{DICTIONARY_ENGINES[engine].name} fills in its cards itself.</>
              )}
            </span>
          </Callout>
        </div>
      )}
    </SettingsSection>
  )
}
