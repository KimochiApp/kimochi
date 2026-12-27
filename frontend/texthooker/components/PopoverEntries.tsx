import { invoke } from '@tauri-apps/api/core'
import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { audioItemForEntry } from '../lib/audio'
import type { SentenceWord } from '../lib/boldWord'
import { indexDictionaryInfo, type DictionaryInfoEntry } from '../lib/dictionaryInfo'
import { hasGlossaryImages, type DictionaryMediaItem } from '../lib/dictionaryMedia'
import { displayCss } from '../lib/html'
import type { AnkiMediaItem, YomitanAnkiFields } from '../lib/types'
import { PopoverAddToAnki, type AnkiConfig, type CardSource } from './PopoverAddToAnki'
import { PopoverAudio } from './PopoverAudio'
import { TermDefinitionView } from './TermDefinition'

const EMPTY_MEDIA: AnkiMediaItem[] = []
/** Render the first few entries immediately on paint; mount the remaining entries on the next frame. */
const INITIAL_RENDER_ENTRIES = 6
// Keep stylesheet order identical to shareGlossaryStyles, including mixed-case tags
// and attributes. The common leading plain block needs only a string search.
function stripStyles(html: string, add: (css: string) => void): string {
  if (html.startsWith('<style>')) {
    const end = html.indexOf('<', 7)
    if (end >= 0 && html.startsWith('</style>', end)) {
      add(html.slice(7, end))
      html = html.slice(end + 8)
    }
  }
  return html.replace(/<style\b[^>]*>([\s\S]*?)<\/style\s*>/gi, (_, css: string) => {
    add(css)
    return ''
  })
}

// Memoize complete chunks locally to this lookup. Returning snapshots lets React
// retry an earlier render without exposing styles or rows from a later frame.
function entrySlices(entries: YomitanAnkiFields[], render: (fields: YomitanAnkiFields, index: number) => ReactNode) {
  const seen = new Set<string>()
  const rows: ReactNode[] = []
  const styles: ReactNode[] = []
  const slices: { end: number; styleCount: number; hasImages: boolean }[] = []
  let hasImages = false
  return (limit: number) => {
    const count = Math.ceil(Math.min(limit, entries.length) / INITIAL_RENDER_ENTRIES)
    while (slices.length < count) {
      const added: string[] = []
      const add = (css: string) => {
        if (!seen.has(css)) {
          seen.add(css)
          added.push(css)
        }
      }
      const end = Math.min(rows.length + INITIAL_RENDER_ENTRIES, entries.length)
      for (let i = rows.length; i < end; i++) {
        const f = entries[i]
        const glossary = f.glossary ? stripStyles(f.glossary, add) : f.glossary
        hasImages ||= hasGlossaryImages(glossary)
        rows.push(render(glossary === f.glossary ? f : { ...f, glossary }, i))
      }
      if (added.length) {
        const sheet = displayCss(added.join('\n'))
        // Mount the sanitized text directly when it is a single plain style
        // element. Keep the sanitized HTML path for any other markup.
        if (sheet.startsWith('<style>') && sheet.endsWith('</style>') && sheet.indexOf('<', 7) === sheet.length - 8) {
          styles.push(<style key={styles.length}>{sheet.slice(7, -8)}</style>)
        } else if (sheet) styles.push(<div key={styles.length} dangerouslySetInnerHTML={{ __html: sheet }} />)
      }
      slices.push({ end, styleCount: styles.length, hasImages })
    }
    const slice = slices[count - 1]
    if (!slice) return null
    return {
      rows: rows.slice(0, slice.end),
      styles: slice.styleCount ? <div hidden>{styles.slice(0, slice.styleCount)}</div> : null,
      hasImages: slice.hasImages
    }
  }
}

/** One lookup's entries, in Kimochi's own pop-up: the desktop's (PopoverApp.tsx) and the browser
 *  extension's (frontend/browser-popup). */
