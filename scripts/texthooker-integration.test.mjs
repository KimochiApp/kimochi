import test, { after } from 'node:test'
const cleanupHosts = []
after(async () => {
  for (const cleanup of cleanupHosts) await cleanup()
})
import assert from 'node:assert/strict'
import { build } from 'esbuild'
import { fileURLToPath } from 'node:url'
const root = fileURLToPath(new URL('../', import.meta.url))
const ENV_KEY = '__kimochiReaderTestEnv'
let bundled
function bundle() {
  bundled ??= build({
    stdin: {
      contents: `export * from './frontend/texthooker/host'; export * as bridge from './frontend/texthooker/bridge'; export * as routing from './frontend/texthooker/source-sessions'; export * as readerSettings from './frontend/texthooker/lib/settings';`,
      resolveDir: root
    },
    bundle: true,
    write: false,
    format: 'esm',
    platform: 'node',
    alias: { '@texthooker': `${root}frontend/texthooker`, '@ui': `${root}ui` },
    plugins: [
      {
        name: 'native-test-transport',
        setup(builder) {
          builder.onResolve({ filter: /^(?:@tauri-apps\/)|bridge\/settings$/ }, (args) => ({
            path: args.path,
            namespace: 'mock'
          }))
          // Measuring a card needs a page to draw it in.
          builder.onResolve({ filter: /lib\/notebookCardSize$/ }, (args) => ({
            path: args.path,
            namespace: 'card-size'
          }))
          builder.onLoad({ filter: /.*/, namespace: 'card-size' }, () => ({
            contents: 'export const notebookCardSize = () => ({ width: 320, height: 200 })'
          }))
          builder.onLoad({ filter: /.*/, namespace: 'mock' }, () => ({
            contents: `const env=globalThis[${JSON.stringify(ENV_KEY)}]; export const {listen,emit,invoke,writeText,getSetting,setSetting,onSettingsChange,BaseDirectory,exists,mkdir,readTextFile,writeTextFile,readFile,writeFile,remove,rename,open,save,getCurrentWindow}=env;`
          }))
        }
      }
    ]
  }).then((built) => built.outputFiles[0].text)
  return bundled
}
async function harness(initial = {}, persistedFiles = new Map(), options = {}) {
  const settings = {
    yomitanSettings: { popupType: 'builtin', customApiUrl: '' },
    ...initial
  }
  const files = new Map(persistedFiles)
  const listeners = new Map()
  const env = {
    settings,
    files,
    failAcknowledgment: false,
    async listen(name, fn) {
      const set = listeners.get(name) || new Set()
      set.add(fn)
      listeners.set(name, set)
      return () => set.delete(fn)
    },
    async emit(name, payload) {
      for (const fn of listeners.get(name) || []) fn({ payload })
    },
    async getSetting(key, fallback) {
      return structuredClone(settings[key] ?? fallback)
    },
    async setSetting(key, value) {
      if (env.failAcknowledgment && key === 'texthookerIngestedHistory')
        throw Error('simulated acknowledgement failure')
      settings[key] = structuredClone(value)
      await env.emit('settings:changed', { key, value })
    },
    onSettingsChange(fn) {
      const wrapped = (e) => fn(e.payload.key, e.payload.value)
      void env.listen('settings:changed', wrapped)
      return () => listeners.get('settings:changed')?.delete(wrapped)
    },
    invoked: [],
    holds: [],
    /** What reached the clipboard (`writeText`, plugin-clipboard-manager). */
    copied: [],
    async writeText(text) {
      env.copied.push(text)
    },
    /** What the Log sent the reading history (`reading_history_append`). */
    history: [],
    async invoke(command, args) {
      env.invoked.push(command)
      if (command === 'hide_popover') return
      if (command === 'history_merge_reset') return
      if (command === 'profile_current') return { key: null, root: options.profileRoot ?? '' }
      if (command === 'boot_log_bundle' && options.bootBundle) return options.bootBundle()
      if (command === 'sync_local_changed') return
      if (command === 'reading_history_append') {
        env.history.push(...structuredClone(args.events))
        return args.events.length
      }
      if (command === 'sync_hold_ready') {
        env.holds.push(args.id)
        return
      }
      if (command === 'reader_settings_patch')
        return env.setSetting('superTexthooker', {
          ...settings.superTexthooker,
          ...args.patch
        })
      throw Error(`Unexpected native command ${command}`)
    },
    BaseDirectory: { AppLocalData: 1 },
    async exists(path) {
      return files.has(path)
    },
    async mkdir(path) {
      files.set(path, 'directory')
    },
    async readTextFile(path) {
      if (options.beforeRead) await options.beforeRead(path)
      if (!files.has(path)) throw Error('missing')
      return files.get(path)
    },
    async writeTextFile(path, value) {
      files.set(path, value)
    },
    async readFile(path) {
      return files.get(path)
    },
    async writeFile(path, bytes) {
      files.set(path, bytes)
    },
    async remove(path, options) {
      files.delete(path)
      if (options?.recursive) for (const key of [...files.keys()]) if (key.startsWith(`${path}/`)) files.delete(key)
    },
    async rename(from, to) {
      files.set(to, files.get(from))
      files.delete(from)
    },
    async open() {
      return null
    },
    async save() {
      return null
    },
    getCurrentWindow() {
      return { label: 'log' }
    }
  }
  // One esbuild bundle per file, not per harness: the mock transport reads its environment from
  // a fixed global at module initialisation, and each harness imports a fresh copy of the same
  // bundle (a unique trailing comment keeps the data: URLs distinct) after pointing that global
  // at its own env. Bundling the reader a dozen times was most of this file's run time.
  globalThis[ENV_KEY] = env
  const built = await bundle()
  // Real owner modules + cross-window protocol; only filesystem and Tauri I/O are replaced.
  const api = await import(
    `data:text/javascript;base64,${Buffer.from(`${built}\n//${crypto.randomUUID()}`).toString('base64')}`
  )
  if (options.duringBoot) await options.duringBoot(api, env)
  await api.startHost()
  await api.bridge.initializeClient()
  cleanupHosts.push(() => api.bridge.call('stats', 'resetStats', []))
  return {
    ...env,
    env,
    api,
    snapshot: () => api.bridge.getSnapshot(),
    call: api.bridge.call,
    drain: () => api.enqueue(async () => undefined)
  }
}
const source = (name, appName = 'OpenEmu') => ({
  type: 'window',
  name,
  appName
})
const entry = (id, name, text = '猫が好きです') => ({
  id,
  source: source(name),
  text,
  timestamp: Number(id) || 1
})

