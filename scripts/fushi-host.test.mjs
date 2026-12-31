/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test. */
/**
 * What the extension host does for Fushi alone (host/ext/fushi.js, host/ext/engines.js), and the
 * package Kimochi builds of it (scripts/build-fushi.mjs).
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'
import { assetNames, hostedUrl, packedPath, writeZip } from './build-fushi.mjs'

const root = new URL('../', import.meta.url)
const load = async (entry) => {
  const out = await build({
    entryPoints: [fileURLToPath(new URL(entry, root))],
    bundle: true,
    format: 'esm',
    platform: 'node',
    write: false,
    logLevel: 'silent'
  })
  return import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString('base64')}`)
}
const host = await load('host/ext/fushi.js')
const { ENGINES } = await load('host/ext/engines.js')
const { GATEWAY, GATEWAY_ORIGIN } = host

const frame = (meta, body = '') => {
  const bytes = Buffer.concat([Buffer.from(`${JSON.stringify(meta)}\n`), Buffer.from(body)])
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)
}
const windowWith = (invoke) => ({
  Request,
  Response,
  DOMException,
  URL,
  __TAURI__: invoke ? { core: { invoke } } : undefined
})

test('the stand-in address is the one native answers for, and nothing real', async () => {
  const native = await readFile(new URL('src-tauri/src/reader/fushi.rs', root), 'utf8')
  assert.ok(native.includes(`const GATEWAY: &str = "${GATEWAY_ORIGIN}";`))
  assert.match(GATEWAY.host, /\.invalid$/)
  assert.ok(host.isGateway(`${GATEWAY_ORIGIN}/api/x`))
  for (const other of ['http://fushi.invalid/x', `https://${GATEWAY.host}:${GATEWAY.port}/`, 'nonsense', null])
    assert.ok(!host.isGateway(other), String(other))
  assert.deepEqual(ENGINES.fushi.storagePinned, GATEWAY)
})

test("a request to it is native's, without the token, and its answer a Response", async () => {
  const calls = []
  const win = windowWith(async (command, args) => {
    calls.push([command, args])
    return frame({ status: 200, statusText: 'OK', headers: [['content-type', 'application/json']] }, '{"a":"\\n猫"}')
  })
  const response = await host.gatewayFetch(win, `${GATEWAY_ORIGIN}/api/lookup/dictionary?x=1`, {
    method: 'POST',
    headers: { authorization: 'Basic secret', 'x-fushi-profile-id': '3' },
    body: '{"term":"猫"}'
  })
  assert.deepEqual(await response.json(), { a: '\n猫' })
  assert.match(calls[0][0], /fushi_fetch$/)
  assert.deepEqual(calls[0][1], {
    method: 'POST',
    path: '/api/lookup/dictionary?x=1',
    body: '{"term":"猫"}',
    profile: '3'
  })
})

test('it fails as fetch does: TypeError, the abort reason, and no word in the report', async () => {
  const reports = []
  const report = (entry) => reports.push(entry)
  const down = windowWith(async () => {
    throw 'fushi: Couldn’t reach the Fushi server.'
  })
  await assert.rejects(
    host.gatewayFetch(down, `${GATEWAY_ORIGIN}/api/media/dictionary?path=猫.png`, {}, { report }),
    TypeError
  )
  assert.equal(reports.length, 1)
  assert.ok(!JSON.stringify(reports).includes('猫') && !JSON.stringify(reports).includes('%E7'))
  await assert.rejects(host.gatewayFetch(windowWith(null), `${GATEWAY_ORIGIN}/api/x`, {}), TypeError)
  const never = windowWith(() => new Promise(() => {}))
  // `AbortSignal.timeout` does not keep Node running by itself, and nothing else here does.
  const awake = setTimeout(() => {}, 10000)
  await assert.rejects(host.gatewayFetch(never, `${GATEWAY_ORIGIN}/api/x`, { signal: AbortSignal.timeout(10) }), {
    name: 'TimeoutError'
  })
  clearTimeout(awake)
  assert.equal(reports.length, 1, 'giving up is not a failure of the server')
  // No line break: not a frame, so not half read.
  await assert.rejects(
    host.gatewayFetch(
      windowWith(async () => new ArrayBuffer(4)),
      `${GATEWAY_ORIGIN}/api/x`,
      {}
    )
  )
})

test("media is loaded from the extension's own origin, whatever else is answered as it came", async () => {
  const put = host.mediaReplies('fushi://localhost')
  const reply = { ok: true, base: GATEWAY_ORIGIN, token: 'fmk1.derived' }
  assert.deepEqual(await put({ type: 'dictMediaConfig' }, Promise.resolve(reply)), {
    ok: true,
    base: 'fushi://localhost',
    token: GATEWAY.token
  })
  assert.deepEqual(await put({ type: 'dictMediaConfig' }, { ok: false }), { ok: false })
  assert.equal(put({ type: 'lookup' }, reply), reply)
  assert.equal(put(undefined, reply), reply)
})

test('only the newest lookup is answered, and none from before a cancel', async () => {
  const guard = host.createLookupGuard()
  const lookup = { type: 'lookup', clientSentEpochMs: 1 }
  const first = guard.replies(lookup, Promise.resolve(1))
  const second = guard.replies(lookup, Promise.resolve(2))
  await assert.rejects(first, /port closed/)
  assert.equal(await second, 2)
  const third = guard.replies(lookup, Promise.resolve(3))
  guard.cancel()
  await assert.rejects(third)
  // A pop-up's own lookups are not in that race.
  const nested = guard.replies({ type: 'lookup' }, 'nested')
  guard.cancel()
  assert.equal(await nested, 'nested')
})

test('notices about its app are said for a server; its other toasts are its own', () => {
  const said = []
  const strings = { conn_api_off: 'Fushi API is off', conn_forbidden: 'Allow this device' }
  const win = { fushiToast: (...args) => void said.push(args), fushiT: (key) => strings[key] ?? key }
  host.installNotices(win)
  win.fushiToast('⚠ Fushi API is off', false, true)
  win.fushiToast('⚠ Allow this device', false, false)
  win.fushiToast('✓ Card created', false)
  assert.deepEqual(said, [
    [`⚠ ${host.UNREACHABLE}`, false, false],
    [`⚠ ${host.UNREACHABLE}`, false, false],
    ['✓ Card created', false]
  ])
  assert.doesNotThrow(() => host.installNotices({}))
})

test('a card that was not added says why, where Fushi says only that it failed', async () => {
  const said = []
  const strings = { mine_failed: 'Mining failed', mine_done: 'Card created' }
  const win = { fushiToast: (text) => void said.push(text), fushiT: (key) => strings[key] ?? key }
  const cards = host.createCardNotices()
  host.installNotices(win, cards)
  /** As bridge-shim.js does: ask, then say one or the other. */
  const mine = async (reply) => {
    const { ok, data } = await cards.replies({ type: 'mine' }, Promise.resolve(reply))
    win.fushiToast(ok && data.result === 'success' ? '✓ Card created' : '✗ Mining failed')
    return said.at(-1)
  }
  const result = (data) => ({ ok: true, status: 200, data })
  assert.match(await mine({ ok: false, status: 404, data: null }), /can’t add cards/)
  assert.match(await mine(result({ result: 'notConfigured' })), /isn’t set up in Fushi/)
  assert.match(await mine(result({ result: 'queued' })), /later/)
  assert.match(await mine(result({ result: 'error', message: 'Anki is closed' })), /Fushi says: Anki is closed$/)
  assert.ok((await mine({ ok: false, error: 'Failed to fetch' })).includes(host.UNREACHABLE))
  assert.equal(await mine({ ok: false, status: 500, data: null }), '✗ Mining failed')
  assert.equal(await mine(result({ result: 'success' })), '✓ Card created')
  win.fushiToast('✗ Mining failed')
  assert.equal(said.at(-1), '✗ Mining failed', 'an earlier reason is not said again')
  const other = { ok: false, status: 404 }
  assert.equal(cards.replies({ type: 'favorite' }, other), other)
  win.fushiToast('✗ Mining failed')
  assert.equal(said.at(-1), '✗ Mining failed')
})

