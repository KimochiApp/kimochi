// Kimochi's pop-up components call `invoke` from '@tauri-apps/api/core'; in the extension that is this
// module (vite.browser.config.ts), and the call goes over the page script's private port to Kimochi.
import type { CardSource } from '@texthooker/components/PopoverAddToAnki'

let port: MessagePort | null = null
let nextId = 0
const pending = new Map<number, (reply: { value?: unknown; error?: string }) => void>()
let show: ((hit: PopupHit) => void) | undefined
let add: (() => void) | undefined
let modifier = 'Alt'
let setModifier: ((key: string) => void) | undefined
let queued: PopupHit | undefined

export interface PopupHit {
  term: string
  sentence: string
  /** Where `term` starts in `sentence` (ui/scan-text.ts), when it was found there. */
  sentenceWord: number | null
  /** The reading and page it was looked up on. */
  source: CardSource
}

export function connect(onShow: (hit: PopupHit) => void, onAdd: () => void, onModifier: (key: string) => void): void {
  setModifier = onModifier
  onModifier(modifier)
  add = onAdd
  show = onShow
  if (queued) onShow(queued)
  queued = undefined
}

window.addEventListener('message', (event) => {
  if (port || event.source !== window.parent || event.data !== 'kimochi-dictionary' || !event.ports[0]) return
  port = event.ports[0]
  port.onmessage = ({ data }) => {
    if (data.type === 'modifier') {
      modifier = data.modifier
      setModifier?.(modifier)
    }
    if (data.type === 'add') add?.()
    if (data.type === 'lookup') {
      if (show) show(data.hit)
      else queued = data.hit
    }
    if (data.type === 'reply') pending.get(data.id)?.(data)
  }
})

export function closePopup(): void {
  port?.postMessage({ type: 'close' })
}

export function invoke<T>(command: string, args: object = {}): Promise<T> {
  return new Promise((resolve, reject) => {
    if (!port) return reject(new Error('Kimochi disconnected'))
    const id = ++nextId
    const timer = setTimeout(() => {
      pending.delete(id)
      reject(new Error('Kimochi did not answer'))
    }, 60_000)
    pending.set(id, (reply) => {
      clearTimeout(timer)
      pending.delete(id)
      if (reply.error) reject(new Error(reply.error))
      else resolve(reply.value as T)
    })
    port.postMessage({ type: 'invoke', id, command, args })
  })
}
