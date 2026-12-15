/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS test. */
/**
 * Yomitan's monochrome dictionary images in WebKit (#430). The rule leans on three things in
 * Yomitan's own stylesheet; an engine update that changes one should fail here, not on a Mac.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'
import vm from 'node:vm'
import { yomitanShimSource } from './yomitan-shims.mjs'

const read = (file) => readFileSync(new URL(`../${file}`, import.meta.url), 'utf8')
const css = /MONOCHROME_IMAGES_CSS = `([^`]*)`/.exec(read('host/yomitan/common.js'))?.[1] ?? ''

test('only WebKit takes the rule, for both themes', () => {
  assert.match(css.trim(), /^@supports \(-webkit-hyphens: none\) \{/)
  assert.match(css, /:root \.gloss-image-link\[data-appearance=monochrome\] \.gloss-image/)
  assert.match(css, /:root\[data-theme=dark\] \.gloss-image-link\[data-appearance=monochrome\] \.gloss-image/)
})

for (const bundle of ['shim.js', 'panel-shim.js'])
  test(`a pop-up page gets it from ${bundle}`, async () => {
    const styles = []
    const frame = vm.createContext({ URL, console, structuredClone, Promise, TextEncoder, setTimeout, clearTimeout })
    vm.runInContext(
      `window = globalThis; top = window
      location = {href:'tauri://localhost/popup.html',origin:'tauri://localhost',protocol:'tauri:',pathname:'/popup.html'}
      navigator = {language:'en',platform:'MacIntel'}
      document = {createElement: () => ({dataset: {}}), querySelectorAll: () => [], addEventListener() {}}
      addEventListener = () => {}; dispatchEvent = () => {}
      CustomEvent = class {}; fetch = async () => ({json: async () => ({})})
      MessageChannel = class { constructor() { this.port1 = {postMessage() {}, close() {}}; this.port2 = {postMessage() {}, close() {}} } }
      __TAURI__ = {core: {invoke: async () => null}, event: {listen: async () => () => {}, emit: async () => {}}}`,
      frame
    )
    frame.document.head = {
      append: (style) => styles.push(style),
      querySelector: () => null,
      querySelectorAll: () => styles
    }
    vm.runInContext(await yomitanShimSource(bundle, { network: 'Promise.resolve()' }), frame)
    assert.equal(styles.filter((style) => style.textContent?.includes('monochrome')).length, 1)
  })

const sheet = 'extensions/yomitan/css/structured-content.css'
const fetched = existsSync(new URL(`../${sheet}`, import.meta.url))
test(
  'Yomitan still colours them with a shadow WebKit does not draw',
  { skip: !fetched && 'Yomitan not fetched' },
  () => {
    const rule = /\.gloss-image-link\[data-appearance=monochrome\] \.gloss-image\s*\{([^}]*)\}/.exec(read(sheet))?.[1]
    assert.match(rule ?? '', /--shadow-settings: 0 0 0\.01px var\(--text-color\)/)
    assert.match(rule ?? '', /filter:[^;]*drop-shadow\(var\(--shadow-settings\)\)/)
  }
)
