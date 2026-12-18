/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS host adapter. */
/**
 * Hachidori's dictionary pictures on WebKitGTK without AVIF.
 *
 * Hachidori keeps a dictionary's media as the archive had it and answers a popup's `hd_media` with
 * a `data:` URL of those bytes. Many dictionaries ship their pictures as AVIF, which Chrome and
 * Firefox draw but some distributions' WebKitGTK builds (Ubuntu's, the AppImage's) cannot decode:
 * the picture stayed an empty box in Kimochi. Yomitan converts at import (linux-dictionary-images.js);
 * Hachidori has no importer hook, so the hub converts the answer instead, with the same native
 * command (`linux_dictionary_image`, libavif to PNG), for the pages that draw it (a popup, the
 * search page). Every window shares one WebView, so the hub's own window says whether AVIF
 * decodes: the first AVIF picture is tried there, and the answer is kept. Anything else, and
 * every other platform, passes through untouched.
 */

const AVIF_PREFIX = 'data:image/avif;base64,'
/** The contexts that draw a picture; the engine's own (Anki export) keep the original bytes. */
const DRAWING_KINDS = new Set(['content', 'page'])

function decodeBase64(win, text) {
  const binary = win.atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i)
  return bytes
}

function encodeBase64(win, bytes) {
  const strings = []
  for (let at = 0; at < bytes.length; at += 32768) strings.push(String.fromCharCode(...bytes.subarray(at, at + 32768)))
  return win.btoa(strings.join(''))
}

function asBytes(value) {
  if (value instanceof Uint8Array) return value
  if (value instanceof ArrayBuffer) return new Uint8Array(value)
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
  return new Uint8Array(value ?? [])
}

/** Whether this window's WebView draws `url`: an `<img>` that decodes it. */
export function imageDecodes(win, url) {
  const image = new win.Image()
  image.src = url
  return image.decode().then(
    () => true,
    () => false
  )
}

/**
 * `(message, reply, kind) => reply`: a Hachidori `hd_media` answer whose AVIF this WebView cannot
 * draw comes back as PNG; everything else comes back as it was.
 */
export function createMediaImages({ win, os, invoke, report = () => {}, decodes = imageDecodes }) {
  if (os !== 'linux') return (message, reply) => reply
  /** `undefined` until the first AVIF picture says whether this WebView draws AVIF. */
  let avifDecodes
  let probe = null

  const convert = async (dataUrl) => {
    const png = asBytes(await invoke('linux_dictionary_image', decodeBase64(win, dataUrl.slice(AVIF_PREFIX.length))))
    return `data:image/png;base64,${encodeBase64(win, png)}`
  }

  return async (message, reply, kind) => {
    if (message?.type !== 'hd_media' || !DRAWING_KINDS.has(kind)) return reply
    const dataUrl = reply?.dataUrl
    if (typeof dataUrl !== 'string' || !dataUrl.startsWith(AVIF_PREFIX)) return reply
    if (avifDecodes === undefined) {
      probe ??= decodes(win, dataUrl)
      const drawn = await probe
      // A picture that does draw settles it; one that does not may just be broken, so the
      // conversion below decides.
      if (drawn) avifDecodes = true
    }
    if (avifDecodes) return reply
    try {
      const converted = { ...reply, dataUrl: await convert(dataUrl) }
      if (avifDecodes === undefined) {
        avifDecodes = false
        report({ check: 'ext-host-avif-converted', path: String(message.path ?? '').slice(0, 200) })
      }
      return converted
    } catch (error) {
      probe = null
      report({ check: 'ext-host-avif-failed', error: String(error?.message ?? error).slice(0, 500) })
      return reply
    }
  }
}
