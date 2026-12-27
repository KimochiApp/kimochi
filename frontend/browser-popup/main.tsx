import { createRoot } from 'react-dom/client'
import { useEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { createScanner, languageOf } from './scanner'
import { Theme } from '@radix-ui/themes'
import { TooltipProvider } from '@radix-ui/react-tooltip'
import { ArrowLeft, X } from 'lucide-react'
import { IconButton } from '@kit'
import { EntryList } from '@texthooker/components/PopoverEntries'
import type { AnkiConfig } from '@texthooker/components/PopoverAddToAnki'
import { hasGlossaryImages } from '@texthooker/lib/dictionaryMedia'
import { stopAudio } from '@texthooker/lib/audio'
import { resolveDisplayPrefs, type YomitanDisplayOptions } from '@texthooker/lib/displayOptions'
import { normalizeMedia } from '@texthooker/lib/yomitan'
import type { AnkiMediaItem, YomitanAnkiFields, YomitanAnkiFieldsResponse } from '@texthooker/lib/types'
import { closePopup, connect, invoke as requestFromApp, type PopupHit } from './bridge'
import '../kit/kit.css'
import '../texthooker/App.css'
import '../texthooker/popover.css'
import './popup.css'

interface Config {
  language: string
  appearance: string
  opacity: number
  audio: boolean
  autoplay: boolean
  volume: number
  /** Bold the word in the card's sentence (`cardBoldWord`). */
  bold: boolean
  anki: Omit<AnkiConfig, 'ankiConnectUrl'> | null
}

interface Lookup {
  hit: PopupHit
  state: 'loading' | 'loaded' | 'error' | 'empty'
  entries: YomitanAnkiFields[]
  audio: AnkiMediaItem[]
  dictionary: AnkiMediaItem[]
  error?: string
}

const pendingLookup = (hit: PopupHit): Lookup => ({ hit, state: 'loading', entries: [], audio: [], dictionary: [] })
/** Stands for the dictionary's and Anki's addresses, which only the app knows. */
const KIMOCHI = 'kimochi'

export function App() {
  const [stack, setStack] = useState<Lookup[]>([])
  const [config, setConfig] = useState<Config>()
  const [options, setOptions] = useState<YomitanDisplayOptions | null>(null)
  const [modifier, setModifier] = useState('Alt')
  const [trigger, setTrigger] = useState<number>()
  const revision = useRef(0)
  const scroll = useRef<HTMLDivElement>(null)

  const load = async (hit: PopupHit, nested: boolean) => {
    const generation = ++revision.current
    stopAudio()
    setTrigger(undefined)
    setStack((current) => [...(nested ? current : []), pendingLookup(hit)])
    scroll.current?.scrollTo(0, 0)
    const update = (lookup: Partial<Lookup>) => {
      if (revision.current === generation)
        setStack((current) =>
          current.map((page, index) => (index === current.length - 1 ? { ...page, ...lookup } : page))
        )
    }
    try {
      const prefs = await requestFromApp<Config>('browser_popup_config')
      if (revision.current !== generation) return
      setConfig(prefs)
      void requestFromApp<YomitanDisplayOptions | null>('yomitan_display_options').then(setOptions, () => {})
      const entries = await requestFromApp<YomitanAnkiFieldsResponse>('yomitan_ankifields', { text: hit.term })
      if (revision.current !== generation) return
      update({ entries: entries.fields ?? [], state: entries.fields?.length ? 'loaded' : 'empty' })
      if (
        entries.fields?.length &&
        (prefs.anki || prefs.audio || entries.fields.some((entry) => hasGlossaryImages(entry.glossary)))
      ) {
        void requestFromApp<YomitanAnkiFieldsResponse>('yomitan_ankifields', {
          text: hit.term,
          includeMedia: true
        }).then(
          (media) =>
            update({
              entries: media.fields?.length ? media.fields : entries.fields,
              audio: prefs.audio || prefs.anki ? normalizeMedia(media.audioMedia) : [],
              dictionary: normalizeMedia(media.dictionaryMedia)
            }),
          () => {}
        )
      }
    } catch (error) {
      update({ state: 'error', error: error instanceof Error ? error.message : String(error) })
    }
  }

  useEffect(() => {
    const add = () => setTrigger((previous) => (previous ?? 0) + 1)
    connect((hit) => void load(hit, false), add, setModifier)
    const onKey = (event: KeyboardEvent) => {
      if (event.isComposing) return
      if (event.key === 'Escape') closePopup()
      if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
        event.preventDefault()
        if (!event.repeat) add()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const active = stack.at(-1)
  const card = config?.anki
  const wordAt = config?.bold === false ? null : active?.hit.sentenceWord
  const word = active?.hit.term
  const sentenceWord = useMemo(
    () => (typeof wordAt === 'number' && word ? { start: wordAt, text: word } : null),
    [wordAt, word]
  )
  const ankiConfig = useMemo(() => (card ? { ...card, ankiConnectUrl: KIMOCHI } : null), [card])
  const prefs = resolveDisplayPrefs(options)
  const appearance = config?.appearance
  const dark = appearance === 'dark' || (appearance !== 'light' && matchMedia('(prefers-color-scheme: dark)').matches)
  useEffect(() => {
    document.documentElement.classList.toggle('dark', dark)
    document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  }, [dark])
  const language = config?.language ?? 'ja'
  // Keep nested definitions inside this tab's iframe, with Back to the previous word.
  const hit = active?.hit
  useEffect(() => {
    if (!hit) return
    const block = 'li, p, td, th, .popover-headword-text, .popover-glossary'
    const scanner = createScanner({
      region: '.popover-scroll',
      block,
      spaces: () => languageOf(language).spaces,
      sentenceOf: (node) => node.parentElement?.closest(block)?.textContent?.trim() ?? hit.sentence,
      tokenize: (text, scanLength) => requestFromApp('yomitan_tokenize', { text, scanLength }),
      show: ({ term, sentence, sentenceWord }) => {
        if (term !== hit.term) void load({ ...hit, term, sentence: sentence ?? hit.sentence, sentenceWord }, true)
      }
    })
    const move = (event: PointerEvent) => {
      if (!event.getModifierState(modifier)) return scanner.stop()
      scanner.scan({ x: event.clientX, y: event.clientY, screenX: event.screenX, screenY: event.screenY })
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('blur', scanner.stop)
    return () => {
      scanner.stop()
      scanner.clearSelection()
      window.removeEventListener('pointermove', move)
      window.removeEventListener('blur', scanner.stop)
    }
  }, [hit, language, modifier])
  if (!active) return null
  const goBack = () => {
    revision.current += 1
    stopAudio()
    setTrigger(undefined)
    setStack((current) => current.slice(0, -1))
  }
  return (
    <Theme appearance={dark ? 'dark' : 'light'} accentColor="indigo" grayColor="slate" hasBackground={false}>
      <TooltipProvider delayDuration={500}>
        <div className="popover-shell visible">
          <div
            className="popover-card"
            data-glossary-layout-mode={prefs.compactGlossary ? 'compact' : undefined}
            data-compact-tags={prefs.compactTags ? 'true' : undefined}
            style={
              {
                opacity: (config?.opacity ?? 100) / 100,
                '--popover-yomitan-font': prefs.fontFamily ?? undefined
              } as CSSProperties
            }
          >
            <div className="browser-popup-controls">
              {stack.length > 1 && (
                <IconButton size="sm" label="Back" onClick={goBack}>
                  <ArrowLeft />
                </IconButton>
              )}
              <IconButton size="sm" label="Close dictionary" onClick={closePopup}>
                <X />
              </IconButton>
            </div>
            <div className="popover-scroll" ref={scroll}>
              <EntryList
                keyPrefix={String(stack.length)}
                term={active.hit.term}
                state={active.state}
                errorMessage={active.error}
                entries={active.entries}
                audioMedia={active.audio}
                dictionaryMedia={active.dictionary}
                autoplay={config?.autoplay ?? false}
                audioVolume={config?.volume ?? 0.9}
                ankiConfig={ankiConfig}
                sentence={active.hit.sentence}
                sentenceWord={sentenceWord}
                source={active.hit.source}
                baseUrl={KIMOCHI}
                showPitchAccents={prefs.showPitchAccents}
                ankiTriggerNonce={trigger}
                onCrossRef={(term) => void load({ ...active.hit, term, sentenceWord: null }, true)}
                languageCode={language}
                textLang={language}
              />
            </div>
          </div>
        </div>
      </TooltipProvider>
    </Theme>
  )
}

createRoot(document.getElementById('root')!).render(<App />)
