/* audio.ts — decode and play base64 audio bytes from Yomitan's /ankiFields,
   with a small in-memory LRU so re-hovering a recent term replays instantly.

   On Linux (WebKitGTK 4.1), `HTMLAudioElement` (`MediaPlayerPrivateGStreamer`)
   deadlocks its web process on teardown, while live `AudioContext` renders at a
   tiny ~10–21 ms quantum that underflows on VM / resampled PipeWire sinks.
   Linux therefore decodes offline with `OfflineAudioContext` (no live output
   stream) and sends buffered S16LE PCM to Rust (`reader_popup_play_pcm` via
   `libpulse-simple.so.0`), falling back to an auto-suspending `AudioContext`
   only if PulseAudio/PipeWire-pulse is unavailable. macOS and Windows use
   `HTMLAudioElement` directly (AVFoundation / Media Foundation). */

import { invoke } from '@tauri-apps/api/core'
import type { AnkiMediaItem, YomitanAnkiFields } from './types'

/** A failure in the evidence log (`popup-audio`): the web view's console is seen by no one. */
function note(stage: string, error: unknown): void {
  console.warn(`audio ${stage} failed`, error)
  void invoke('report', { value: { check: 'popup-audio', stage, error: String(error) } }).catch(() => undefined)
}

const CACHE_LIMIT = 64
const LINUX_TARGET_RATE = 48_000
const IDLE_SUSPEND_MS = 10_000

interface CacheEntry {
  url: string
  filename: string
  bytes: Uint8Array
  decoded?: Promise<AudioBuffer | null>
}

const cache = new Map<string, CacheEntry>()
const byUrl = new Map<string, CacheEntry>()

let activeElement: HTMLAudioElement | null = null
let fallbackCtx: AudioContext | null = null
let fallbackSource: AudioBufferSourceNode | null = null
let fallbackIdle: ReturnType<typeof setTimeout> | undefined
let playNonce = 0

function isLinux(): boolean {
  if (globalThis.location?.protocol === 'chrome-extension:') return false
  const platform = (globalThis as { __KIMOCHI_PLATFORM__?: { os?: string } }).__KIMOCHI_PLATFORM__
  if (platform?.os) return platform.os === 'linux'
  return typeof navigator !== 'undefined' && /Linux/i.test(navigator.userAgent)
}

function getFallbackAudioContext(): AudioContext | null {
  if (typeof AudioContext === 'undefined') return null
  if (!fallbackCtx || fallbackCtx.state === 'closed') {
    fallbackCtx = new AudioContext()
  }
  return fallbackCtx
}

function scheduleFallbackSuspend(): void {
  clearTimeout(fallbackIdle)
  fallbackIdle = setTimeout(() => {
    if (fallbackCtx?.state === 'running') void fallbackCtx.suspend().catch(() => undefined)
  }, IDLE_SUSPEND_MS)
}

function base64ToBytes(base64: string): Uint8Array {
  const bin = atob(base64)
  const len = bin.length
  const bytes = new Uint8Array(len)
  for (let i = 0; i < len; i++) bytes[i] = bin.charCodeAt(i)
  return bytes
}

function mimeForFilename(name: string): string {
  const lower = name.toLowerCase()
  if (lower.endsWith('.mp3')) return 'audio/mpeg'
  if (lower.endsWith('.ogg') || lower.endsWith('.oga')) return 'audio/ogg'
  if (lower.endsWith('.opus')) return 'audio/ogg'
  if (lower.endsWith('.wav')) return 'audio/wav'
  if (lower.endsWith('.m4a') || lower.endsWith('.aac')) return 'audio/aac'
  return 'audio/mpeg'
}

function buildBlobUrl(bytes: Uint8Array, filename: string): string {
  const blob = new Blob([new Uint8Array(bytes)], {
    type: mimeForFilename(filename)
  })
  return URL.createObjectURL(blob)
}

/**
 * Get a cache key / blob URL for one media item, keyed by its ankiFilename (a
 * content hash), so re-hovering replays without re-decoding. One looked-up term
 * can carry several audio files now — one per matched entry.
 */
export function getOrCacheAudio(item: AnkiMediaItem): string {
  const existing = cache.get(item.ankiFilename)
  if (existing) {
    // Refresh LRU order.
    cache.delete(item.ankiFilename)
    cache.set(item.ankiFilename, existing)
    return existing.url
  }
  const bytes = base64ToBytes(item.contentBase64)
  const url = buildBlobUrl(bytes, item.ankiFilename)
  const entry: CacheEntry = { url, filename: item.ankiFilename, bytes }
  cache.set(item.ankiFilename, entry)
  byUrl.set(url, entry)
  while (cache.size > CACHE_LIMIT) {
    const oldestKey = cache.keys().next().value
    if (oldestKey === undefined) break
    const oldest = cache.get(oldestKey)
    if (oldest) {
      byUrl.delete(oldest.url)
      URL.revokeObjectURL(oldest.url)
    }
    cache.delete(oldestKey)
  }
  return url
}

/**
 * The audio media item a single /ankiFields entry refers to, or null. The
 * entry's `audio` marker renders as "[sound:yomitan_audio_<hash>.mp3]"; the
 * bundled audioMedia array holds the bytes for every entry of the lookup.
 */
export function audioItemForEntry(fields: YomitanAnkiFields, audioMedia: AnkiMediaItem[]): AnkiMediaItem | null {
  const m = /\[sound:([^\]]+)\]/.exec(fields.audio ?? '')
  if (!m) return null
  return audioMedia.find((item) => item.ankiFilename === m[1]) ?? null
}

