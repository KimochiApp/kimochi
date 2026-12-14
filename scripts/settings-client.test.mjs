import assert from 'node:assert/strict'
import { test } from 'node:test'
import { build } from 'esbuild'
import { fileURLToPath } from 'node:url'

const compiled = await build({
  entryPoints: [fileURLToPath(new URL('../frontend/bridge/settings.ts', import.meta.url))],
  bundle: true,
  write: false,
  format: 'esm',
  alias: { '@ui': fileURLToPath(new URL('../ui', import.meta.url)) },
  plugins: [
    {
      name: 'settings-transport',
      setup(builder) {
        builder.onResolve({ filter: /^\.\/tauri$/ }, () => ({ path: 'transport', namespace: 'test' }))
        builder.onLoad({ filter: /.*/, namespace: 'test' }, () => ({
          contents: `
        const backend = globalThis.__settingsClientTest;
        export const settingsGet = key => backend.get(key);
        export const settingsSet = (key, value) => backend.set(key, value);
        export const settingsAll = () => backend.all();
        export const onSettingsChanged = callback => {
          backend.change = callback;
          return backend.subscription ?? Promise.resolve(() => {});
        };
      `
        }))
      }
    }
  ]
})
let sequence = 0
async function client(backend) {
  globalThis.__settingsClientTest = backend
  const source = compiled.outputFiles[0].text + `\n// instance ${sequence++}`
  return import(`data:text/javascript;base64,${Buffer.from(source).toString('base64')}`)
}

test('concurrent setting reads share one IPC but keep each caller’s fallback', async () => {
  let calls = 0
  let resolve
  const api = await client({
    get: () => {
      calls++
      return new Promise((r) => {
        resolve = r
      })
    }
  })
  const requests = Array.from({ length: 100 }, (_, i) => api.getSetting('custom-key', i))
  assert.equal(calls, 1)
  resolve(null)
  assert.deepEqual(
    await Promise.all(requests),
    Array.from({ length: 100 }, (_, i) => i)
  )
  const next = api.getSetting('custom-key')
  assert.equal(calls, 2, 'settled values are not cached')
  resolve('fresh')
  assert.equal(await next, 'fresh')
})

test('failed setting reads can be retried', async () => {
  let calls = 0
  const api = await client({ get: () => (++calls === 1 ? Promise.reject(Error('offline')) : Promise.resolve(42)) })
  await assert.rejects(api.getSetting('custom-key'), /offline/)
  assert.equal(await api.getSetting('custom-key'), 42)
})

test('writes and external changes invalidate pending reads without old cleanup dropping a new read', async () => {
  const resolves = []
  const backend = { get: () => new Promise((r) => resolves.push(r)), set: async () => {} }
  const api = await client(backend)
  api.onSettingsChange(() => {})
  const first = api.getSetting('custom-key')
  backend.change('custom-key', 2)
  const second = api.getSetting('custom-key')
  resolves[0](1)
  await first
  const shared = api.getSetting('custom-key')
  assert.equal(resolves.length, 2)
  resolves[1](2)
  assert.deepEqual(await Promise.all([second, shared]), [2, 2])
  const stale = api.getSetting('custom-key')
  await api.setSetting('custom-key', 3)
  const fresh = api.getSetting('custom-key')
  assert.equal(resolves.length, 4)
  resolves[2](2)
  resolves[3](3)
  assert.deepEqual(await Promise.all([stale, fresh]), [2, 3])
})