test('OCR intake routes to window sessions, preserves manual selection, and never replays acknowledged history', async () => {
  const h = await harness()
  await h.setSetting('scannedTextHistory', [entry('1', 'Game A')])
  await h.drain()
  assert.equal(h.snapshot().sessions.sessions.find((s) => s.id === h.snapshot().sessions.activeId).name, 'Game A')
  assert.equal(h.snapshot().lines.length, 1)
  const a = h.snapshot().sessions.activeId
  const manual = await h.call('sessions', 'createSession', ['Chapter 2'])
  await h.setSetting('scannedTextHistory', [entry('2', 'Game A', '次の台詞'), entry('1', 'Game A')])
  await h.drain()
  assert.equal(h.snapshot().sessions.activeId, manual.id)
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['次の台詞']
  )
  await h.setSetting('scannedTextHistory', [entry('3', 'Game B')])
  await h.drain()
  assert.notEqual(h.snapshot().sessions.activeId, manual.id)
  await h.setSetting('lastSelectedSource', source('Game A'))
  await h.drain()
  assert.equal(h.snapshot().sessions.activeId, manual.id, 'explicit choice is remembered for the source')
  await h.call('sessions', 'switchSession', [a])
  assert.equal(h.snapshot().lines.length, 1, 'original session remains intact')
  await h.setSetting('scannedTextHistory', [entry('1', 'Game A')])
  await h.drain()
  assert.equal(h.snapshot().lines.length, 1)
  assert.ok(h.files.has(`sessions/${a}/lines.json`))
  await h.call('stats', 'resetStats')
})

test('Gaming Mode with the screen chosen: each game gets its own session, and a chosen session is kept', async () => {
  // #312. The screen has no session of its own; native names the game being played instead
  // (`sessionSource` in the state, and as each reading's source).
  const h = await harness()
  const screen = { type: 'display', name: 'Screen', sourceId: 'gamescope:display:0' }
  const game = (name) => ({ type: 'window', name, appName: name, sourceId: 'gamescope:display:0' })
  const active = () => h.snapshot().sessions.sessions.find((s) => s.id === h.snapshot().sessions.activeId).name
  await h.setSetting('lastSelectedSource', screen)
  await h.emit('state', { source: screen, sessionSource: game('ATRI') })
  await h.drain()
  assert.equal(active(), 'ATRI')
  await h.setSetting('scannedTextHistory', [{ id: '1', source: game('ATRI'), text: '猫が好きです', timestamp: 1 }])
  await h.drain()
  // The second game comes to the front: its lines go to a session of its own.
  await h.emit('state', { source: screen, sessionSource: game('Higurashi') })
  await h.drain()
  assert.equal(active(), 'Higurashi')
  await h.setSetting('scannedTextHistory', [
    { id: '2', source: game('Higurashi'), text: '次の台詞', timestamp: 2 },
    { id: '1', source: game('ATRI'), text: '猫が好きです', timestamp: 1 }
  ])
  await h.drain()
  assert.equal(active(), 'Higurashi')
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['次の台詞']
  )
  // A session chosen by hand for this game stays through further state events and readings.
  const manual = await h.call('sessions', 'createSession', ['Chapter 2'])
  await h.emit('state', { source: screen, sessionSource: game('Higurashi') })
  await h.setSetting('scannedTextHistory', [
    { id: '3', source: game('Higurashi'), text: 'もう一つ', timestamp: 3 },
    { id: '2', source: game('Higurashi'), text: '次の台詞', timestamp: 2 }
  ])
  await h.drain()
  assert.equal(h.snapshot().sessions.activeId, manual.id)
  // No game in front: the screen alone moves nothing.
  await h.emit('state', { source: screen, sessionSource: null })
  await h.drain()
  assert.equal(h.snapshot().sessions.activeId, manual.id)
  await h.call('stats', 'resetStats')
})

test('notebook edits and images use the owner and survive a session round trip', async () => {
  const h = await harness()
  const original = h.snapshot().sessions.activeId
  const person = await h.call('notebook', 'createPerson', [{ family: '田中', given: '花子' }])
  await h.call('notebook', 'addNote', [person.id, '幼なじみ'])
  await h.call('notebook', 'attachImage', [person.id, [1, 2, 3], 'png'])
  await h.call('sessions', 'createSession', ['Other'])
  assert.equal(h.snapshot().notebook.entries.length, 0)
  await h.call('sessions', 'switchSession', [original])
  assert.equal(h.snapshot().notebook.entries[0].notes[0].text, '幼なじみ')
  assert.equal(h.snapshot().notebook.entries[0].images.length, 1)
})

test("the overlay is told what the session's Notebook has, and gets an entry's card (#496)", async () => {
  const h = await harness()
  const told = []
  const cards = []
  await h.env.listen('notebook:terms', (event) => told.push(event.payload.patterns.map((p) => p.text)))
  await h.env.listen('notebook:card', (event) => cards.push(event.payload))
  const original = h.snapshot().sessions.activeId
  const person = await h.call('notebook', 'createPerson', [{ family: '田中', given: '花子' }])
  assert.ok(told.at(-1).includes('田中花子'))
  await h.emit('notebook:card-request', { id: 'a', entryId: person.id })
  await h.emit('notebook:card-request', { id: 'b', entryId: 'gone' })
  await new Promise((resolve) => setTimeout(resolve, 20))
  assert.equal(cards.find((card) => card.id === 'a').card.entry.displayName, '田中 花子')
  assert.equal(cards.find((card) => card.id === 'a').card.height, 200)
  assert.equal(cards.find((card) => card.id === 'b').card, null)
  // Another session's Notebook is another list, and an overlay that starts late asks for it.
  await h.call('sessions', 'createSession', ['Other'])
  assert.deepEqual(told.at(-1), [])
  await h.call('sessions', 'switchSession', [original])
  told.length = 0
  await h.emit('notebook:terms-request')
  assert.ok(told.at(-1).includes('田中花子'))
})

test('matching normalizes case and spacing, avoids ambiguous app matches, and does not associate displays', async () => {
  const { api } = await harness()
  const sessions = [
    { id: 'a', name: 'Game A' },
    { id: 'b', name: 'OpenEmu' },
    { id: 'c', name: 'openemu' }
  ]
  assert.equal(api.routing.matchedSession(source(' ＧＡＭＥ   Ａ '), sessions, {}), 'a')
  assert.equal(api.routing.matchedSession(source('unknown'), sessions, {}), null)
  assert.equal(api.routing.sourceKey({ type: 'screen', name: 'Display 1' }), null)
})