test("a pop-up's frame is answered where it is, since WebKit won't post to chrome-extension:", () => {
  class MessageEvent extends Event {
    constructor(type, { data, origin }) {
      super(type)
      this.data = data
      this.origin = origin
    }
  }
  const win = new EventTarget()
  const posted = []
  const real = { postMessage: (...args) => posted.push(args) }
  const element = { contentWindow: real }
  Object.assign(win, { MessageEvent, document: { querySelectorAll: () => [element] } })
  host.installNestedBridge(win, { origin: 'fushi://localhost', runtimeId: 'kimochi-fushi' })
  const heard = []
  win.addEventListener('message', (event) => {
    heard.push(event.origin)
    if (event.origin !== 'chrome-extension://kimochi-fushi' || element.contentWindow !== event.source) return
    element.contentWindow.postMessage('connect', 'chrome-extension://kimochi-fushi', ['port'])
  })
  const send = (data, origin, source = real) => {
    const event = new MessageEvent('message', { data, origin })
    event.source = source
    win.dispatchEvent(event)
  }
  const ready = { __fushiPopupFrame: true, type: 'ready' }
  send(ready, 'https://elsewhere.example')
  send(ready, 'fushi://localhost', {})
  assert.deepEqual(posted, [], 'neither another origin nor a frame that is not a pop-up')
  send(ready, 'fushi://localhost')
  assert.deepEqual(posted, [['connect', '*', ['port']]])
  assert.equal(heard.at(-1), 'chrome-extension://kimochi-fushi')
})

