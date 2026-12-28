/**
 * The Agent scripts collection's updates (`agent_scripts_status`, `agent_scripts_check`,
 * `agent_scripts_update`, and the `agent-scripts-status` event; see COMMANDS.md → Agent scripts).
 * The check and the download run in Rust; this mirrors their status and sends the commands.
 */
import { useCallback, useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { normalizeAgentScripts, type AgentScriptsAction, type AgentScriptsStatus } from '@ui/agent-scripts'
import { nativeError, onEvent } from './tauri'

export interface AgentScriptsControls {
  /** Null until native answers, and on a backend without these commands. */
  status: AgentScriptsStatus | null
  error: string | null
  run: (action: AgentScriptsAction) => void
}

export function useAgentScripts(): AgentScriptsControls {
  const [status, setStatus] = useState<AgentScriptsStatus | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    let stop: (() => void) | undefined
    const take = (raw: unknown): void => {
      const next = normalizeAgentScripts(raw)
      if (live && next) setStatus(next)
    }
    // Listening first, so nothing is missed between the reply and the first event.
    void onEvent<unknown>('agent-scripts-status', take)
      .then((unlisten) => (live ? (stop = unlisten) : unlisten()))
      .catch(() => undefined)
      .then(() => invoke('agent_scripts_status'))
      .then(take)
      .catch(() => undefined)
    return () => {
      live = false
      stop?.()
    }
  }, [])
  // The events carry the results: a slow reply must not put an older status back.
  const run = useCallback((action: AgentScriptsAction): void => {
    setError(null)
    const call = action === 'check' ? invoke('agent_scripts_check') : invoke('agent_scripts_update')
    call.catch((e: unknown) => setError(nativeError(e).message))
  }, [])
  return { status, error, run }
}