test("a refresh's readings, arriving in one change, are logged together: one write, one acknowledgment", async () => {
  const h = await harness()
  await h.setSetting('scannedTextHistory', [entry('1', 'Game A', '一')])
  await h.drain()
  // From here on: how often the session's lines are written, and the ingested ids acknowledged.
  const linesWrites = []
  const set = h.files.set.bind(h.files)
  h.files.set = (path, value) => {
    if (String(path).endsWith('lines.json')) linesWrites.push(path)
    return set(path, value)
  }
  let acknowledgments = 0
  await h.listen('settings:changed', ({ payload }) => {
    if (payload.key === 'texthookerIngestedHistory') acknowledgments++
  })
  // Auto OCR's refresh (`history_add_many`): three readings in one change, newest first.
  await h.setSetting('scannedTextHistory', [
    entry('4', 'Game A', '四'),
    entry('3', 'Game A', '三'),
    entry('2', 'Game A', '二'),
    entry('1', 'Game A', '一')
  ])
  await h.drain()
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['一', '二', '三', '四']
  )
  assert.equal(linesWrites.length, 1, 'the session is written once for the whole refresh')
  assert.equal(acknowledgments, 1, 'and its readings acknowledged once')
  assert.deepEqual(h.settings.texthookerIngestedHistory.slice(-4), ['1', '2', '3', '4'])
})

test('the Log can paint while the notebook loads, without losing a scan or an early edit', async () => {
  const first = entry('1', 'Game', '一行目')
  const second = entry('2', 'Game', '二行目')
  const original = await harness({ scannedTextHistory: [first], superTexthooker: { dedupeDepth: 0 } })
  const sid = original.snapshot().sessions.activeId
  const person = await original.call('notebook', 'createPerson', [{ family: '田中' }])
  const notebook = Promise.withResolvers()
  const restarted = await harness(structuredClone(original.settings), original.files, {
    beforeRead(path) {
      if (path === `sessions/${sid}/notebook.json`) return notebook.promise
    },
    async duringBoot(api, env) {
      await api.startHostForLog()
      const early = api.bridge.getSnapshot()
      assert.deepEqual(
        early.lines.map((line) => line.text),
        ['一行目']
      )
      assert.deepEqual(early.notebook.entries, [])

      // The Log's first frame is interactive. An edit must wait for its target to load,
      // and the history read must include scans published during that wait.
      const edit = api.bridge.call('notebook', 'addNote', [person.id, '幼なじみ'])
      await env.setSetting('scannedTextHistory', [second, first])
      notebook.resolve()
      await edit
    }
  })
  await restarted.drain()
  assert.deepEqual(
    linesFile(restarted, sid).lines.map((line) => line.text),
    ['一行目', '二行目']
  )
  assert.deepEqual(restarted.settings.texthookerIngestedHistory, ['1', '2'])
  assert.equal(restarted.snapshot().notebook.entries[0].notes[0].text, '幼なじみ')
})

test('restart restores the selected session and never duplicates OCR after an acknowledgment failure', async () => {
  const h = await harness({ superTexthooker: { dedupeDepth: 0 } })
  h.env.failAcknowledgment = true
  await h.setSetting('scannedTextHistory', [entry('10', 'Persistent game')])
  await h.drain()
  const id = h.snapshot().sessions.activeId
  // The line reached disk; the separate acknowledgment did not. Its durable ingestion id wins.
  await h.call('stats', 'resetStats')
  const restarted = await harness(structuredClone(h.settings), h.files)
  assert.equal(restarted.snapshot().sessions.activeId, id)
  assert.equal(restarted.snapshot().lines.length, 1)
  assert.deepEqual(restarted.snapshot().lines[0].ingestIds, ['10'])
  await restarted.call('stats', 'resetStats')
})

test('disabled matching keeps manual sessions and all input paths share deduplication', async () => {
  const h = await harness({ superTexthooker: { autoMatchSource: false } })
  const active = h.snapshot().sessions.activeId
  await h.api.readerSettings.updateSettings({ inputSource: 'clipboard' })
  await h.call('host', 'ingest', ['同じ台詞', 'clipboard'])
  await h.api.readerSettings.updateSettings({ inputSource: 'websocket' })
  await h.call('host', 'ingest', ['同じ台詞', 'websocket'])
  await h.api.readerSettings.updateSettings({ inputSource: 'ocr' })
  await h.setSetting('scannedTextHistory', [entry('11', 'Different game', '次の台詞')])
  await h.drain()
  assert.equal(h.snapshot().sessions.activeId, active)
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['同じ台詞', '次の台詞']
  )
  await h.call('stats', 'resetStats')
})

test('typed input is the selected one, scans are logged whatever it is (a Quick Shot), and once', async () => {
  const h = await harness({
    superTexthooker: { inputSource: 'clipboard', autoMatchSource: false, japaneseFilter: 'off' }
  })
  await h.call('host', 'ingest', ['clipboard line', 'clipboard'])
  await h.call('host', 'ingest', ['wrong socket', 'websocket'])
  await h.setSetting('scannedTextHistory', [{ ...entry('50', 'x', 'quick shot'), source: null }])
  await h.drain()
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['clipboard line', 'quick shot']
  )
  await h.api.readerSettings.updateSettings({ inputSource: 'websocket' })
  await h.call('host', 'ingest', ['late clipboard', 'clipboard'])
  await h.call('host', 'ingest', ['socket line', 'websocket'])
  await h.api.readerSettings.updateSettings({ inputSource: 'ocr' })
  await h.setSetting('scannedTextHistory', [
    entry('51', 'Game', 'new scan'),
    { ...entry('50', 'x', 'quick shot'), source: null }
  ])
  await h.drain()
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['clipboard line', 'quick shot', 'socket line', 'new scan']
  )
  await h.call('stats', 'resetStats')
})

