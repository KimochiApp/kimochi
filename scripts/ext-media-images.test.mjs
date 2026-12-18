import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createMediaImages } from '../host/ext/media-images.js'

const win = { atob, btoa }
const AVIF = readFileSync(new URL('../src-tauri/src/platform/linux/testdata/sample.avif', import.meta.url))
const avifUrl = `data:image/avif;base64,${AVIF.toString('base64')}`
const PNG = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10, 1, 2, 3])
const pngUrl = `data:image/png;base64,${Buffer.from(PNG).toString('base64')}`
const media = { type: 'hd_media', target: 'hoshidicts-offscreen', dictionary: 'Dict', path: 'img/a.avif' }
const reply = (dataUrl) => ({ type: 'hd_media_result', requestId: 'media-1', generation: 3, dataUrl })

function setup({ os = 'linux', drawn = false, convert = async () => PNG.buffer } = {}) {
  const calls = { decodes: 0, invoke: [], reports: [] }
  const fix = createMediaImages({
    win,
    os,
    invoke: async (command, bytes) => {
      calls.invoke.push({ command, bytes })
      return convert(bytes)
    },
    report: (value) => calls.reports.push(value),
    decodes: async () => {
      calls.decodes += 1
      return drawn
    }
  })
  return { fix, calls }
}

test('an AVIF picture the WebView cannot draw reaches the popup as PNG', async () => {
  const { fix, calls } = setup()
  const answer = await fix(media, reply(avifUrl), 'content')
  assert.equal(answer.dataUrl, pngUrl)
  assert.equal(answer.type, 'hd_media_result')
  assert.equal(answer.requestId, 'media-1')
  assert.equal(answer.generation, 3)
  assert.equal(calls.invoke.length, 1)
  assert.equal(calls.invoke[0].command, 'linux_dictionary_image')
  assert.ok(calls.invoke[0].bytes instanceof Uint8Array)
  assert.deepEqual(Buffer.from(calls.invoke[0].bytes), AVIF)
  assert.equal(calls.reports[0].check, 'ext-host-avif-converted')
})

test('once AVIF is known not to draw, later pictures convert without another probe', async () => {
  const { fix, calls } = setup()
  await fix(media, reply(avifUrl), 'content')
  await fix(media, reply(avifUrl), 'page')
  assert.equal(calls.decodes, 1)
  assert.equal(calls.invoke.length, 2)
  assert.equal(calls.reports.filter((r) => r.check === 'ext-host-avif-converted').length, 1)
})

test('a WebView that draws AVIF keeps the original bytes and never converts', async () => {
  const { fix, calls } = setup({ drawn: true })
  const original = reply(avifUrl)
  assert.equal(await fix(media, original, 'content'), original)
  assert.equal(await fix(media, reply(avifUrl), 'content').then((r) => r.dataUrl), avifUrl)
  assert.equal(calls.decodes, 1)
  assert.equal(calls.invoke.length, 0)
})

test('other platforms, formats, messages and the engine’s own contexts pass through', async () => {
  const { fix: mac, calls: macCalls } = setup({ os: 'mac' })
  const original = reply(avifUrl)
  assert.equal(await mac(media, original, 'content'), original)
  assert.equal(macCalls.decodes + macCalls.invoke.length, 0)

  const { fix, calls } = setup()
  const png = reply(pngUrl)
  assert.equal(await fix(media, png, 'content'), png)
  const empty = reply(null)
  assert.equal(await fix(media, empty, 'content'), empty)
  const lookup = { type: 'hd_lookup_result', dataUrl: avifUrl }
  assert.equal(await fix({ type: 'hd_lookup' }, lookup, 'content'), lookup)
  // Anki export reads media from the engine's own contexts: it keeps the dictionary's bytes.
  assert.equal(await fix(media, original, 'offscreen'), original)
  assert.equal(await fix(media, original, 'background'), original)
  assert.equal(calls.decodes + calls.invoke.length, 0)
})

test('a picture neither the WebView nor libavif can decode is left as it was, and asked again later', async () => {
  let fail = true
  const { fix, calls } = setup({
    convert: async () => {
      if (fail) throw Error('AVIF decode failed: BMFF parsing failed')
      return PNG
    }
  })
  const broken = reply(avifUrl)
  assert.equal(await fix(media, broken, 'content'), broken)
  assert.equal(calls.reports.at(-1).check, 'ext-host-avif-failed')
  fail = false
  assert.equal((await fix(media, reply(avifUrl), 'content')).dataUrl, pngUrl)
  assert.equal(calls.decodes, 2)
})

test('the hub runs Hachidori media answers through the conversion', () => {
  const hub = readFileSync(new URL('../host/ext/hub.js', import.meta.url), 'utf8')
  assert.match(hub, /createMediaImages\(/)
  assert.match(hub, /this\.mediaImages\(\s*args\.message,\s*await this\.deliver\(/)
})
