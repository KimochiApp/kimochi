/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS host adapter. */
/**
 * What Fushi's extension needs that the other engines' do not. Its files are served as they were
 * published (its licence asks a modified copy to drop the name), so all of it is here.
 *
 * - **Its server.** In a browser it asks a Fushi server for everything, at an address and with a
 *   token kept in its own storage. Here it is given a stand-in address ({@link GATEWAY}), and every
 *   request to that goes to native's `fushi_fetch` (src-tauri/src/reader/fushi.rs), which sends the
 *   ones a dictionary needs to the Fushi the reader chose. No page ever holds its address, token or
 *   key.
 * - **Pictures and fonts** are loaded by URL (`<img>`, `url()`), which no `fetch` sees: they are
 *   asked of the extension's own origin, where native answers them from the server ({@link
 *   mediaReplies}).
 * - **Sounds.** An `<audio>` element loads its URL without `fetch`, so one for the stand-in address
 *   is fetched first and played from a blob ({@link installGatewayAudio}).
 * - **Pop-ups in pop-ups** are frames it only talks to at `chrome-extension://` ({@link
 *   installNestedBridge}).
 * - **Its pop-up's size, style and sound button.** Its app sends them with each look-up; a Fushi
 *   Server doesn't ({@link popupLook}).
 * - **A card's sentence** is read from the text on the page, which is not laid out as a web page's
 *   ({@link installSentences}).
 * - **Scrolling** its pop-up on Linux ({@link installScrollSettling}).
 * - **Answers out of turn.** It draws whatever answer comes last, even to a word already left
 *   ({@link createLookupGuard}).
 */
import { extCommand, platformInfo } from './primitives.js'
import { NULL_BODY } from './frame-network.js'

/** `GATEWAY` in src-tauri/src/reader/fushi.rs. `.invalid` never resolves, so nothing can leak. */
export const GATEWAY = { host: 'fushi.invalid', port: 19633, token: 'kimochi' }
export const GATEWAY_ORIGIN = `http://${GATEWAY.host}:${GATEWAY.port}`

export function isGateway(url) {
  try {
    return new URL(String(url)).origin === GATEWAY_ORIGIN
  } catch {
    return false
  }
}

/** Native's frame: JSON up to the first LF, then the body (as `extension_fetch` answers). */
function unpack(frame) {
  // Another realm's ArrayBuffer is not `instanceof` this one's; some transports send an array.
  const bytes = ArrayBuffer.isView(frame)
    ? new Uint8Array(frame.buffer, frame.byteOffset, frame.byteLength)
    : new Uint8Array(frame)
  const end = bytes.indexOf(10)
  if (end < 0) throw Error('Missing response metadata')
  return { ...JSON.parse(new TextDecoder().decode(bytes.subarray(0, end))), body: bytes.subarray(end + 1) }
}

/** A `fetch` of the stand-in address, answered by the paired server. Rejects as `fetch` does. */
export async function gatewayFetch(win, input, init, { report } = {}) {
  const request = new win.Request(input, init)
  const signal = init?.signal ?? request.signal
  const aborted = () => signal?.reason ?? new win.DOMException('The operation was aborted.', 'AbortError')
  if (signal?.aborted) throw aborted()
  const url = new URL(request.url)
  const invoke = win.__TAURI__?.core?.invoke
  if (typeof invoke !== 'function') throw new TypeError('Failed to fetch: Fushi’s server is reached through Kimochi')
  const body = ['GET', 'HEAD'].includes(request.method) ? null : await request.text()
  const answer = invoke(extCommand(win, 'fushi_fetch'), {
    method: request.method,
    path: url.pathname + url.search,
    body,
    profile: request.headers.get('x-fushi-profile-id')
  })
  let stop
  const stopped = new Promise((_, reject) => {
    stop = () => reject(aborted())
    signal?.addEventListener('abort', stop, { once: true })
  })
  try {
    const reply = unpack(await Promise.race([answer, stopped]))
    const response = new win.Response(NULL_BODY.has(reply.status) ? null : reply.body, {
      status: reply.status,
      statusText: reply.statusText ?? '',
      headers: reply.headers ?? []
    })
    Object.defineProperty(response, 'url', { value: url.href })
    return response
  } catch (error) {
    if (signal?.aborted) throw error
    const why = String(error?.message ?? error)
    // Its path only: a query can hold the word being read.
    report?.({ check: 'fushi-fetch-failed', path: url.pathname, error: why.slice(0, 300) })
    throw new TypeError(`Failed to fetch: ${why}`)
  } finally {
    signal?.removeEventListener('abort', stop)
    // Whichever lost the race may still reject.
    answer.catch(() => {})
    stopped.catch(() => {})
  }
}

