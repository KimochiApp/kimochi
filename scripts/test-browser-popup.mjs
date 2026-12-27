// npm run build:browser && node scripts/test-browser-popup.mjs
// A real unpacked extension in a temporary profile. Replace only its WebSocket
// transport so this never touches a running Kimochi or writes a real note.
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { cp, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { launchChrome, evaluate, waitFor } from './cdp.mjs'

function mockSocket(css) {
  globalThis.WebSocket = class {
    static OPEN = 1
    readyState = 1
    constructor() {
      globalThis.changeSettings = (settings) =>
        this.onmessage({ data: JSON.stringify({ type: 'settings', settings: { active: true, ...settings } }) })
      queueMicrotask(() => this.onopen())
    }
    send(raw) {
      const { type, command, args, id, ...payload } = JSON.parse(raw)
      const reply = (value) => this.onmessage({ data: JSON.stringify({ type: 'result', id, ...value }) })
      if (type === 'hello')
        this.onmessage({
          // The pop-up is off, as it is until switched on in Kimochi.
          data: JSON.stringify({ type: 'welcome', settings: { active: true, dictionaryPopup: false }, css })
        })
      if (type === 'scan') {
        globalThis.scans ??= []
        globalThis.scans.push(payload)
        reply({
          scan: `scan-${scans.length}`,
          lines: [
            {
              text: '日本語',
              points: [
                [0.1, 0.1],
                [0.2, 0.1],
                [0.2, 0.15],
                [0.1, 0.15]
              ]
            }
          ]
        })
      }
      if (type !== 'popup') return
      if (command === 'yomitan_tokenize') globalThis.tokenized = true
      if (command === 'anki_add_note') globalThis.note = args
      if (command === 'screenshot_attach') globalThis.shot = args
      reply({
        value:
          {
            yomitan_tokenize: [{ content: [[{ text: '日本語' }]] }],
            browser_popup_config: {
              language: 'ja',
              anki: {
                deck: 'Japanese',
                model: 'Basic',
                modelFields: ['Word', 'Sentence', 'Picture'],
                mappings: [
                  { ankiField: 'Word', mappingType: 'template', template: '{expression} [{reading}]' },
                  { ankiField: 'Sentence', mappingType: 'template', template: '<b>{cloze-body}</b>{cloze-suffix}' },
                  { ankiField: 'Picture', mappingType: 'template', template: '{screenshot}' }
                ],
                tags: []
              }
            },
            yomitan_ankifields: {
              fields: [{ expression: '日本語', reading: 'にほんご', glossary: 'Japanese language' }]
            },
            anki_find_notes: [],
            anki_add_note: 123
          }[command] ?? null
      })
    }
    close() {}
  }
}

const extension = await mkdtemp(join(tmpdir(), 'kimochi-popup-'))
const server = createServer((_, res) => res.end('<!doctype html><body style="height:2000px;background:tomato">'))
const browser = await launchChrome({ args: ['--enable-unsafe-extension-debugging'] })
try {
  await cp('browser-extension/extension', extension, { recursive: true })
  const path = join(extension, 'bridge.js')
  const css = await readFile('ui/overlay-text.css', 'utf8')
  await writeFile(path, `(${mockSocket})(${JSON.stringify(css)});\n${await readFile(path, 'utf8')}`)
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const origin = 'http://127.0.0.1:' + server.address().port
  const { id } = await browser.send('Extensions.loadUnpacked', { path: extension })
  async function attach(type) {
    for (let n = 0; n < 80; n++) {
      const { targetInfos } = await browser.send('Target.getTargets')
      const target = targetInfos.find((t) => t.type === type && t.url.includes(id))
      if (target) {
        const { sessionId } = await browser.send('Target.attachToTarget', { targetId: target.targetId, flatten: true })
        return browser.session(sessionId)
      }
      await new Promise((resolve) => setTimeout(resolve, 100))
    }
    throw Error('Missing extension ' + type)
  }
  const other = await browser.newPage(origin + '/other')
  const page = await browser.newPage(origin + '/reader')
  await waitFor(page, 'document.readyState==="complete"')
  const worker = await attach('service_worker')
  await waitFor(worker, '!!globalThis.chrome?.scripting')
  await evaluate(
    worker,
    `(async()=>{
    const {id:tabId}=(await chrome.tabs.query({active:true})).find(t=>t.url.endsWith('/reader'))
    await chrome.scripting.executeScript({target:{tabId},files:['content.js']})
    await chrome.tabs.sendMessage(tabId,{type:'activate'})
  })()`
  )
  const mouse = (type, x, y) => page.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 })
  await mouse('mousePressed', 540, 380)
  await mouse('mouseMoved', 40, 80)
  await mouse('mouseReleased', 40, 80)
  const box = 'document.querySelector(".ocr-word-text")'
  await waitFor(page, '!!' + box)
  assert.deepEqual(await evaluate(worker, '[scans[0].width,scans[0].height]'), [500, 300])
  assert.equal(await evaluate(other, '!!' + box), false)
  const [x, y] = await evaluate(
    page,
    `(()=>{const r=${box}.getBoundingClientRect(); return [r.left+4,r.top+r.height/2]})()`
  )
  assert.ok(Math.abs(x - 94) < 5 && Math.abs(y - 117.5) < 5)
  await mouse('mouseMoved', x, y)
  // Off: Alt does nothing, and Shift hands the text to the browser's own dictionary.
  const open = 'document.querySelector("#kimochi-ext-boxes").hasAttribute("data-open")'
  const press = (key, code, modifiers) => page.send('Input.dispatchKeyEvent', { type: 'keyDown', key, code, modifiers })
  const release = (key, code) => page.send('Input.dispatchKeyEvent', { type: 'keyUp', key, code, modifiers: 0 })
  await press('Alt', 'AltLeft', 1)
  await new Promise((resolve) => setTimeout(resolve, 150))
  assert.equal(await evaluate(page, open), false)
  await release('Alt', 'AltLeft')
  await press('Shift', 'ShiftLeft', 8)
  await waitFor(page, open)
  await release('Shift', 'ShiftLeft')
  assert.equal(await evaluate(worker, '!!globalThis.tokenized'), false)
  await evaluate(worker, 'changeSettings({dictionaryPopup:true})')
  await mouse('mouseMoved', 5, 5)
  await mouse('mouseMoved', x, y)
  // On: Shift still does.
  await page.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Shift', code: 'ShiftLeft', modifiers: 8 })
  await waitFor(page, 'document.querySelector("#kimochi-ext-boxes").hasAttribute("data-open")')
  await new Promise((resolve) => setTimeout(resolve, 150))
  assert.equal(await evaluate(worker, '!!globalThis.tokenized'), false)
  await page.send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Shift', code: 'ShiftLeft', modifiers: 0 })
  await page.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Alt', code: 'AltLeft', modifiers: 1 })
  const popup = await attach('iframe')
  await page.send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Alt', code: 'AltLeft', modifiers: 0 })
  await waitFor(popup, 'document.querySelector(".popover-anki")?.getAttribute("aria-label")==="Add to Anki"')
  assert.match(await evaluate(popup, 'document.body.innerText'), /Japanese language/)
  await evaluate(worker, "globalThis.tokenized=false;changeSettings({dictionaryPopup:true,browserLookupKey:'ctrl'})")
  const nested = (key) =>
    evaluate(
      popup,
      `(()=>{
    const r=document.querySelector('.popover-glossary').getBoundingClientRect()
    window.dispatchEvent(new PointerEvent('pointermove',{clientX:r.left+4,clientY:r.top+9,[${JSON.stringify(key)}]:true}))
  })()`
    )
  await new Promise((resolve) => setTimeout(resolve, 150))
  await nested('altKey')
  await new Promise((resolve) => setTimeout(resolve, 150))
  assert.equal(await evaluate(worker, 'globalThis.tokenized'), false)
  await nested('ctrlKey')
  await waitFor(worker, 'globalThis.tokenized', { timeout: 3000 })
  await evaluate(page, 'document.body.style.background="blue"')
  await evaluate(popup, 'document.querySelector(".popover-anki").click()')
  await waitFor(worker, '!!globalThis.shot')
  // The card names the reading the word came from; Kimochi puts that reading's picture on it.
  assert.deepEqual(await evaluate(worker, '[shot.scan,shot.noteId,shot.field,scans.length]'), [
    'scan-1',
    123,
    'Picture',
    1
  ])
  assert.deepEqual(await evaluate(worker, '[note.fields.Word,note.fields.Sentence,note.fields.Picture]'), [
    '日本語 [にほんご]',
    '<b>日本語</b>',
    ''
  ])
  await evaluate(page, 'window.scrollTo(0,200)')
  await waitFor(worker, 'scans.length===2')
  assert.deepEqual(await evaluate(worker, '[scans[1].width,scans[1].height,scans[1].png!==scans[0].png]'), [
    500,
    300,
    true
  ])
  // Switch from an area to a directly picked canvas and verify its own screenshot.
  await evaluate(
    page,
    `const canvas=document.createElement('canvas')
    canvas.style.cssText='position:fixed;left:40px;top:110px;'
    document.body.append(canvas)`
  )
  await evaluate(
    worker,
    `(async()=>{
    const {id:tabId}=(await chrome.tabs.query({active:true})).find(t=>t.url.endsWith('/reader'))
    await chrome.tabs.sendMessage(tabId,{type:'activate'})
  })()`
  )
  await mouse('mouseMoved', 100, 150)
  await mouse('mousePressed', 100, 150)
  await mouse('mouseReleased', 100, 150)
  await waitFor(worker, 'scans.at(-1).width===300 && scans.at(-1).height===150', { timeout: 5000 })
  await waitFor(page, '!!' + box)
  const [cx, cy] = await evaluate(
    page,
    `(()=>{const r=${box}.getBoundingClientRect();return [r.left+2,r.top+r.height/2]})()`
  )
  // A modifier already held when the pointer enters the tab has no keydown here.
  await page.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: cx, y: cy, modifiers: 2 })
  const picture = await attach('iframe')
  await waitFor(picture, 'document.querySelector(".popover-anki")?.getAttribute("aria-label")==="Add to Anki"')
  await evaluate(picture, 'document.querySelector(".popover-anki").click()')
  await waitFor(worker, 'shot.scan===`scan-${scans.length}`', { timeout: 3000 })
  await evaluate(worker, 'changeSettings({dictionaryPopup:false})')
  await waitFor(page, `!(${open})`)
  console.log(
    'Verified the switch, tab isolation, live key changes, area and picture lookups, cards and their screenshots.'
  )
} finally {
  await browser.close()
  server.close()
  await rm(extension, { force: true, recursive: true })
}
