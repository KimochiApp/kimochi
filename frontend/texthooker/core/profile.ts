/**
 * The profile whose Log this window shows. Every account keeps its sessions, notebook, presets and
 * stats in a folder of its own under AppLocalData (`profiles/<key>/`); signed out, the Local
 * profile is AppLocalData itself. Paths stored in the files (a notebook image's `path`) stay
 * relative to the profile; only file-system calls go through `inProfile`.
 *
 * The profile is fixed for the life of the window: switching accounts reloads the windows
 * (`src-tauri/src/account.rs`), so a late write always lands in the profile it was made in.
 */
import { invoke } from '@tauri-apps/api/core'

let root = ''
let loading: Promise<string> | null = null

/** Ask native once which profile is in use. Never rejects: the Local profile on failure. */
export function loadProfileRoot(): Promise<string> {
  loading ??= invoke<{ root?: unknown }>('profile_current')
    .then((reply) => {
      root = typeof reply?.root === 'string' ? reply.root : ''
      return root
    })
    .catch(() => root)
  return loading
}

/** Outcome of one pre-read file inside `boot_log_bundle`. */
export type BootFileRead = { status: 'ok'; text: string } | { status: 'missing' }

/** Native sends a JSON header followed by five UTF-8 files, with byte lengths
 * so even large transcripts don't need a second layer of JSON escaping. */
export function decodeBootBundle(reply: ArrayBuffer | number[]) {
  const bytes = new Uint8Array(reply)
  const end = bytes.indexOf(10)
  if (end < 0) throw new Error('Missing Log header')
  const decoder = new TextDecoder('utf-8', { fatal: true })
  const { profileRoot, activeSessionId, lengths } = JSON.parse(decoder.decode(bytes.subarray(0, end)))
  if (
    typeof profileRoot !== 'string' ||
    typeof activeSessionId !== 'string' ||
    !Array.isArray(lengths) ||
    lengths.length !== 5 ||
    lengths[0] === null
  )
    throw new Error('Invalid Log header')
  let offset = end + 1
  const [sessionsJson, linesJson, notebookJson, presetsJson, statsJson] = lengths.map((size): BootFileRead => {
    if (size === null) return { status: 'missing' }
    if (!Number.isSafeInteger(size) || size < 0 || size > bytes.length - offset)
      throw new Error('Invalid Log file length')
    const start = offset
    offset += size
    return { status: 'ok', text: decoder.decode(bytes.subarray(start, offset)) }
  })
  if (offset !== bytes.length) throw new Error('Unexpected Log data')
  return { profileRoot, activeSessionId, sessionsJson, linesJson, notebookJson, presetsJson, statsJson }
}

/** Seeds the profile root from `boot_log_bundle` without an extra `profile_current` IPC. */
export function seedProfileRoot(value: string): void {
  root = value
  loading = Promise.resolve(value)
}

export const profileRoot = (): string => root

/** A profile-relative path as AppLocalData sees it. */
export function inProfile(path: string): string {
  if (!root) return path
  return path ? `${root}/${path}` : root
}

/**
 * While Sync merges another computer's changes into the files (`sync:hold` … `sync:release`), the
 * Log keeps its writes to itself; they are made after it reloads.
 */
let paused = false
export const writesPaused = (): boolean => paused
export function setWritesPaused(value: boolean): void {
  paused = value
}
