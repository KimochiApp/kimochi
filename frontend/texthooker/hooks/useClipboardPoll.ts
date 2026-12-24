import { useEffect } from 'react'
import { readText } from '@tauri-apps/plugin-clipboard-manager'
import { listen } from '@tauri-apps/api/event'
import { getSettings, onSettingsChange } from '@texthooker/lib/settings'
import { consumeIfSelfWrite } from '@texthooker/lib/clipboardWrite'
import { useIngest } from './useIngest'
import { announceExternalLine } from '../lib/externalLine'

export function useClipboardPoll(): void {
  const ingest = useIngest()
  useEffect(() => {
    let epoch = 0
    let key = ''
    let timer: ReturnType<typeof setTimeout> | undefined
    const selfCopies = new Set<string>()
    const onCopy = (): void => {
      const text = window.getSelection()?.toString()
      if (text) {
        if (selfCopies.size >= 32) selfCopies.clear()
        selfCopies.add(text)
      }
    }
    window.addEventListener('copy', onCopy)
    // Copied by another window through native (`clipboard_write`: Recent text's Copy in the
    // overlay), told before the clipboard changes: not a new line either.
    const remember = (text: unknown): void => {
      if (typeof text !== 'string' || !text) return
      if (selfCopies.size >= 32) selfCopies.clear()
      selfCopies.add(text)
    }
    const unlisten = listen<{ text?: unknown }>('clipboard:self-write', (event) => remember(event.payload?.text)).catch(
      () => undefined
    )
    const stop = (): void => {
      epoch++
      if (timer !== undefined) clearTimeout(timer)
    }
    const configure = (): void => {
      const settings = getSettings()
      const next = JSON.stringify([settings.inputSource, settings.clipboardPollMs])
      if (key === next) return
      key = next
      stop()
      if (settings.inputSource !== 'clipboard') return
      const mine = epoch
      const ms = Math.max(50, Number.isFinite(settings.clipboardPollMs) ? settings.clipboardPollMs : 200)
      let previous: string | null = null
      const poll = async (): Promise<void> => {
        try {
          const text = await readText()
          if (mine !== epoch) return
          if (typeof text === 'string') {
            const changed = previous !== null && text !== previous
            previous = text
            if (changed && !consumeIfSelfWrite(text) && !selfCopies.delete(text)) {
              announceExternalLine(text, 'clipboard')
              await ingest(text, 'clipboard')
            }
          }
        } catch {
          /* Clipboard can be temporarily unavailable. Retry without overlap. */
        }
        if (mine === epoch) timer = setTimeout(() => void poll(), ms)
      }
      // First sample seeds the clipboard; enabling input must not import old clipboard contents.
      void poll()
    }
    configure()
    const unsubscribe = onSettingsChange(configure)
    return () => {
      stop()
      unsubscribe()
      window.removeEventListener('copy', onCopy)
      void unlisten.then((stopListening) => stopListening?.())
    }
  }, [ingest])
}
