/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS host adapter. */
/**
 * `speechSynthesis` for extension pages on WebKitGTK builds that have none.
 *
 * Hachidori's default pronunciation source is browser speech (`speech.js`: `speechSynthesis`,
 * `SpeechSynthesisUtterance`). Chrome, Firefox, macOS's and Windows' WebViews have it; WebKitGTK
 * has it only when built with libspiel, which Ubuntu's and the AppImage's are not, so the source
 * failed with "undefined is not an object (evaluating 'speech.getVoices')". This puts the Web
 * Speech API back, spoken by the system's speech-dispatcher (`platform/linux/speech.rs`), the
 * service Firefox and Chrome speak through on Linux. The calls go to the hub (`speech`), which
 * runs the native commands.
 *
 * Voices load on first use; `voiceschanged` fires when they arrive, even when there are none (no
 * speech-dispatcher, as on the Steam Deck), so a page waiting for voices learns at once that there
 * are none instead of waiting out its deadline. While there are none, each new `voiceschanged`
 * listener looks again (speech-dispatcher may have started since). Utterances are spoken one at a
 * time, in order, as the Web Speech API queues them.
 */

const INSTALLED = Symbol.for('kimochi.speechSynthesis.installed')

/** Whether this window needs one: Linux, and no speech synthesis of its own. */
export function needsSpeechSynthesis(win, os) {
  return os === 'linux' && !win.speechSynthesis && !win[INSTALLED]
}

function speechEvent(win, type, utterance, extra = {}) {
  const event = new win.Event(type)
  Object.assign(event, { utterance, charIndex: 0, charLength: 0, elapsedTime: 0, name: '' }, extra)
  return event
}

/** EventTarget with `on<type>` handler properties, as the Web Speech API objects have. */
function withHandlers(target, types) {
  for (const type of types) {
    let handler = null
    Object.defineProperty(target, `on${type}`, {
      configurable: true,
      enumerable: true,
      get: () => handler,
      set(value) {
        if (handler) target.removeEventListener(type, handler)
        handler = typeof value === 'function' ? value : null
        if (handler) target.addEventListener(type, handler)
      }
    })
  }
}

/**
 * Install `speechSynthesis` and `SpeechSynthesisUtterance` on `win`.
 *
 * @param {Window} win
 * @param {(action: string, args?: object) => Promise<any>} call the hub's `speech` call
 * @param {(value: object) => void} [report]
 */
export function installSpeechSynthesis(win, call, report = () => {}) {
  if (win[INSTALLED]) return win.speechSynthesis
  win[INSTALLED] = true

  class SpeechSynthesisUtterance extends win.EventTarget {
    constructor(text = '') {
      super()
      this.text = String(text)
      this.lang = ''
      this.voice = null
      this.rate = 1
      this.pitch = 1
      this.volume = 1
      withHandlers(this, ['start', 'end', 'error', 'pause', 'resume', 'mark', 'boundary'])
    }
  }

  let voices = []
  let loading = null
  let loaded = false

  class SpeechSynthesis extends win.EventTarget {
    addEventListener(type, listener, options) {
      super.addEventListener(type, listener, options)
      // A page that found no voices waits for `voiceschanged` (Hachidori's speech.js does, inside
      // its 15-second deadline). With none known, look again, and say so either way.
      if (type === 'voiceschanged' && loaded && !voices.length && loading) {
        loading = null
        void loadVoices()
      }
    }
  }
  const speech = new SpeechSynthesis()
  withHandlers(speech, ['voiceschanged'])

  const loadVoices = () => {
    loading ??= call('voices')
      .then(
        (list) => (Array.isArray(list) ? list : []),
        (error) => {
          report({ check: 'speech-voices-failed', error: String(error?.message ?? error) })
          return []
        }
      )
      .then((list) => {
        // Native lists speech-dispatcher's default module first, so a page that takes the first
        // voice of its language gets what speech-dispatcher would choose. None is `default`:
        // speech-dispatcher has a default module, not a default voice across languages.
        voices = list.map((voice) =>
          Object.freeze({
            voiceURI: voice.voiceURI,
            name: voice.name,
            lang: voice.lang,
            localService: true,
            default: false
          })
        )
        loaded = true
        speech.dispatchEvent(new win.Event('voiceschanged'))
        return voices
      })
    return loading
  }

  /** Utterances waiting their turn, and `{utterance, id, cancelled}` for the one speaking. */
  const queue = []
  let current = null
  /** Names each utterance for native, so a cancel stops that one and never a newer one. */
  const documentId = Math.random().toString(36).slice(2)
  let spoken = 0

  const finish = (utterance, type, extra) => {
    utterance.dispatchEvent(speechEvent(win, type, utterance, extra))
  }

  const next = () => {
    if (current || !queue.length) return
    const utterance = queue.shift()
    const job = { utterance, id: `${documentId}-${++spoken}`, cancelled: false }
    current = job
    const settle = (type, extra) => {
      if (job.cancelled) return
      current = null
      finish(utterance, type, extra)
      next()
    }
    finish(utterance, 'start')
    const text = utterance.text
    if (!text.trim()) {
      queueMicrotask(() => settle('end'))
      return
    }
    call('speak', {
      id: job.id,
      text,
      lang: utterance.lang || utterance.voice?.lang || null,
      voice: utterance.voice?.voiceURI ?? null,
      rate: Number(utterance.rate),
      pitch: Number(utterance.pitch),
      volume: Number(utterance.volume)
    }).then(
      (outcome) => settle(...(outcome === 'cancelled' ? ['error', { error: 'interrupted' }] : ['end'])),
      (error) => {
        if (!job.cancelled) report({ check: 'speech-speak-failed', error: String(error?.message ?? error) })
        settle('error', { error: 'synthesis-failed' })
      }
    )
  }

  Object.defineProperties(speech, {
    speaking: { get: () => current !== null },
    pending: { get: () => queue.length > 0 },
    paused: { get: () => false }
  })
  Object.assign(speech, {
    getVoices() {
      void loadVoices()
      return voices.slice()
    },
    speak(utterance) {
      if (!(utterance instanceof SpeechSynthesisUtterance)) {
        throw new TypeError("Failed to execute 'speak': parameter 1 is not a SpeechSynthesisUtterance.")
      }
      queue.push(utterance)
      next()
    },
    cancel() {
      const dropped = queue.splice(0)
      const speaking = current
      current = null
      for (const utterance of dropped) finish(utterance, 'error', { error: 'canceled' })
      if (speaking) {
        speaking.cancelled = true
        void call('cancel', { id: speaking.id }).catch(() => {})
        finish(speaking.utterance, 'error', { error: 'interrupted' })
      }
    },
    // speech-dispatcher can pause, but a word's pronunciation is never paused: no-ops, as Chrome's
    // are for voices that cannot.
    pause() {},
    resume() {}
  })

  for (const [name, value] of [
    ['speechSynthesis', speech],
    ['SpeechSynthesisUtterance', SpeechSynthesisUtterance]
  ]) {
    Object.defineProperty(win, name, { configurable: true, writable: true, value })
  }
  return speech
}
