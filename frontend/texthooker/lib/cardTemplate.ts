/* cardTemplate.ts — a card field written as a Yomitan template (`{expression} [{reading}]`), as the
   browser pop-up gets them from the reader's own Yomitan setup (ui/yomitan-card.ts). Yomitan has
   rendered the dictionary's markers; the ones about where the word was read are filled here. */

import type { SentenceWord } from './boldWord'
import type { YomitanAnkiFields } from './types'

/** Yomitan's own marker syntax. */
const MARKER = /\{([\p{Letter}\p{Number}_-]+)\}/gu

/** Where the word was read. */
export interface CardContext {
  /** Plain text. */
  sentence: string | null
  sentenceWord?: SentenceWord | null
  page?: { title: string; url: string } | null
}

const escape = (text: string): string =>
  text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

/** The field a template puts the screenshot in (`{screenshot}`): added once the card is, as on the desktop. */
export const wantsScreenshot = (template: string | undefined): boolean => Boolean(template?.includes('{screenshot}'))

export function fillTemplate(template: string, markers: YomitanAnkiFields, context: CardContext): string {
  const sentence = context.sentence ?? ''
  const found = context.sentenceWord
  // Without the word's place the sentence stays whole, in front of it, rather than being lost.
  const at = found ? found.start : sentence.length
  const end = found ? found.start + found.text.length : sentence.length
  const page = context.page
  const known: Record<string, string> = {
    // Plain, as Yomitan writes it: a card that bolds the word does it with the cloze markers.
    sentence: escape(sentence),
    'cloze-prefix': escape(sentence.slice(0, at)),
    'cloze-body': escape(sentence.slice(at, end)),
    'cloze-suffix': escape(sentence.slice(end)),
    // Yomitan reads the sentence itself for these, and only has the word here.
    'sentence-furigana': escape(sentence),
    'sentence-furigana-plain': escape(sentence),
    'document-title': escape(page?.title ?? ''),
    url: page?.url ? `<a href="${escape(page.url)}">${escape(page.url)}</a>` : '',
    screenshot: ''
  }
  return template.replace(MARKER, (_, marker: string) => {
    if (Object.hasOwn(known, marker)) return known[marker]
    const value = (markers as Record<string, string | undefined>)[marker]
    return typeof value === 'string' ? value : ''
  })
}