export function EntryList({
  keyPrefix,
  term,
  state,
  errorMessage,
  entries,
  audioMedia,
  dictionaryMedia,
  autoplay,
  audioVolume,
  ankiConfig,
  sentence,
  sentenceWord,
  source,
  baseUrl,
  showPitchAccents,
  ankiTriggerNonce,
  onCrossRef,
  languageCode,
  textLang
}: {
  keyPrefix: string
  term: string
  state: 'loading' | 'loaded' | 'error' | 'empty'
  errorMessage?: string
  entries: YomitanAnkiFields[]
  audioMedia: AnkiMediaItem[]
  dictionaryMedia: AnkiMediaItem[]
  autoplay: boolean
  audioVolume: number
  ankiConfig: AnkiConfig | null
  sentence: string | null
  sentenceWord: SentenceWord | null
  source?: CardSource | null
  baseUrl: string | null
  showPitchAccents: boolean
  ankiTriggerNonce?: number
  onCrossRef?: (target: string) => void
  languageCode: string
  textLang: string
}) {
  const stableAudioMedia = audioMedia.length > 0 ? audioMedia : EMPTY_MEDIA
  const stableDictMedia = dictionaryMedia.length > 0 ? dictionaryMedia : EMPTY_MEDIA
  // Progressive chunked rendering: when Step 2 expands 2 -> 32 entries with 20+ dictionaries,
  // painting the visible head first and mounting off-screen entries in small per-frame batches
  // keeps hover snappy and avoids a 100ms+ main-thread burst on Steam Deck / low-power CPUs.
  const listKey = `${keyPrefix}:${term}`
  const [expanded, setExpanded] = useState<{ key: string; limit: number }>({
    key: listKey,
    limit: INITIAL_RENDER_ENTRIES
  })
  const renderedLimit = expanded.key === listKey ? expanded.limit : INITIAL_RENDER_ENTRIES
  useEffect(() => {
    if (entries.length <= renderedLimit) return
    const nextLimit = renderedLimit + INITIAL_RENDER_ENTRIES
    const id = requestAnimationFrame(() => setExpanded({ key: listKey, limit: nextLimit }))
    return () => cancelAnimationFrame(id)
  }, [entries.length, renderedLimit, listKey])
  const [fetchedMedia, setFetchedMedia] = useState<{ key: string; items: DictionaryMediaItem[][] } | null>(null)
  const [dictInfoState, setDictInfoState] = useState<{
    baseUrl: string
    map: Map<string, DictionaryInfoEntry>
  } | null>(null)
  const mediaKey = `${baseUrl ?? ''}::${term}`
  useEffect(() => {
    if (!baseUrl) return
    let cancelled = false
    void invoke<DictionaryInfoEntry[] | null>('yomitan_dictionary_info', { baseUrl })
      .then((list) => {
        if (!cancelled && Array.isArray(list)) {
          setDictInfoState({ baseUrl, map: indexDictionaryInfo(list) })
        }
      })
      .catch(() => {})
    return () => {
      cancelled = true
    }
  }, [baseUrl])
  const dictionaryInfo = dictInfoState?.baseUrl === baseUrl ? dictInfoState.map : null
  const entryImages = fetchedMedia?.key === mediaKey ? fetchedMedia.items : null
  const prepare = useMemo(() => {
    // Autoplay belongs to the first entry that actually has audio — the most
    // exact match wins; shorter sub-term matches stay silent unless clicked.
    const firstAudioIdx =
      stableAudioMedia.length === 0 ? -1 : entries.findIndex((f) => audioItemForEntry(f, stableAudioMedia) !== null)
    return entrySlices(entries, (fields, i) => {
      // Add to Anki keeps the original glossary, including its styles.
      const f = entries[i]
      return (
        <div key={`${keyPrefix}:${term}:${i}`} className="popover-entry">
          <TermDefinitionView
            term={term}
            state="loaded"
            fields={fields}
            dictionaryMedia={stableDictMedia}
            entryImages={entryImages?.[i]}
            dictionaryInfo={dictionaryInfo}
            showPitchAccents={showPitchAccents}
            onCrossRef={onCrossRef}
            languageCode={languageCode}
            textLang={textLang}
            actions={
              <>
                <PopoverAudio
                  item={audioItemForEntry(f, stableAudioMedia)}
                  autoplay={autoplay && i === firstAudioIdx}
                  volume={audioVolume}
                />
                {ankiConfig ? (
                  <PopoverAddToAnki
                    term={f.expression || term}
                    fields={f}
                    audioMedia={stableAudioMedia}
                    dictionaryMedia={stableDictMedia}
                    sentence={sentence}
                    sentenceWord={sentenceWord}
                    source={source}
                    config={ankiConfig}
                    triggerNonce={i === 0 ? ankiTriggerNonce : undefined}
                  />
                ) : null}
              </>
            }
          />
        </div>
      )
    })
  }, [
    entries,
    stableAudioMedia,
    keyPrefix,
    term,
    stableDictMedia,
    entryImages,
    dictionaryInfo,
    showPitchAccents,
    onCrossRef,
    languageCode,
    textLang,
    autoplay,
    audioVolume,
    ankiConfig,
    sentence,
    sentenceWord,
    source,
    ankiTriggerNonce
  ])
  const slice = prepare(renderedLimit)
  const needsDictionaryImages = Boolean(
    baseUrl && term && state === 'loaded' && stableDictMedia.length === 0 && slice?.hasImages
  )
  useEffect(() => {
    if (!needsDictionaryImages || !baseUrl || !term) return
    let cancelled = false
    void invoke<DictionaryMediaItem[][]>('yomitan_dictionary_media', { baseUrl, term })
      .then((items) => {
        if (!cancelled && Array.isArray(items) && items.length > 0) {
          setFetchedMedia({ key: mediaKey, items })
        }
      })
      .catch(() => {})
    return () => {
      cancelled = true
    }
  }, [needsDictionaryImages, baseUrl, term, mediaKey])
  if (state !== 'loaded') {
    return (
      <TermDefinitionView
        term={term}
        state={state}
        errorMessage={errorMessage}
        languageCode={languageCode}
        textLang={textLang}
      />
    )
  }
  return (
    <>
      {slice?.styles}
      {slice?.rows}
    </>
  )
}
