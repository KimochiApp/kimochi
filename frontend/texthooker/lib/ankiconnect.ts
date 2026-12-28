/* ankiconnect.ts — TS wrapper around the Rust AnkiConnect commands +
   a sendCardForTerm orchestrator. Status pub/sub mirrors yomitan.ts. */

import { invoke } from '@tauri-apps/api/core'
import type { AnkiConnectStatus } from '@ui/anki-connect'
import { attachSentenceAudio } from './sentenceAudio'
import { attachScreenshot } from './screenshots'
import { boldWord, type SentenceWord } from './boldWord'
import { glossaryMarkerValue, markerFromText, takesSessionName } from './ankiMarkers'
import type { AnkiFieldMapping, AnkiMediaItem, AnkiStatus, YomitanAnkiFields } from './types'

/* ---------------- status pub/sub ---------------- */

type StatusSub = (s: AnkiStatus) => void
const subs = new Set<StatusSub>()
let current: AnkiStatus = 'unknown'

function setStatus(next: AnkiStatus) {
  if (next === current) return
  current = next
  for (const fn of subs) {
    try {
      fn(next)
    } catch (e) {
      console.error(e)
    }
  }
}

export function onAnkiStatus(fn: StatusSub): () => void {
  subs.add(fn)
  fn(current)
  return () => {
    subs.delete(fn)
  }
}

export function getAnkiStatus(): AnkiStatus {
  return current
}

/* ---------------- thin invoke wrappers ---------------- */

/** The connection check behind Settings → Anki: the given address and key, or the saved ones.
 *  Never rejects for a failed connection; the status says what happened. */
export async function checkAnkiConnect(url?: string, key?: string): Promise<AnkiConnectStatus> {
  const status = await invoke<AnkiConnectStatus>('anki_connect_status', {
    url: url ?? null,
    key: key ?? null
  })
  setStatus(status.state === 'connected' ? 'ok' : 'err')
  return status
}

export async function probeAnki(url: string): Promise<{ ok: true; latencyMs: number } | { ok: false; error: string }> {
  try {
    const ms = await invoke<number>('anki_probe', { url })
    setStatus('ok')
    return { ok: true, latencyMs: ms }
  } catch (err) {
    setStatus('err')
    return { ok: false, error: String(err) }
  }
}

export async function listDecks(url: string): Promise<string[]> {
  return invoke<string[]>('anki_deck_names', { url })
}

export async function listModels(url: string): Promise<string[]> {
  return invoke<string[]>('anki_model_names', { url })
}

export async function listModelFields(url: string, model: string): Promise<string[]> {
  return invoke<string[]>('anki_model_field_names', {
    url,
    modelName: model
  })
}

export async function findNotesByQuery(url: string, query: string): Promise<number[]> {
  return invoke<number[]>('anki_find_notes', { url, query })
}

export async function openInAnkiBrowser(url: string, query: string): Promise<void> {
  await invoke<number[]>('anki_gui_browse', { url, query })
}

/** Store a media file; resolves with the name it was stored under, which fields must use: Anki
 *  keeps `filename` unless another file has it, and Manatan SRS converts and renames every file
 *  (`a.mp3` becomes `mtn_<hash>.webm`). */
export async function storeMedia(url: string, filename: string, base64: string): Promise<string> {
  return invoke<string>('anki_store_media_file', {
    url,
    filename,
    dataBase64: base64
  })
}

/** The markers with each stored media file's sent name replaced by the name it was stored under
 *  (`renamed`: sent → stored), wherever the markers name it (`[sound:…]`, `<img src="…">`). */
export function withStoredMediaNames(markers: YomitanAnkiFields, renamed: Map<string, string>): YomitanAnkiFields {
  const changes = [...renamed].filter(([sent, stored]) => sent && stored && sent !== stored)
  if (changes.length === 0) return markers
  const out: YomitanAnkiFields = { ...markers }
  for (const [marker, value] of Object.entries(out)) {
    if (typeof value !== 'string') continue
    let next = value
    for (const [sent, stored] of changes) next = next.split(sent).join(stored)
    ;(out as Record<string, unknown>)[marker] = next
  }
  return out
}

/** Add a note. Returns { id, duplicate }. Catches the "duplicate" error and
 *  recovers the existing note id via findNotes when possible. `card` names the
 *  word for the Anki tab's record of the session's cards (native reads it from
 *  the fields otherwise). Native puts the open session's name in `sessionFields`. */