test('Dictionary is authoritative across reader updates and resets', async () => {
  const h = await harness({
    yomitanSettings: {
      popupType: 'custom-api',
      customApiUrl: 'http://localhost:1234'
    },
    superTexthooker: {
      yomitanApiUrl: 'http://obsolete.invalid',
      dictionaryMode: 'builtin'
    }
  })
  assert.equal(h.api.readerSettings.getSettings().yomitanApiUrl, 'http://localhost:1234')
  assert.equal(h.api.readerSettings.getSettings().dictionaryMode, 'custom-api')
  await h.api.readerSettings.updateSettings({
    yomitanApiUrl: 'http://ignored.invalid',
    dictionaryMode: 'builtin',
    fontSizePx: 20
  })
  assert.equal(h.api.readerSettings.getSettings().yomitanApiUrl, 'http://localhost:1234')
  assert.equal(h.api.readerSettings.getSettings().fontSizePx, 20)
  assert.equal(h.api.readerSettings.getSettings().dictionaryMode, 'custom-api')
  await h.setSetting('yomitanSettings', {
    popupType: 'builtin',
    customApiUrl: 'http://localhost:2345'
  })
  await new Promise((resolve) => setImmediate(resolve))
  assert.equal(h.api.readerSettings.getSettings().yomitanApiUrl, 'http://localhost:2345')
  assert.equal(h.api.readerSettings.getSettings().dictionaryMode, 'builtin')
  await h.call('stats', 'resetStats')
})

test('semantic OCR groups remain separate with independent durable replay IDs', async () => {
  const scan = {
    ...entry('page-1', 'Manga', '同じ台詞\n同じ台詞\n同じ台詞の続き'),
    engine: 'mangaocr',
    groups: [
      { id: 'bubble-1', text: '同じ台詞', bbox: [0, 0, 20, 80], orientation: 'vertical' },
      { id: 'bubble-2', text: '同じ台詞', bbox: [50, 0, 70, 80], orientation: 'vertical' },
      { id: 'bubble-3', text: '同じ台詞の続き', bbox: [100, 0, 120, 80], orientation: 'vertical' }
    ]
  }
  const h = await harness({
    scannedTextHistory: [scan],
    superTexthooker: {
      inputSource: 'ocr',
      startMergeEnabled: true,
      startMergePrefixLen: 2,
      dedupeDepth: 100,
      tokenizeOnArrival: false
    }
  })
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    scan.groups.map((g) => g.text)
  )
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.ocr.groupIndex),
    [0, 1, 2]
  )
  assert.equal(h.snapshot().lines[0].ocr.groupCount, 3)
  const replay = await harness({ ...h.settings, texthookerIngestedHistory: [] }, h.files)
  assert.equal(replay.snapshot().lines.length, 3)
})

test('a fuller reading that only says the last line again is not logged twice while Skip repeats is on', async () => {
  // Recorded: a screen left alone, its blinking "next" mark misread as one more character now and
  // then. Native logs that reading (the line itself is over a minute old), then the clean reading
  // replaces it: the same line as the one above.
  const line = 'その看護師さんに、お礼を伝えてほしいです。とっても助かりました、ってく'
  const at = 1_000_000
  const read = (id, text, ms, replaces) => ({
    ...entry(id, 'Game', text),
    timestamp: at + ms,
    engine: 'meikiocr',
    groups: [{ id: 'group-0', text, bbox: [0, 0, 400, 40], orientation: 'horizontal' }],
    ...(replaces ? { replaces } : {})
  })
  const run = async (dedupeDepth, cleanAfterMs) => {
    const h = await harness({ superTexthooker: { inputSource: 'ocr', dedupeDepth } })
    await h.setSetting('scannedTextHistory', [read('1', line, 0)])
    await h.drain()
    await h.setSetting('scannedTextHistory', [read('2', `${line}V`, cleanAfterMs - 1000), read('1', line, 0)])
    await h.drain()
    assert.deepEqual(
      h.snapshot().lines.map((l) => l.text),
      [line, `${line}V`]
    )
    await h.setSetting('scannedTextHistory', [read('3', line, cleanAfterMs, ['2']), read('1', line, 0)])
    await h.drain()
    return h.snapshot().lines.map((l) => l.text)
  }
  assert.deepEqual(await run(1, 90_000), [line], 'the misread line goes and its clean reading is not shown again')
  assert.deepEqual(await run(0, 90_000), [line, line], 'with Skip repeats off, every reading is logged')
  assert.deepEqual(await run(1, 10 * 60_000), [line], 'however long the screen was left alone')
})

const resets = (h) => h.invoked.filter((c) => c === 'history_merge_reset').length

test('clearing the log tells native to forget the scans it held, so the same text logs again', async () => {
  const h = await harness({ superTexthooker: { autoMatchSource: false } })
  await h.setSetting('scannedTextHistory', [entry('20', 'Game', '消した台詞')])
  await h.drain()
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['消した台詞']
  )
  const before = resets(h)
  await h.setSetting('scannedTextHistory', [entry('21', 'Game', '次の台詞'), entry('20', 'Game', '消した台詞')])
  await h.drain()
  assert.equal(resets(h), before, 'nothing to forget while the log holds its lines')
  await h.call('store', 'clearLines')
  await h.drain()
  assert.deepEqual(h.snapshot().lines, [])
  // Native merges a rescan of recent text into the entry already there; after the clear it
  // must not, and only this signal tells it the log no longer holds that entry.
  assert.equal(resets(h), before + 1)
  await h.setSetting('scannedTextHistory', [
    entry('22', 'Game', '消した台詞'),
    entry('21', 'Game', '次の台詞'),
    entry('20', 'Game', '消した台詞')
  ])
  await h.drain()
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['消した台詞']
  )
  await h.call('stats', 'resetStats')
})

test('a new or switched-to session tells native to forget the scans, so the same text logs there too', async () => {
  const h = await harness({ superTexthooker: { autoMatchSource: false } })
  const first = h.snapshot().sessions.activeId
  await h.setSetting('scannedTextHistory', [entry('30', 'Game', '同じ台詞')])
  await h.drain()
  let before = resets(h)
  await h.call('sessions', 'createSession', ['Empty'])
  assert.deepEqual(h.snapshot().lines, [])
  assert.ok(resets(h) > before, 'creating a session forgets')
  await h.setSetting('scannedTextHistory', [entry('31', 'Game', '同じ台詞'), entry('30', 'Game', '同じ台詞')])
  await h.drain()
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['同じ台詞']
  )
  before = resets(h)
  await h.call('sessions', 'switchSession', [first])
  assert.ok(resets(h) > before, 'switching sessions forgets')
  await h.call('stats', 'resetStats')
})

