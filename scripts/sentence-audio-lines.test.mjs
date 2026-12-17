/**
 * The Log's side of sentence audio (frontend/texthooker/lib/sentenceAudio.ts): lines reported before
 * the setting has been read wait for it. The first line after a start arrived before the read
 * finished and was dropped as if the setting were off: the first voiced line after coming back to
 * the game never got its audio.
 */
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtemp, rm } from 'node:fs/promises'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { tmpdir } from 'node:os'
import path from 'node:path'
import { build } from 'esbuild'

const stubs = {
  '@tauri-apps/api/core': `export const invoke = (cmd, args) => { globalThis.__sent.push([cmd, args]); return Promise.resolve() }`,
  '@tauri-apps/api/event': `export const listen = () => Promise.resolve(() => {})`,
  react: `export const useSyncExternalStore = () => undefined`,
  settings: `
    export const getSetting = () => new Promise((resolve) => { globalThis.__resolveSetting = resolve })
    export const onSettingsChange = () => () => {}`,
  player: `export const createLineAudioPlayer = () => ({})`
}

const outDir = await mkdtemp(path.join(tmpdir(), 'kimochi-sentence-audio-'))
const outfile = path.join(outDir, 'sentence-audio.mjs')
await build({
  entryPoints: [fileURLToPath(new URL('../frontend/texthooker/lib/sentenceAudio.ts', import.meta.url))],
  outfile,
  bundle: true,
  format: 'esm',
  platform: 'neutral',
  target: 'es2022',
  alias: { '@ui': fileURLToPath(new URL('../ui', import.meta.url)) },
  plugins: [
    {
      name: 'stubs',
      setup(builder) {
        builder.onResolve({ filter: /^(@tauri-apps\/api\/(core|event)|react)$/ }, (a) => ({
          path: a.path,
          namespace: 'stub'
        }))
        builder.onResolve({ filter: /bridge\/settings$/ }, () => ({ path: 'settings', namespace: 'stub' }))
        builder.onResolve({ filter: /\/lineAudioPlayer$/ }, () => ({ path: 'player', namespace: 'stub' }))
        builder.onLoad({ filter: /.*/, namespace: 'stub' }, (a) => ({ contents: stubs[a.path], loader: 'js' }))
      }
    }
  ]
})
globalThis.__sent = []
const { reportLine } = await import(pathToFileURL(outfile).href)
test.after(() => rm(outDir, { recursive: true, force: true }))

const line = (uid, text) => ({ uid, text, ts: 1000, source: 'websocket' })
const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

test('a line reported before the setting is read is sent once it is, when sentence audio is on', async () => {
  reportLine(line('a', '「ささ、早く着替えて教会行きましょうね♪」'))
  await settle()
  assert.deepEqual(globalThis.__sent, [], 'nothing is sent before the setting is known')
  globalThis.__resolveSetting({ enabled: true })
  await settle()
  assert.deepEqual(
    globalThis.__sent.map(([cmd, args]) => [cmd, args.uid]),
    [['sentence_audio_line', 'a']]
  )
  reportLine(line('b', '「うーん…やっぱりパス」'))
  assert.deepEqual(
    globalThis.__sent.map(([, args]) => args.uid),
    ['a', 'b']
  )
})
