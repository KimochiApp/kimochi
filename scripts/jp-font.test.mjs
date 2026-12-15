import assert from 'node:assert/strict'
import { test } from 'node:test'
import { build } from 'esbuild'
import { fileURLToPath } from 'node:url'

const compiled = await build({
  entryPoints: [fileURLToPath(new URL('../frontend/entries/boot.ts', import.meta.url))],
  bundle: true,
  write: false,
  format: 'esm',
  define: { 'process.env.NODE_ENV': '"production"' },
  plugins: [
    {
      name: 'mock-font-css',
      setup(builder) {
        builder.onResolve({ filter: /^@tauri-apps\/api\/core$/ }, () => ({ path: 'report', namespace: 'transport' }))
        builder.onLoad({ filter: /.*/, namespace: 'transport' }, () => ({
          contents: 'export async function invoke(command,{value}){globalThis.__report=value.web}'
        }))
        builder.onResolve({ filter: /^@fontsource-variable\/noto-sans-jp\/wght\.css$/ }, () => ({
          path: 'noto-css',
          namespace: 'mock'
        }))
        builder.onLoad({ filter: /.*/, namespace: 'mock' }, () => ({
          contents: 'globalThis.__jpFontLoads = (globalThis.__jpFontLoads || 0) + 1; export default {};'
        }))
      }
    }
  ]
})

let seq = 0
async function loadModule(os) {
  globalThis.__jpFontLoads = 0
  globalThis.window = { __KIMOCHI_PLATFORM__: { os } }
  const src = compiled.outputFiles[0].text + `\n// inst ${seq++}`
  return import(`data:text/javascript;base64,${Buffer.from(src).toString('base64')}`)
}

test('the log reports ready-painted before requesting Japanese CSS, even after a slow render', async () => {
  globalThis.document = { getElementById: () => null }
  const frames = []
  globalThis.requestAnimationFrame = (cb) => frames.push(cb)
  for (const os of ['linux', 'windows', 'macos']) {
    globalThis.__report = null
    const mod = await loadModule(os)
    const idle = []
    void mod.firstPainted.then(() => idle.push(globalThis.__report?.['ready-painted']))
    mod.bootReady('log')
    assert.equal(frames.length, 1)
    frames.shift()()
    await Promise.resolve()
    assert.deepEqual(idle, [], 'idle imports wait for the report, even after the animation frame')
    await new Promise((resolve) => setTimeout(resolve, 10))
    assert.ok('ready-painted' in globalThis.__report)
    assert.deepEqual(idle, [globalThis.__report['ready-painted']])
    assert.equal(globalThis.__jpFontLoads, 0)
    if (os !== 'macos') frames.shift()()
    await new Promise((resolve) => setTimeout(resolve, 10))
    assert.equal(globalThis.__jpFontLoads, os === 'macos' ? 0 : 1)
  }
})
