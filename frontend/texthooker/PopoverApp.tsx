import { invoke } from '@tauri-apps/api/core'
/* eslint react-hooks/preserve-manual-memoization: "off" -- The imported popup derives mutable display locals; this build does not enable React Compiler. */
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { ArrowLeft } from 'lucide-react'
import { Button } from '@kit'
import { popupOpacityOf, SETTINGS_DEFAULTS } from '@ui/settings'
import { entryStepTarget } from '@ui/entry-step.js'
import { useSetting } from '../bridge/useSetting'
import { useLanguage } from '../bridge/useLanguage'
import { useTextLang } from '../bridge/useTextLang'
import { PopoverAudio } from '@texthooker/components/PopoverAudio'
import { PopoverAddToAnki, type AnkiConfig } from '@texthooker/components/PopoverAddToAnki'
import { TermDefinitionView } from '@texthooker/components/TermDefinition'
import { NotebookEntryCard } from '@texthooker/components/NotebookEntryCard'
import { usePopupScan, popupLevel, POPUP_LEVELS } from '@texthooker/hooks/usePopupScan'
import { checkAnkiConnect } from '@texthooker/lib/ankiconnect'
import { audioItemForEntry, stopAudio } from '@texthooker/lib/audio'
import { indexDictionaryInfo, type DictionaryInfoEntry } from '@texthooker/lib/dictionaryInfo'
import { hasGlossaryImages, type DictionaryMediaItem } from '@texthooker/lib/dictionaryMedia'
import { DEFAULT_DISPLAY_PREFS, resolveDisplayPrefs, type YomitanDisplayOptions } from '@texthooker/lib/displayOptions'
import { termAllEntries } from '@texthooker/lib/yomitan'
import { displayCss } from '@texthooker/lib/html'
import { isAnkiConnected, nextCheckMs, type AnkiConnectStatus } from '@ui/anki-connect'
import type { SentenceWord } from '@texthooker/lib/boldWord'
import type { AnkiMediaItem, ResolvedTheme, SerializedNotebookEntry, YomitanAnkiFields } from '@texthooker/lib/types'

/**
 * A cross-reference view pushed on top of the originally-scanned term when the
 * user follows a glossary link (e.g. a redirect entry's `⟶ 取り憑く`). Each
 * frame carries its own resolved entries + media so the popover renders exactly
 * like a normal lookup, including audio. The stack lets nested links go deeper
 * and the back button unwind them. Cleared on every fresh popover:show.
 */
interface XrefFrame {
  term: string
  state: 'loading' | 'loaded' | 'empty' | 'error'
  entries: YomitanAnkiFields[]
  audioMedia: AnkiMediaItem[]
  dictionaryMedia: AnkiMediaItem[]
}

interface EntryFieldPatch {
  index: number
  fields: Partial<YomitanAnkiFields>
}

interface MediaDeltaPayload {
  lookupId: number
  audioMedia: (AnkiMediaItem | number)[]
  dictionaryMedia: (AnkiMediaItem | number)[]
  entryPatches?: EntryFieldPatch[]
}

// Numbers reference existing blobs in the preceding snapshot. Keep array
// identity for unchanged lists, including empty ones.
function resolveMedia(prev: AnkiMediaItem[], delta: (AnkiMediaItem | number)[]) {
  if (prev.length === delta.length && delta.every((item, i) => item === i)) return prev
  return delta.map((item) => (typeof item === 'number' ? prev[item] : item))
}

type ShowPayload =
  | {
      kind: 'loading'
      term: string
      sentence: string | null
    }
  | {
      kind: 'loaded'
      /** Monotonic lookup generation for matching subsequent `popover:media` delta events. */
      lookupId?: number
      term: string
      /** A new word's first result; false when the same lookup's media arrives. */
      fresh: boolean
      /** All matched entries, longest match first (Yomitan-style). */
      entries: YomitanAnkiFields[]
      audioMedia: AnkiMediaItem[]
      dictionaryMedia: AnkiMediaItem[]
      sentence: string | null
      /** Where `term` starts in `sentence`: the occurrence looked up, bold on a card. */
      sentenceWord?: number
      audioAutoplay: boolean
      audioVolume: number
      ankiConfig: AnkiConfig | null
      baseUrl: string
      preferredWidth?: number
      preferredHeight?: number
    }
  | {
      kind: 'error'
      term: string
      message: string
      sentence: string | null
    }
  | {
      kind: 'notebook'
      entry: SerializedNotebookEntry
      sentence: string | null
    }

