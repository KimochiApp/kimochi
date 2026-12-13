// Kimochi browser extension: the service worker.
//
// It owns the one WebSocket to the Kimochi app (bridge.js) and everything that needs extension
// privileges: injecting the page script, taking the tab's screenshot, and fetching an image's
// own bytes from any site. The page script (content.js) owns the page: picking, the boxes, the
// toolbar, and noticing when the picked element changes.
//
// Per tab: the page script holds a long-lived port named "kimochi". Over it the page asks for
// scans ({type: "scan"}) and the worker answers with Kimochi's results; app-wide news (connected,
// settings, Kimochi left browser mode) goes to every open port.

import { Bridge } from './bridge.js'

const MAX_SIDE = 4096
/** No more than this many pixels go to Kimochi, however the picture is shaped (a long strip). */
const MAX_PIXELS = 12_000_000

/** tabId -> { port, busy, queued, hashes } (hashes: picture id -> its last fingerprint) */
const tabs = new Map()
const windowActivation = new Map()
let captureQueue = Promise.resolve()
let lastCaptureAt = -Infinity

chrome.tabs.onActivated.addListener(({ windowId }) =>
  windowActivation.set(windowId, (windowActivation.get(windowId) ?? 0) + 1)
)
chrome.windows.onRemoved.addListener((windowId) => windowActivation.delete(windowId))

const bridge = new Bridge({
  onStatus: (status) => broadcast({ type: 'status', status }),
  onSettings: (settings) => broadcast({ type: 'settings', settings, css: bridge.css }),
  onEnded: () => broadcast({ type: 'ended' }),
  onSessions: (sessions) => broadcast({ type: 'sessions', sessions }),
  onEngines: (engines) => broadcast({ type: 'engines', engines }),
  onReply: (message) => broadcast(message),
  // Kimochi's Read again follows the current reading tab, even after switching tabs.
  onRescan: async () => {
    const [current] = await chrome.tabs.query({ active: true, lastFocusedWindow: true }).catch(() => [])
    const tab = tabs.get(current?.id)
    tab?.port.postMessage({ type: 'rescan' })
  }
})

function broadcast(message) {
  for (const tab of tabs.values()) {
    try {
      tab.port.postMessage(message)
    } catch {
      // A port whose page went away; onDisconnect removes it.
    }
  }
}

/** The page script, and the hook in the page's own world that tells it when a canvas is drawn on. */
async function inject(tabId) {
  await chrome.scripting.executeScript({ target: { tabId }, files: ['draws.js'], world: 'MAIN' })
  await chrome.scripting.executeScript({ target: { tabId }, files: ['content.js'] })
}

chrome.action.onClicked.addListener(async (tab) => {
  if (!tab.id) return
  try {
    await inject(tab.id)
    await chrome.tabs.sendMessage(tab.id, { type: 'activate' })
  } catch (error) {
    // chrome:// pages, the Web Store and PDFs refuse scripts.
    console.warn('Kimochi: cannot run on this page', error)
    await chrome.action.setBadgeText({ tabId: tab.id, text: '✕' })
    await chrome.action.setBadgeBackgroundColor({ tabId: tab.id, color: '#888' })
    setTimeout(() => chrome.action.setBadgeText({ tabId: tab.id, text: '' }), 2000)
  }
})

chrome.runtime.onConnect.addListener((port) => {
  if (port.name !== 'kimochi' || !port.sender?.tab?.id) return
  const tabId = port.sender.tab.id
  const tab = { port, id: tabId, busy: false, queued: null, cancelledThrough: 0, hashes: new Map(), frames: new Map() }
  tabs.set(tabId, tab)
  bridge.retain()
  port.postMessage({ type: 'status', status: bridge.status })
  if (bridge.settings) port.postMessage({ type: 'settings', settings: bridge.settings, css: bridge.css })
  if (bridge.sessions) port.postMessage({ type: 'sessions', sessions: bridge.sessions })
  if (bridge.engines) port.postMessage({ type: 'engines', engines: bridge.engines })
  updateBadge(tabId, true)

  port.onMessage.addListener((message) => {
    if (message.type === 'popup') {
      void popupRequest(tab, message)
    } else if (message.type === 'release-frame') {
      tab.frames.delete(message.id)
    } else if (message.type === 'scan') {
      requestScan(tabId, message)
    } else if (message.type === 'cancel-scan') {
      tab.cancelledThrough = Math.max(tab.cancelledThrough, message.id)
      if (tab.queued?.id <= tab.cancelledThrough) tab.queued = null
    } else if (message.type === 'connect') bridge.connectNow()
    else if (message.type === 'stop') {
      tab.hashes.clear()
      if (tabs.size === 1) bridge.send({ type: 'stop' })
    } else if (message.type === 'forget') tab.hashes.clear()
    // Session requests and Open Kimochi go straight to Kimochi.
    else if (['page', 'assign', 'createSession', 'renameSession', 'show', 'setEngine'].includes(message.type))
      bridge.send(message)
    else if (message.type === 'remember-target') rememberTarget(tabId, message.signature)
    else if (message.type === 'forget-target') rememberTarget(tabId, null)
  })
  port.onDisconnect.addListener(() => {
    if (tabs.get(tabId)?.port === port) tabs.delete(tabId)
    bridge.release()
    updateBadge(tabId, false)
  })
})

