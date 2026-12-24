/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/** A view of the Log's newest lines (or, before the Log has any, the scan history). Opening old
 * text never republishes it. A on a line (or a click, or a right-click) opens that line's menu:
 * Read words, and what the Log's own line menu offers that makes sense over a game (Copy, Read
 * aloud, Translate, Delete line), as the overlay can do them (`actions`). */
import { logSections } from './log-sections.js'

/** How a Log line's source is named beside it. */
const SOURCE_NAMES = {
  ocr: 'OCR',
  hook: 'Text Hooker',
  clipboard: 'Clipboard',
  websocket: 'WebSocket',
  webhook: 'Webhook'
}
export function historyEntries(value) {
  const seen = new Set()
  return (Array.isArray(value) ? value : [])
    .filter((entry) => {
      if (
        !entry ||
        typeof entry.id !== 'string' ||
        typeof entry.text !== 'string' ||
        !entry.text.trim() ||
        seen.has(entry.id)
      )
        return false
      seen.add(entry.id)
      return true
    })
    .slice(0, 50)
}

export function historyIndex(index, direction, count) {
  if (!count) return -1
  const delta = direction === 'up' || direction === 'left' ? -1 : 1
  return Math.max(0, Math.min(count - 1, index + delta))
}

const LIST_HINTS = 'D-pad / stick: choose · A: actions · B: back'
/** Where a line has no menu here (no `actions`), A reads its words at once. */
const READ_HINTS = 'D-pad / stick: choose · A: read words · B: back'
const MENU_HINTS = 'D-pad / stick: choose · A: pick · B: close'
/** How long a note (Copied, a failure) stands in the footer before its hints come back. */
export const NOTE_MS = 2500

/** Whether a line shows its translation under it (the Log's Translate, kept on the line). */
const translated = (entry) => Boolean(entry.showTranslation && entry.translation)

/**
 * What a line's menu offers, in order: Read words always; Copy, Read aloud, Translate and Delete
 * line as `can` allows (the overlay's `actions.can`: signed in, the language, a translation route,
 * a line of the Log rather than the older scan history). A shown translation can always be hidden.
 */
export function lineMenuItems(entry, can = {}) {
  const items = [{ id: 'read', label: 'Read words' }]
  if (can.copy) items.push({ id: 'copy', label: 'Copy' })
  if (can.speak) items.push({ id: 'speak', label: 'Read aloud' })
  if (translated(entry)) items.push({ id: 'translate', label: 'Hide translation' })
  else if (can.translate) items.push({ id: 'translate', label: 'Translate' })
  if (can.remove) items.push({ id: 'delete', label: 'Delete line', danger: true })
  return items
}

/** A refusal from native (`network: …`, `native: …`) as a sentence, without its prefix. */
const reason = (error) => String(error?.message ?? error).replace(/^[a-z-]+: /, '')

export class ControllerHistory {
  /**
   * @param {object} [options.actions] what a line's menu can do here; without it A reads the line's
   *   words at once, as before there was a menu. `can(entry)` says which apply to a line
   *   (`{copy, speak, translate, remove}`); `copy(text)`, `speak(text)`, `translate(entry)` (the
   *   English, kept on the Log's line), `showTranslation(entry, visible)` and `remove(entry)`.
   */
  constructor(host, { onRead, onBack, onClose, actions }) {
    this.host = host
    this.onRead = onRead
    this.onBack = onBack
    this.onClose = onClose
    this.actions = actions ?? null
    this.root = null
    this.entries = []
    this.index = 0
    this.node = null
    /** The open line menu: `{entry, items, index, element, buttons, confirming, busy}`. */
    this.menu = null
    this.hintText = this.listHints
    this.noteTimer = null
  }

  show(entries, center) {
    this.remove()
    this.entries = historyEntries(entries)
    const root = document.createElement('section')
    root.className = 'cm-history'
    root.setAttribute('role', 'dialog')
    root.setAttribute('aria-label', 'Recent text')
    root.style.left = `${center.x}px`
    root.style.top = `${center.y}px`
    const heading = document.createElement('header')
    const title = document.createElement('strong')
    title.textContent = 'Recent text'
    heading.append(title)
    const close = document.createElement('button')
    close.textContent = 'Close'
    close.addEventListener('click', this.onClose)
    heading.append(close)
    const content = document.createElement('div')
    content.className = 'cm-history-content'
    const hints = document.createElement('footer')
    hints.setAttribute('aria-live', 'polite')
    root.append(heading, content, hints)
    this.root = root
    this.content = content
    this.hints = hints
    this.host.append(root)
    this.showList()
  }