/** `new Audio(url)` for the stand-in address: fetched, then played from a blob. */
export function installGatewayAudio(win) {
  const Native = win.Audio
  if (typeof Native !== 'function') return
  function Audio(src) {
    if (src === undefined || !isGateway(src)) return src === undefined ? new Native() : new Native(src)
    const audio = new Native()
    const play = audio.play.bind(audio)
    const pause = audio.pause.bind(audio)
    let turn = 0
    const loaded = win.fetch(String(src)).then(async (response) => {
      if (!response.ok) throw new win.DOMException(`HTTP ${response.status}`, 'NotSupportedError')
      const url = win.URL.createObjectURL(await response.blob())
      const release = () => win.URL.revokeObjectURL(url)
      audio.addEventListener('ended', release, { once: true })
      audio.addEventListener('error', release, { once: true })
      audio.src = url
    })
    loaded.catch(() => {})
    audio.play = async () => {
      const mine = ++turn
      await loaded
      if (mine !== turn) throw new win.DOMException('The play() request was interrupted', 'AbortError')
      return play()
    }
    audio.pause = () => {
      turn += 1
      pause()
    }
    return audio
  }
  Audio.prototype = Native.prototype
  win.Audio = Audio
}

/**
 * The first messages between a pop-up and the frame of one opened inside it. nested-popup-host.js
 * expects the frame's `ready` from `chrome-extension://<id>` and answers there with a port; here
 * the frame has another origin, and WebKit throws at that one ("The string did not match the
 * expected pattern"). So its `ready` is handed on under the origin expected, from a stand-in for
 * the frame's window whose `postMessage` goes where the frame really is. Installed before the
 * content scripts, so this listener hears the message first.
 */
export function installNestedBridge(win, { origin, runtimeId }) {
  win.addEventListener('message', (event) => {
    if (event.origin !== origin || event.data?.__fushiPopupFrame !== true || event.data.type !== 'ready') return
    const frame = [...win.document.querySelectorAll('.fushi-nested-layer iframe')].find(
      (element) => element.contentWindow === event.source
    )
    if (!frame) return
    event.stopImmediatePropagation()
    const target = event.source
    const source = {
      postMessage: (message, _origin, transfer) => target.postMessage(message, targetOrigin(origin), transfer)
    }
    Object.defineProperty(frame, 'contentWindow', { configurable: true, value: source })
    const ready = new win.MessageEvent('message', { data: event.data, origin: `chrome-extension://${runtimeId}` })
    Object.defineProperty(ready, 'source', { value: source })
    win.dispatchEvent(ready)
  })
}

/** A custom scheme's origin is not one `postMessage` can name everywhere; the frame's window is known. */
const targetOrigin = (origin) => (/^https?:/.test(origin) ? origin : '*')

/** Where its scripts are told to load a dictionary's media from: `origin`, not the stand-in address. */
export function mediaReplies(origin) {
  return (message, answer) => {
    if (message?.type !== 'dictMediaConfig') return answer
    return Promise.resolve(answer).then((reply) =>
      reply?.ok && isGateway(reply.base) ? { ...reply, base: origin, token: GATEWAY.token } : reply
    )
  }
}

/** What Fushi's own app sends for its pop-up, at its defaults. Colours are left to the extension's theme. */
const POPUP_LOOK = {
  '--fushi-popup-zoom': '1.0000',
  '--dict-columns': '3',
  '--fushi-radius-card': '12px',
  '--fushi-glass': '1',
  '--fushi-dedup-pitch': '1',
  '--fushi-harmonic-frequency': '1'
}
const POPUP_SIZE = { width: 480, height: 480 }
/**
 * Its pop-up shows a sound button only when told of audio sources, and reads no more of them than that
 * there are some: the server itself picks the sound.
 */