/**
 * Subset of `media` actually referenced by this entry's field values (audio
 * [sound:] tags, glossary <img> srcs). Lets an Anki add for entry N store only
 * entry N's files instead of every sibling entry's.
 */
export function mediaForFields(fields: YomitanAnkiFields, media: AnkiMediaItem[]): AnkiMediaItem[] {
  const values = Object.values(fields).filter((v): v is string => typeof v === 'string')
  return media.filter((item) => values.some((v) => v.includes(item.ankiFilename)))
}

export function clearAudioCache() {
  for (const entry of cache.values()) URL.revokeObjectURL(entry.url)
  cache.clear()
  byUrl.clear()
}

/** Stop any audio currently playing in this window. */
export function stopAudio(): void {
  playNonce += 1
  if (isLinux()) {
    void invoke('reader_popup_stop_audio').catch(() => undefined)
  }
  if (fallbackSource) {
    try {
      fallbackSource.stop()
      fallbackSource.disconnect()
    } catch {
      // Already stopped.
    }
    fallbackSource = null
  }
  if (activeElement) {
    try {
      activeElement.pause()
      activeElement.currentTime = 0
    } catch {
      // Already stopped.
    }
    activeElement = null
  }
}

async function decodeOffline(url: string): Promise<AudioBuffer | null> {
  const entry = byUrl.get(url)
  if (entry?.decoded) return entry.decoded
  const decode = async (): Promise<AudioBuffer | null> => {
    const raw = entry ? entry.bytes.slice().buffer : await (await fetch(url)).arrayBuffer()
    if (typeof OfflineAudioContext !== 'undefined') {
      const ctx = new OfflineAudioContext(1, 1, LINUX_TARGET_RATE)
      return ctx.decodeAudioData(raw)
    }
    const ctx = getFallbackAudioContext()
    return ctx ? ctx.decodeAudioData(raw) : null
  }
  const promise = decode().catch((err) => {
    note('decode', err)
    if (entry) entry.decoded = undefined
    return null
  })
  if (entry) entry.decoded = promise
  return promise
}

function encodePcmS16LE(buffer: AudioBuffer, gainLevel: number): { pcm: Uint8Array; channels: number } {
  const channels = Math.min(2, Math.max(1, buffer.numberOfChannels))
  const length = buffer.length
  const out = new Int16Array(length * channels)
  const inputs = Array.from({ length: channels }, (_, ch) => buffer.getChannelData(ch))
  for (let i = 0; i < length; i++) {
    for (let ch = 0; ch < channels; ch++) {
      const sample = Math.max(-1, Math.min(1, inputs[ch][i] * gainLevel))
      out[i * channels + ch] = sample < 0 ? Math.round(sample * 32768) : Math.round(sample * 32767)
    }
  }
  return { pcm: new Uint8Array(out.buffer), channels }
}

async function playWithWebAudioFallback(buffer: AudioBuffer, gainLevel: number, nonce: number): Promise<void> {
  const ctx = getFallbackAudioContext()
  if (!ctx || nonce !== playNonce) return
  if (ctx.state === 'suspended') {
    await ctx.resume()
  }
  if (nonce !== playNonce) return
  if (fallbackSource) {
    try {
      fallbackSource.stop()
      fallbackSource.disconnect()
    } catch {
      // Already stopped.
    }
    fallbackSource = null
  }
  const source = ctx.createBufferSource()
  const gain = ctx.createGain()
  source.buffer = buffer
  gain.gain.value = gainLevel
  source.connect(gain)
  gain.connect(ctx.destination)
  source.onended = () => {
    if (fallbackSource === source) fallbackSource = null
    source.disconnect()
    gain.disconnect()
    scheduleFallbackSuspend()
  }
  fallbackSource = source
  source.start(0)
  scheduleFallbackSuspend()
}

/** Fire-and-forget audio playback. Swallows autoplay-policy / decode rejections. */
export async function playAudio(url: string, volume: number): Promise<void> {
  const gainLevel = Math.max(0, Math.min(1, volume))
  const nonce = ++playNonce
  if (isLinux()) {
    try {
      const buffer = await decodeOffline(url)
      if (!buffer || nonce !== playNonce) return
      const { pcm, channels } = encodePcmS16LE(buffer, gainLevel)
      const played = await invoke<boolean>('reader_popup_play_pcm', pcm, {
        headers: {
          'x-sample-rate': String(Math.round(buffer.sampleRate)),
          'x-channels': String(channels)
        }
      }).catch((err) => {
        note('native', err)
        return false
      })
      void invoke('report', {
        value: {
          check: 'popup-audio',
          stage: played ? 'native' : 'fallback',
          rate: buffer.sampleRate,
          bytes: pcm.length
        }
      }).catch(() => undefined)
      if (!played && nonce === playNonce) {
        await playWithWebAudioFallback(buffer, gainLevel, nonce)
      }
    } catch (err) {
      note('play', err)
    }
    return
  }
  try {
    if (activeElement) {
      activeElement.pause()
      activeElement = null
    }
    const a = new Audio(url)
    a.volume = gainLevel
    activeElement = a
    a.addEventListener('ended', () => {
      if (activeElement === a) activeElement = null
    })
    await a.play()
  } catch (err) {
    console.warn('audio play failed', err)
  }
}