/** The last entry a step landed on, where it scrolled to, and when (ui/entry-step.js). */
let lastStep: { scroller: HTMLElement; index: number; to: number; at: number } | null = null
/** How long a smooth step counts as still under way: a press meanwhile carries on from its end. */
const STEP_SETTLE_MS = 500

/**
 * Scroll so the next (`step` 1) or previous (-1) entry sits at the top of the card: exactly one
 * entry per press, also when a quick second press comes mid-scroll or the last entries cannot
 * reach the top.
 */
function jumpEntry(scroller: HTMLElement, step: number): void {
  const entries = [...scroller.querySelectorAll<HTMLElement>('.popover-entry')]
  const top = scroller.getBoundingClientRect().top
  const last = lastStep?.scroller === scroller ? lastStep : null
  const settling = last !== null && performance.now() - last.at < STEP_SETTLE_MS
  const target = entryStepTarget({
    offsets: entries.map((entry) => entry.getBoundingClientRect().top - top + scroller.scrollTop),
    from: settling ? last.to : scroller.scrollTop,
    max: Math.max(0, scroller.scrollHeight - scroller.clientHeight),
    step,
    last
  })
  if (!target) return
  lastStep = { scroller, ...target, at: performance.now() }
  scroller.scrollTo({ top: target.to, behavior: 'smooth' })
}

/** This window's place in the stack of pop-ups: 0 for the first. */
const level = popupLevel()