const AUDIO_SOURCES = ['server']
const SIZE_KEY = 'kimochiPopupSize'

/**
 * A look-up's answer with audio sources, and a pop-up size and style, when the server sends none
 * (`audioSources`, `theme`). Without a size the pop-up has no width of its own, so it stretches with its text and grows after it is
 * placed. A size the reader drags or types is sent to the server, which has nowhere to put it, so
 * it is kept in the extension's own storage.
 */
export function popupLook(storage) {
  const size = async () => {
    const saved = await Promise.resolve(storage.get(SIZE_KEY)).catch(() => null)
    const { width, height } = saved?.[SIZE_KEY] ?? {}
    return width > 0 && height > 0 ? { width, height } : POPUP_SIZE
  }
  return (message, answer) => {
    if (message?.type === 'lookup')
      return Promise.resolve(answer).then(async (reply) => {
        if (!reply?.data) return reply
        const data = { audioSources: AUDIO_SOURCES, ...reply.data }
        if (data.theme) return { ...reply, data }
        const { width, height } = await size()
        const theme = {
          ...POPUP_LOOK,
          '--fushi-popup-max-width': `${width}px`,
          '--fushi-popup-max-height': `${height}px`
        }
        return { ...reply, data: { ...data, theme } }
      })
    if (message?.type === 'popupSize')
      return Promise.resolve(answer).then(async (reply) => {
        const [width, height] = [Math.round(message.maxWidth), Math.round(message.maxHeight)]
        if (![404, 405].includes(reply?.status) || !(width > 0 && height > 0)) return reply
        await storage.set({ [SIZE_KEY]: { width, height } })
        return { ok: true, status: 200 }
      })
    return answer
  }
}

/** Its notices of a server it can't use. All are about the Fushi app beside a browser. */
const CONNECTION_NOTICES = [
  'conn_api_off',
  'conn_no_response',
  'conn_unauthorized',
  'conn_forbidden',
  'conn_wrong_service',
  'conn_yomitan_conflict'
]
export const UNREACHABLE = 'Fushi didn’t answer. Check it in Settings → Dictionary.'

/**
 * Why a card was not added. Fushi's pop-up says only that it failed, whatever the reason: a server
 * with no Anki set up looks the same as a closed Anki. `replies` notes what the server answered to
 * a card; `take` hands that over, once, to the toast that follows it ({@link installNotices}).
 */
export function createCardNotices() {
  let notice = null
  return {
    replies(message, answer) {
      if (message?.type !== 'mine') return answer
      notice = null
      return Promise.resolve(answer).then((reply) => {
        notice = cardNotice(reply)
        return reply
      })
    },
    take() {
      const said = notice
      notice = null
      return said
    }
  }
}

function cardNotice(reply) {
  // The route is there only on a Fushi that can add cards.
  if (reply?.status === 404) return '✗ This Fushi can’t add cards. See Settings → Dictionary.'
  // No answer from it at all: closed, or it turned the key or token down.
  if (reply && !reply.ok && !reply.status) return `✗ Card not added. ${UNREACHABLE}`
  if (!reply?.ok) return null
  const { result, message } = reply.data ?? {}
  if (result === 'notConfigured')
    return '✗ Card not added: Anki isn’t set up in Fushi. Choose a deck and note type there.'
  // Kept by Fushi until it can reach Anki: neither failed nor added.
  if (result === 'queued') return 'Fushi saved this card and will add it to Anki later.'
  if (result === 'error' && typeof message === 'string' && message.trim())
    return `✗ Card not added. Fushi says: ${message.trim().slice(0, 300)}`
  return null
}

