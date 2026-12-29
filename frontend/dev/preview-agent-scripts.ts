/**
 * DEV-ONLY: the Agent scripts' update commands for the browser preview (`preview-setup.ts`), with
 * a simulated check and update that emit `agent-scripts-status` like
 * `src-tauri/src/text_hook/agent/updates.rs`.
 *
 *   ?scripts=current|idle|checking|available|updating|failed   the starting state (default: current)
 *
 * Check for updates finds newer scripts unless the page started `current`.
 */
import { emit } from '@tauri-apps/api/event'
import type { AgentScriptsStatus } from '@ui/agent-scripts'

const LATEST = { commit: '8f338508da29748ce8a6f3b901dd079b8487fd71', date: '2026-12-25T23:03:13Z' }
const OLD = { commit: 'e847940fc6d9f0adc0d91d4bda92a9dcef0dec98', date: '2026-11-30T12:00:00Z' }

const seeded = new URLSearchParams(location.search).get('scripts') ?? 'current'
const upToDate = seeded === 'current'

const base: AgentScriptsStatus = {
  state: 'current',
  stage: null,
  message: null,
  ...(upToDate ? LATEST : OLD),
  scripts: upToDate ? 564 : 555,
  bundled: true,
  latest: null,
  receivedBytes: null,
  checkedAt: Date.now() - 4 * 60_000,
  automatic: true
}
let current: AgentScriptsStatus = (() => {
  switch (seeded) {
    case 'idle':
      return { ...base, state: 'idle', checkedAt: null }
    case 'checking':
      return { ...base, state: 'checking' }
    case 'available':
      return { ...base, state: 'available', latest: LATEST }
    case 'updating':
      return { ...base, state: 'updating', latest: LATEST, receivedBytes: 1_240_000 }
    case 'failed':
      return {
        ...base,
        state: 'failed',
        stage: 'update',
        latest: LATEST,
        message: 'codeload.github.com answered HTTP 503'
      }
    default:
      return base
  }
})()

function publish(next: AgentScriptsStatus): AgentScriptsStatus {
  current = next
  void emit('agent-scripts-status', next)
  return next
}
const busy = (): boolean => current.state === 'checking' || current.state === 'updating'

/** Merged into the preview's command table. */
export const AGENT_SCRIPTS_HANDLERS: Record<string, () => unknown> = {
  agent_scripts_status: () => current,
  agent_scripts_check: () => {
    if (busy()) return current
    setTimeout(
      () =>
        publish({
          ...current,
          state: upToDate || current.commit === LATEST.commit ? 'current' : 'available',
          latest: upToDate || current.commit === LATEST.commit ? null : LATEST,
          checkedAt: Date.now()
        }),
      1000
    )
    return publish({ ...current, state: 'checking', stage: null, message: null })
  },
  agent_scripts_update: () => {
    if (busy()) return current
    if (!current.latest) throw 'invalid: there are no newer scripts to update to'
    setTimeout(
      () => publish({ ...current, ...LATEST, state: 'current', scripts: 564, bundled: false, latest: null }),
      1500
    )
    return publish({ ...current, state: 'updating', stage: null, message: null })
  }
}
