/* ankiMarkers.ts — the markers a field can take that Kimochi fills from a lookup's glossary, and
   which text in Settings → Anki's field mapping is a marker.

   Yomitan's `{single-glossary-<dictionary>}` is its `{glossary}` with the other dictionaries'
   items left out. Kimochi leaves them out itself instead of asking the Yomitan API for the
   marker: Yomitan fails the whole /ankiFields request, and so the pop-up, on a marker it has no
   template for, which a dictionary's becomes once it is turned off, removed or renamed (Jitendex
   and JMdict have their date in their name). It also costs Yomitan nothing to render. */

import {
  LOCAL_MARKERS,
  MAIN_DEFINITION_MARKER,
  SESSION_NAME_MARKER,
  YOMITAN_MARKERS,
  type AnkiFieldMapping,
  type YomitanAnkiFields
} from './types'

const SINGLE_GLOSSARY = 'single-glossary-'
/** Yomitan's variants of a dictionary's marker. They get the dictionary's definitions as they are. */
const VARIANT = /-(?:no-dictionary|brief|plain|plain-no-dictionary)$/
/** The date at the end of a dictionary's name, which changes when it is updated. */
const DATE = /-\d{4}-\d{2}-\d{2}$/

/** A dictionary's name as Yomitan writes it in its markers (its `getKebabCase`). */
function dictionarySlug(title: string): string {
  return title
    .replace(/[\s_\u3000]/g, '-')
    .replace(/[^\p{L}\p{N}-]/gu, '')
    .replace(/--+/g, '-')
    .replace(/^-|-$/g, '')
    .toLowerCase()
}

/** The marker for one dictionary's definitions: `single-glossary-jitendexorg-2026-12-01`. */
export const singleGlossaryMarker = (title: string): string => SINGLE_GLOSSARY + dictionarySlug(title)

/** The marker `text` names, with or without Yomitan's braces (`{furigana-plain}`), or null. */
export function markerFromText(text: string): string | null {
  const trimmed = text.trim()
  // As it is written in card enhancement's tags.
  if (trimmed === `{{${SESSION_NAME_MARKER}}}`) return SESSION_NAME_MARKER
  const name = /^\{([^{}]+)\}$/.exec(trimmed)?.[1] ?? trimmed
  if (YOMITAN_MARKERS.includes(name) || LOCAL_MARKERS.includes(name)) return name
  return /^single-glossary-[\p{L}\p{N}-]+$/u.test(name) ? name : null
}

/** Whether the field takes the session's name: `session-name`, or Yomitan's `document-title` from
    an import, the title of the page read, which the Yomitan API leaves empty. */
export function takesSessionName(mapping: AnkiFieldMapping): boolean {
  const marker = mapping.mappingType === 'literal' ? markerFromText(mapping.literal ?? '') : mapping.marker
  return marker === SESSION_NAME_MARKER || marker === 'document-title'
}

interface GlossaryItem {
  /** The dictionary's name. */
  dictionary: string
  /** Its `<li>`, with the `<style>` Yomitan puts after it. */
  html: string
}

const ENTITIES: Record<string, string> = {
  '&amp;': '&',
  '&lt;': '<',
  '&gt;': '>',
  '&quot;': '"',
  '&#x27;': "'",
  '&#x60;': '`',
  '&#x3D;': '='
}
const unescapeAttribute = (value: string): string =>
  value.replace(/&(?:amp|lt|gt|quot|#x27|#x60|#x3D);/g, (e) => ENTITIES[e])

/** Yomitan's glossary taken apart: each dictionary's items, and the HTML around them. Items hold
    lists of their own, so a `</li>` ends one only when every `<li>` inside it is closed. Null when
    the glossary is not a list by dictionary (results not grouped, or the reader's own template). */
function splitGlossary(html: string): { before: string; items: GlossaryItem[]; after: string } | null {
  const tags = /<style\b[^>]*>[\s\S]*?<\/style>|<(\/?)li\b[^>]*>/g
  const items: GlossaryItem[] = []
  let depth = 0
  let start = 0
  let first = 0
  let end = 0
  let dictionary: string | undefined
  for (let tag = tags.exec(html); tag; tag = tags.exec(html)) {
    if (tag[1] === undefined) {
      // A style right after an item is that item's.
      if (depth === 0 && items.length > 0 && !html.slice(end, tag.index).trim()) {
        items[items.length - 1].html += html.slice(end, tags.lastIndex)
        end = tags.lastIndex
      }
    } else if (tag[1] === '') {
      if (depth++ > 0) continue
      dictionary = /\sdata-dictionary="([^"]*)"/.exec(tag[0])?.[1]
      if (dictionary === undefined) return null
      start = tag.index
      if (items.length === 0) first = start
    } else if (depth > 0 && --depth === 0) {
      end = tags.lastIndex
      items.push({ dictionary: unescapeAttribute(dictionary ?? ''), html: html.slice(start, end) })
    }
  }
  if (items.length === 0 || depth !== 0) return null
  return { before: html.slice(0, first), items, after: html.slice(end) }
}

/** Which of `dictionaries` a `single-glossary-` marker names: the exact name, else the same one
    with another date (the dictionary was updated since the field was mapped). */
function namedDictionary(marker: string, dictionaries: string[]): string | null {
  const slug = marker.slice(SINGLE_GLOSSARY.length)
  const names = [slug, slug.replace(VARIANT, '')]
  const undated = (name: string) => name.replace(DATE, '')
  return (
    dictionaries.find((d) => names.includes(dictionarySlug(d))) ??
    dictionaries.find((d) => names.some((name) => undated(name) === undated(dictionarySlug(d)))) ??
    null
  )
}

/** What a marker filled from the glossary gives, or null when `marker` is not one:
    - `single-glossary-<dictionary>`: that dictionary's definitions, empty when it has none;
    - `main-definition`: those of the first dictionary with the word, in Yomitan's order;
    - `glossary-first`: the first definition alone. */
export function glossaryMarkerValue(marker: string, fields: YomitanAnkiFields): string | null {
  const single = marker.startsWith(SINGLE_GLOSSARY)
  if (!single && marker !== MAIN_DEFINITION_MARKER && marker !== 'glossary-first') return null
  const glossary = fields.glossary ?? ''
  if (!glossary) return ''
  const split = splitGlossary(glossary)
  if (!split) {
    // One dictionary's entry (results not grouped): all of it, or nothing if it is another's.
    return single && namedDictionary(marker, [fields.dictionary ?? '']) === null ? '' : glossary
  }
  const { before, items, after } = split
  const wanted = single
    ? namedDictionary(
        marker,
        items.map((i) => i.dictionary)
      )
    : items[0].dictionary
  const kept = marker === 'glossary-first' ? items.slice(0, 1) : items.filter((i) => i.dictionary === wanted)
  return kept.length === 0 ? '' : before + kept.map((i) => i.html).join('') + after
}
