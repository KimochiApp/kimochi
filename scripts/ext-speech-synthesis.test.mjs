import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { installSpeechSynthesis, needsSpeechSynthesis } from '../host/ext/speech-synthesis.js'

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

function fakeWindow() {
  return { EventTarget, Event }
}

/** A hub `speech` call that answers from `voices` and keeps each `speak` until finished. */
function fakeHub(voices) {
  const calls = []
  const speaking = []
  const call = async (action, args = {}) => {
    calls.push({ action, ...args })
    if (action === 'voices') return typeof voices === 'function' ? voices() : voices
    if (action === 'cancel') {
      speaking.shift()?.resolve('cancelled')
      return null
    }
    if (action === 'speak') return new Promise((resolve, reject) => speaking.push({ resolve, reject, args }))
    throw new Error(`unexpected ${action}`)
  }
  return { call, calls, speaking }
}

const OPEN_JTALK = { voiceURI: 'openjtalk/Default', name: 'Default (openjtalk)', lang: 'ja' }
const ESPEAK = { voiceURI: 'espeak-ng/Japanese', name: 'Japanese (espeak-ng)', lang: 'ja' }

test('only Linux windows without speech synthesis get one', () => {
  assert.equal(needsSpeechSynthesis({}, 'linux'), true)
  assert.equal(needsSpeechSynthesis({ speechSynthesis: {} }, 'linux'), false)
  assert.equal(needsSpeechSynthesis({}, 'mac'), false)
  assert.equal(needsSpeechSynthesis({}, 'win'), false)
})

test("Hachidori's voice wait resolves once the system voices arrive", async () => {
  const win = fakeWindow()
  const hub = fakeHub([OPEN_JTALK, ESPEAK])
  const speech = installSpeechSynthesis(win, hub.call)
  assert.equal(win.speechSynthesis, speech)
  assert.deepEqual(speech.getVoices(), [])
  const voices = await new Promise((resolve) =>
    speech.addEventListener('voiceschanged', () => resolve(speech.getVoices()))
  )
  assert.deepEqual(
    voices.map((v) => [v.voiceURI, v.lang, v.localService, v.default]),
    [
      ['openjtalk/Default', 'ja', true, false],
      ['espeak-ng/Japanese', 'ja', true, false]
    ]
  )
  assert.equal(hub.calls.filter((c) => c.action === 'voices').length, 1)
})

test('with no system voices, a page waiting for voices hears at once, each time it waits', async () => {
  const win = fakeWindow()
  let available = []
  const hub = fakeHub(() => available)
  const speech = installSpeechSynthesis(win, hub.call)
  const wait = () =>
    new Promise((resolve) => {
      speech.addEventListener('voiceschanged', () => resolve(speech.getVoices()), { once: true })
      speech.getVoices()
    })
  assert.deepEqual(await wait(), [])
  // A second pronunciation waits again: it must not wait out its deadline.
  assert.deepEqual(await wait(), [])
  // speech-dispatcher started meanwhile: the next wait finds it.
  available = [ESPEAK]
  assert.deepEqual(
    (await wait()).map((v) => v.name),
    ['Japanese (espeak-ng)']
  )
})

test('an utterance is spoken with its voice and language, then ends', async () => {
  const win = fakeWindow()
  const hub = fakeHub([OPEN_JTALK])
  const speech = installSpeechSynthesis(win, hub.call)
  speech.getVoices()
  await settle()
  const utterance = new win.SpeechSynthesisUtterance('きく')
  utterance.lang = 'ja-JP'
  utterance.voice = speech.getVoices()[0]
  const events = []
  utterance.onstart = () => events.push('start')
  utterance.addEventListener('end', () => events.push('end'))
  speech.speak(utterance)
  assert.equal(speech.speaking, true)
  const { args } = hub.speaking[0]
  assert.deepEqual(
    { text: args.text, lang: args.lang, voice: args.voice, rate: args.rate },
    { text: 'きく', lang: 'ja-JP', voice: 'openjtalk/Default', rate: 1 }
  )
  hub.speaking.shift().resolve('end')
  await settle()
  assert.deepEqual(events, ['start', 'end'])
  assert.equal(speech.speaking, false)
})

test('utterances queue, and cancel stops the one speaking and drops the rest', async () => {
  const win = fakeWindow()
  const hub = fakeHub([])
  const speech = installSpeechSynthesis(win, hub.call)
  const first = new win.SpeechSynthesisUtterance('一')
  const second = new win.SpeechSynthesisUtterance('二')
  const errors = []
  for (const u of [first, second]) u.onerror = (event) => errors.push([u.text, event.error])
  speech.speak(first)
  speech.speak(second)
  assert.equal(hub.calls.filter((c) => c.action === 'speak').length, 1, 'the second waits for the first')
  assert.equal(speech.pending, true)
  speech.cancel()
  await settle()
  assert.deepEqual(errors, [
    ['二', 'canceled'],
    ['一', 'interrupted']
  ])
  const spoken = hub.calls.find((c) => c.action === 'speak')
  assert.deepEqual(
    hub.calls.filter((c) => c.action === 'cancel'),
    [{ action: 'cancel', id: spoken.id }],
    'the cancel names the utterance it stops'
  )
  assert.equal(speech.speaking, false)
  assert.equal(speech.pending, false)
})

test('a failed utterance reports synthesis-failed and the next one still speaks', async () => {
  const win = fakeWindow()
  const hub = fakeHub([])
  const reports = []
  const speech = installSpeechSynthesis(win, hub.call, (value) => reports.push(value.check))
  const first = new win.SpeechSynthesisUtterance('一')
  const second = new win.SpeechSynthesisUtterance('二')
  let failed
  first.onerror = (event) => (failed = event.error)
  speech.speak(first)
  speech.speak(second)
  hub.speaking.shift().reject(new Error('speech-dispatcher is not running'))
  await settle()
  assert.equal(failed, 'synthesis-failed')
  assert.deepEqual(reports, ['speech-speak-failed'])
  assert.equal(hub.speaking[0].args.text, '二')
})

test('the hub speaks through the registered native commands', async () => {
  const hub = await readFile(new URL('../host/ext/hub.js', import.meta.url), 'utf8')
  for (const command of ['linux_speech_voices', 'linux_speech_speak', 'linux_speech_cancel'])
    assert.match(hub, new RegExp(`invoke\\('${command}'`))
})