test("an account's profile keeps the Log in its own folder", async () => {
  const h = await harness({}, new Map(), { profileRoot: 'profiles/cloud-u1' })
  await h.setSetting('scannedTextHistory', [entry('1', 'Game A')])
  await h.drain()
  const sid = h.snapshot().sessions.activeId
  assert.ok(h.files.has('profiles/cloud-u1/sessions.json'))
  assert.ok(h.files.has(`profiles/cloud-u1/sessions/${sid}/lines.json`))
  assert.ok(!h.files.has('sessions.json'), 'the Local profile is untouched')
})

const waitFor = async (check) => {
  for (let i = 0; i < 200 && !check(); i++) await new Promise((resolve) => setTimeout(resolve, 5))
  assert.ok(check(), 'timed out')
}
const linesFile = (h, sid) => JSON.parse(h.files.get(`sessions/${sid}/lines.json`))

test('lines carry uids for Sync, old lines get the same uid Rust derives, and deletes are remembered', async () => {
  const files = new Map([
    [
      'sessions.json',
      JSON.stringify({
        version: 1,
        activeId: 's1',
        sessions: [{ id: 's1', name: 'Old', description: '', createdAt: 1, updatedAt: 1 }]
      })
    ],
    [
      'sessions/s1/lines.json',
      JSON.stringify({ version: 1, lines: [{ id: 7, text: '猫', source: 'ocr', ts: 1700000000000 }] })
    ]
  ])
  const h = await harness({ superTexthooker: { inputSource: 'ocr' } }, files)
  // The same vector as sync_core's `lines_without_uids_get_the_same_uid_everywhere`.
  assert.equal(h.snapshot().lines[0].uid, 'lac08c75e3214c5be')
  await h.setSetting('scannedTextHistory', [{ id: 'n1', text: '犬', timestamp: 2 }])
  await h.drain()
  const fresh = h.snapshot().lines.find((l) => l.text === '犬')
  assert.match(fresh.uid, /^[0-9a-f-]{36}$/)
  await h.call('store', 'deleteLine', [7])
  const file = linesFile(h, 's1')
  assert.deepEqual(
    file.deleted.map((d) => d.uid),
    ['lac08c75e3214c5be']
  )
  assert.equal(file.lines[0].uid, fresh.uid, 'uids are written to the file')
})

test('deleting a selection removes its lines and notes in one go, for Sync and the history too', async () => {
  const h = await harness({
    superTexthooker: { inputSource: 'clipboard', autoMatchSource: false, japaneseFilter: 'off' }
  })
  await h.call('host', 'ingest', ['一行目', 'clipboard'])
  await h.call('store', 'addNote', ['my note'])
  await h.call('host', 'ingest', ['二行目', 'clipboard'])
  await h.call('host', 'ingest', ['三行目', 'clipboard'])
  const [one, note, two, three] = h.snapshot().lines
  const writes = h.history.length
  await h.call('store', 'deleteLines', [[note.id, three.id, one.id, 999]])
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['二行目'],
    'the other windows are sent the Log without them'
  )
  const file = linesFile(h, h.snapshot().sessions.activeId)
  assert.deepEqual(
    file.lines.map((l) => l.uid),
    [two.uid]
  )
  assert.deepEqual(
    file.deleted.map((d) => d.uid),
    [one.uid, note.uid, three.uid],
    'Sync deletes each of them everywhere, in the order they were in the Log'
  )
  assert.deepEqual(
    h.history.slice(writes).map((e) => [e.op, e.uid]),
    [
      ['delete', one.uid],
      ['delete', three.uid]
    ],
    'the lines leave the reading history; the note was never in it'
  )
  await h.call('store', 'deleteLines', [[]])
  assert.equal(h.snapshot().lines.length, 1, 'nothing selected deletes nothing')
})

test('an edited line keeps what was recorded, drops its old translation, and still catches a repeat', async () => {
  const h = await harness({ superTexthooker: { inputSource: 'clipboard', autoMatchSource: false } })
  await h.call('host', 'ingest', ['かれが来た', 'clipboard'])
  const id = h.snapshot().lines[0].id
  await h.call('store', 'setLineTranslation', [id, 'He came', true])
  await h.call('store', 'setLineText', [id, '  かれが来た。 '])
  let line = h.snapshot().lines[0]
  assert.equal(line.text, 'かれが来た。', 'trimmed')
  assert.equal(line.originalText, 'かれが来た')
  assert.equal(line.translation, undefined, "the old text's translation goes")
  assert.equal(line.showTranslation, undefined)
  // A second edit keeps the first recording, and nothing (empty, unchanged) changes nothing.
  await h.call('store', 'setLineText', [id, '彼が来た。'])
  await h.call('store', 'setLineText', [id, '   '])
  line = h.snapshot().lines[0]
  assert.equal(line.text, '彼が来た。')
  assert.equal(line.originalText, 'かれが来た')
  // The next reading of the same screen is the recorded text: still a duplicate.
  await h.call('host', 'ingest', ['かれが来た', 'clipboard'])
  await h.call('host', 'ingest', ['彼が来た。', 'clipboard'])
  assert.equal(h.snapshot().lines.length, 1)
  // Edited back to what was recorded, it is no longer an edit.
  await h.call('store', 'setLineText', [id, 'かれが来た'])
  assert.equal(h.snapshot().lines[0].originalText, undefined)
  await h.call('store', 'setLineText', [id, '彼が来た。'])
  await h.call('stats', 'resetStats')
})

test("a note is the person's own line: never compared with what is read, and edited without a recording", async () => {
  const h = await harness({ superTexthooker: { inputSource: 'clipboard', autoMatchSource: false } })
  await h.call('host', 'ingest', ['猫が鳴いた', 'clipboard'])
  assert.equal(await h.call('store', 'addNote', ['   ']), null, 'a blank note is let go')
  await h.call('store', 'addNote', ['**Place:** 東京\r\nthe station'])
  let lines = h.snapshot().lines
  assert.equal(lines.length, 2)
  const note = lines[1]
  assert.equal(note.source, 'note')
  assert.equal(note.text, '**Place:** 東京\nthe station')
  assert.match(note.uid, /^[0-9a-f-]{36}$/, 'it syncs like any line')
  // The next reading of the line before the note is still that line's repeat.
  await h.call('host', 'ingest', ['猫が鳴いた', 'clipboard'])
  assert.equal(h.snapshot().lines.length, 2)
  // A note's text that is then read is a new line, not a repeat of the note.
  await h.call('host', 'ingest', ['**Place:** 東京\nthe station', 'clipboard'])
  assert.equal(h.snapshot().lines.length, 3)
  await h.call('store', 'setLineText', [note.id, 'Tokyo station'])
  lines = h.snapshot().lines
  assert.equal(lines[1].text, 'Tokyo station')
  assert.equal(lines[1].originalText, undefined, 'a note keeps no recorded text')
  // A note holds at most NOTE_MAX_LENGTH (10,000) characters, however it is written.
  await h.call('store', 'addNote', ['あ'.repeat(12_000)])
  assert.equal(h.snapshot().lines.at(-1).text.length, 10_000)
  await h.call('store', 'setLineText', [note.id, 'い'.repeat(11_000)])
  assert.equal(h.snapshot().lines[1].text.length, 10_000)
  await h.call('stats', 'resetStats')
})