  showList() {
    if (!this.root) return
    this.node = null
    this.menu = null
    this.content.replaceChildren()
    this.setHints(this.listHints)
    if (!this.entries.length) {
      const empty = document.createElement('p')
      empty.textContent = 'Nothing in the Log yet.'
      this.content.append(empty)
    }
    this.rows = this.entries.map((entry, index) => {
      const row = document.createElement('button')
      row.className = 'cm-history-entry'
      const detail = document.createElement('small')
      // A Log line names where it came from; an older scan-history entry, its app.
      const name =
        typeof entry.source === 'string' ? SOURCE_NAMES[entry.source] : (entry.source?.appName ?? entry.source?.name)
      const time = Number.isFinite(entry.timestamp)
        ? new Date(entry.timestamp).toLocaleTimeString([], {
            hour: '2-digit',
            minute: '2-digit'
          })
        : ''
      detail.textContent = [name, time].filter(Boolean).join(' · ')
      const text = document.createElement('span')
      text.textContent = entry.text
      row.append(detail, text)
      this.showTranslation(row, entry)
      // A click opens the line's menu (or reads it, where there is no menu), and closes it again;
      // so does a right-click, as on the Log's lines.
      const open = (event) => {
        event?.preventDefault?.()
        if (this.menu && this.index === index) return this.closeMenu()
        this.closeMenu()
        this.select(index)
        this.openMenu()
      }
      row.addEventListener('click', open)
      row.addEventListener('contextmenu', open)
      this.content.append(row)
      return row
    })
    this.select(this.index)
  }

  /** The line's translation under its text, while it shows one. */
  showTranslation(row, entry) {
    const shown = row.querySelector?.('.cm-history-translation')
    if (!translated(entry)) return void shown?.remove()
    const line = shown ?? document.createElement('span')
    line.className = 'cm-history-translation'
    line.setAttribute('lang', 'en')
    line.textContent = entry.translation
    if (!shown) row.append(line)
  }

  /** The footer's hints, or a note standing in for them a moment (`note`). */
  setHints(text) {
    this.hintText = text
    if (!this.noteTimer && this.hints) this.hints.textContent = text
  }

  note(text) {
    if (!this.hints) return
    clearTimeout(this.noteTimer)
    this.hints.textContent = text
    this.noteTimer = setTimeout(() => {
      this.noteTimer = null
      if (this.hints) this.hints.textContent = this.hintText
    }, NOTE_MS)
  }

  get listHints() {
    return this.actions ? LIST_HINTS : READ_HINTS
  }

  get menuOpen() {
    return Boolean(this.menu)
  }

  /** The selected line's menu, under it; A reads its words at once where nothing else applies. */
  openMenu() {
    const entry = this.entries[this.index]
    const row = this.rows?.[this.index]
    if (!entry || !row) return false
    const actions = this.actions
    const can = actions?.can?.(entry) ?? {}
    const items = lineMenuItems(entry, {
      copy: Boolean(actions?.copy) && can.copy !== false,
      speak: Boolean(actions?.speak && can.speak),
      translate: Boolean(actions?.translate && can.translate),
      remove: Boolean(actions?.remove && can.remove)
    })
    if (items.length < 2) {
      this.onRead()
      return true
    }
    const element = document.createElement('div')
    element.className = 'cm-history-menu'
    element.setAttribute('role', 'menu')
    element.setAttribute('aria-label', 'Line actions')
    const buttons = items.map((item, at) => {
      const button = document.createElement('button')
      button.className = item.danger ? 'cm-history-action cm-danger' : 'cm-history-action'
      button.setAttribute('role', 'menuitem')
      button.textContent = item.label
      button.addEventListener('click', (event) => {
        event?.stopPropagation?.()
        this.menuSelect(at)
        void this.activate()
      })
      button.addEventListener('mouseenter', () => this.menuSelect(at))
      element.append(button)
      return button
    })
    row.after(element)
    row.setAttribute('aria-expanded', 'true')
    this.menu = { entry, items, index: 0, element, buttons, confirming: false, busy: null }
    this.menuSelect(0)
    this.setHints(MENU_HINTS)
    return true
  }

  closeMenu() {
    if (!this.menu) return
    this.menu.element.remove()
    this.rows?.[this.index]?.setAttribute('aria-expanded', 'false')
    this.rows?.[this.index]?.scrollIntoView({ block: 'nearest' })
    this.menu = null
    this.setHints(this.listHints)
  }

  menuSelect(index) {
    const menu = this.menu
    if (!menu) return
    const next = Math.max(0, Math.min(menu.items.length - 1, index))
    // Delete asks twice: moving off it takes the question back.
    if (next !== menu.index && menu.confirming) {
      menu.confirming = false
      this.label(menu.items.findIndex((item) => item.id === 'delete'))
    }
    menu.index = next
    menu.buttons.forEach((button, at) => button.setAttribute('aria-current', String(at === next)))
    menu.buttons[next]?.scrollIntoView({ block: 'nearest' })
  }

