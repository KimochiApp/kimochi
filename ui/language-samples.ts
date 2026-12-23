/**
 * Sample text for the previews that stand for "your text" (Settings → Overlay → Overlay appearance, the capture
 * border step's game, the Text Hooker card's example), by the language being read. A language
 * with no sample here is previewed with glyph blocks instead (frontend/components/GlyphBlocks.tsx),
 * so nothing claims to be text in a language it is not.
 *
 * NOT YET CHECKED BY NATIVE SPEAKERS. Every sentence but Japanese was machine-written
 * (docs/languages-audit/language-data.md section 4) and needs a native speaker's check before
 * release. Keep them short and plain: one everyday sentence, the same idea in each (an old village
 * beyond a mountain, forest or river), so the previews compare.
 */
import { languageOf } from './languages.js'

export interface LanguageSample {
  /** One sentence, as a game would show it. */
  sentence: string
  /** Words of `sentence` that make a good selected word (as they appear in it). */
  highlights: readonly string[]
  /**
   * A short line of its own for a one-line preview, a word each (without the spaces between them):
   * someone's name first, which the previews underline as a Notebook entry, then where they are,
   * the word shown hovered (`lit`, an index into them).
   */
  preview: readonly string[]
  lit: number
}

const SAMPLES: Readonly<Record<string, LanguageSample>> = {
  ja: {
    sentence: 'この先の森には、古い神社があると聞きました。',
    highlights: ['森', '神社', '聞きました'],
    preview: ['マリア', 'は', '神社', 'にいます'],
    lit: 2
  },
  ko: {
    sentence: '저 산 너머에 오래된 마을이 있다고 들었어요.',
    highlights: ['산', '마을', '들었어요'],
    preview: ['마리아', '지금', '마을에', '있어요'],
    lit: 2
  },
  'zh-Hans': {
    sentence: '听说山的那边有一座古老的村庄，我们明天出发吧。',
    highlights: ['听说', '村庄', '出发'],
    preview: ['玛丽亚', '住在', '村庄', '里'],
    lit: 2
  },
  'zh-Hant': {
    sentence: '聽說山的那邊有一座古老的村莊，我們明天出發吧。',
    highlights: ['聽說', '村莊', '出發'],
    preview: ['瑪麗亞', '住在', '村莊', '裡'],
    lit: 2
  },
  en: {
    sentence: 'They say there is an old village on the other side of the river.',
    highlights: ['village', 'river', 'side'],
    preview: ['Maria', 'is', 'in', 'the', 'village'],
    lit: 4
  },
  es: {
    sentence: 'Dicen que al otro lado del río hay un pueblo muy antiguo.',
    highlights: ['río', 'pueblo', 'antiguo'],
    preview: ['María', 'está', 'en', 'el', 'pueblo'],
    lit: 4
  },
  fr: {
    sentence: "On raconte qu'un vieux village se cache derrière cette montagne.",
    highlights: ['village', 'cache', 'montagne'],
    preview: ['Maria', 'vit', 'au', 'village'],
    lit: 3
  },
  de: {
    sentence: 'Hinter dem Wald soll es ein altes Dorf am Fluss geben.',
    highlights: ['Wald', 'Dorf', 'Fluss'],
    preview: ['Maria', 'wohnt', 'im', 'Dorf'],
    lit: 3
  },
  it: {
    sentence: 'Dicono che oltre il fiume ci sia un piccolo villaggio antico.',
    highlights: ['fiume', 'villaggio', 'antico'],
    preview: ['Maria', 'vive', 'nel', 'villaggio'],
    lit: 3
  },
  pt: {
    sentence: 'Dizem que do outro lado do rio existe uma aldeia muito antiga.',
    highlights: ['rio', 'aldeia', 'antiga'],
    preview: ['Maria', 'mora', 'na', 'aldeia'],
    lit: 3
  },
  ru: {
    sentence: 'Говорят, что за этим лесом есть старая деревня у реки.',
    highlights: ['лесом', 'деревня', 'реки'],
    preview: ['Мария', 'живёт', 'в', 'деревне'],
    lit: 3
  },
  hi: {
    sentence: 'कहते हैं कि उस पहाड़ के पीछे एक पुराना गाँव है।',
    highlights: ['पहाड़', 'पुराना', 'गाँव'],
    preview: ['मारिया', 'इस', 'गाँव', 'में', 'है।'],
    lit: 2
  },
  // Thai has no spaces between words; the preview's words are its word boundaries.
  th: {
    sentence: 'ว่ากันว่าหลังภูเขาลูกนั้นมีหมู่บ้านเก่าแก่อยู่',
    highlights: ['ภูเขา', 'หมู่บ้าน', 'เก่าแก่'],
    preview: ['มาเรีย', 'อยู่', 'ใน', 'หมู่บ้าน'],
    lit: 3
  },
  // ngôi làng is two syllables that make one word (classifier and noun): a selection of two.
  vi: {
    sentence: 'Người ta nói rằng phía sau ngọn núi kia có một ngôi làng cổ.',
    highlights: ['núi', 'ngôi làng', 'cổ'],
    preview: ['Maria', 'ở', 'trong', 'làng'],
    lit: 3
  },
  id: {
    sentence: 'Katanya di balik gunung itu ada sebuah desa yang sangat tua.',
    highlights: ['gunung', 'desa', 'tua'],
    preview: ['Maria', 'ada', 'di', 'desa'],
    lit: 3
  },
  tr: {
    sentence: 'Bu dağın ardında çok eski bir köy olduğunu söylüyorlar.',
    highlights: ['dağın', 'köy', 'söylüyorlar'],
    preview: ['Maria', 'bu', 'köyde', 'yaşıyor'],
    lit: 2
  },
  pl: {
    sentence: 'Mówią, że za tym lasem jest stara wioska nad rzeką.',
    highlights: ['lasem', 'wioska', 'rzeką'],
    preview: ['Maria', 'mieszka', 'w', 'wiosce'],
    lit: 3
  },
  nl: {
    sentence: 'Ze zeggen dat er achter het bos een oud dorp ligt.',
    highlights: ['bos', 'dorp', 'ligt'],
    preview: ['Maria', 'woont', 'in', 'het', 'dorp'],
    lit: 4
  },
  sv: {
    sentence: 'De säger att det finns en gammal by bakom den där skogen.',
    highlights: ['gammal', 'by', 'skogen'],
    preview: ['Maria', 'bor', 'i', 'byn'],
    lit: 3
  }
}

/** The sample for the language `code` (absent or unknown: Japanese), or null when it has none. */
export function sampleFor(code?: unknown): LanguageSample | null {
  return SAMPLES[languageOf(code).code] ?? null
}

/** The languages that have a sample. */
export const SAMPLE_LANGUAGES: readonly string[] = Object.keys(SAMPLES)