test("Sync's hold pauses the Log's writes, and its release reloads the merged lines", async () => {
  const h = await harness()
  await h.setSetting('scannedTextHistory', [entry('1', 'Game A')])
  await h.drain()
  const sid = h.snapshot().sessions.activeId
  await h.emit('sync:hold', { id: 1 })
  await waitFor(() => h.holds.includes(1))
  // Meanwhile a Log operation waits its turn rather than writing over the merge.
  const pending = h.call('sessions', 'renameSession', [sid, 'Renamed'])
  const merged = linesFile(h, sid)
  merged.lines.push({ id: 2, uid: 'from-other-computer', text: '二', source: 'ocr', ts: 9e12 })
  h.files.set(`sessions/${sid}/lines.json`, JSON.stringify(merged))
  await h.emit('sync:release', { id: 1, changed: { sessions: false, lines: [sid], notebook: [], presets: false } })
  await pending
  await h.drain()
  assert.deepEqual(
    h.snapshot().lines.map((l) => l.text),
    ['猫が好きです', '二']
  )
  assert.equal(h.snapshot().sessions.sessions.find((s) => s.id === sid).name, 'Renamed')
  assert.equal(linesFile(h, sid).lines.length, 2, 'the merged file is kept')
})

test('Japanese filter: on by default, stricter when asked, and can be turned off', async () => {
  const lines = ['Save データ', '猫が好きです', 'Options 設定', 'Options', '「はい」']
  const history = lines.map((text, i) => entry(String(i + 1), 'Game', text))
  const run = async (extra) => {
    const h = await harness({
      scannedTextHistory: history,
      superTexthooker: { inputSource: 'ocr', dedupeDepth: 0, tokenizeOnArrival: false, ...extra }
    })
    await h.drain()
    // Newest first in the snapshot; which lines got in is what matters here.
    return h
      .snapshot()
      .lines.map((l) => l.text)
      .toSorted()
  }
  assert.deepEqual(await run({}), ['Save データ', '猫が好きです', 'Options 設定', '「はい」'].toSorted())
  assert.deepEqual(await run({ japaneseFilter: 'mostlyNonJapanese' }), ['猫が好きです', '「はい」'].toSorted())
  assert.deepEqual(await run({ japaneseFilter: 'off' }), lines.toSorted())
})

test('a hooked line that carries on the last one replaces it, and only that one', async () => {
  const h = await harness({
    superTexthooker: { inputSource: 'hook', autoMatchSource: false, japaneseFilter: 'off' }
  })
  await h.call('host', 'ingest', ['「はぁっ、もうだめよぉ、ん', 'hook', 1, 'hook-1'])
  await h.call('host', 'ingest', ['「はぁっ、もうだめよぉ、んーーっ」', 'hook', 2, 'hook-2', null, 'hook-1'])
  // Naming a line that is not the last one adds a line: an older line is never rewritten.
  await h.call('host', 'ingest', ['「何よ……！」', 'hook', 3, 'hook-3'])
  await h.call('host', 'ingest', ['「何よ……！　私を」', 'hook', 4, 'hook-4', null, 'hook-1'])
  const lines = h.snapshot().lines
  assert.deepEqual(
    lines.map((l) => l.text),
    ['「はぁっ、もうだめよぉ、んーーっ」', '「何よ……！」', '「何よ……！　私を」']
  )
  assert.deepEqual(lines[0].ingestIds, ['hook-1', 'hook-2'])
  await h.call('stats', 'resetStats')
})

test('Copy hooked lines to clipboard copies each hooked line the Log takes in, once', async () => {
  const output = { copyToClipboard: false, copyHookedLines: true, sendToWebSocket: false, webSocketUrl: '' }
  const h = await harness({
    superTexthooker: { inputSource: 'hook', autoMatchSource: false, japaneseFilter: 'off' },
    texthookerSettings: output
  })
  // Copies wait on a settings read each, one after another.
  const copies = () => new Promise((resolve) => setTimeout(() => resolve(h.copied), 30))
  await h.call('host', 'ingest', ['「おはよう」', 'hook', 1, 'hook-1'])
  // The same line again is a duplicate: not in the Log, not copied again.
  await h.call('host', 'ingest', ['「おはよう」', 'hook', 2, 'hook-2'])
  // The typewriter carries a line on: copied again, whole.
  await h.call('host', 'ingest', ['「今日は', 'hook', 3, 'hook-3'])
  await h.call('host', 'ingest', ['「今日はいい天気だね」', 'hook', 4, 'hook-4', null, 'hook-3'])
  assert.deepEqual(await copies(), ['「おはよう」', '「今日は', '「今日はいい天気だね」'])
  // Off: nothing more is copied.
  h.copied.length = 0
  h.settings.texthookerSettings = { ...output, copyHookedLines: false }
  await h.call('host', 'ingest', ['「またね」', 'hook', 5, 'hook-5'])
  assert.deepEqual(await copies(), [])
  assert.equal(h.snapshot().lines.at(-1).text, '「またね」')
  await h.call('stats', 'resetStats')
})

test('Copy hooked lines to clipboard leaves lines from other sources alone', async () => {
  const h = await harness({
    superTexthooker: { inputSource: 'clipboard', autoMatchSource: false, japaneseFilter: 'off' },
    texthookerSettings: { copyToClipboard: false, copyHookedLines: true, sendToWebSocket: false, webSocketUrl: '' }
  })
  await h.call('host', 'ingest', ['「クリップボードから」', 'clipboard', 1, 'clip-1'])
  await new Promise((resolve) => setTimeout(resolve, 30))
  assert.equal(h.snapshot().lines.length, 1)
  assert.deepEqual(h.copied, [])
  await h.call('stats', 'resetStats')
})