// Only the tab that received the OCR result can mine its matching capture.
async function popupRequest(tab, { id, command, args }) {
  let reply
  try {
    if (!bridge.settings?.dictionaryPopup) throw new Error('Update Kimochi to use the dictionary')
    if (command === 'anki_add_note') {
      args.png = tab.frames.get(args.browserFrame)
      if (!args.png) throw new Error('Read this picture again before adding a card')
    }
    const { value } = await bridge.request('popup', { command, args })
    reply = { value }
  } catch (error) {
    reply = { error: error.message }
  }
  if (tabs.get(tab.id) === tab) tab.port.postMessage({ type: 'popup-reply', id, ...reply })
}

function updateBadge(tabId, on) {
  chrome.action.setBadgeText({ tabId, text: on ? 'on' : '' }).catch(() => {})
  if (on) chrome.action.setBadgeBackgroundColor({ tabId, color: '#d6455d' }).catch(() => {})
}

/** One scan in flight per tab; a request arriving meanwhile replaces any queued one. */
function requestScan(tabId, request) {
  const tab = tabs.get(tabId)
  if (!tab) return
  if (tab.busy) {
    tab.queued = request
    return
  }
  tab.busy = true
  runScan(tab, request)
    .catch((error) => {
      if (tabs.get(tabId) === tab)
        tab.port.postMessage({ type: 'error', id: request.id, message: String(error?.message ?? error) })
    })
    .finally(() => {
      tab.busy = false
      const next = tab.queued
      tab.queued = null
      if (next && tabs.get(tabId) === tab) requestScan(tabId, next)
    })
}

async function runScan(tab, request) {
  const started = performance.now()
  const current = () => tabs.get(tab.id) === tab && request.id > tab.cancelledThrough
  let bitmap
  try {
    bitmap = await grab(tab, request)
  } finally {
    // The page hid its boxes for the screenshot; it can show them again.
    if (tabs.get(tab.id) === tab) tab.port.postMessage({ type: 'captured', id: request.id })
  }
  if (!bitmap || !current()) {
    bitmap?.close()
    return
  }
  const hash = fingerprint(bitmap)
  // Auto updates only reach Kimochi when the pixels changed. Kept per picture: with two pages in
  // view, one tab-wide fingerprint would compare each page with the other and never match.
  if (request.reason === 'auto' && !request.fresh && hash === tab.hashes.get(request.pic)) {
    bitmap.close()
    tab.port.postMessage({ type: 'unchanged', id: request.id })
    return
  }
  const { base64, width, height } = await encode(bitmap)
  if (!current()) return
  tab.port.postMessage({ type: 'reading', id: request.id })
  const result = await bridge.request('scan', {
    reason: request.reason,
    page: request.page,
    session: request.session,
    width,
    height,
    png: base64
  })
  if (!current()) return
  // Keep the original capture for each visible picture. The page releases
  // it when that picture leaves the overlay or gets a new OCR result.
  tab.frames.set(request.id, base64)
  tab.hashes.set(request.pic, hash)
  if (tab.hashes.size > 50) tab.hashes.delete(tab.hashes.keys().next().value)
  tab.port.postMessage({
    type: 'result',
    id: request.id,
    bytes: base64.length,
    region: request.region,
    result,
    ms: Math.round(performance.now() - started)
  })
}

/**
 * The picture to read, as an ImageBitmap.
 *
 * An <img> is read from its own bytes at full resolution, so all of it is read even when part is
 * scrolled away (the worker's fetch may cross origins). Anything else, or an image whose bytes
 * can't be had, is cut from a screenshot of the tab: `request.rect` is the visible part in CSS
 * pixels, `request.viewport` the page's viewport size.
 */
async function grab(tab, request) {
  if (request.src) {
    try {
      const response = await fetch(request.src, { credentials: 'include' })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      return await createImageBitmap(await response.blob())
    } catch (error) {
      // The page reads it off a screenshot instead (content.js).
      console.debug('Kimochi: could not fetch the picture', request.src.slice(0, 120), error)
      throw new Error('fetch-failed')
    }
  }
  if (!request.rect) throw new Error('Nothing to read')
  const dataUrl = await captureTab(tab, request.id)
  if (!dataUrl) return null
  const shot = await createImageBitmap(await (await fetch(dataUrl)).blob())
  if (request.fullTab) return shot
  const scale = shot.width / request.viewport.width
  const { x, y, width, height } = request.rect
  const sx = Math.max(0, Math.round(x * scale))
  const sy = Math.max(0, Math.round(y * scale))
  const sw = Math.min(shot.width - sx, Math.round(width * scale))
  const sh = Math.min(shot.height - sy, Math.round(height * scale))
  try {
    if (sw < 4 || sh < 4) throw new Error('That part of the page is off screen')
    return await createImageBitmap(shot, sx, sy, sw, sh)
  } finally {
    shot.close()
  }
}