  menuMove(direction) {
    if (direction !== 'up' && direction !== 'down') return
    this.menuSelect(historyIndex(this.menu?.index ?? 0, direction, this.menu?.items.length ?? 0))
  }

  /** An item's label, or what it says while it runs or asks again. */
  label(at, text) {
    const menu = this.menu
    const button = menu?.buttons[at]
    if (button) button.textContent = text ?? menu.items[at].label
  }

  /** Whether `menu` is still the one open, after something it started has finished. */
  still(menu) {
    return Boolean(this.root) && this.menu === menu
  }

  /** The chosen item, done. */
  async activate() {
    const menu = this.menu
    if (!menu || menu.busy) return
    const at = menu.index
    const item = menu.items[at]
    const { entry } = menu
    const actions = this.actions
    if (item.id === 'read') {
      this.closeMenu()
      return this.onRead()
    }
    if (item.id === 'delete' && !menu.confirming) {
      menu.confirming = true
      return this.label(at, 'Delete line? Press again')
    }
    const busy = { copy: 'Copying…', speak: 'Reading aloud…', translate: 'Translating…', delete: 'Deleting…' }
    const failed = { copy: 'Copy', speak: 'Read aloud', translate: 'Translate', delete: 'Delete line' }
    menu.busy = item.id
    if (item.id !== 'translate' || !entry.translation) this.label(at, busy[item.id])
    try {
      if (item.id === 'copy') {
        await actions.copy(entry.text)
        if (!this.still(menu)) return
        this.closeMenu()
        return this.note('Copied')
      }
      if (item.id === 'speak') {
        await actions.speak(entry.text)
        return
      }
      if (item.id === 'translate') {
        const visible = !translated(entry)
        if (visible && !entry.translation) entry.translation = await actions.translate(entry)
        else await actions.showTranslation?.(entry, visible)
        entry.showTranslation = visible
        const row = this.rows?.[this.entries.indexOf(entry)]
        if (row) this.showTranslation(row, entry)
        if (this.still(menu)) this.closeMenu()
        return
      }
      if (item.id === 'delete') {
        await actions.remove(entry)
        if (!this.root) return
        const gone = this.entries.indexOf(entry)
        if (gone >= 0) this.entries.splice(gone, 1)
        if (this.index > gone && gone >= 0) this.index--
        this.showList()
        return this.note('Line deleted')
      }
    } catch (error) {
      if (this.root) this.note(`${failed[item.id]} failed: ${reason(error)}`)
    } finally {
      if (this.menu === menu) {
        menu.busy = null
        menu.confirming = false
        this.label(at)
      }
    }
  }

  select(index) {
    this.index = Math.max(0, Math.min(this.entries.length - 1, index))
    this.rows?.forEach((row, at) => row.setAttribute('aria-current', String(at === this.index)))
    this.rows?.[this.index]?.scrollIntoView({ block: 'nearest' })
  }

  move(direction) {
    this.select(historyIndex(this.index, direction, this.entries.length))
  }

  read() {
    const entry = this.entries[this.index]
    if (!entry) return false
    this.menu = null
    this.content.replaceChildren()
    const back = document.createElement('button')
    back.textContent = 'Back to recent text'
    back.addEventListener('click', this.onBack)
    const text = document.createElement('div')
    text.className = 'cm-history-text'
    this.node = document.createTextNode(entry.text)
    text.append(this.node)
    this.content.append(back, text)
    this.setHints('D-pad / stick: word · LB / RB: definition · RS: scroll · B: recent text')
    return true
  }

  /** The open entry's sections, as the Log shows them: its groups, or its whole text. */
  sections() {
    const entry = this.node ? this.entries[this.index] : null
    return entry ? logSections(entry.groups, entry.text) : []
  }

  units() {
    return this.node
      ? [
          {
            element: this.node.parentElement,
            node: this.node,
            text: this.node.textContent,
            vertical: false,
            history: true
          }
        ]
      : []
  }

  ensureVisible(range) {
    const rect = range.getBoundingClientRect()
    const viewport = this.content.getBoundingClientRect()
    if (rect.top < viewport.top) this.content.scrollTop -= viewport.top - rect.top + 8
    else if (rect.bottom > viewport.bottom) this.content.scrollTop += rect.bottom - viewport.bottom + 8
  }

  bounds() {
    return this.root?.getBoundingClientRect() ?? null
  }
  remove() {
    clearTimeout(this.noteTimer)
    this.noteTimer = null
    this.root?.remove()
    this.root = null
    this.node = null
    this.menu = null
  }
}
