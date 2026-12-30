/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS host adapter. */
/**
 * An app-origin top document: the overlay (the hub, whose background and offscreen documents run in
 * the engine's hidden extension window and relay to it), the Log (a relay client running content
 * scripts over its transcript), the dictionary panel and the welcome window (relay clients for
 * their extension iframes), or the browser harness (a hub). Publishes
 * `window.__kimochiExtensionHost` — the API ui/overlay.js and the Log code against.
 */
import { scanOf } from './capture.js'
import { installCaretPosition } from './caret.js'
import { installShadowSelection } from './selection.js'
import { createExtensionContext } from './chrome-api.js'
import {
  createDriver,
  injectContentScripts,
  installOpenPopupRoot,
  installScope,
  observePopup as watchPopup,
  tentenPopupSize
} from './content.js'
import { Hub } from './hub.js'
import { loadMessages } from './i18n.js'
import { Router, connectRelay, localUpstream, serveRelay } from './links.js'
import { createNetworkServer, guardPageFetch } from './network.js'
import { installGlobals } from './frame.js'
import {
  PAGE_CSS,
  createCardNotices,
  createLookupGuard,
  mediaReplies,
  popupLook,
  installGatewayAudio,
  installNestedBridge,
  installNotices,
  installScrollSettling,
  installSentences
} from './fushi.js'
import { describe, extensionOrigin, originOf, randomId, sleep, tabIdFor, within } from './util.js'
import { canLookUp, watchReadiness } from './readiness.js'

const START_TIMEOUT_MS = 120000
/** Windows whose own document runs content scripts and therefore gets `chrome` at document start. */
const CONTENT_WINDOWS = new Set(['overlay', 'log'])

