/* oxlint-disable react/set-state-in-effect -- Adapted editor drafts synchronize to session/setting changes and reset when dialogs close. */
import { useEffect, useState } from 'react'
import { Button, Dialog, DialogContent, Input, Select, SettingsRow, Textarea } from '@kit'
import { updateSettings } from '@texthooker/lib/settings'
import { defaultExplainPrompt, explainTemplate, isDefaultExplainPrompt } from '@texthooker/lib/explainPrompt'
import type { ExplainProvider, Settings } from '@texthooker/lib/types'
import { useAccount } from '../../bridge/account'
import { useLanguage } from '../../bridge/useLanguage'

interface Props {
  open: boolean
  onOpenChange: (open: boolean) => void
  settings: Settings
}

/** Claude CLI model aliases. Opus is the default per project preference —
    deliberately not the newer Fable tier, though it stays selectable. */
const CLAUDE_MODELS = [
  { value: 'opus', label: 'Opus (default)' },
  { value: 'sonnet', label: 'Sonnet' },
  { value: 'haiku', label: 'Haiku' },
  { value: 'fable', label: 'Fable' }
]

export function ExplainSettingsModal({ open, onOpenChange, settings }: Props) {
  const { cloud } = useAccount()
  const [language] = useLanguage()
  // A default prompt is shown as the language's template; the user's own as written.
  const shown = explainTemplate(settings.explainPrompt, language.code)
  const fallback = defaultExplainPrompt(language.code)
  const [promptDraft, setPromptDraft] = useState(shown)
  const [codexModelDraft, setCodexModelDraft] = useState(settings.explainCodexModel)

  useEffect(() => {
    if (open) {
      setPromptDraft(shown)
      setCodexModelDraft(settings.explainCodexModel)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open])

  const savePrompt = () => {
    const next = promptDraft.trim() ? promptDraft : fallback
    // A default stays as stored (it follows the language either way).
    if (isDefaultExplainPrompt(next) && isDefaultExplainPrompt(settings.explainPrompt)) return
    if (next !== settings.explainPrompt) {
      void updateSettings({ explainPrompt: next })
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent size="lg" title="Explain settings">
        <div className="explain-settings">
          <div className="k-settings-group">
            <SettingsRow label="Provider">
              <Select
                aria-label="Provider"
                value={settings.explainProvider}
                onValueChange={(v) => void updateSettings({ explainProvider: v as ExplainProvider })}
                // Kimochi cloud needs Kimochi Cloud; still listed while it is the choice.
                options={[
                  { value: 'kimochi', label: 'Kimochi cloud' },
                  { value: 'codex', label: 'Codex CLI' },
                  { value: 'claude', label: 'Claude CLI' }
                ].filter((o) => o.value !== 'kimochi' || cloud || settings.explainProvider === 'kimochi')}
              />
            </SettingsRow>
            {settings.explainProvider === 'kimochi' ? (
              <SettingsRow
                label="Kimochi cloud"
                description={
                  cloud
                    ? 'Uses your Kimochi Cloud monthly explanations.'
                    : 'Needs Kimochi Cloud: see Settings → Account.'
                }
              />
            ) : settings.explainProvider === 'claude' ? (
              <SettingsRow label="Claude model">
                <Select
                  aria-label="Claude model"
                  value={settings.explainClaudeModel}
                  onValueChange={(v) => void updateSettings({ explainClaudeModel: v })}
                  options={CLAUDE_MODELS}
                />
              </SettingsRow>
            ) : (
              <SettingsRow label="Codex model" controlId="explain-codex-model">
                <Input
                  id="explain-codex-model"
                  mono
                  className="settings-field"
                  value={codexModelDraft}
                  onChange={(e) => setCodexModelDraft(e.target.value)}
                  onBlur={() => {
                    const next = codexModelDraft.trim()
                    if (next !== settings.explainCodexModel) {
                      void updateSettings({ explainCodexModel: next })
                    }
                  }}
                  placeholder="(CLI default)"
                />
              </SettingsRow>
            )}
          </div>

          <div className="explain-prompt-head">
            <label className="k-settings-row-label" htmlFor="explain-prompt">
              Prompt
            </label>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => setPromptDraft(fallback)}
              disabled={promptDraft === fallback}
            >
              Reset to default
            </Button>
          </div>
          <Textarea
            id="explain-prompt"
            mono
            className="explain-prompt"
            value={promptDraft}
            onChange={(e) => setPromptDraft(e.target.value)}
            onBlur={savePrompt}
            spellCheck={false}
          />
          {language.code !== 'ja' && !isDefaultExplainPrompt(promptDraft) && (
            <p className="k-description">
              Your prompt is sent as written. Reset to default for one that follows the language you&apos;re learning ({' '}
              {language.name}).
            </p>
          )}
          <p className="k-description">
            <span className="k-mono">{'{{language}}'}</span> is the language you&apos;re learning,{' '}
            <span className="k-mono">{'{{context}}'}</span> the previous lines and{' '}
            <span className="k-mono">{'{{sentence}}'}</span> the line. Regenerate saved explanations to use an edited
            prompt.
          </p>
        </div>
      </DialogContent>
    </Dialog>
  )
}
