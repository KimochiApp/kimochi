/**
 * The panels refuse a user-configured URL that the app's capability would reject anyway, so the
 * user sees an explanation instead of an opaque plugin failure. That check needs to know the real
 * allow-list, which lives in the Rust capability file — this test fails if the two drift apart.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'
import { build } from 'esbuild'

const capability = JSON.parse(
  await readFile(new URL('../src-tauri/capabilities/network.json', import.meta.url), 'utf8')
)
const source = await readFile(fileURLToPath(new URL('../frontend/bridge/net.ts', import.meta.url)), 'utf8')

const scopeFromCapability = capability.permissions
  .filter((permission) => typeof permission === 'object' && permission.identifier === 'http:default')
  .flatMap((permission) => permission.allow ?? [])
  .map((entry) => entry.url)

function listFromSource(name) {
  const start = source.indexOf(`${name}`)
  assert.notEqual(start, -1, `${name} not found in frontend/bridge/net.ts`)
  // `= [` rather than `[`, so a `string[]` type annotation is not mistaken for the literal.
  const open = source.indexOf('= [', start) + 2
  const close = source.indexOf(']', open)
  assert.ok(open !== -1 && close !== -1, `${name} is not an array literal`)
  return [...source.slice(open, close).matchAll(/'([^']+)'/g)].map((entry) => entry[1])
}

test('the frontend HTTP scope matches the Rust capability', () => {
  assert.deepEqual(
    listFromSource('HTTP_SCOPE').slice().sort(),
    scopeFromCapability.slice().sort(),
    'frontend/bridge/net.ts HTTP_SCOPE has drifted from src-tauri/capabilities/network.json'
  )
})

test('AnkiConnect is outside the plugin scope at every address: it is reached from Rust only', async () => {
  const { scopeFromCapability, scopeAllows } = await import('./ext-dev-server.mjs')
  const scope = scopeFromCapability(capability)
  const bundled = await build({
    stdin: { contents: source, loader: 'ts' },
    bundle: true,
    format: 'esm',
    write: false,
    plugins: [
      {
        name: 'unused-http-transport',
        setup(builder) {
          builder.onResolve({ filter: /^@tauri-apps\/plugin-http$/ }, () => ({ path: 'http', namespace: 'stub' }))
          builder.onLoad({ filter: /.*/, namespace: 'stub' }, () => ({
            contents: 'export const fetch = () => { throw Error("not used") }'
          }))
        }
      }
    ]
  })
  const { isWithinHttpScope } = await import(
    `data:text/javascript;base64,${Buffer.from(bundled.outputFiles[0].text).toString('base64')}`
  )
  // plugin-http would send the webview's Origin, which AnkiConnect's default config refuses
  // (HTTP 403); the anki_* commands and anki_connect_relay (host/anki-relay.js) send none.
  for (const url of [
    'http://127.0.0.1:8765/',
    'http://localhost:8765/',
    'http://192.0.2.42:8765/',
    'http://127.0.0.1:8770/'
  ]) {
    assert.equal(scopeAllows(scope, url), false, url)
    assert.equal(isWithinHttpScope(url), false, url)
  }
  for (const url of ['http://127.0.0.1:19633/', 'https://github.com/x']) {
    assert.equal(scopeAllows(scope, url), true, url)
    assert.equal(isWithinHttpScope(url), true, url)
  }
})

test('the Yomitan API client goes through the native command, not the plugin scope', async () => {
  const yomitan = await readFile(fileURLToPath(new URL('../frontend/bridge/yomitan.ts', import.meta.url)), 'utf8')
  // A user-configured URL cannot be limited to an enumerated allow-list, so it is validated in
  // Rust instead. If this ever reverts to httpFetch, most addresses silently stop working.
  assert.ok(yomitan.includes("invoke<T>('yomitan_request'"), 'expected yomitan_request transport')
  assert.ok(!yomitan.includes('httpFetch'), 'the Yomitan client must not use the scoped plugin')
})

test('the extension windows get event listening and the same HTTP scope as network.json, nothing else', async () => {
  const dir = new URL('../src-tauri/capabilities/', import.meta.url)
  const read = async (name) => JSON.parse(await readFile(new URL(name, dir), 'utf8'))
  const extension = await read('extension-windows.json')
  assert.deepEqual(extension.windows.slice().sort(), ['ext-fushi', 'ext-hachidori', 'ext-tenten'])
  const names = extension.permissions.map((permission) =>
    typeof permission === 'string' ? permission : permission.identifier
  )
  assert.deepEqual(names, ['core:event:allow-listen', 'http:default'])
  const scope = extension.permissions
    .filter((permission) => typeof permission === 'object' && permission.identifier === 'http:default')
    .flatMap((permission) => permission.allow ?? [])
    .map((entry) => entry.url)
  assert.deepEqual(scope.slice().sort(), scopeFromCapability.slice().sort())
  // No other capability names an extension window (a broader grant would apply to it too).
  const { readdir } = await import('node:fs/promises')
  // Except Hachidori's one-time storage copy window (src-tauri/src/loopback.rs): only the copy's
  // own plugin commands, nothing else.
  const migration = await read('extension-migration.json')
  assert.deepEqual(migration.windows, ['ext-migrate-hachidori'])
  assert.deepEqual(migration.permissions, ['kimochi-ext:default'])
  assert.equal(migration.remote, undefined)
  for (const file of await readdir(dir)) {
    if (!file.endsWith('.json') || file === 'extension-windows.json' || file === 'extension-migration.json') continue
    const capability = await read(file)
    for (const window of capability.windows ?? []) {
      assert.ok(!/^ext-|\*/.test(window), `${file} lists ${window}, which would reach an extension window`)
    }
  }
})