test('every line read reaches the reading history with its session and source; notes do not', async () => {
  const h = await harness({
    superTexthooker: { inputSource: 'hook', autoMatchSource: false, japaneseFilter: 'off' }
  })
  await h.emit('texthook-status', { phase: 'hooked', exe: 'C:\\Games\\game.exe' })
  await h.setSetting('lastSelectedSource', source('ゲーム', 'game.exe'))
  await h.drain()
  await h.call('host', 'ingest', ['「はぁっ、ん', 'hook', 1, 'hook-1'])
  await h.call('host', 'ingest', ['「はぁっ、んーーっ」', 'hook', 2, 'hook-2', null, 'hook-1'])
  await h.call('host', 'ingest', ['誤読', 'hook', 3, 'hook-3'])
  await h.call('store', 'addNote', ['my own note'])
  const misread = h.snapshot().lines.find((l) => l.text === '誤読')
  await h.call('store', 'deleteLine', [misread.id])
  await h.call('store', 'clearLines')
  // The Log flushes the history with its files: everything has been sent by now.
  assert.deepEqual(
    h.history.map((e) => [e.op, e.text]),
    [
      ['add', '「はぁっ、ん'],
      ['edit', '「はぁっ、んーーっ」'],
      ['add', '誤読'],
      ['delete', undefined]
    ],
    'a fuller reading edits its line, a deleted line is deleted, a note and clearing the Log are not sent'
  )
  const [first, edit] = h.history
  assert.equal(edit.uid, first.uid)
  assert.equal(first.ts, 1)
  assert.equal(edit.ts, 1, 'an edit keeps when the line was read')
  assert.equal(first.via, 'hook')
  assert.equal(first.session, h.snapshot().sessions.activeId)
  assert.equal(first.sessionName, h.snapshot().sessions.sessions[0].name)
  assert.deepEqual(first.source, { window: 'ゲーム', app: 'game.exe', exe: 'C:\\Games\\game.exe' })
  assert.equal(first.language, 'ja')
  assert.equal(typeof first.tz, 'number')
  assert.equal(h.history[3].uid, misread.uid)
  await h.call('stats', 'resetStats')
})

test("the session list's summaries count each session's lines and reading time, live for the open one", async () => {
  const files = new Map([
    [
      'sessions.json',
      JSON.stringify({
        version: 1,
        activeId: 's1',
        sessions: [
          { id: 's1', name: 'Open', description: '', createdAt: 1, updatedAt: 1 },
          { id: 's2', name: 'Other', description: '', createdAt: 1, updatedAt: 1 }
        ]
      })
    ],
    ['sessions/s1/lines.json', JSON.stringify({ version: 1, lines: [] })],
    [
      'sessions/s2/lines.json',
      JSON.stringify({
        version: 1,
        lines: [
          // Ten characters each: before the pace is known, a line may count 30 s (3 s each).
          { id: 1, text: '一二三四五六七八九十', source: 'ocr', ts: 0 },
          { id: 2, text: '二二三四五六七八九十', source: 'ocr', ts: 30_000 },
          // A pause past what the line may count is a break, not reading time.
          { id: 3, text: '三二三四五六七八九十', source: 'ocr', ts: 600_000 },
          { id: 4, text: '四二三四五六七八九十', source: 'ocr', ts: 610_000 }
        ]
      })
    ]
  ])
  const h = await harness({ superTexthooker: { inputSource: 'ocr' } }, files)
  const [open, other] = await h.call('sessions', 'sessionSummaries')
  assert.deepEqual(open, { id: 's1', lines: 0, readingMs: 0, recent: [] })
  assert.deepEqual(other, {
    id: 's2',
    lines: 4,
    // 30 s, 30 s of the break, 10 s, and the last line's 30 s.
    readingMs: 100_000,
    recent: ['一二三四五六七八九十', '二二三四五六七八九十', '三二三四五六七八九十', '四二三四五六七八九十']
  })
  await h.setSetting('scannedTextHistory', [{ id: 'n1', text: '猫', timestamp: 2 }])
  await h.drain()
  const [after] = await h.call('sessions', 'sessionSummaries')
  assert.equal(after.lines, 1)
  assert.deepEqual(after.recent, ['猫'])
})

test('clearing sessions empties their lines, notebook and images but keeps them, and Sync learns of the deletes', async () => {
  const files = new Map([
    [
      'sessions.json',
      JSON.stringify({
        version: 1,
        activeId: 's1',
        sessions: [
          { id: 's1', name: 'Open', description: 'Mine', createdAt: 1, updatedAt: 1 },
          { id: 's2', name: 'Closed', description: 'Kept', createdAt: 1, updatedAt: 1 }
        ]
      })
    ],
    [
      'sessions/s1/lines.json',
      JSON.stringify({ version: 1, lines: [{ id: 1, uid: 'u-open', text: '猫', source: 'ocr', ts: 5 }] })
    ],
    [
      'sessions/s1/notebook.json',
      JSON.stringify({
        version: 2,
        cacheVersion: 0,
        entries: [
          {
            id: 'e1',
            kind: 'thing',
            name: '猫',
            aliases: [],
            images: [{ id: 'i1', path: 'sessions/s1/images/a.png', addedAt: 1 }],
            notes: [],
            createdAt: 1,
            updatedAt: 1
          }
        ]
      })
    ],
    ['sessions/s1/images/a.png', 'png'],
    [
      'sessions/s2/lines.json',
      JSON.stringify({
        version: 1,
        lines: [{ id: 7, text: '猫', source: 'ocr', ts: 1700000000000 }],
        deleted: [{ uid: 'old', at: 1 }]
      })
    ],
    ['sessions/s2/notebook.json', JSON.stringify({ version: 2, cacheVersion: 3, entries: [{ id: 'e2' }] })],
    ['sessions/s2/images/b.png', 'png']
  ])
  const h = await harness({ superTexthooker: { inputSource: 'ocr' } }, files)
  await h.call('sessions', 'clearSessions', [['s1', 's2']])
  await h.drain()
  assert.deepEqual(h.snapshot().lines, [])
  assert.deepEqual(h.snapshot().notebook.entries, [])
  assert.deepEqual(
    h.snapshot().sessions.sessions.map((s) => [s.id, s.description]),
    [
      ['s1', 'Mine'],
      ['s2', 'Kept']
    ],
    'the sessions stay, with their descriptions'
  )
  assert.deepEqual(
    linesFile(h, 's1').deleted.map((d) => d.uid),
    ['u-open']
  )
  // A line from before uids is remembered under the uid Rust derives for it.
  const [kept, derived] = linesFile(h, 's2').deleted.map((d) => d.uid)
  assert.equal(kept, 'old')
  assert.match(derived, /^l[0-9a-f]{16}$/)
  assert.deepEqual(linesFile(h, 's2').lines, [])
  assert.deepEqual(JSON.parse(h.files.get('sessions/s1/notebook.json')).entries, [])
  assert.deepEqual(JSON.parse(h.files.get('sessions/s2/notebook.json')).entries, [])
  assert.ok(!h.files.has('sessions/s1/images/a.png'), "the open session's pictures are gone")
  assert.ok(!h.files.has('sessions/s2/images/b.png'), "a closed session's pictures are gone")
})

