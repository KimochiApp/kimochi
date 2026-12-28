/**
 * Settings → Text Hooker → Agent scripts: which scripts are in use, whether newer ones are out,
 * Check for updates and Update, as Settings → About has for the app itself, and whether Kimochi
 * keeps them up to date on its own (text_hook/agent/updates.rs).
 */
import { useEffect, useState, type ReactNode } from 'react'
import { Button, Callout, SettingsRow, SettingsSubgroup, Switch } from '@kit'
import { agentScriptsAction, agentScriptsLine, agentScriptsTitle } from '@ui/agent-scripts'
import { useAgentScripts } from '../../bridge/agentScripts'
import { useSetting } from '../../bridge/useSetting'

export function AgentScriptsUpdates(): ReactNode {
  const { status, error, run } = useAgentScripts()
  const [auto, setAuto] = useSetting<boolean>('textHookerAgentScriptsAutoUpdate', true)
  const [now, setNow] = useState(() => Date.now())
  // "checked 4 minutes ago" moves on its own.
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 60_000)
    return () => window.clearInterval(timer)
  }, [])
  if (!status) return null
  const next = agentScriptsAction(status)
  const automatic = auto !== false
  return (
    <SettingsSubgroup>
      <SettingsRow
        label={agentScriptsTitle(status)}
        description={
          <span className="k-num" role="status" title={`${status.scripts} scripts · ${status.commit.slice(0, 7)}`}>
            {agentScriptsLine(status, automatic, now)}
          </span>
        }
      >
        {next && (
          <Button
            size="sm"
            variant={next.action === 'update' ? 'primary' : 'secondary'}
            onClick={() => run(next.action)}
          >
            {next.label}
          </Button>
        )}
      </SettingsRow>
      {error && <Callout tone="danger">{error}</Callout>}
      <SettingsRow
        label="Update automatically"
        controlId="th-agent-scripts-auto"
        description="Get new and fixed scripts without waiting for a Kimochi update."
      >
        <Switch
          id="th-agent-scripts-auto"
          checked={automatic}
          onCheckedChange={(on) =>
            // Turned on: what is out now is fetched now, not in six hours.
            void setAuto(on).then(() => {
              if (on) run('check')
            })
          }
        />
      </SettingsRow>
    </SettingsSubgroup>
  )
}
