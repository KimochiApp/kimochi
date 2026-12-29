/**
 * Dictionary metadata and profile options from Yomitan 26.11.25.0+'s `/dictionaryInfo`:
 * - `options.alias` gives the display name the reader chose for a dictionary;
 * - `revision`, `author`, `description` populate the dictionary badge's tooltip;
 * - `options.definitionsCollapsible` lets collapsed/force-collapsed dictionaries start folded in
 *   Kimochi's Yomitan API pop-up, matching browser Yomitan.
 */

export type DefinitionsCollapsible = 'not-collapsible' | 'expanded' | 'collapsed' | 'force-collapsed' | 'force-expanded'

export interface DictionaryInfoOptions {
  alias?: string
  enabled?: boolean
  definitionsCollapsible?: DefinitionsCollapsible
}

export interface DictionaryInfoEntry {
  title: string
  revision?: string
  author?: string
  description?: string
  url?: string
  counts?: { terms?: { total?: number } }
  options?: DictionaryInfoOptions | null
}

/** Index `/dictionaryInfo` entries by their canonical `title` (`data-dictionary` value). */
export function indexDictionaryInfo(
  list: readonly DictionaryInfoEntry[] | null | undefined
): Map<string, DictionaryInfoEntry> {
  const map = new Map<string, DictionaryInfoEntry>()
  if (!Array.isArray(list)) return map
  for (const entry of list) {
    if (entry && typeof entry.title === 'string' && entry.title.length > 0) {
      map.set(entry.title, entry)
    }
  }
  return map
}

/** The display name for a dictionary: its active-profile alias when set, otherwise its title. */
export function dictionaryAlias(title: string, infoMap?: ReadonlyMap<string, DictionaryInfoEntry> | null): string {
  const alias = infoMap?.get(title)?.options?.alias?.trim()
  return alias || title
}

/** The active profile's dictionaries that have definitions, by name, in the order listed. */
export function definitionDictionaries(list: readonly DictionaryInfoEntry[] | null | undefined): string[] {
  return [...indexDictionaryInfo(list).values()]
    .filter((entry) => entry.options?.enabled && (entry.counts?.terms?.total ?? 0) > 0)
    .map((entry) => entry.title)
}

/** Concise metadata summary for a dictionary badge tooltip, or null when nothing extra is known. */
export function dictionaryTooltip(
  title: string,
  infoMap?: ReadonlyMap<string, DictionaryInfoEntry> | null
): string | null {
  const info = infoMap?.get(title)
  if (!info) return null
  const lines: string[] = []
  const alias = info.options?.alias?.trim()
  if (alias && alias !== info.title) lines.push(info.title)
  const meta: string[] = []
  if (info.revision?.trim()) meta.push(`Rev. ${info.revision.trim()}`)
  if (info.author?.trim()) meta.push(`by ${info.author.trim()}`)
  if (meta.length > 0) lines.push(meta.join(' · '))
  const firstLine = info.description
    ?.split(/\r?\n/)
    .map((line) => line.trim())
    .find(Boolean)
  if (firstLine) {
    lines.push(firstLine.length > 160 ? `${firstLine.slice(0, 159).trimEnd()}…` : firstLine)
  }
  return lines.length > 0 ? lines.join('\n') : null
}

export interface CollapsibleMode {
  collapsible: boolean
  collapsed: boolean
}

/** Whether a dictionary's definitions can collapse and whether they start collapsed. */
export function collapsibleModeFor(
  title: string,
  infoMap?: ReadonlyMap<string, DictionaryInfoEntry> | null
): CollapsibleMode {
  switch (infoMap?.get(title)?.options?.definitionsCollapsible) {
    case 'collapsed':
    case 'force-collapsed':
      return { collapsible: true, collapsed: true }
    case 'expanded':
    case 'force-expanded':
      return { collapsible: true, collapsed: false }
    default:
      return { collapsible: false, collapsed: false }
  }
}

/**
 * Applies `definitionsCollapsible` to `<li data-dictionary="…">` items inside a rendered glossary
 * container. Never alters `data-dictionary` itself so dictionary stylesheets keep matching.
 * Returns a cleanup function that removes listeners attached here.
 */
export function applyCollapsibleGlossaries(
  container: ParentNode,
  infoMap?: ReadonlyMap<string, DictionaryInfoEntry> | null,
  doc: Document = container.ownerDocument ?? document
): () => void {
  if (!infoMap || infoMap.size === 0) return () => {}
  const items = Array.from(container.querySelectorAll<HTMLElement>('li[data-dictionary]'))
  const cleanups: Array<() => void> = []

  for (const li of items) {
    const title = li.getAttribute('data-dictionary')
    if (!title) continue
    const mode = collapsibleModeFor(title, infoMap)
    if (!mode.collapsible) continue

    const label = dictionaryAlias(title, infoMap)
    let toggle = Array.from(li.children).find(
      (child): child is HTMLButtonElement =>
        child.tagName === 'BUTTON' && child.classList.contains('popover-dict-toggle')
    )
    if (!toggle) {
      toggle = doc.createElement('button')
      toggle.type = 'button'
      toggle.className = 'popover-dict-toggle'
      li.insertBefore(toggle, li.firstChild)
    }
    toggle.textContent = label
    li.dataset.kimochiCollapsible = '1'
    if (li.dataset.kimochiCollapsed === undefined) {
      li.dataset.kimochiCollapsed = mode.collapsed ? 'true' : 'false'
    }
    const syncExpanded = () => {
      toggle.setAttribute('aria-expanded', li.dataset.kimochiCollapsed === 'true' ? 'false' : 'true')
    }
    syncExpanded()
    const onClick = (e: Event) => {
      e.stopPropagation()
      li.dataset.kimochiCollapsed = li.dataset.kimochiCollapsed === 'true' ? 'false' : 'true'
      syncExpanded()
    }
    toggle.addEventListener('click', onClick)
    cleanups.push(() => toggle.removeEventListener('click', onClick))
  }

  return () => {
    for (const cleanup of cleanups) cleanup()
  }
}