test('deleting several sessions at once keeps at least one', async () => {
  const h = await harness()
  const first = h.snapshot().sessions.activeId
  const b = await h.call('sessions', 'createSession', ['B'])
  const c = await h.call('sessions', 'createSession', ['C'])
  await assert.rejects(h.call('sessions', 'deleteSessions', [[first, b.id, c.id]]), /Keep at least one session/)
  assert.equal(h.snapshot().sessions.sessions.length, 3)
  await h.call('sessions', 'deleteSessions', [[b.id, c.id]])
  assert.deepEqual(
    h.snapshot().sessions.sessions.map((s) => s.id),
    [first]
  )
  assert.equal(h.snapshot().sessions.activeId, first, 'the active session moved off the deleted ones')
  assert.ok(![...h.files.keys()].some((path) => path.startsWith(`sessions/${b.id}`)))
})

test('translation writes recheck their originating line after bridge delivery', async () => {
  const h = await harness({ superTexthooker: { inputSource: 'clipboard', autoMatchSource: false } })
  await h.call('host', 'ingest', ['猫', 'clipboard'])
  const original = h.snapshot().lines[0]
  const expected = {
    sessionId: h.snapshot().sessions.activeId,
    uid: original.uid,
    text: original.text,
    ts: original.ts
  }
  await h.call('store', 'setLineTranslation', [original.id, 'Wrong session', true, { ...expected, sessionId: 'other' }])
  assert.equal(h.snapshot().lines[0].translation, undefined)
  await h.call('store', 'setLineTranslation', [original.id, 'Wrong line', true, { ...expected, uid: 'other' }])
  assert.equal(h.snapshot().lines[0].translation, undefined)
  await h.call('store', 'setLineTranslation', [original.id, 'Cat', true, expected])
  assert.equal(h.snapshot().lines[0].translation, 'Cat')
  await h.call('store', 'setLineText', [original.id, '犬'])
  await h.call('store', 'setLineTranslation', [original.id, 'Cat', true, expected])
  assert.equal(h.snapshot().lines[0].translation, undefined, 'an edit invalidates a queued translation')
})

test('boot_log_bundle hydrates sessions, lines, notebook, presets and stats with zero plugin-fs reads', async () => {
  const reads = []
  const files = new Map([
    [
      'profiles/p1/sessions.json',
      JSON.stringify({
        version: 1,
        activeId: 's1',
        sessions: [{ id: 's1', name: 'Bundled', description: '', createdAt: 1, updatedAt: 1 }]
      })
    ],
    [
      'profiles/p1/sessions/s1/lines.json',
      JSON.stringify({
        version: 1,
        lines: Array.from({ length: 50000 }, (_, i) => ({
          id: i + 1,
          uid: 'u' + i,
          text: '猫がいる' + i,
          source: 'ocr',
          ts: 1000 + i
        })),
        deleted: []
      })
    ],
    [
      'profiles/p1/sessions/s1/notebook.json',
      JSON.stringify({
        version: 2,
        cacheVersion: 3,
        entries: [
          {
            id: 'e1',
            kind: 'person',
            family: '田中',
            given: '花子',
            aliases: [],
            notes: [],
            images: [],
            matchGivenAlone: true,
            createdAt: 1,
            updatedAt: 1
          }
        ]
      })
    ],
    [
      'profiles/p1/presets.json',
      JSON.stringify({ version: 1, active: 'Default', presets: { Default: { settings: {}, replacements: [] } } })
    ],
    ['profiles/p1/stats.json', JSON.stringify({ version: 1, totalChars: 42, totalMs: 1200 })]
  ])
  const h = await harness({ superTexthooker: { maxLines: 50000 }, nativeWindowPinned: { log: false } }, files, {
    beforeRead(path) {
      reads.push(path)
    },
    bootBundle() {
      const data = Array.from(files.values(), (text) => Buffer.from(text))
      const header = JSON.stringify({
        profileRoot: 'profiles/p1',
        activeSessionId: 's1',
        lengths: data.map((b) => b.length)
      })
      return Uint8Array.from(Buffer.concat([Buffer.from(header + '\n'), ...data])).buffer
    }
  })
  assert.deepEqual(reads, [], 'no plugin-fs reads needed when boot_log_bundle supplies all files')
  assert.ok(!h.invoked.includes('profile_current'), 'profile_current skipped when bundled')
  assert.equal(h.snapshot().sessions.activeId, 's1')
  assert.equal(h.snapshot().lines.length, 50000)
  assert.equal(h.snapshot().lines.at(-1).text, '猫がいる49999')
  assert.equal(h.snapshot().notebook.entries[0].family, '田中')
  assert.equal(h.snapshot().stats.stats.totalChars, 42)
  assert.equal(h.api.readerSettings.getSettings().alwaysOnTop, false)
})

test('truncated boot data falls back to the current profile on disk', async () => {
  const h = await harness(
    {},
    new Map([
      [
        'profiles/p1/sessions.json',
        JSON.stringify({ version: 1, activeId: 'live', sessions: [{ id: 'live', name: 'Live' }] })
      ]
    ]),
    {
      profileRoot: 'profiles/p1',
      bootBundle: () =>
        new TextEncoder().encode('{"profileRoot":"","activeSessionId":"old","lengths":[50,null,null,null,null]}\n{}')
          .buffer
    }
  )
  assert.equal(h.snapshot().sessions.activeId, 'live')
  assert.ok(h.invoked.includes('profile_current'))
})