export async function addNote(
  url: string,
  deck: string,
  model: string,
  fields: Record<string, string>,
  tags: string[],
  expressionFieldName: string,
  expressionValue: string,
  card: { term: string | null; reading: string | null } = {
    term: null,
    reading: null
  },
  sessionFields: string[] = []
): Promise<{ id: number; duplicate: boolean }> {
  try {
    const id = await invoke<number>('anki_add_note', {
      url,
      deck,
      model,
      fields,
      tags,
      allowDuplicate: false,
      term: card.term,
      reading: card.reading,
      sessionFields
    })
    return { id, duplicate: false }
  } catch (err) {
    const msg = String(err)
    if (!/duplicate/i.test(msg)) throw err
    // Try to find the existing note by the expression field's exact value.
    const safe = expressionValue.replace(/"/g, '\\"')
    const query = `"${expressionFieldName}:${safe}"`
    let ids: number[] = []
    try {
      ids = await findNotesByQuery(url, query)
    } catch {
      // ignore — fall through to original error if recovery fails
    }
    if (ids.length > 0) {
      return { id: ids[0], duplicate: true }
    }
    throw err
  }
}

/* ---------------- mining orchestrator ---------------- */

export interface SendCardOpts {
  ankiUrl: string
  deck: string
  model: string
  modelFields: string[]
  mappings: AnkiFieldMapping[]
  tags: string[]
  yomitan: {
    fields: YomitanAnkiFields
    audioMedia: AnkiMediaItem[]
    dictionaryMedia: AnkiMediaItem[]
  }
  sentence: string | null
  /** The looked-up word in `sentence`, bold in the sentence field (`cardBoldWord`); none: plain. */
  sentenceWord?: SentenceWord | null
  /** The OCR scan the sentence was read in, when known: its screenshot goes on the card. */
  scan?: string | null
  /** Text the reader selected in the pop-up, for the `popup-selection-text` marker (as Yomitan). */
  popupSelectionText?: string
}

export interface SendCardResult {
  noteId: number
  duplicate: boolean
}

/** The field Anki/AnkiConnect dedups on: the first field of the note type.
 *  Returns the field name and the value it would hold for this term, so a
 *  pre-add existence check and the actual add agree on the dedup key. */
export function resolveExpressionField(
  modelFields: string[],
  mappings: AnkiFieldMapping[],
  fields: YomitanAnkiFields,
  sentence: string | null
): { name: string; value: string } {
  const name = modelFields[0] ?? 'Expression'
  const mapping = mappings.find((m) => m.ankiField === name)
  const value = mapping ? resolveFieldValue(mapping, fields, sentence) : ''
  return { name, value }
}

/** True if a note with this expression already exists in the deck. Used to
 *  show a "already added" state before offering to add. Throws on transport
 *  errors so callers can distinguish "not present" from "couldn't check". */
const NOTE_EXISTS_TTL_MS = 15_000
const NOTE_EXISTS_MAX = 256
const noteExistsCache = new Map<string, { at: number; noteId: number | null }>()
const noteExistsInFlight = new Map<string, Promise<number | null>>()

export async function noteExistsForTerm(
  url: string,
  deck: string,
  expressionFieldName: string,
  expressionValue: string
): Promise<number | null> {
  if (!expressionValue.trim()) return null
  const safeField = expressionFieldName.replace(/"/g, '\\"')
  const safeValue = expressionValue.replace(/"/g, '\\"')
  const safeDeck = deck.replace(/"/g, '\\"')
  const query = `"deck:${safeDeck}" "${safeField}:${safeValue}"`
  const key = `${url}\0${query}`
  const now = Date.now()
  const cached = noteExistsCache.get(key)
  if (cached && now - cached.at < NOTE_EXISTS_TTL_MS) return cached.noteId
  const pending = noteExistsInFlight.get(key)
  if (pending) return pending
  const req = findNotesByQuery(url, query)
    .then((ids) => {
      const noteId = ids.length > 0 ? ids[0] : null
      if (noteExistsCache.size >= NOTE_EXISTS_MAX) {
        const oldest = noteExistsCache.keys().next().value
        if (oldest !== undefined) noteExistsCache.delete(oldest)
      }
      noteExistsCache.set(key, { at: Date.now(), noteId })
      return noteId
    })
    .finally(() => {
      noteExistsInFlight.delete(key)
    })
  noteExistsInFlight.set(key, req)
  return req
}

/** Yomitan's marker for the text selected in the pop-up; Kimochi's pop-up fills it itself. */
export const POPUP_SELECTION_MARKER = 'popup-selection-text'

/** The selection as a field's HTML, as Yomitan writes it: escaped, its line breaks kept. */
export function selectionHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/\r?\n/g, '<br>\n')
}

function markerValue(marker: string, yomitan: YomitanAnkiFields, sentence: string | null): string {
  // The Yomitan API is asked about the word alone, so its own `sentence` is always empty.
  if (marker === 'sentence') return sentence ?? ''
  const v = glossaryMarkerValue(marker, yomitan) ?? (yomitan as Record<string, string | undefined>)[marker]
  return typeof v === 'string' ? v : ''
}

function resolveFieldValue(mapping: AnkiFieldMapping, yomitan: YomitanAnkiFields, sentence: string | null): string {
  switch (mapping.mappingType) {
    case 'marker':
      return mapping.marker ? markerValue(mapping.marker, yomitan, sentence) : ''
    case 'sentence':
      return sentence ?? ''
    case 'sentenceAudio':
    case 'wordAudio':
      // Filled in after the card is added (attachSentenceAudio).
      return ''
    case 'literal': {
      // A marker typed before Kimochi knew it, or with Yomitan's braces, was saved as text.
      const marker = markerFromText(mapping.literal ?? '')
      return marker ? markerValue(marker, yomitan, sentence) : (mapping.literal ?? '')
    }
    case 'empty':
      return ''
    default:
      return ''
  }
}

/** Send the current popover term as an Anki card.
 *  1. storeMedia for each audio + dictionary media item
 *  2. resolve field mappings → record
 *  3. addNote (with duplicate detection)
 *  4. a new card gets its line's recorded audio and its scan's screenshot afterwards, when on
 */
export async function sendCardForTerm(opts: SendCardOpts): Promise<SendCardResult> {
  const { ankiUrl, deck, model, modelFields, mappings, tags, yomitan, sentence } = opts
  // Not one of /ankiFields' markers: the selection is the pop-up's, read as the card was added.
  const sentMarkers: YomitanAnkiFields = {
    ...yomitan.fields,
    [POPUP_SELECTION_MARKER]: selectionHtml(opts.popupSelectionText ?? '')
  }

  // 1. Store any media bundled with the term, and name each file in the fields as it was stored.
  const renamed = new Map<string, string>()
  for (const item of [...yomitan.audioMedia, ...yomitan.dictionaryMedia]) {
    renamed.set(item.ankiFilename, await storeMedia(ankiUrl, item.ankiFilename, item.contentBase64))
  }
  const markers = withStoredMediaNames(sentMarkers, renamed)

  // 2. Build the fields record. Skip Anki fields with no mapping (default empty). The sentence
  //    field has the looked-up word in bold; matching the card to its line (sentence audio, the
  //    screenshot) uses the plain sentence.
  const sentenceField = sentence === null ? null : boldWord(sentence, opts.sentenceWord)
  const fields: Record<string, string> = {}
  const mappingByField = new Map(mappings.map((m) => [m.ankiField, m]))
  for (const f of modelFields) {
    const m = mappingByField.get(f)
    if (m) {
      fields[f] = resolveFieldValue(m, markers, sentenceField)
    } else {
      fields[f] = ''
    }
  }

  // 3. Add note. For duplicate recovery we use the first Anki field as the
  //    dedup key (Anki/AnkiConnect's default duplicate check looks there).
  const { name: expressionFieldName, value: expressionValue } = resolveExpressionField(
    modelFields,
    mappings,
    markers,
    sentenceField
  )
  const { id, duplicate } = await addNote(
    ankiUrl,
    deck,
    model,
    fields,
    tags,
    expressionFieldName,
    expressionValue,
    { term: yomitan.fields.expression ?? null, reading: yomitan.fields.reading ?? null },
    mappings.filter((m) => m.ankiField in fields && takesSessionName(m)).map((m) => m.ankiField)
  )
  // Update the existence cache immediately so subsequent lookups reflect the added card.
  if (expressionValue.trim()) {
    const safeField = expressionFieldName.replace(/"/g, '\\"')
    const safeValue = expressionValue.replace(/"/g, '\\"')
    const safeDeck = deck.replace(/"/g, '\\"')
    const query = `"deck:${safeDeck}" "${safeField}:${safeValue}"`
    noteExistsCache.set(`${ankiUrl}\0${query}`, { at: Date.now(), noteId: id })
  }
  // 4. In the background: the card is not held up while the voice finishes or is cut.
  if (!duplicate) {
    const fieldFor = (type: AnkiFieldMapping['mappingType']): string | null =>
      mappings.find((m) => m.mappingType === type)?.ankiField ?? null
    attachSentenceAudio(
      ankiUrl,
      id,
      sentence,
      fieldFor('sentenceAudio'),
      yomitan.fields.expression ?? null,
      fieldFor('wordAudio'),
      yomitan.fields.reading ?? null
    )
    attachScreenshot(ankiUrl, id, sentence, opts.scan ?? null)
  }
  return { noteId: id, duplicate }
}
