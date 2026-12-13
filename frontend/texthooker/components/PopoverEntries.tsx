import { invoke } from '@tauri-apps/api/core'
import { useEffect, useMemo, useState } from 'react'
import { PopoverAudio } from './PopoverAudio'
import { PopoverAddToAnki, type AnkiConfig } from './PopoverAddToAnki'
import { TermDefinitionView } from './TermDefinition'
import { audioItemForEntry } from '../lib/audio'
import { indexDictionaryInfo, type DictionaryInfoEntry } from '../lib/dictionaryInfo'
import { hasGlossaryImages, type DictionaryMediaItem } from '../lib/dictionaryMedia'
import { shareGlossaryStyles } from '../lib/glossaryStyles'
import { displayCss } from '../lib/html'
import type { AnkiMediaItem, YomitanAnkiFields } from '../lib/types'

const EMPTY_MEDIA: AnkiMediaItem[] = []
/** Render the first few entries immediately on paint; mount the remaining entries on the next frame. */
const INITIAL_RENDER_ENTRIES = 6

/** One lookup's entries. */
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
    const nextLimit = Math.min(entries.length, renderedLimit + INITIAL_RENDER_ENTRIES)
    const id = requestAnimationFrame(() => setExpanded({ key: listKey, limit: nextLimit }))
    return () => cancelAnimationFrame(id)
  }, [entries.length, renderedLimit, listKey])
  const visibleEntries = entries.length > renderedLimit ? entries.slice(0, renderedLimit) : entries

  // The dictionaries' stylesheets once for the whole list, not once per entry they appear in
  // (lib/glossaryStyles.ts); Add to Anki still gets each entry's glossary as Yomitan gave it.
  const shared = useMemo(() => shareGlossaryStyles(visibleEntries.map((f) => f.glossary ?? '')), [visibleEntries])
  const sheet = useMemo(() => displayCss(shared.css), [shared.css])
  const needsDictionaryImages = useMemo(
    () =>
      Boolean(baseUrl && term && state === 'loaded') &&
      stableDictMedia.length === 0 &&
      visibleEntries.some((f) => hasGlossaryImages(f.glossary)),
    [baseUrl, term, state, stableDictMedia.length, visibleEntries]
  )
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
  const entryImages = fetchedMedia?.key === mediaKey ? fetchedMedia.items : null
  const displayEntries = useMemo(
    () => visibleEntries.map((f, i) => (f.glossary ? { ...f, glossary: shared.glossaries[i] } : f)),
    [visibleEntries, shared.glossaries]
  )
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
  // Autoplay belongs to the first entry that actually has audio — the most
  // exact match wins; shorter sub-term matches stay silent unless clicked.
  const firstAudioIdx = visibleEntries.findIndex((f) => audioItemForEntry(f, stableAudioMedia) !== null)
  const list = visibleEntries.map((f, i) => (
    <div key={`${keyPrefix}:${term}:${i}`} className="popover-entry">
      <TermDefinitionView
        term={term}
        state="loaded"
        fields={displayEntries[i]}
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
                config={ankiConfig}
                triggerNonce={i === 0 ? ankiTriggerNonce : undefined}
              />
            ) : null}
          </>
        }
      />
    </div>
  ))
  return (
    <>
      {sheet ? <div hidden dangerouslySetInnerHTML={{ __html: sheet }} /> : null}
      {list}
    </>
  )
}