/** Its toasts, with those notices in words that hold here. After its content scripts are in. */
export function installNotices(win, cards = null) {
  const toast = win.fushiToast
  if (typeof toast !== 'function') return
  win.fushiToast = (text, ...rest) => {
    const card = String(text) === `✗ ${win.fushiT?.('mine_failed')}` ? cards?.take() : null
    if (card) return toast(card, ...rest)
    const said = String(text).replace(/^⚠ /, '')
    const notice = CONNECTION_NOTICES.some((key) => win.fushiT?.(key, { port: GATEWAY.port }) === said)
    // Its third argument makes the toast a link to its own settings, where nothing can be put right.
    return notice ? toast(`⚠ ${UNREACHABLE}`, false, false) : toast(text, ...rest)
  }
}

/**
 * Whether a lookup's answer is still wanted: only the newest one's, and none from before a
 * `cancel()`. Lookups from inside a pop-up carry no `clientSentEpochMs`, and Fushi keeps those in
 * order itself. A dropped answer fails as a closed message channel does, which Fushi takes quietly.
 */
export function createLookupGuard() {
  let newest = 0
  return {
    cancel: () => void (newest += 1),
    replies(message, answer) {
      if (message?.type !== 'lookup' || message.clientSentEpochMs === undefined) return answer
      const mine = ++newest
      return Promise.resolve(answer).then((reply) => {
        if (mine !== newest) throw Error('The message port closed before a response was received.')
        return reply
      })
    }
  }
}

/** Each run of text Kimochi shows to be read: an overlay box, the Text Hooker's card, a Log line, Read along's. */
const READ_TEXT = '[data-ocr-word-box], .hook-card-text, .line, .gd-sentence'
/** What stands among it without being part of it: buttons, hints, marks and notes. */
const NOT_READ = '[data-no-scan], [aria-hidden="true"], .line-media, .line-note, .line-actions'

/**
 * The sentence a card gets, from the text being read alone. Fushi reads outwards from the word to the
 * nearest full stop, within a paragraph (`<p>`); Kimochi's text is in none, so it went on through the
 * whole page, hidden menus and hints included. After its content scripts are in.
 */
export function installSentences(win) {
  const selection = win.fushiSelection
  if (typeof selection?.getSentence !== 'function') return
  const elementOf = (node) => (node?.nodeType === 3 ? node.parentElement : node)
  // Only while it reads a sentence: a look-up still runs on from one box into the next.
  const reader = Object.create(selection, {
    findParagraph: {
      value: (node) => selection.findParagraph(node) ?? elementOf(node)?.closest?.(READ_TEXT) ?? null
    },
    isIgnoredLookupText: {
      value: (node) => selection.isIgnoredLookupText(node) || Boolean(elementOf(node)?.closest?.(NOT_READ))
    }
  })
  const { getSentence } = selection
  selection.getSentence = (node, offset) => getSentence.call(reader, node, offset)
}

/** The elements its pop-ups scroll in: the first one's, and that of one opened inside it. */
const SCROLLERS = new Set(['fushi-popup-host', 'fushi-nested-root'])
const SETTLED_MS = 100

/**
 * Linux: draws a pop-up where it was scrolled to. Fushi scrolls by script, a step per frame, and
 * WebKitGTK can leave the last step undrawn: at the top by its own account, with the first lines
 * still cut off, and as it is at the top, scrolling up does nothing. A pixel away and back, once it
 * has stopped, makes WebKitGTK draw it again.
 */
export function installScrollSettling(win) {
  if (platformInfo(win).os !== 'linux') return
  let timer = null
  let settled = null
  win.document.addEventListener(
    'scroll',
    ({ target }) => {
      if (!SCROLLERS.has(target?.id)) return
      // The move there and back is told of too.
      if (settled?.target === target && settled.top === target.scrollTop) return
      settled = null
      win.clearTimeout(timer)
      timer = win.setTimeout(() => {
        const top = target.scrollTop
        settled = { target, top }
        target.scrollTop = top > 0 ? top - 1 : 1
        target.scrollTop = top
      }, SETTLED_MS)
    },
    { capture: true, passive: true }
  )
}

/** Sections of its settings for things Kimochi does itself or that only a browser has. */
const SETTINGS_CSS = `#connectionCard, #advancedConnection, #sec-subtitle, #sec-subtitle-style, #sec-shortcut,
#sectionNav a[href="#sec-subtitle"], #sectionNav a[href="#sec-subtitle-style"], #sectionNav a[href="#sec-shortcut"] {
  display: none !important;
}`

