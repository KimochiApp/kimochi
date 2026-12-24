/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/**
 * What Recent text's line menu (ui/controller-history.js) does in the overlay: the Log's own line
 * actions that make sense over a game. Copy goes through native (`clipboard_write`), as the overlay
 * has no clipboard permission; Read aloud is the overlay's text to speech; Translate asks Kimochi
 * cloud or DeepL as the Log does (`translationProvider`), and Translate and Delete line change the
 * Log's line through its request channel (`reader:request`, frontend/texthooker/host.ts), as the
 * Log owns its files.
 */
import { translationRoute } from './account.js'

/** How long the Log has to answer a change to one of its lines. */
export const LOG_REPLY_MS = 5000

/** Whether an entry is a line of the Log (from `log_recent`), which can be changed there. */
export const logLine = (entry) =>
  typeof entry?.line?.session === 'string' && Number.isFinite(entry.line.id) ? entry.line : null

/**
 * @param {object} options
 * @param {(command: string, args?: object) => Promise<any>} options.invoke native commands
 * @param {(event: string, payload: unknown) => Promise<void>} options.emit
 * @param {(event: string, fn: (event: {payload: any}) => void) => Promise<() => void>} options.listen
 * @param {() => boolean} options.cloudAccess signed in to a Kimochi account (`capabilities().cloudAccess`)
 * @param {() => boolean} options.japanese the language being read is Japanese (Read aloud's voices are)
 * @param {() => {translationProvider?: string, deeplApiKey?: string}} options.logSettings the Log's settings (`superTexthooker`)
 * @param {(text: string) => Promise<unknown>} options.speak
 */
export function createRecentTextActions({ invoke, emit, listen, cloudAccess, japanese, logSettings, speak }) {
  let sequence = 0
  /** One change to the Log (`store` module), answered by its `reader:response`. */
  async function logRequest(method, args, session) {
    const id = `overlay-${Date.now()}-${++sequence}`
    let settle
    const answered = new Promise((resolve, reject) => {
      settle = { resolve, reject }
    })
    const stop = await listen('reader:response', (event) => {
      if (event.payload?.id !== id) return
      if (event.payload.error) settle.reject(new Error(String(event.payload.error).replace(/^Error: /, '')))
      else settle.resolve(event.payload.value)
    })
    const timer = setTimeout(() => settle.reject(new Error('the Log did not answer')), LOG_REPLY_MS)
    try {
      await emit('reader:request', { id, module: 'store', method, args, sessionId: session })
      return await answered
    } finally {
      clearTimeout(timer)
      stop()
    }
  }

  const route = () => {
    const settings = logSettings() ?? {}
    return translationRoute(settings.translationProvider, String(settings.deeplApiKey ?? ''), cloudAccess())
  }

  return {
    can: (entry) => ({
      copy: true,
      speak: cloudAccess() && japanese(),
      translate: route() !== null,
      remove: logLine(entry) !== null
    }),
    copy: (text) => invoke('clipboard_write', { text }),
    speak: (text) => speak(text),
    /** The line in English, kept on the Log's line (shown there too, as its own Translate does). */
    async translate(entry) {
      const how = route()
      if (!how) throw new Error('no translation is set up (Settings → Translation & AI)')
      const text = entry.text
      const english =
        how === 'kimochi'
          ? await invoke('cloud_translate', { text })
          : await invoke('deepl_translate', { text, apiKey: String(logSettings()?.deeplApiKey ?? '').trim() })
      const line = logLine(entry)
      // The translation is shown here either way; the Log keeps it when it still has the line.
      if (line)
        await logRequest(
          'setLineTranslation',
          [
            line.id,
            english,
            true,
            { sessionId: line.session, uid: line.uid ?? undefined, text: line.text, ts: line.ts }
          ],
          line.session
        ).catch(() => {})
      return english
    },
    async showTranslation(entry, visible) {
      const line = logLine(entry)
      if (line) await logRequest('setLineTranslationVisible', [line.id, visible], line.session).catch(() => {})
    },
    async remove(entry) {
      const line = logLine(entry)
      if (!line) throw new Error('this line is not in the Log')
      await logRequest('deleteLine', [line.id], line.session)
    }
  }
}
