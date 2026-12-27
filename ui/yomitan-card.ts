/**
 * The reader's own Yomitan card setup, for Kimochi's pop-up in the browser (browser-dictionary.js).
 *
 * With the built-in dictionary, Add to Anki in a game is Yomitan's button and uses the deck, note
 * type and fields chosen in Yomitan's settings. The browser pop-up is Kimochi's own, so it reads that
 * setup from the profile rather than asking for a second one. A field keeps its whole template
 * (`{expression} [{reading}]`): Yomitan renders the markers in it, custom handlebars included, and
 * Add to Anki fills in the ones only the page knows (`fillTemplate` in
 * frontend/texthooker/lib/cardTemplate.ts).
 */

/** Yomitan's own marker syntax in a card field. */
const MARKER = /\{([\p{Letter}\p{Number}_-]+)\}/gu

interface CardFormat {
  type?: string
  deck?: string
  model?: string
  fields?: Record<string, { value?: string } | undefined>
}

export interface YomitanProfileOptions {
  anki?: { enable?: boolean; tags?: unknown; cardFormats?: CardFormat[] }
  audio?: { enabled?: boolean; autoPlay?: boolean; volume?: number }
}

export interface YomitanCard {
  deck: string
  model: string
  modelFields: string[]
  mappings: { ankiField: string; mappingType: 'template'; template: string }[]
  tags: string[]
}

/** The profile's first complete term card, as Kimochi's pop-up takes one; null without one. */
export function yomitanCard(options: YomitanProfileOptions): YomitanCard | null {
  const anki = options.anki
  if (!anki?.enable) return null
  const format = anki.cardFormats?.find((f) => f.type === 'term' && f.deck && f.model)
  if (!format?.deck || !format.model) return null
  const fields = Object.entries(format.fields ?? {})
  if (!fields.some(([, field]) => field?.value?.trim())) return null
  return {
    deck: format.deck,
    model: format.model,
    // Yomitan keeps every field of the note type, in the note type's order.
    modelFields: fields.map(([name]) => name),
    mappings: fields
      .filter(([, field]) => field?.value)
      .map(([ankiField, field]) => ({ ankiField, mappingType: 'template', template: field?.value ?? '' })),
    tags: Array.isArray(anki.tags)
      ? anki.tags.filter((tag): tag is string => typeof tag === 'string' && tag !== '')
      : []
  }
}

/** Every marker the card's fields use, for Yomitan to render. */
export function cardMarkers(card: YomitanCard | null): string[] {
  const markers = new Set<string>()
  for (const { template } of card?.mappings ?? [])
    for (const [, marker] of template.matchAll(MARKER)) markers.add(marker)
  return [...markers]
}

/** Word audio as the profile has it, in the pop-up's terms (volume 0..1). */
export function yomitanAudio(options: YomitanProfileOptions): { audio: boolean; autoplay: boolean; volume: number } {
  const audio = options.audio?.enabled !== false
  return {
    audio,
    autoplay: audio && options.audio?.autoPlay === true,
    volume: Math.min(1, Math.max(0, (options.audio?.volume ?? 100) / 100))
  }
}