test('a look-up without a size gets one, which the reader can change', async () => {
  const kept = {}
  const storage = {
    get: async (key) => (key in kept ? { [key]: kept[key] } : {}),
    set: async (values) => void Object.assign(kept, values)
  }
  const look = host.popupLook(storage)
  const lookup = (data) => look({ type: 'lookup' }, Promise.resolve({ ok: true, data }))
  const width = async () => (await lookup({ popupJson: '[]' })).data.theme['--fushi-popup-max-width']
  assert.equal(await width(), '480px')
  const resize = { type: 'popupSize', maxWidth: 600.4, maxHeight: 420 }
  assert.deepEqual(await look(resize, { ok: false, status: 405 }), { ok: true, status: 200 })
  assert.equal(await width(), '600px')
  const theme = { '--fushi-popup-max-width': '300px' }
  assert.deepEqual((await lookup({ theme })).data.theme, theme, "a server's own is left alone")
  const sources = async (data) => (await lookup(data)).data.audioSources
  assert.ok((await sources({ theme })).length, 'without any, its pop-up has no sound button')
  assert.deepEqual(await sources({ theme, audioSources: [] }), [], 'the app says when it has none')
  assert.deepEqual(await look(resize, { ok: false, status: 500 }), { ok: false, status: 500 })
  assert.equal(await lookup(null).then((reply) => reply.data), null)
  const other = {}
  assert.equal(look({ type: 'mine' }, other), other)
})

test('a card gets the picture on screen only while screenshots are on', async () => {
  const { Hub } = await load('host/ext/hub.js')
  const card = { type: 'mine', fields: {} }
  assert.ok(ENGINES.fushi.minePicture(card))
  const made = async (setting) => {
    const hub = {
      invoke: async (command, args) => {
        assert.deepEqual([command, args], ['settings_get', { key: 'cardScreenshot' }])
        if (setting instanceof Error) throw setting
        return setting
      },
      captureVisibleTab: async () => 'data:image/jpeg;base64,AAAA'
    }
    return Hub.prototype.withPicture.call(hub, card)
  }
  assert.deepEqual(await made({ enabled: false }), card)
  for (const on of [{ enabled: true }, null, Error('unreadable')])
    assert.deepEqual(await made(on), { ...card, screenshotBase64: 'AAAA' })
})

test("a card's sentence stops at the text being read; a look-up still runs on", () => {
  const box = { name: 'box' }
  const text = (inside) => ({
    nodeType: 3,
    parentElement: { closest: (selector) => inside.find(([part]) => selector.includes(part))?.[1] ?? null }
  })
  const selection = {
    findParagraph: (node) => node.paragraph ?? null,
    isIgnoredLookupText: (node) => node.furigana === true,
    getSentence(node) {
      return { within: this.findParagraph(node), skips: this.isIgnoredLookupText(node) }
    }
  }
  host.installSentences({ fushiSelection: selection })
  const line = text([['.hook-card-text', box]])
  assert.deepEqual(selection.getSentence(line, 0), { within: box, skips: false })
  assert.equal(selection.findParagraph(line), null)
  assert.deepEqual(selection.getSentence({ ...line, paragraph: 'p' }, 0).within, 'p', 'its own comes first')
  assert.ok(selection.getSentence(text([['[data-no-scan]', {}]]), 0).skips)
  assert.ok(selection.getSentence({ ...line, furigana: true }, 0).skips)
  host.installSentences({})
})