export function installApp(win, { engine, descriptor }) {
  const label = win.__kimochiPanelLabel || (win.location.pathname === '/ui/overlay.html' ? 'overlay' : undefined)
  const origin = extensionOrigin(engine, win)
  const tauri = win.__TAURI__
  const invoke = (command, args) => {
    if (!tauri?.core?.invoke) return Promise.reject(Error(`Native command ${command} is unavailable here`))
    return tauri.core.invoke(command, args)
  }
  const reportLabel = label ?? 'harness'
  const report = (value) => {
    const record = { check: 'ext-host', engine, window: reportLabel, ...value, at: Date.now() }
    console.log('[ext-host]', record)
    win.dispatchEvent(new win.CustomEvent('kimochi-ext-host-report', { detail: record }))
    void invoke('report', { value: record }).catch(() => {})
  }

  const network = createNetworkServer(win, { denied: descriptor.deniedHosts, report })
  const router = new Router({
    win,
    engine,
    descriptor,
    origin,
    label: label ?? 'overlay',
    report,
    network,
    save: (name, bytes) => saveDownload(win, name, bytes)
  })
  router.acceptChildren()

  const api = {
    engine,
    descriptor,
    label: label ?? null,
    tabId: tabIdFor(label ?? 'overlay'),
    pendingNavigate: null,
    ready: null,
    log: (value) => report(typeof value === 'object' && value !== null ? value : { message: String(value) })
  }
  let resolveReady
  api.ready = new Promise((resolve) => (resolveReady = resolve))
  void router.upstreamReady.then(() => resolveReady())

  let lastNavigateAt = 0
  const navigate = (url) => {
    let parsed
    try {
      parsed = new URL(url)
    } catch {
      return
    }
    if (originOf(parsed.href) !== origin) {
      report({ check: 'ext-host-navigate-refused', url: String(url).slice(0, 300) })
      return
    }
    // The same page can arrive twice: relayed, and picked up by this window's hello when it was
    // not yet listening for the relay (the hub keeps the last one for a minute). Once is enough.
    if (api.pendingNavigate === parsed.href && Date.now() - lastNavigateAt < 3000) return
    lastNavigateAt = Date.now()
    api.pendingNavigate = parsed.href
    win.dispatchEvent(new win.CustomEvent('kimochi-dictionary-navigate', { detail: { url: parsed.href } }))
  }

  // Relay client: every Kimochi window other than the overlay (and the harness, which is a hub).
  let relay = null
  let requestedEnabled = true
  let lookupReady = false
  const scopeState = { enabled: false, scope: null, lastTarget: null }
  const applyReadiness = (status) => {
    lookupReady = canLookUp(status)
    scopeState.enabled = requestedEnabled && lookupReady
    if (!scopeState.enabled && driver?.visible()) void driver.dismiss()
  }
  const isHubWindow = label === 'overlay' || label === undefined
  if (!isHubWindow && label !== 'popup-host' && tauri?.event?.listen) {
    relay = connectRelay(router, { tauri, label, engine, report, onNavigate: navigate, onSetup: applyReadiness })
  }

  // `chrome` exists from document start where content scripts will run; other windows only relay.
  let context = null
  let contentLink = null
  if (CONTENT_WINDOWS.has(label) || label === undefined) {
    const link = {
      call: async (op, args) => {
        if (!contentLink) throw Error('The extension host has not been started in this window')
        return contentLink.call(op, args)
      }
    }
    // The transcript line last scanned (the Log's scope), whose OCR frame a capture should show.
    const captureHint = () => {
      const scan = scanOf(scopeState.lastTarget)
      return scan ? { scan } : null
    }
    context = createExtensionContext({ win, engine, descriptor, origin, kind: 'content', link, report, captureHint })
    installGlobals(win, context.chrome)
    guardPageFetch(win, { denied: descriptor.deniedHosts, report, gateway: engine === 'fushi' })
  }

  const lookupGuard = context && engine === 'fushi' ? createLookupGuard() : null
  const cardNotices = lookupGuard ? createCardNotices() : null
  if (lookupGuard) {
    const media = mediaReplies(origin)
    const look = popupLook(context.chrome.storage.local)
    context.setReplies((message, answer) =>
      media(message, look(message, cardNotices.replies(message, lookupGuard.replies(message, answer))))
    )
  }

  // ---------------------------------------------------------------- hub (overlay, harness)

  let hub = null
  let relayServer = null
  /** Set after a failed start, so the next one asks native for a fresh extension window. */
  let reloadWindow = false
  let stopReadiness = null
  const publishReadiness = (status) => {
    status = { ...status, settingsReady: Boolean(hub?.engineReady) }
    if (hub) hub.setup = status
    applyReadiness(status)
    report({ check: 'dictionary-readiness', ...status })
    void relayServer?.broadcast({ type: 'setup', setup: status })
  }
  if (isHubWindow)
    report({
      check: 'dictionary-readiness',
      phase: 'starting',
      settingsReady: false,
      message: `Starting ${descriptor.name}…`
    })

  /**
   * The engine's background and offscreen documents live in its hidden extension window
   * (`ext-<id>`, DICTIONARY_ENGINES.md §5.4), the top document there, so their storage is
   * first-party and outlives a quit. Native creates it at startup and on a switch; asking again
   * here is idempotent, and covers a hub that came up first.
   */
  async function ensureExtensionWindow() {
    const reload = reloadWindow
    let answer
    try {
      answer = await invoke('extension_window_ensure', { engine, reload })
    } catch (error) {
      throw Error(`The ${descriptor.name} background window could not be opened: ${describe(error)}`)
    }
    report({
      check: 'ext-host-window',
      action: answer?.action ?? null,
      label: answer?.label ?? `ext-${engine}`,
      reload
    })
  }

  async function startHub() {
    hub = new Hub({ engine, origin, label: 'overlay', invoke, report, openLocally: navigate, win })
    hub.setup = { phase: 'starting', message: `Starting ${descriptor.name}…` }
    await hub.loadStorage()
    router.setUpstream(localUpstream(hub, router))
    relayServer = await serveRelay(hub, { tauri, label: 'overlay', engine, report })
    // Windows already waiting (the extension window, the Log) say hello at once.
    void relayServer.broadcast({ type: 'serving', hub: hub.instance })
    try {
      await ensureExtensionWindow()
      const failed = () => hub.failure
      const up = (kind) => () => {
        if (failed()) throw Error(failed())
        return hub.readyContext(kind)
      }
      await hub.until(
        up('background'),
        START_TIMEOUT_MS,
        `The ${descriptor.name} background did not start within ${START_TIMEOUT_MS / 1000}s`
      )
      if (descriptor.offscreen) {
        await hub.until(
          up('offscreen'),
          START_TIMEOUT_MS,
          `The ${descriptor.name} offscreen document did not load within ${START_TIMEOUT_MS / 1000}s`
        )
      }
    } catch (error) {
      hub.engineError = describe(error)
      // Hachidori's port could not be bound (loopback.rs): retrying cannot help, but Settings →
      // Dictionary says why and can move it to another port.
      const blocked = String(hub.engineError).includes('unavailable: ')
      publishReadiness({
        phase: 'failed',
        message: blocked
          ? `${descriptor.name} could not start: its local port is blocked. See Settings → Dictionary.`
          : `${descriptor.name} could not start. Open its settings or choose the engine again to retry.`
      })
      report({ check: 'ext-host-ready', ready: false, error: hub.engineError, ...hub.status() })
      throw error
    }
    hub.engineReady = true
    hub.engineError = null
    void relayServer.broadcast({ type: 'ready', hub: hub.instance })
    report({ check: 'ext-host-ready', ready: true, ...hub.status() })
    await ensureContentLink()
    stopReadiness?.()
    stopReadiness = watchReadiness({
      win,
      engine,
      chrome: context.chrome,
      publish: publishReadiness,
      invoke,
      subscribe: (observe) => {
        hub.observeMessage = observe
      }
    })
  }

  // ---------------------------------------------------------------- client (Log)

  async function startClient() {
    if (!relay) throw Error(`No relay to the overlay from the ${reportLabel} window`)
    const deadline = Date.now() + START_TIMEOUT_MS
    let last = 'The overlay did not answer'
    while (Date.now() < deadline) {
      try {
        const reply = await relay.probe(Math.max(1, Math.min(1500, deadline - Date.now())))
        if (reply.ready) return
        last = reply.error ?? `The overlay's ${descriptor.name} host is still starting`
      } catch (error) {
        last = describe(error)
      }
      await sleep(250)
    }
    throw Error(`${descriptor.name} is unavailable in the ${reportLabel} window: ${last}`)
  }

  // ---------------------------------------------------------------- content scripts here

  let driver = null
  let contentRunning = false

  async function ensureContentLink() {
    if (!context || contentLink) return
    contentLink = router.attach(
      { kind: 'content', url: win.location.href, documentId: randomId(), top: true },
      (event) => context.handleEvent(event)
    )
    await contentLink.registered
  }

  /** Hand `apply` the setting `key`, now and as it changes. */
  function followSetting(key, apply) {
    void Promise.resolve(invoke('settings_get', { key }))
      .then(apply)
      .catch(() => {})
    void tauri?.event
      ?.listen('settings:changed', ({ payload }) => {
        if (payload?.key === key) apply(payload.value)
      })
      .catch(() => {})
  }

  async function startContent(scope, messages) {
    if (!context) return
    scopeState.scope = scope ?? null
    await ensureContentLink()
    context.setMessages(await messages)
    if (driver) return
    // Before the scope captures the native hit-tests: nested lookups on older WebKit (caret.js).
    installCaretPosition(win)
    // The pop-up's selection, for Anki's `popup-selection-text` (selection.js).
    installShadowSelection(win)
    // Hachidori's pop-up root, open as Kimochi reads it (content.js `installOpenPopupRoot`).
    installOpenPopupRoot(win, descriptor)
    if (engine === 'fushi') {
      installGatewayAudio(win)
      installScrollSettling(win)
      installNestedBridge(win, { origin, runtimeId: context.runtimeId })
      const style = win.document.createElement('style')
      style.textContent = PAGE_CSS
      ;(win.document.head ?? win.document.documentElement).append(style)
    }
    installScope(win, { origin, popupSelector: descriptor.popupSelector, state: scopeState })
    driver = createDriver(win, {
      descriptor,
      context,
      report,
      cancelLookups: () => lookupGuard?.cancel(),
      backgroundSender: () => ({ id: context.runtimeId, url: `${origin}/${descriptor.background.script}`, origin })
    })
    // 10ten's pop-up size (Settings → Dictionary), and every engine's opacity (Settings → Overlay).
    if (descriptor.id === 'tenten') {
      driver.size(tentenPopupSize(undefined))
      followSetting('tentenPopupSize', (value) => driver?.size(tentenPopupSize(value)))
    }
    followSetting('dictionaryPopupOpacity', (value) => driver?.opacity(value))
    if (win.document.readyState === 'loading') {
      await new Promise((resolve) => win.document.addEventListener('DOMContentLoaded', resolve, { once: true }))
    }
    await injectContentScripts(win, { origin, descriptor, report })
    if (engine === 'fushi') {
      installNotices(win, cardNotices)
      installSentences(win)
    }
    contentRunning = true
    win.addEventListener('error', (event) => {
      if (String(event.filename ?? '').startsWith(origin)) {
        report({ check: 'ext-host-content-error', error: event.message, file: event.filename, line: event.lineno })
      }
    })
    win.addEventListener('unhandledrejection', (event) => {
      if (String(event.reason?.stack ?? '').includes(origin)) {
        report({ check: 'ext-host-content-rejection', error: describe(event.reason) })
      }
    })
    win.addEventListener('pagehide', () => {
      context.disconnectAll()
      contentLink?.detach()
    })
  }

  // ---------------------------------------------------------------- the API

  let starting = null
  let hubStarted = null
  const ensureHub = () => {
    hubStarted ??= within(startHub(), START_TIMEOUT_MS + 5000, `The ${descriptor.name} host did not start`).catch(
      (error) => {
        // Nothing of a failed hub survives, so a retry starts clean, in a fresh extension window.
        hubStarted = null
        hub = null
        reloadWindow = true
        throw error
      }
    )
    return hubStarted
  }
  api.start = (options = {}) => {
    starting ??= (async () => {
      const host = options.host ?? label === 'overlay'
      try {
        if (label === 'popup-host') throw Error('The popup-host window does not run an extension engine')
        // Fetch translations while the hub starts. Injection still requires a ready engine.
        const messages = context ? loadMessages(origin, descriptor.manifest, win) : null
        if (host) await ensureHub()
        else await startClient()
        await startContent(options.scope, messages)
        report({
          check: 'ext-host-started',
          host: Boolean(host),
          scope: options.scope ?? null,
          content: contentRunning
        })
        return { ready: true }
      } catch (error) {
        const message = describe(error)
        report({ check: 'ext-host-start-failed', error: message })
        starting = null
        return { ready: false, error: message }
      }
    })()
    return starting
  }
  api.setEnabled = (enabled) => {
    requestedEnabled = Boolean(enabled)
    scopeState.enabled = requestedEnabled && lookupReady
    if (!scopeState.enabled && driver?.visible()) void driver.dismiss()
  }
  api.observePopup = (callback) => watchPopup(win, descriptor, callback)
  api.isPopupVisible = () => Boolean(driver?.visible())
  /** Hachidori: the words a lookup would match in `text` (its `hd_segment`), else null. */
  api.segment = async (text) => (contentRunning && driver?.segment ? driver.segment(text) : null)
  /**
   * The same gate a pointer lookup meets. 10ten's pointer lookup hits the scope wrappers; the
   * controller's lookups never hit-test, and would otherwise look up text outside the scope or
   * while disabled.
   */
  const lookupAllowed = (range) => {
    if (!scopeState.enabled) return false
    if (scopeState.scope) {
      const start = range?.startContainer
      const element = start?.nodeType === 1 ? start : start?.parentElement
      const line = element?.closest?.(scopeState.scope)
      if (!line) return false
      scopeState.lastTarget = line
    }
    return true
  }
  api.lookupRange = async (range) => {
    if (!contentRunning || !driver) return false
    // The same gate a pointer lookup meets. 10ten's lookup is a pointer move, so the scope
    // wrappers already refuse it; Hachidori's is a selection plus `scanTextAtSelection`, which
    // never hit-tests, and would otherwise look up text outside the scope or while disabled.
    if (!lookupAllowed(range)) return false
    try {
      return await driver.lookupRange(range)
    } catch (error) {
      report({ check: 'ext-host-lookup-failed', error: describe(error) })
      return false
    }
  }
  /**
   * Read along's lookup of the text from `range` on (`text`, the same characters): the engine's
   * own lookup and pop-up, asked for directly (content.js `lookupText`). `{shown, length}`, or
   * null when this engine cannot, for `lookupRange` instead.
   */
  api.lookupText = async ({ range, text }) => {
    if (!contentRunning || !driver || !range) return { shown: false, length: null }
    if (!lookupAllowed(range)) return { shown: false, length: null }
    try {
      return await driver.lookupText({ range, text: String(text ?? range.toString()) })
    } catch (error) {
      report({ check: 'ext-host-lookup-failed', error: describe(error) })
      return { shown: false, length: null }
    }
  }
  api.matchedRange = () => driver?.matched() ?? null
  api.popupControl = (control) => driver?.popupControl(control ?? {}) ?? false
  api.popupFocusable = () => Boolean(driver?.focusable)
  api.dismiss = () => void driver?.dismiss()
  // Read along's full-screen dictionary: the pop-up over a rectangle, or (null) back beside the word.
  api.placePopup = (rect) => void driver?.place(rect ?? null)
  api.openOptionsPage = () => {
    const url = `${origin}/${descriptor.optionsPage}`
    // Same as `chrome.runtime.openOptionsPage`; from a window without a context of its own the
    // router asks the hub directly.
    void router.upstreamReady
      .then((upstream) => upstream.call('open', { url }))
      .catch((error) => report({ check: 'ext-host-open-failed', error: describe(error) }))
  }
  api.clickAction = () => hub?.clickAction()
  /**
   * The engine's own storage and messages, as a content script of it sees them: what
   * ui/hachidori-languages.ts reads and sends to keep Hachidori in the language being learned.
   */
  api.extension = context
    ? {
        storage: (keys) => context.chrome.storage.local.get(keys),
        send: (message) => context.chrome.runtime.sendMessage(message),
        // Hachidori's reader-options.js, one of its content scripts here: its reading of the flags.
        experimental: (stored) => win.HDReaderOptions?.normaliseExperimental?.(stored) ?? stored
      }
    : null
  api.status = () => (hub ? hub.status() : { ...relay?.status, hub: relay?.status.hub ?? null })
  /**
   * 10ten looks up on bare hover in this window while `on` (the overlay's Look up on hover), as it
   * does by default in a browser: every pointer move looks up, so the pop-up glides from word to
   * word. Kimochi sets its "Show popup" key to Shift (engines.js `tenten-hold-shift`), and with a
   * key set 10ten closes a pop-up the key opened on the next move without it, so a key added to
   * a resting pointer never glides. Its stored settings stay as they are, so the Log and the
   * reader's other windows keep waiting for the key: only the config its background sends this
   * window (`enable`) is read without hold-to-show keys, and sent again when `on` changes.
   */
  let bareHoverOn = false
  let lastEnable = null
  const withBareHover = (message) =>
    bareHoverOn && message?.config && typeof message.config === 'object'
      ? { ...message, config: { ...message.config, holdToShowKeys: [] } }
      : message
  if (context && descriptor.id === 'tenten') {
    context.setInbound((message) => {
      if (message?.type !== 'enable') return message
      lastEnable = message
      return withBareHover(message)
    })
  }
  api.bareHover = (on) => {
    if (!context || descriptor.id !== 'tenten' || Boolean(on) === bareHoverOn) return
    bareHoverOn = Boolean(on)
    report({ check: 'tenten-bare-hover', on: bareHoverOn })
    const sender = { id: context.runtimeId, url: `${origin}/${descriptor.background.script}`, origin }
    if (lastEnable) void context.deliverLocal(withBareHover(lastEnable), sender)
  }

  win.__kimochiExtensionHost = api
  return api
}

/**
 * Save a file an extension page in this window downloads (page.js): native's save dialog
 * (`ext_save_file`) in Kimochi; outside it (the browser harness) an ordinary download from this
 * document, which is not an extension frame and so still has the browser's.
 */
export async function saveDownload(win, name, bytes) {
  const tauri = win.__TAURI__
  if (tauri?.core?.invoke) {
    return tauri.core.invoke('ext_save_file', new Uint8Array(bytes), {
      headers: { 'x-kimochi-filename': encodeURIComponent(name) }
    })
  }
  const url = win.URL.createObjectURL(new win.Blob([bytes]))
  const anchor = win.document.createElement('a')
  anchor.href = url
  anchor.download = name
  anchor.click()
  win.setTimeout(() => win.URL.revokeObjectURL(url), 60000)
  return { saved: true }
}