test('boot waits for the subscription and preserves changes arriving during the snapshot read', async () => {
  const order = []
  const reading = Promise.withResolvers()
  const snapshot = Promise.withResolvers()
  const backend = {
    subscription: Promise.resolve().then(() => {
      order.push('subscribed')
      return () => {}
    }),
    all() {
      order.push('read')
      reading.resolve()
      return snapshot.promise
    },
    get: (key) => assert.fail(`unexpected settings_get for ${key}`),
    set: async () => {}
  }
  const api = await client(backend)
  const seeding = api.seedSettings()
  await reading.promise
  assert.deepEqual(order, ['subscribed', 'read'])

  backend.change('scannedTextHistory', [{ id: 'new' }])
  backend.change('removed', null)
  await api.setSetting('local', 2)
  snapshot.resolve({ scannedTextHistory: [{ id: 'old' }], removed: true, local: 1, ocrMode: 'local' })
  await seeding

  assert.deepEqual(await api.getSetting('scannedTextHistory'), [{ id: 'new' }])
  assert.equal(await api.getSetting('removed', false), false)
  assert.equal(await api.getSetting('local'), 2)
  assert.equal(await api.getSetting('ocrMode'), 'meikiocr', 'seeded values use the normal migration')
  assert.equal(await api.getSetting('missing', 1), 1)
  assert.equal(await api.getSetting('missing', 2), 2)
  backend.change('local', 3)
  assert.equal(await api.getSetting('local'), 3)
})

test('a dotted event invalidates a seeded parent until its full replacement arrives', async () => {
  const reads = []
  const backend = {
    all: async () => ({ browserExtension: { pages: ['old'] } }),
    get: async (key) => {
      reads.push(key)
      return { pages: ['new'] }
    }
  }
  const api = await client(backend)
  await api.seedSettings()
  assert.deepEqual(await api.getSetting('browserExtension'), { pages: ['old'] })
  backend.change('browserExtension.pages', ['new'])
  assert.deepEqual(await api.getSetting('browserExtension'), { pages: ['new'] })
  backend.change('browserExtension', { pages: [] })
  assert.deepEqual(await api.getSetting('browserExtension'), { pages: [] })
  assert.deepEqual(reads, ['browserExtension'])
})

test('a failed boot snapshot leaves direct reads available and can be retried', async () => {
  const backend = {
    all: async () => {
      throw Error('offline')
    },
    get: async () => 'direct'
  }
  const api = await client(backend)
  await assert.rejects(api.seedSettings(), /offline/)
  assert.equal(await api.getSetting('custom-key'), 'direct')
  backend.all = async () => ({ 'custom-key': 'seeded' })
  await api.seedSettings()
  assert.equal(await api.getSetting('custom-key'), 'seeded')
})

test('panel subscribes before prefetch and adopts changes on both sides of module load', async () => {
  const { readFileSync } = await import('node:fs')
  const { runInNewContext } = await import('node:vm')
  const html = readFileSync(new URL('../frontend/panel.html', import.meta.url), 'utf8')
  const script = html.match(/<script id="settings-prefetch">([\s\S]+?)<\/script>/)[1]
  const subscription = Promise.withResolvers()
  const snapshot = Promise.withResolvers()
  const calls = []
  let deliver
  const window = {
    __TAURI__: {
      event: {
        listen(name, callback) {
          calls.push(name)
          deliver = (key, value) => callback({ payload: { key, value } })
          return subscription.promise
        }
      },
      core: {
        invoke(command) {
          calls.push(command)
          return snapshot.promise
        }
      }
    }
  }
  runInNewContext(script, { window })
  assert.deepEqual(calls, ['settings:changed'])
  subscription.resolve()
  await new Promise((resolve) => setImmediate(resolve))
  assert.deepEqual(calls, ['settings:changed', 'settings_all'])
  deliver('before', 2)
  globalThis.__kimochiSettings = window.__kimochiSettings
  try {
    const backend = {}
    const api = await client(backend)
    const seed = api.seedSettings()
    await new Promise((resolve) => setImmediate(resolve))
    deliver('during', 3)
    snapshot.resolve({ before: 1, during: 1, stable: 4 })
    await seed
    assert.equal(backend.change, undefined)
    assert.equal(await api.getSetting('before'), 2)
    assert.equal(await api.getSetting('during'), 3)
    assert.equal(await api.getSetting('stable'), 4)
    deliver('stable', 5)
    assert.equal(await api.getSetting('stable'), 5)
  } finally {
    delete globalThis.__kimochiSettings
  }
})