test('on Linux a pop-up that stopped scrolling is moved a pixel and back, once', () => {
  const session = (os) => {
    let heard = null
    let due = null
    const win = {
      __KIMOCHI_PLATFORM__: { os },
      document: { addEventListener: (type, listener) => type === 'scroll' && (heard = listener) },
      setTimeout: (run) => ((due = run), 1),
      clearTimeout: () => (due = null)
    }
    host.installScrollSettling(win)
    return {
      scroll: (target) => heard?.({ target }),
      settle: () => (due?.(), (due = null)),
      waiting: () => !!due,
      heard
    }
  }
  assert.equal(session('macos').heard, null)
  const linux = session('linux')
  const moves = []
  let top = 0
  const popup = {
    id: 'fushi-popup-host',
    get scrollTop() {
      return top
    },
    set scrollTop(to) {
      moves.push((top = to))
    }
  }
  linux.scroll({ id: 'log', scrollTop: 0 })
  assert.ok(!linux.waiting(), 'nothing but its pop-ups')
  linux.scroll(popup)
  linux.settle()
  assert.deepEqual(moves, [1, 0])
  linux.scroll(popup)
  assert.ok(!linux.waiting(), 'its own move is not another scroll')
  top = 40
  linux.scroll(popup)
  linux.settle()
  assert.deepEqual(moves, [1, 0, 39, 40])
})

test('readiness: connect it, add a dictionary, or say what is wrong', () => {
  const { fushiReadiness } = host
  assert.equal(fushiReadiness({ dictionaries: 6 }).phase, 'ready')
  assert.equal(fushiReadiness({}).phase, 'ready', 'a server that does not say is not a server without')
  assert.equal(fushiReadiness({ dictionaries: 0 }).phase, 'setup-needed')
  assert.equal(
    fushiReadiness({ error: "fushi: Kimochi isn't connected. Connect it in Settings." }).phase,
    'setup-needed'
  )
  const down = fushiReadiness({ error: "fushi: Couldn't reach the Fushi server." })
  assert.deepEqual(down, { phase: 'failed', message: "Couldn't reach the Fushi server." })
})

test('its files are served as published: no patches, and the scripts named are the ones it ships', async () => {
  const patches = await readFile(new URL('host/ext/patches.json', root), 'utf8')
  // ADDITIONAL_TERMS.md: a modified copy must be renamed.
  assert.ok(!/"engine":\s*"fushi"/.test(patches))
  const files = JSON.parse(await readFile(new URL('extensions/fushi.sha256.json', root), 'utf8'))
  const { background, contentScripts, offscreen, optionsPage } = ENGINES.fushi
  for (const file of [background.script, ...background.imports, ...contentScripts, offscreen, optionsPage])
    assert.ok(files[file], file)
  assert.ok(files['LICENSE'] && files['ADDITIONAL_TERMS.md'], 'the notices travel with it')
  const release = new URL('extensions/fushi/background.js', root)
  if (!existsSync(release)) return
  const listed = /importScripts\(([^)]*)\)/.exec(await readFile(release, 'utf8'))[1].match(/[\w./-]+\.js/g)
  assert.deepEqual(background.imports, listed)
})

test('the package is the extension and its terms, named by tag and commit, the same every time', () => {
  assert.equal(packedPath('tools/browser-extension/background.js'), 'background.js')
  assert.equal(packedPath('fushi/lib/main.dart'), null)
  const at = { tag: 'v3.4.2', commit: 'dc08f81f08b3ddea61478a5a9043da1c5c5f0189' }
  const names = Object.values(assetNames(at))
  assert.ok(names.includes('fushi-v3.4.2-dc08f81f08b3-chrome.zip'), names.join())
  assert.equal(hostedUrl(at, 'x.zip'), 'https://downloads.kimochiapp.com/extensions/fushi/v3.4.2/x.zip')
  const files = [{ name: 'a.txt', data: Buffer.from('a') }]
  assert.deepEqual(writeZip(files), writeZip(files))
})
