/**
 * Waits for the Yomitan backend in `/spike/background.html` to be prepared, for the overlay
 * (`startYomitan` in ui/overlay.js) and the browser harness.
 *
 * Yomitan says so with an `applicationBackendReady` broadcast. OwOtan (a Yomitan fork the same
 * host runs) sends none: its backend holds every message until it is prepared, so an answer to
 * `requestBackendReadySignal` is the signal (OwOtan's js/application.js `waitForBackendReady`).
 * Both are watched: the broadcast, and that request, sent until the backend's listener is there
 * (before it is, the host answers no one, `undefined`) and then answered `true`. Yomitan answers it
 * without a result, by broadcasting, so for Yomitan nothing changes.
 *
 * @param {typeof chrome} chromeApi the host's `chrome` (the Yomitan shim's)
 * @param {{timeoutMs: number, timeoutMessage: string, retryMs?: number}} options
 * @returns {Promise<void>}
 */
export function waitForYomitanBackend(chromeApi, { timeoutMs, timeoutMessage, retryMs = 75 }) {
  return new Promise((resolve, reject) => {
    let done = false
    let retry = null
    const finish = (error) => {
      if (done) return
      done = true
      chromeApi.runtime.onMessage.removeListener(listener)
      clearTimeout(timer)
      clearTimeout(retry)
      if (error) reject(error)
      else resolve()
    }
    const listener = (message) => {
      if (message?.action === 'applicationBackendReady') finish()
    }
    chromeApi.runtime.onMessage.addListener(listener)
    const timer = setTimeout(() => finish(Error(timeoutMessage)), timeoutMs)
    const ask = async () => {
      if (done) return
      try {
        const response = await chromeApi.runtime.sendMessage({ action: 'requestBackendReadySignal' })
        if (response?.result === true) return finish()
      } catch {
        // No backend listening yet, or it timed out while preparing: ask again.
      }
      if (!done) retry = setTimeout(() => void ask(), retryMs)
    }
    void ask()
  })
}
