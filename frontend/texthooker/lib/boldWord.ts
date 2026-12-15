/**
 * Card enhancement's bold word (`cardBoldWord`, Settings → Anki → Card enhancement): the word a
 * card was mined from, bold in its sentence field, as Anki note types expect (`<b>`, the way
 * Yomitan's `{cloze-prefix}<b>{cloze-body}</b>{cloze-suffix}` writes it).
 *
 * Only the occurrence that was looked up, as it appears in the sentence (its inflected form): the
 * scanner finds where it is (`wordInSentence` in ui/scan-text.ts). Nothing changes when that isn't
 * the word there, or when the sentence already has bold text in it.
 */

/** The looked-up word in a sentence: where it starts (UTF-16) and its text as it appears there. */
export interface SentenceWord {
  start: number
  text: string
}

const BOLD = /<\s*(b|strong)(\s[^>]*)?>/i

/** `sentence` with `word` wrapped in `<b>`, or unchanged. */
export function boldWord(sentence: string, word: SentenceWord | null | undefined): string {
  if (!word || !word.text || !Number.isInteger(word.start) || word.start < 0) return sentence
  const end = word.start + word.text.length
  if (sentence.slice(word.start, end) !== word.text) return sentence
  if (BOLD.test(sentence)) return sentence
  return `${sentence.slice(0, word.start)}<b>${word.text}</b>${sentence.slice(end)}`
}
