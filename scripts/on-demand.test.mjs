import assert from 'node:assert/strict'
import test from 'node:test'
import { build } from 'esbuild'
import { fileURLToPath } from 'node:url'

// Exercise the real loader and its effect cleanup without a DOM or wall-clock thresholds.
const compiled = await build({
  entryPoints: [fileURLToPath(new URL('../frontend/shell/onDemand.tsx', import.meta.url))],
  bundle: true,
  write: false,
  format: 'esm',
  jsx: 'automatic',
  plugins: [
    {
      name: 'mount',
      setup(builder) {
        builder.onResolve({ filter: /^react(\/jsx-runtime)?$/ }, () => ({ path: 'hooks', namespace: 'test' }))
        builder.onLoad({ filter: /.*/, namespace: 'test' }, () => ({
          contents: `
    export const jsx=(type,props)=>({type,props})
    export const useState=init=>[init(),globalThis.__mount.update]
    export const useEffect=fn=>{globalThis.__mount.cleanup=fn()}
  `
        }))
      }
    }
  ]
})
const { onDemand } = await import(
  `data:text/javascript;base64,${Buffer.from(compiled.outputFiles[0].text).toString('base64')}`
)
function mount(Component) {
  const updates = []
  const hooks = { update: (fn) => updates.push(fn()) }
  globalThis.__mount = hooks
  try {
    const rendered = Component({ id: 42 })
    return { rendered, updates, cleanup: hooks.cleanup }
  } finally {
    delete globalThis.__mount
  }
}
const settle = () => new Promise((resolve) => setImmediate(resolve))
test('a cold view shares an in-flight preload, ignores unmount and reopens synchronously', async () => {
  const request = Promise.withResolvers()
  let loads = 0
  const Page = () => null
  const Loading = () => null
  const View = onDemand(() => {
    loads++
    return request.promise
  }, Loading)
  View.preload()
  const first = mount(View)
  assert.deepEqual(first.rendered, { type: Loading, props: { id: 42 } })
  first.cleanup()
  const next = mount(View)
  request.resolve({ default: Page })
  await settle()
  assert.deepEqual(first.updates, [])
  assert.deepEqual(next.updates, [Page])
  assert.deepEqual(mount(View).rendered, { type: Page, props: { id: 42 } })
  assert.equal(loads, 1)
})
test('a failed idle import is retried when the user opens the view', async () => {
  let loads = 0
  const Page = () => null
  const View = onDemand(async () => {
    if (++loads === 1) throw Error('transient failure')
    return { default: Page }
  })
  View.preload()
  await settle()
  const opened = mount(View)
  await settle()
  assert.deepEqual(opened.updates, [Page])
  assert.equal(loads, 2)
})