/**
 * Its pages fill in their text, icons and colours themselves only at `chrome-extension:`
 * (i18n.js, icons.js, theme.js), so the host asks them to.
 */
export function installFushiPage(win, { report }) {
  installGatewayAudio(win)
  installScrollSettling(win)
  const doc = win.document
  const style = doc.createElement('style')
  style.textContent = SETTINGS_CSS
  const dress = () => {
    ;(doc.head ?? doc.documentElement).append(style)
    for (const [name, method] of [
      ['fushiI18n', 'applyToDocument'],
      ['fushiIcons', 'hydrate'],
      ['fushiTheme', 'applyToDocument']
    ]) {
      try {
        win[name]?.[method]?.(doc)
      } catch (error) {
        report({ check: 'fushi-page', step: name, error: String(error?.message ?? error) })
      }
    }
  }
  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', dress, { once: true })
  else dress()
  const refresh = () => {
    // Its language and theme settings, chosen on the page itself.
    try {
      win.fushiI18n?.applyToDocument?.(doc)
      win.fushiTheme?.applyToDocument?.(doc)
    } catch {
      // Told above.
    }
  }
  win.chrome?.storage?.onChanged?.addListener?.((changes, area) => {
    if (area !== 'local') return
    if (['extensionLanguage', 'extensionTheme', 'extensionPalette', 'extensionStyle'].some((key) => key in changes))
      win.setTimeout(refresh, 50)
  })
}

/**
 * What it draws on the page outside its pop-ups' shadow roots; the rest of its page stylesheet is
 * for video sites. Its toast, its pop-up's scrollbar, and its mark over the matched word, not drawn
 * where Kimochi outlines the word; nor its resize grip in the full-screen dictionary, which sizes it.
 * Its pop-up opens without its zoom: Fushi measures it part way
 * through, and so placed it past the window's right edge.
 */
export const PAGE_CSS = `#fushi-toast {
  padding: 10px 16px; border-radius: 10px; font: 500 13px/1.45 system-ui, sans-serif;
  color: #f1f3f4; background: #2b3236; box-shadow: 0 6px 24px rgba(0, 0, 0, 0.35);
  transition: opacity 0.2s ease;
}
#fushi-popup-host {
  transform: none !important;
  background-image: linear-gradient(to left, var(--fushi-host-gutter, transparent) 10px, transparent 10px);
}
#fushi-popup-host::-webkit-scrollbar { width: 10px; height: 10px; background: transparent; }
#fushi-popup-host::-webkit-scrollbar-track,
#fushi-popup-host::-webkit-scrollbar-track-piece,
#fushi-popup-host::-webkit-scrollbar-corner { background: transparent; }
#fushi-popup-host::-webkit-scrollbar-button { display: none; }
#fushi-popup-host::-webkit-scrollbar-thumb {
  min-height: 36px; border: 2px solid transparent; border-radius: 999px;
  background: rgba(128, 128, 128, 0.5) content-box;
}
#fushi-toast[data-visible="0"] { opacity: 0; }
:root:has([data-ocr-theme="transparent"], .gd-sentence) #fushi-highlight-overlay { display: none; }
:root:has(.gd-sentence) #fushi-popup-resize-grip { display: none !important; }`

/**
 * Where the reader's Fushi server stands, from native's answer (`fushi_dictionaries`): how many
 * dictionaries it has (null: it does not say), or why it can't be used (`fushi: …`).
 */
export function fushiReadiness({ dictionaries = null, error = null }) {
  if (error) {
    const why = String(error?.message ?? error).replace(/^fushi: /, '')
    // Native's words when it is for the reader to connect (again): fushi.rs `NOT_PAIRED` and the rest.
    return { phase: /Connect it/.test(why) ? 'setup-needed' : 'failed', message: why }
  }
  if (dictionaries === 0)
    return { phase: 'setup-needed', message: 'Fushi has no dictionaries yet. Add one in Fushi first.' }
  return { phase: 'ready', message: 'Fushi is ready.', ...(dictionaries === null ? {} : { dictionaries }) }
}
