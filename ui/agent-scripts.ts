/**
 * The Agent scripts collection's updates, as Settings → Text Hooker shows them: the
 * `agent_scripts_status` reply and `agent-scripts-status` event payload
 * (`src-tauri/src/text_hook/agent/updates.rs`), and the wording and decisions about them.
 */
import { formatBytes } from './model-download.js'
import { relativeTime } from './update.js'

export type AgentScriptsState = 'idle' | 'checking' | 'current' | 'available' | 'updating' | 'failed'
export type AgentScriptsAction = 'check' | 'update'

export interface AgentScriptsStatus {
  state: AgentScriptsState
  /** Which step failed. */
  stage: AgentScriptsAction | null
  /** Why it failed. */
  message: string | null
  /** The scripts in use: their commit, when it was made (RFC 3339), and how many there are. */
  commit: string
  date: string
  scripts: number
  /** Whether they are the ones this Kimochi was released with. */
  bundled: boolean
  /** The newer scripts on offer. */
  latest: { commit: string; date: string } | null
  receivedBytes: number | null
  /** When the last successful check finished, in milliseconds since the epoch. */
  checkedAt: number | null
  /** Whether this build checks on its own (a bundle, not `tauri dev`). */
  automatic: boolean
}

const STATES: readonly AgentScriptsState[] = ['idle', 'checking', 'current', 'available', 'updating', 'failed']

const count = (value: unknown): number | null =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : null

/** A native payload as a status, or null when it is not one (an older backend, a mock). */
export function normalizeAgentScripts(raw: unknown): AgentScriptsStatus | null {
  if (!raw || typeof raw !== 'object') return null
  const r = raw as Record<string, unknown>
  if (!STATES.includes(r.state as AgentScriptsState)) return null
  if (typeof r.commit !== 'string' || typeof r.date !== 'string') return null
  const latest = r.latest as { commit?: unknown; date?: unknown } | null | undefined
  return {
    state: r.state as AgentScriptsState,
    stage: r.stage === 'check' || r.stage === 'update' ? r.stage : null,
    message: typeof r.message === 'string' ? r.message : null,
    commit: r.commit,
    date: r.date,
    scripts: count(r.scripts) ?? 0,
    bundled: r.bundled === true,
    latest:
      typeof latest?.commit === 'string' && typeof latest.date === 'string'
        ? { commit: latest.commit, date: latest.date }
        : null,
    receivedBytes: count(r.receivedBytes),
    checkedAt: count(r.checkedAt),
    automatic: r.automatic === true
  }
}

/** "Dec 25, 2026", as the reader's computer writes dates. */
const day = (date: string, locale?: string): string =>
  new Date(date).toLocaleDateString(locale, { dateStyle: 'medium' })

/** The version: the collection has no numbers, so the day its newest script changed. */
export const agentScriptsTitle = (status: AgentScriptsStatus, locale?: string): string =>
  `Scripts from ${day(status.date, locale)}`

/** The last check's outcome, or what is happening now. */
export function agentScriptsLine(status: AgentScriptsStatus, auto: boolean, nowMs: number, locale?: string): string {
  const why = status.message ? `: ${status.message}` : '.'
  switch (status.state) {
    case 'checking':
      return 'Checking for updates…'
    case 'current':
      return status.checkedAt
        ? `You're up to date · checked ${relativeTime(status.checkedAt, nowMs)}`
        : "You're up to date"
    case 'available':
      return status.latest
        ? `Scripts from ${day(status.latest.date, locale)} are available.`
        : 'An update is available.'
    case 'updating':
      return status.receivedBytes ? `Updating… · ${formatBytes(status.receivedBytes)}` : 'Updating…'
    case 'failed':
      return status.stage === 'update'
        ? `Could not update, so nothing changed${why}`
        : `Could not check for updates${why}`
    case 'idle':
      if (!auto) return 'Not checked for updates yet.'
      return status.automatic
        ? 'Kimochi checks for updates shortly after it starts.'
        : "Development builds don't check on their own."
  }
}

/** The button that makes sense now, if any. */
export function agentScriptsAction(status: AgentScriptsStatus): { action: AgentScriptsAction; label: string } | null {
  switch (status.state) {
    case 'checking':
    case 'updating':
      return null
    case 'available':
      return { action: 'update', label: 'Update' }
    case 'failed':
      return status.stage === 'update' && status.latest
        ? { action: 'update', label: 'Retry' }
        : { action: 'check', label: 'Check for updates' }
    default:
      return { action: 'check', label: 'Check for updates' }
  }
}
