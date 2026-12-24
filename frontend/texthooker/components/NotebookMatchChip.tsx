/* oxlint-disable react/set-state-in-effect -- Adapted editor drafts synchronize to session/setting changes and reset when dialogs close. */
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { getSettings } from '@texthooker/lib/settings'
import { readImageAsObjectURL, serializeEntryForPopover } from '@texthooker/lib/notebook'
import { useNotebookEntry } from '@texthooker/hooks/useNotebookEntry'
import { desktopPointOf } from '@ui/desktop-point'
import { pagePointOf } from '@texthooker/lib/popupFrame'

interface Props {
  entryId: string
  /** The matched substring as it appears in the line. */
  text: string
  /** Full line text for the popover sentence context. */
  sentence: string
}

const KIND_GLYPH = { person: '人', place: '地', thing: '物' } as const

export function NotebookMatchChip({ entryId, text, sentence }: Props) {
  const entry = useNotebookEntry(entryId)
  const [avatarUrl, setAvatarUrl] = useState<string | null>(null)

  // Build a fresh object URL for the first image whenever it changes.
  useEffect(() => {
    let revoked = false
    let url: string | null = null
    const first = entry?.images[0]
    if (!first) {
      setAvatarUrl(null)
      return
    }
    void readImageAsObjectURL(first).then((u) => {
      if (revoked) {
        URL.revokeObjectURL(u)
        return
      }
      url = u
      setAvatarUrl(u)
    })
    return () => {
      revoked = true
      if (url) URL.revokeObjectURL(url)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [entry?.images[0]?.id])

  const handleClick = async (e: React.MouseEvent<HTMLButtonElement>) => {
    e.preventDefault()
    e.stopPropagation()
    if (!entry) return
    const settings = getSettings()
    const chipRect = e.currentTarget.getBoundingClientRect()
    // Desktop points, which is what show_popover takes. On Wayland `event.screenX/Y` are
    // window-local, so translate from the window's desktop bounds instead.
    let cursor = pagePointOf(e) ?? desktopPointOf(e.nativeEvent)
    let originX = cursor.x - e.clientX
    let originY = cursor.y - e.clientY
    try {
      const caps = await invoke<{ session?: { backend?: string } }>('platform_capabilities').catch(() => null)
      if (caps?.session?.backend === 'wayland') {
        const bounds = await invoke<{ x: number; y: number }>('window_bounds').catch(() => null)
        if (bounds && Number.isFinite(bounds.x) && Number.isFinite(bounds.y)) {
          originX = bounds.x
          originY = bounds.y
          cursor = { x: originX + e.clientX, y: originY + e.clientY }
        }
      }
    } catch {
      // Fall back to DOM screen coordinates.
    }
    const anchor =
      chipRect.width > 0 || chipRect.height > 0
        ? { x: originX + chipRect.left, y: originY + chipRect.top, width: chipRect.width, height: chipRect.height }
        : null
    try {
      // A fixed size like the dictionary pop-up's, whatever the Log's text size.
      const [serialized, { notebookCardSize }] = await Promise.all([
        serializeEntryForPopover(entry),
        import('@texthooker/lib/notebookCardSize')
      ])
      const size = notebookCardSize(serialized)
      await invoke('show_popover', {
        kind: 'notebook',
        term: text,
        cursorX: cursor.x,
        cursorY: cursor.y,
        anchor,
        // A fixed card width and the content's own height (measured here, before the window
        // opens), so short entries get a compact popover.
        width: size.width,
        height: size.height,
        baseUrl: settings.yomitanApiUrl,
        focus: true,
        sentence,
        notebookEntry: serialized
      })
    } catch (err) {
      console.warn('show_popover (notebook) failed', err)
    }
  }

  const glyph = entry ? KIND_GLYPH[entry.kind] : '?'

  return (
    <span className="notebook-chip-wrap">
      <button
        type="button"
        translate="no"
        onMouseDown={(e) => e.preventDefault()}
        onClick={handleClick}
        className="notebook-chip"
        aria-label={entry ? `${text}: open notebook entry` : text}
      >
        {avatarUrl ? (
          <img className="notebook-chip-avatar" src={avatarUrl} alt="" draggable={false} />
        ) : (
          <span className="notebook-chip-glyph" aria-hidden>
            <span>{glyph}</span>
          </span>
        )}
        <span className="notebook-chip-name">{text}</span>
      </button>
    </span>
  )
}