function captureTab(tab, requestId) {
  // Chrome allows two captures per second across the extension, including different tabs.
  const capture = captureQueue.then(async () => {
    const delay = 550 - (performance.now() - lastCaptureAt)
    if (delay > 0) await new Promise((resolve) => setTimeout(resolve, delay))
    if (tabs.get(tab.id) !== tab || requestId <= tab.cancelledThrough) return null
    return captureActiveTab(tab)
  })
  captureQueue = capture.catch(() => {})
  return capture
}

async function captureActiveTab(tab) {
  // Chrome snapshots whichever tab is active in the window. Check again before using the
  // pixels, including when the reader switched away and back while capture was pending.
  const before = await chrome.tabs.get(tab.id)
  const { windowId } = before
  const activation = windowActivation.get(windowId)
  if (!before.active || tabs.get(tab.id) !== tab) throw new Error('tab-inactive')
  lastCaptureAt = performance.now()
  const dataUrl = await chrome.tabs.captureVisibleTab(windowId, { format: 'png' })
  const after = await chrome.tabs.get(tab.id)
  if (
    !after.active ||
    after.windowId !== windowId ||
    after.url !== before.url ||
    windowActivation.get(windowId) !== activation ||
    tabs.get(tab.id) !== tab
  )
    throw new Error('tab-inactive')
  return dataUrl
}

/** A coarse 16x16 luminance signature, to tell whether a re-read would see anything new. */
function fingerprint(bitmap) {
  const canvas = new OffscreenCanvas(16, 16)
  const context = canvas.getContext('2d', { willReadFrequently: true })
  context.drawImage(bitmap, 0, 0, 16, 16)
  const { data } = context.getImageData(0, 0, 16, 16)
  let signature = `${bitmap.width}x${bitmap.height}:`
  for (let i = 0; i < data.length; i += 4) {
    const luma = (data[i] * 3 + data[i + 1] * 6 + data[i + 2]) / 10
    signature += String.fromCharCode(65 + Math.round(luma / 16))
  }
  return signature
}

async function encode(bitmap) {
  const longest = Math.max(bitmap.width, bitmap.height)
  const scale = Math.min(1, MAX_SIDE / longest, Math.sqrt(MAX_PIXELS / (bitmap.width * bitmap.height)))
  const width = Math.max(1, Math.round(bitmap.width * scale))
  const height = Math.max(1, Math.round(bitmap.height * scale))
  const canvas = new OffscreenCanvas(width, height)
  const context = canvas.getContext('2d')
  // Transparent images (PNG speech bubbles) read better on white than on black.
  context.fillStyle = '#fff'
  context.fillRect(0, 0, width, height)
  context.drawImage(bitmap, 0, 0, width, height)
  bitmap.close()
  const blob = await canvas.convertToBlob({ type: 'image/png' })
  const bytes = new Uint8Array(await blob.arrayBuffer())
  let binary = ''
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000))
  }
  return { base64: btoa(binary), width, height }
}

// ------------------------------------------------------------------ the next page

/**
 * The picture each reading tab picked, as where it sits in its page (content.js `signatureOf`):
 * after a full page load on the same site with Auto on, the page script comes back by itself and
 * looks for the picture in the same place (a gallery's next image, a reader's next page). Kept in
 * session storage, which outlives this worker but not the browser.
 */
const targetKey = (tabId) => `target:${tabId}`

function rememberTarget(tabId, signature) {
  const key = targetKey(tabId)
  const write = signature ? chrome.storage.session.set({ [key]: signature }) : chrome.storage.session.remove(key)
  write.catch(() => {})
}

chrome.tabs.onUpdated.addListener(async (tabId, change, tab) => {
  if (change.status !== 'complete' || tabs.has(tabId) || !tab.url) return
  const key = targetKey(tabId)
  const signature = (await chrome.storage.session.get(key).catch(() => ({})))[key]
  if (!signature?.auto) return
  let origin
  try {
    origin = new URL(tab.url).origin
  } catch {
    return
  }
  // Another site: this tab has moved on.
  if (origin !== signature.origin) {
    rememberTarget(tabId, null)
    return
  }
  try {
    await inject(tabId)
    await chrome.tabs.sendMessage(tabId, { type: 'resume', signature })
  } catch (error) {
    console.debug('Kimochi: could not come back to this page', error)
  }
})

chrome.tabs.onRemoved.addListener((tabId) => rememberTarget(tabId, null))