function PopoverApp() {
  const [payload, setPayload] = useState<ShowPayload | null>(null)
  const [visible, setVisible] = useState(false)
  const [ankiTriggerNonce, setAnkiTriggerNonce] = useState<number | undefined>(undefined)
  const [ankiConnection, setAnkiConnection] = useState<{ url: string; connected: boolean } | null>(null)
  // Settings → Overlay → Dictionary pop-up opacity, for the whole card.
  const [popupOpacity] = useSetting<number>('dictionaryPopupOpacity', 100)
  // Settings → Anki → Card enhancement → Bold the word: the looked-up word, bold in the card's sentence.
  const [boldOn] = useSetting<boolean>('cardBoldWord', SETTINGS_DEFAULTS.cardBoldWord)
  // Stack of cross-reference lookups followed within the current popover. Empty
  // = showing the originally-scanned term. Reset whenever a new lookup arrives.
  const [xrefStack, setXrefStack] = useState<XrefFrame[]>([])
  // Guards against a slow xref fetch landing after the user moved on (a new
  // popover:show, or popping the frame). Bumped on every navigation.
  const xrefGen = useRef(0)
  const [displayOptsState, setDisplayOptsState] = useState<{
    baseUrl: string
    options: YomitanDisplayOptions | null
  } | null>(null)

  const ankiUrl = payload?.kind === 'loaded' ? (payload.ankiConfig?.ankiConnectUrl ?? null) : null
  useEffect(() => {
    if (!visible || !ankiUrl) return
    let live = true
    let running = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const run = async (): Promise<void> => {
      if (running) return
      running = true
      let status: AnkiConnectStatus
      try {
        status = await checkAnkiConnect(ankiUrl)
      } catch (error) {
        status = { state: 'error', url: ankiUrl, message: String(error) }
      }
      running = false
      if (!live) return
      setAnkiConnection({ url: ankiUrl, connected: isAnkiConnected(status) })
      timer = setTimeout(() => {
        if (document.visibilityState === 'visible') void run()
      }, nextCheckMs(status))
    }
    const onVisible = (): void => {
      if (document.visibilityState === 'visible') void run()
    }
    void run()
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      live = false
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [visible, ankiUrl])

  // Listen for show/hide events from the main window (via Rust).
  useEffect(() => {
    let cancelled = false
    const unlistens: UnlistenFn[] = []

    const registrations: Promise<unknown>[] = []
    const register = async <T,>(
      event: string,
      handler: (e: { payload: T }) => void,
      /** Every pop-up's, rather than addressed to this window alone. */
      shared = false
    ) => {
      const registration = shared ? listen<T>(event, handler) : getCurrentWebviewWindow().listen<T>(event, handler)
      registrations.push(registration)
      const u = await registration
      if (cancelled) {
        u()
      } else {
        unlistens.push(u)
      }
    }

    void register<ShowPayload>('popover:show', (e) => {
      const incoming = e.payload
      if (incoming.kind === 'loaded' && !incoming.fresh && incoming.lookupId !== undefined) {
        setPayload((prev) => (prev?.kind === 'loaded' && prev.lookupId === incoming.lookupId ? incoming : prev))
        return
      }
      setPayload(incoming)
      // A new lookup starts with a "loading", "error" or fresh "loaded" payload
      // (notebook payloads arrive standalone). Reset the Cmd+Enter nonce so a
      // leftover value can't auto-fire an Anki add when the new term's (keyed,
      // freshly mounted) entry buttons appear, discard any followed
      // cross-reference links so a re-hover shows the freshly-scanned term — not
      // where we drilled to — and start the new word at the top.
      if (e.payload.kind !== 'loaded' || e.payload.fresh) {
        setAnkiTriggerNonce(undefined)
        xrefGen.current += 1
        setXrefStack([])
        document.querySelector('.popover-scroll')?.scrollTo(0, 0)
      }
      // Show window if hidden (Rust also shows it; both are idempotent).
      setVisible(true)
    })

    void register<MediaDeltaPayload>('popover:media', ({ payload: delta }) => {
      // Check against the queued React state, including any preceding show or hide.
      setPayload((prev) => {
        if (prev?.kind !== 'loaded' || prev.lookupId !== delta.lookupId) return prev
        const entries = delta.entryPatches?.length ? prev.entries.slice() : prev.entries
        for (const { index, fields } of delta.entryPatches ?? []) {
          entries[index] = { ...entries[index], ...fields }
        }
        return {
          ...prev,
          entries,
          audioMedia: resolveMedia(prev.audioMedia, delta.audioMedia),
          dictionaryMedia: resolveMedia(prev.dictionaryMedia, delta.dictionaryMedia)
        }
      })
    })

    // Every pop-up hears every hide: this one closes when its level or one below it does.
    // Clear the previous lookup state on hide so re-opening this window never flashes stale text.
    void register<{ level?: number } | null>(
      'popover:hide',
      (e) => {
        if ((e.payload?.level ?? 0) <= level) {
          stopAudio()
          setVisible(false)
          setPayload(null)
          setAnkiConnection(null)
          setXrefStack([])
          xrefGen.current += 1
        }
      },
      true
    )

    // The overlay's controller mode: the right stick scrolls, the shoulder buttons jump from
    // one definition to the next.
    void register<{ scroll?: number; step?: number }>('popover:control', (e) => {
      if (level !== 0) return
      const scroller = document.querySelector<HTMLElement>('.popover-scroll')
      if (!scroller) return
      if (e.payload.scroll) {
        scroller.scrollTop += e.payload.scroll
        lastStep = null
      }
      if (e.payload.step) jumpEntry(scroller, e.payload.step)
    })

    // Mirror the main window's resolved theme onto our document root.
    void register<ResolvedTheme>(
      'popover:theme',
      (e) => {
        document.documentElement.dataset.theme = e.payload
      },
      true
    )

    void Promise.all(registrations).then(() => invoke('reader_popup_ready'))

    return () => {
      cancelled = true
      for (const u of unlistens) u()
    }
  }, [])

  // Esc unwinds the topmost open pop-up (returning focus to the parent underneath it).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !e.isComposing) {
        e.preventDefault()
        void invoke('hide_popover', { top: true })
      } else if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') {
        e.preventDefault()
        setAnkiTriggerNonce((n) => (n ?? 0) + 1)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  // Note: we intentionally do NOT dismiss on window blur. The popover stays
  // visible until the user explicitly hits Escape or another show_popover /
  // hide_popover command updates it. This keeps scan-mode gliding smooth.

  // When the user moves the cursor onto the card, take focus so clicks, scroll,
  // and Esc work on it. (Rust shows the window without focus by default so it
  // doesn't steal focus during scan-mode glides.) Only the card: the window's
  // transparent shadow margin around it must not take focus from the page
  // being scanned.
  const focusPopup = useCallback(() => {
    void invoke('reader_popup_focus')
  }, [])

  // Clicking back into a parent pop-up dismisses any child pop-ups nested on top of it
  // (needed on Wayland where the global pointer poll cannot read mouse button presses over
  // native surfaces, and harmlessly idempotent alongside native `pointer_down` elsewhere).
  const dismissChildren = useCallback(() => {
    if (level + 1 < POPUP_LEVELS) {
      void invoke('hide_popover', { level: level + 1 })
    }
  }, [])

  // Render
  let state: 'loading' | 'loaded' | 'error' | 'empty' = 'loading'
  let entries: YomitanAnkiFields[] = []
  let term = ''
  let errorMessage: string | undefined
  let audioMedia: AnkiMediaItem[] = []
  let dictionaryMedia: AnkiMediaItem[] = []
  let audioAutoplay = false
  let audioVolume = 0.9
  let ankiConfig: AnkiConfig | null = null
  let sentence: string | null = null
  let notebookEntry: SerializedNotebookEntry | null = null
  let baseUrl: string | null = null
  // Whether the popover would normally carry media for this lookup, so a
  // followed cross-reference fetches audio/dictionary media too. Anki on or
  // autoplay on imply it; so does the base lookup having already returned audio
  // (covers audio-enabled-but-autoplay-off, where the phase-2 fetch ran).
  let baseWantsMedia = false

  if (payload) {
    if (payload.kind === 'loading') {
      term = payload.term
      state = 'loading'
      sentence = payload.sentence
    } else if (payload.kind === 'error') {
      term = payload.term
      state = 'error'
      errorMessage = payload.message
      sentence = payload.sentence
    } else if (payload.kind === 'loaded') {
      term = payload.term
      entries = payload.entries ?? []
      state = entries.length > 0 ? 'loaded' : 'empty'
      audioMedia = payload.audioMedia
      dictionaryMedia = payload.dictionaryMedia
      audioAutoplay = payload.audioAutoplay
      audioVolume = payload.audioVolume
      ankiConfig = payload.ankiConfig
      sentence = payload.sentence
      baseUrl = payload.baseUrl
      baseWantsMedia = payload.ankiConfig !== null || payload.audioAutoplay || payload.audioMedia.length > 0
    } else if (payload.kind === 'notebook') {
      notebookEntry = payload.entry
      sentence = payload.sentence
    }
  }

  // Follow a glossary cross-reference link: resolve the target term and push it
  // onto the stack, so the popover content becomes that word. Media is fetched
  // when the popover would normally include it (audio/Anki on) so audio and
  // add-to-Anki keep working on the drilled-to entry, in the steps show_popover
  // takes: the entries, the first entry's media (what autoplay plays, quick),
  // then every entry's (seconds for a common word).
  const followCrossRef = useCallback(
    (target: string) => {
      if (!baseUrl) return
      const gen = (xrefGen.current += 1)
      setXrefStack((prev) => [
        ...prev,
        {
          term: target,
          state: 'loading',
          entries: [],
          audioMedia: [],
          dictionaryMedia: []
        }
      ])
      const setTop = (update: (top: XrefFrame) => XrefFrame | null) =>
        setXrefStack((prev) => {
          if (prev.length === 0) return prev
          const top = update(prev[prev.length - 1])
          if (!top) return prev
          const next = prev.slice()
          next[next.length - 1] = top
          return next
        })
      let allMedia = false
      const media = async () => {
        if (!baseWantsMedia) return
        void termAllEntries(baseUrl, target, true, 1).then((first) => {
          const entry = first.entries[0]
          if (xrefGen.current !== gen || allMedia || !entry) return
          setTop((top) => {
            const own = top.entries[0]
            if (top.state !== 'loaded' || !own || own.expression !== entry.expression || own.reading !== entry.reading)
              return null
            return {
              ...top,
              entries: [entry, ...top.entries.slice(1)],
              audioMedia: first.audioMedia,
              dictionaryMedia: first.dictionaryMedia
            }
          })
        })
        const all = await termAllEntries(baseUrl, target, true)
        if (xrefGen.current !== gen || all.entries.length === 0) return
        allMedia = true
        setTop(() => ({ term: target, state: 'loaded', ...all }))
      }
      void termAllEntries(baseUrl, target, false)
        .then((res) => {
          if (xrefGen.current !== gen) return // superseded
          setTop(() => ({
            term: target,
            state: res.entries.length > 0 ? 'loaded' : 'empty',
            entries: res.entries,
            audioMedia: [],
            dictionaryMedia: []
          }))
          if (res.entries.length > 0) void media()
        })
        .catch(() => {
          if (xrefGen.current !== gen) return
          setXrefStack((prev) => {
            if (prev.length === 0) return prev
            const next = prev.slice()
            next[next.length - 1] = {
              ...next[next.length - 1],
              state: 'error'
            }
            return next
          })
        })
    },
    [baseUrl, baseWantsMedia]
  )

  const goBackCrossRef = useCallback(() => {
    xrefGen.current += 1 // cancel any in-flight fetch for the popped frame
    setXrefStack((prev) => prev.slice(0, -1))
  }, [])

  // A followed cross-reference overrides the base payload's entries/media while
  // it's on the stack. Re-scanning (a fresh popover:show) clears the stack.
  const activeXref = xrefStack.length > 0 ? xrefStack[xrefStack.length - 1] : null
  if (activeXref) {
    term = activeXref.term
    state = activeXref.state
    entries = activeXref.entries
    audioMedia = activeXref.audioMedia
    dictionaryMedia = activeXref.dictionaryMedia
    errorMessage = activeXref.state === 'error' ? 'Lookup failed.' : undefined
  }

  const isNotebook = notebookEntry !== null
  const ankiAvailable =
    ankiConfig !== null && ankiConnection?.url === ankiConfig.ankiConnectUrl && ankiConnection.connected
  // The scanned word's place in its sentence, for its card; not for a cross-reference followed
  // from it, which isn't in the sentence.
  const scannedAt = payload?.kind === 'loaded' && !activeXref && boldOn !== false ? payload.sentenceWord : undefined
  const scannedTerm = payload?.kind === 'loaded' ? payload.term : ''
  const sentenceWord = useMemo<SentenceWord | null>(
    () => (typeof scannedAt === 'number' && scannedTerm ? { start: scannedAt, text: scannedTerm } : null),
    [scannedAt, scannedTerm]
  )

  useEffect(() => {
    if (!baseUrl) return
    let cancelled = false
    void invoke<YomitanDisplayOptions | null>('yomitan_display_options', { baseUrl })
      .then((options) => {
        if (!cancelled) setDisplayOptsState({ baseUrl, options })
      })
      .catch(() => {})
    return () => {
      cancelled = true
    }
  }, [baseUrl])

  const displayPrefs = useMemo(
    () =>
      displayOptsState?.baseUrl === baseUrl ? resolveDisplayPrefs(displayOptsState.options) : DEFAULT_DISPLAY_PREFS,
    [displayOptsState, baseUrl]
  )

  const cardStyle: CSSProperties = {
    opacity: popupOpacityOf(popupOpacity) / 100,
    ...(displayPrefs.fontFamily ? ({ '--popover-yomitan-font': displayPrefs.fontFamily } as CSSProperties) : {})
  }

  // Shift over a word in this pop-up opens the next one on top, with this lookup's settings.
  usePopupScan(
    level,
    payload?.kind === 'loaded'
      ? {
          baseUrl: payload.baseUrl,
          includeMedia: baseWantsMedia,
          audioAutoplay: payload.audioAutoplay,
          audioVolume: payload.audioVolume,
          ankiConfig: payload.ankiConfig,
          preferredWidth: payload.preferredWidth,
          preferredHeight: payload.preferredHeight
        }
      : null
  )

  return (
    <div className={`popover-shell ${visible ? 'visible' : ''}`}>
      <div
        className="popover-card"
        style={cardStyle}
        data-glossary-layout-mode={displayPrefs.compactGlossary ? 'compact' : undefined}
        data-compact-tags={displayPrefs.compactTags ? 'true' : undefined}
        onMouseEnter={focusPopup}
        onMouseDown={dismissChildren}
      >
        <div className={`popover-scroll${isNotebook ? ' popover-scroll-flush' : ''}`}>
          {isNotebook && notebookEntry ? (
            <NotebookEntryCard
              entry={notebookEntry}
              onOpen={(entryId) => {
                // Hand off to the main window: it opens the edit modal (and
                // the notebook drawer) and focuses itself; we just disappear.
                void emit('notebook:edit-request', { entryId })
                setVisible(false)
                void invoke('hide_popover', { level })
              }}
            />
          ) : (
            <>
              {/* Cross-reference breadcrumb: shown once the user has followed a
                  glossary link, so they can return to the scanned term. */}
              {activeXref ? (
                <Button
                  variant="ghost"
                  size="sm"
                  className="popover-xref-back"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={goBackCrossRef}
                >
                  <ArrowLeft aria-hidden />
                  Back
                </Button>
              ) : null}
              <EntryList
                keyPrefix={`${xrefStack.length}`}
                term={term}
                state={state}
                errorMessage={errorMessage}
                entries={entries}
                audioMedia={audioMedia}
                dictionaryMedia={dictionaryMedia}
                autoplay={audioAutoplay}
                audioVolume={audioVolume}
                ankiConfig={ankiConfig}
                ankiAvailable={ankiAvailable}
                sentence={sentence}
                sentenceWord={sentenceWord}
                baseUrl={baseUrl}
                showPitchAccents={displayPrefs.showPitchAccents}
                ankiTriggerNonce={activeXref ? undefined : ankiTriggerNonce}
                onCrossRef={baseUrl ? followCrossRef : undefined}
              />
            </>
          )}
        </div>
      </div>
    </div>
  )
}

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

/** One lookup's entries. */
function EntryList({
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
  ankiAvailable,
  sentence,
  sentenceWord,
  baseUrl,
  showPitchAccents,
  ankiTriggerNonce,
  onCrossRef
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
  ankiAvailable: boolean
  sentence: string | null
  sentenceWord: SentenceWord | null
  baseUrl: string | null
  showPitchAccents: boolean
  ankiTriggerNonce?: number
  onCrossRef?: (target: string) => void
}) {
  const [language] = useLanguage()
  const textLang = useTextLang()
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
            languageCode={language.code}
            textLang={textLang}
            actions={
              <>
                <PopoverAudio
                  item={audioItemForEntry(f, stableAudioMedia)}
                  autoplay={autoplay && i === firstAudioIdx}
                  volume={audioVolume}
                />
                {ankiConfig && ankiAvailable ? (
                  <PopoverAddToAnki
                    term={f.expression || term}
                    fields={f}
                    audioMedia={stableAudioMedia}
                    dictionaryMedia={stableDictMedia}
                    sentence={sentence}
                    sentenceWord={sentenceWord}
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
    language.code,
    textLang,
    autoplay,
    audioVolume,
    ankiConfig,
    ankiAvailable,
    sentence,
    sentenceWord,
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
        languageCode={language.code}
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

export default PopoverApp
