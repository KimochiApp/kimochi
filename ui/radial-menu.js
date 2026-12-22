/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/**
 * The controller menu: a ring of actions that pops in over the game.
 *
 * Pointed at with the left stick, stepped through with the D-pad or arrow keys, and clicked
 * with the mouse. Items sit at even angles clockwise from the top, so with four items each
 * D-pad direction names one item directly. The chosen item's name shows under its icon; the hub is
 * left empty, the game showing through it. The menu draws and reports; what an item does is the
 * caller's business.
 */

import { padGlyphHtml } from './pad-layout.js'

const SVG = 'http://www.w3.org/2000/svg'
/**
 * The ring's geometry (the Halo design, styled by controller-variants.css): the empty hub, the
 * track round it (a band from HUB to INNER) that the marker fills as it slides, the thick
 * donut of segments (from INNER to OUTER) the icons sit in on the orbit, how far the chosen
 * segment stands out past the rim, and the size of the whole.
 */
const HUB = 64
const INNER = 74
const TRACK = (HUB + INNER) / 2
export const ORBIT = 156
const OUTER = 238
const LIFT = 8
const HALO = 254
/** How far the stick must lean before it points at an item. */
export const AIM_THRESHOLD = 0.5
/** How far past an item's edge the stick may stray before the next item takes over. */
export const AIM_HYSTERESIS_DEGREES = 6
/** How far the stick must lean before the marker follows it. */
const POINTER_THRESHOLD = 0.3
/**
 * The marker's time constant following the stick: it closes most of the gap within a frame or
 * two, enough to blend the controller's discrete reports into a smooth sweep without trailing it.
 */
const POINTER_SMOOTHING_MS = 18
/** Its time constant gliding to an item chosen by the D-pad, the mouse or a drag. */
const GLIDE_SMOOTHING_MS = 45

const SCAN_ICON =
  '<path d="M3 7V5a2 2 0 0 1 2-2h2"/><path d="M17 3h2a2 2 0 0 1 2 2v2"/><path d="M21 17v2a2 2 0 0 1-2 2h-2"/><path d="M7 21H5a2 2 0 0 1-2-2v-2"/><path d="M7 8h8"/><path d="M7 12h10"/><path d="M7 16h6"/>'
const READ_ALONG_ICON =
  '<path d="M12 7v14"/><path d="M16 12h2"/><path d="M16 8h2"/><path d="M3 18a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h5a4 4 0 0 1 4 4 4 4 0 0 1 4-4h5a1 1 0 0 1 1 1v13a1 1 0 0 1-1 1h-6a3 3 0 0 0-3 3 3 3 0 0 0-3-3z"/><path d="M6 12h2"/><path d="M6 8h2"/>'

/** Gives each mark its own mask id: an id shared between icons breaks them all inside a hidden one. */
let pauseMarks = 0
/**
 * An icon with Pause game's mark: a solid circle in its top-right corner with a pause sign cut out
 * of it, and a gap cut round the circle from the icon, which is drawn a little smaller and down to
 * the left so the gap takes less of it. A fresh mask id each call.
 */
function withPauseMark(paths) {
  const id = `kimochi-pause-mark-${++pauseMarks}`
  return (
    `<mask id="${id}" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">` +
    '<rect width="24" height="24" fill="#fff" stroke="none"/>' +
    '<circle cx="18.6" cy="5.4" r="7" fill="#000" stroke="none"/></mask>' +
    `<g mask="url(#${id})"><g transform="translate(0 2.4) scale(0.9)" stroke-width="2">${paths}</g></g>` +
    '<path fill="currentColor" stroke="none" fill-rule="evenodd" d="M13.2 5.4a5.4 5.4 0 1 0 10.8 0a5.4 5.4 0 1 0 -10.8 0ZM16.45 3.2h1.5v4.4h-1.5ZM19.25 3.2h1.5v4.4h-1.5Z"/>'
  )
}

/** Lucide icons: one for each menu item, and the read-along mark. */
export const ICONS = {
  scan: SCAN_ICON,
  dictionary: READ_ALONG_ICON,
  auto: '<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>',
  history: '<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l4 2"/>',
  app: '<rect x="2" y="4" width="20" height="16" rx="2"/><path d="M10 4v4"/><path d="M2 8h20"/><path d="M6 4v4"/>',
  card: '<rect x="3" y="13" width="18" height="8" rx="2"/><path d="M7 17h10"/><path d="M12 3v6"/><path d="m9 6 3 3 3-3"/>',
  settings:
    '<path d="M10 5H3"/><path d="M12 19H3"/><path d="M14 3v4"/><path d="M16 17v4"/><path d="M21 12h-9"/><path d="M21 19h-5"/><path d="M21 5h-7"/><path d="M8 10v4"/><path d="M8 12H3"/>',
  /** Pause & scan's: a fresh copy (its own mask id) each time it is read. */
  get pauseScan() {
    return withPauseMark(SCAN_ICON)
  },
  /** Pause & read along's: a fresh copy (its own mask id) each time it is read. */
  get pauseReadAlong() {
    return withPauseMark(READ_ALONG_ICON)
  },
  pause: '<rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/>',
  /** Quick Shot's aperture, as on its button in Kimochi's window. */
  quickShot:
    '<circle cx="12" cy="12" r="10"/><path d="m14.31 8 5.74 9.94"/><path d="M9.69 8h11.48"/><path d="m7.38 12 5.74-9.94"/><path d="M9.69 16 3.95 6.06"/><path d="M14.31 16H2.83"/><path d="m16.62 12-5.74 9.94"/>'
}

/** A stick's direction in degrees clockwise from the top, in [0, 360). */
function stickDegrees(x, y) {
  return ((Math.atan2(x, y) * 180) / Math.PI + 360) % 360
}

/** How far apart two angles are, the short way round. */
function angleBetween(a, b) {
  const away = Math.abs(a - b) % 360
  return Math.min(away, 360 - away)
}

/**
 * The item a stick angle points at: angles run clockwise from the top. With `current`, that
 * item holds on a little past its edges, so a stick resting on a boundary cannot flicker.
 */
export function itemAt(x, y, count, current = -1) {
  if (count <= 0 || Math.hypot(x, y) < AIM_THRESHOLD) return -1
  const degrees = stickDegrees(x, y)
  const span = 360 / count
  if (current >= 0 && current < count && angleBetween(degrees, current * span) <= span / 2 + AIM_HYSTERESIS_DEGREES)
    return current
  return Math.floor(((degrees + span / 2) % 360) / span)
}

/**
 * The item a D-pad direction names: the one whose middle lies nearest that direction, the
 * earlier one on a tie. With four items each direction is one item; with three, down falls
 * between the two lower items and takes the first.
 */
export function itemFor(dir, count, current) {
  const target = { up: 0, right: 90, down: 180, left: 270 }[dir]
  if (target === undefined || count <= 0) return current
  // More than four wedges cannot all be reached by cardinal directions. Step
  // around the ring with the D-pad; analog aiming still selects by angle.
  if (count > 4) {
    if (current < 0) return 0
    const delta = dir === 'left' || dir === 'up' ? -1 : 1
    return (current + delta + count) % count
  }
  let best = 0
  let distance = Infinity
  for (let index = 0; index < count; index++) {
    const angle = (index * 360) / count
    const away = Math.min(Math.abs(angle - target), 360 - Math.abs(angle - target))
    if (away < distance - 0.001) {
      best = index
      distance = away
    }
  }
  return best
}

function polar(degrees, radius) {
  const radians = ((degrees - 90) * Math.PI) / 180
  return [radius * Math.cos(radians), radius * Math.sin(radians)]
}

/** An annular sector from `from` to `to` degrees, clockwise from the top; the whole ring at 360. */
function sectorPath(from, to, outer, inner) {
  if (to - from >= 360) {
    const ring = (r) => `M0 ${-r}A${r} ${r} 0 1 1 0 ${r}A${r} ${r} 0 1 1 0 ${-r}Z`
    return `${ring(outer)}${ring(inner)}`
  }
  const [ax, ay] = polar(from, outer)
  const [bx, by] = polar(to, outer)
  const [cx, cy] = polar(to, inner)
  const [dx, dy] = polar(from, inner)
  const large = to - from > 180 ? 1 : 0
  return `M${ax} ${ay}A${outer} ${outer} 0 ${large} 1 ${bx} ${by}L${cx} ${cy}A${inner} ${inner} 0 ${large} 0 ${dx} ${dy}Z`
}

function icon(paths) {
  return `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`
}

export class RadialMenu {
  /**
   * @param {HTMLElement} host
   * @param {{onChoose: (id: string) => void, onClose: () => void, wholeScreen?: () => boolean}} hooks
   *   `wholeScreen`: whether the menu takes the mouse everywhere while it is open, not only over
   *   the ring; a click outside the ring then closes it
   */
  constructor(host, hooks) {
    this.host = host
    this.hooks = hooks
    this.root = null
    this.items = []
    this.selected = -1
    /**
     * The marker on the track: where it is headed (the stick, or the chosen item), where it is
     * drawn, how quickly it closes the gap, and the frame drawing it.
     */
    this.aimTarget = null
    this.aimDrawn = null
    this.aimSmoothing = POINTER_SMOOTHING_MS
    this.aimFrame = 0
    this.aimTime = 0
    /** Whether the stick is leaning far enough to steer the marker. */
    this.stickAiming = false
    this.span = 360
    this.wholeScreen = false
  }

  get open() {
    return this.root !== null && !this.root.classList.contains('cm-leaving')
  }

  /**
   * @param {{x: number, y: number}} center where to draw, in overlay coordinates
   * @param {{id: string, label: string, icon: string, enabled: boolean, detail?: string, shortcut?: string, lit?: boolean}[]} items
   * @param {'pad'|'keys'} input which button closes it (the hub's name says)
   * @param {number} [initial] the item to start on, so A alone chooses it; nothing when -1
   */
  show(center, items, input = 'pad', initial = -1) {
    this.remove()
    this.items = items
    this.selected = items[initial]?.enabled ? initial : -1
    const root = document.createElement('div')
    root.className = 'cm-root'
    root.innerHTML = '<div class="cm-vignette"></div>'
    this.wholeScreen = Boolean(this.hooks.wholeScreen?.())
    if (this.wholeScreen) {
      root.classList.add('cm-whole-screen')
      root.addEventListener('click', (event) => {
        // The ring's own clicks (a segment, the hub) are theirs, and one between them is no click away.
        if (this.open && Math.hypot(event.clientX - center.x, event.clientY - center.y) > OUTER + LIFT)
          this.hooks.onClose()
      })
    }
    const ring = document.createElement('div')
    ring.className = 'cm-ring'
    ring.style.left = `${center.x}px`
    ring.style.top = `${center.y}px`
    const size = HALO * 2
    ring.style.setProperty('--cm-size', `${size}px`)
    ring.style.setProperty('--cm-hub', `${HUB}px`)
    ring.style.setProperty('--cm-track', `${TRACK}px`)
    ring.style.setProperty('--cm-inner', `${INNER}px`)
    ring.style.setProperty('--cm-orbit', `${ORBIT}px`)
    ring.style.setProperty('--cm-outer', `${OUTER}px`)
    ring.style.setProperty('--cm-halo', `${HALO}px`)
    // The glass: the game blurred behind the donut, clear in the track and the hub.
    const glass = document.createElement('div')
    glass.className = 'cm-glass'
    ring.append(glass)

    const svg = document.createElementNS(SVG, 'svg')
    svg.setAttribute('class', 'cm-wedges')
    svg.setAttribute('viewBox', `${-size / 2} ${-size / 2} ${size} ${size}`)
    const span = 360 / items.length
    this.span = span
    // The chosen segment lights from its outer edge in, whichever way it faces: the gradient is
    // round the ring's centre, so every segment's runs out along its own angle.
    svg.innerHTML = `
      <defs>
        <radialGradient id="cm-lit" cx="0" cy="0" r="${OUTER + LIFT}" gradientUnits="userSpaceOnUse">
          <stop offset="${INNER / (OUTER + LIFT)}" class="cm-lit-from"/>
          <stop offset="1" class="cm-lit-to"/>
        </radialGradient>
      </defs>
      <circle class="cm-track" r="${TRACK}" stroke-width="${INNER - HUB}"/>
      <circle class="cm-rim" r="${OUTER}"/>
      <circle class="cm-rim cm-rim-inner" r="${INNER}"/>`
    // The segments of the donut, each an item's, and where the mouse points at it. Each reaches
    // past the rim, unseen, so the chosen one stands out beyond it.
    this.wedges = items.map((item, index) => {
      const middle = index * span
      const path = document.createElementNS(SVG, 'path')
      path.setAttribute('d', sectorPath(middle - span / 2, middle + span / 2, OUTER + LIFT, INNER))
      path.setAttribute('class', 'cm-wedge')
      path.dataset.index = String(index)
      svg.append(path)
      return path
    })
    // Thin lines between the segments.
    this.spokes =
      items.length < 2
        ? []
        : items.map((item, index) => {
            const [x1, y1] = polar(index * span - span / 2, INNER)
            const [x2, y2] = polar(index * span - span / 2, OUTER)
            const spoke = document.createElementNS(SVG, 'line')
            Object.entries({ class: 'cm-spoke', x1, y1, x2, y2 }).forEach(([name, value]) =>
              spoke.setAttribute(name, String(value))
            )
            svg.append(spoke)
            return spoke
          })
    ring.append(svg)

    // The marker: a bright bar filling the track, from the hub's edge to the chosen segment's and
    // between its sides, with a notch pointing out into it. It turns every frame the stick moves,
    // so it is its own layer: rotating it repaints nothing else, the blurred glass included.
    const pointer = document.createElement('div')
    pointer.className = 'cm-pointer'
    pointer.style.setProperty('--cm-pointer-size', `${INNER * 2}px`)
    pointer.innerHTML = `<svg viewBox="${-INNER} ${-INNER} ${INNER * 2} ${INNER * 2}" aria-hidden="true">
      <path class="cm-marker-arc" fill-rule="evenodd" d="${sectorPath(-span / 2, span / 2, INNER, HUB)}"/>
      <path class="cm-marker-notch" d="M-12 ${-INNER + 1}L0 ${-INNER - 13}L12 ${-INNER + 1}Z"/>
    </svg>`
    ring.append(pointer)
    this.pointer = pointer
    this.aimTarget = null
    this.aimDrawn = null
    this.stickAiming = false

    this.labels = items.map((item, index) => {
      const [x, y] = polar(index * span, ORBIT)
      const label = document.createElement('div')
      label.className = 'cm-item'
      label.style.setProperty('--x', `${x}px`)
      label.style.setProperty('--y', `${y}px`)
      label.style.setProperty('--i', String(index))
      if (!item.enabled) label.dataset.disabled = ''
      if (item.lit) label.dataset.lit = ''
      label.innerHTML = `<span class="cm-icon">${icon(item.icon)}</span><span class="cm-label"></span>`
      label.querySelector('.cm-label').textContent = item.label
      if (item.detail) {
        const detail = document.createElement('span')
        detail.className = 'cm-detail'
        detail.innerHTML = padGlyphHtml(item.detail)
        label.append(detail)
      }
      ring.append(label)
      return label
    })
    // Each item's own shortcut (Settings' preview), on the rim at the middle of its segment, half
    // over the line, so it reads as the segment's; the chosen segment's moves out with it.
    this.shortcuts = items.map((item, index) => {
      if (!item.shortcut) return null
      const [x, y] = polar(index * span, OUTER)
      const [lx, ly] = polar(index * span, OUTER + LIFT)
      const chip = document.createElement('div')
      chip.className = 'cm-shortcut'
      for (const [name, value] of Object.entries({ x, y, lx, ly })) chip.style.setProperty(`--${name}`, `${value}px`)
      chip.style.setProperty('--i', String(index))
      chip.innerHTML = padGlyphHtml(item.shortcut)
      ring.append(chip)
      return chip
    })

    // The pointed-at item's name, or why it can't be chosen now, in a pill under the ring
    // (controller-variants.css), so a long name never runs out of its segment.
    const caption = document.createElement('div')
    caption.className = 'cm-caption'
    caption.setAttribute('aria-live', 'polite')
    ring.append(caption)
    this.caption = caption

    // The hub: empty, the game showing through; clicking it closes the menu.
    const middle = document.createElement('div')
    middle.className = 'cm-center'
    middle.setAttribute('aria-label', input === 'keys' ? 'Close (esc)' : 'Close (B)')
    ring.append(middle)

    // The mouse works too: the overlay passes clicks through except over what it reports as
    // interactive, and the ring is reported while it is open.
    for (const wedge of this.wedges) {
      const index = Number(wedge.dataset.index)
      wedge.addEventListener('mouseenter', () => this.select(index))
      wedge.addEventListener('click', () => {
        this.select(index)
        this.confirm()
      })
    }
    middle.addEventListener('click', () => this.hooks.onClose())

    root.append(ring)
    this.ring = ring
    this.root = root
    this.host.append(root)
    this.renderSelection()
  }

  /** Point with the stick; a stick back at rest keeps whatever was pointed at last. */
  aim(x, y) {
    if (!this.open) return
    const steering = Math.hypot(x, y) >= POINTER_THRESHOLD
    const was = this.stickAiming
    this.stickAiming = steering
    if (steering) this.pointAt(stickDegrees(x, y), POINTER_SMOOTHING_MS)
    const index = itemAt(x, y, this.items.length, this.selected)
    if (index >= 0) this.select(index)
    else if (was && !steering) this.pointAtSelected()
  }

  /**
   * Slide the marker to `degrees` (clockwise from the top), closing the gap with time constant
   * `smoothing` (0: there at once). It appears where it is sent, rather than swinging in from
   * where it last was.
   */
  pointAt(degrees, smoothing = GLIDE_SMOOTHING_MS) {
    if (!this.root) return
    this.pointer.classList.add('cm-aiming')
    this.aimSmoothing = smoothing
    this.aimTarget = degrees
    // Appearing, or told to be there at once (0): no glide.
    if (this.aimDrawn === null || smoothing <= 0) {
      this.aimDrawn = degrees
      this.drawPointer()
      return
    }
    this.animatePointer()
  }

  /** The marker at the chosen item, or hidden with none chosen; the stick steers it otherwise. */
  pointAtSelected() {
    if (this.stickAiming || !this.root) return
    if (this.selected >= 0) this.pointAt(this.selected * this.span)
    else {
      this.pointer.classList.remove('cm-aiming')
      this.aimTarget = null
      this.aimDrawn = null
    }
  }

  /** Ease the pointer towards the stick, a frame at a time, until it is there. */
  animatePointer() {
    if (this.aimFrame) return
    // Nowhere to animate (a document without frames): there at once.
    if (typeof requestAnimationFrame !== 'function') {
      this.aimDrawn = this.aimTarget
      this.drawPointer()
      return
    }
    this.aimTime = performance.now()
    const step = (now) => {
      this.aimFrame = 0
      if (!this.root || this.aimTarget === null || this.aimDrawn === null) return
      const elapsed = Math.min(now - this.aimTime, 100)
      this.aimTime = now
      // The short way round, so sweeping past straight down never spins the pointer back.
      const gap = ((this.aimTarget - this.aimDrawn + 540) % 360) - 180
      const settled = Math.abs(gap) < 0.05
      this.aimDrawn = settled
        ? this.aimTarget
        : (this.aimDrawn + gap * (1 - Math.exp(-elapsed / Math.max(this.aimSmoothing, 1))) + 360) % 360
      this.drawPointer()
      if (!settled) this.aimFrame = requestAnimationFrame(step)
    }
    this.aimFrame = requestAnimationFrame(step)
  }

  drawPointer() {
    this.pointer.style.transform = `translate(-50%, -50%) rotate(${this.aimDrawn}deg)`
  }

  /** A D-pad or arrow-key direction. */
  direction(dir) {
    if (!this.open) return
    this.select(itemFor(dir, this.items.length, this.selected))
  }

  select(index) {
    if (index === this.selected || index < 0 || index >= this.items.length) return
    this.selected = index
    this.renderSelection()
  }

  /** Choose the selected item; a disabled one shakes instead. Returns the chosen id, if any. */
  confirm() {
    if (!this.open) return null
    const item = this.items[this.selected]
    if (!item) return null
    if (!item.enabled) {
      const label = this.labels[this.selected]
      label.classList.remove('cm-refuse')
      void label.offsetWidth
      label.classList.add('cm-refuse')
      return null
    }
    this.labels[this.selected].classList.add('cm-chosen')
    this.wedges[this.selected].classList.add('cm-chosen')
    this.hooks.onChoose(item.id)
    return item.id
  }

  renderSelection() {
    this.wedges.forEach((wedge, index) => {
      wedge.classList.toggle('cm-selected', index === this.selected)
      wedge.classList.toggle('cm-disabled', !this.items[index].enabled)
    })
    // The chosen item's name shows in the caption under the ring (controller-variants.css), or why
    // it can't be chosen now; the plain look shows it under its icon.
    this.shortcuts.forEach((chip, index) => chip?.classList.toggle('cm-selected', index === this.selected))
    const said = (item) => (item.enabled ? item.label : (item.unavailable ?? 'Unavailable'))
    this.labels.forEach((label, index) => {
      label.classList.toggle('cm-selected', index === this.selected)
      const item = this.items[index]
      label.querySelector('.cm-label').textContent = index === this.selected ? said(item) : item.label
    })
    const chosen = this.items[this.selected]
    if (chosen) this.caption.textContent = said(chosen)
    const flag = (name, on) => (on ? (this.caption.dataset[name] = '') : delete this.caption.dataset[name])
    flag('shown', Boolean(chosen))
    flag('disabled', Boolean(chosen && !chosen.enabled))
    this.pointAtSelected()
  }

  /** Where the menu takes the mouse, in overlay coordinates: over the ring, or everywhere (`wholeScreen`). */
  bounds() {
    if (!this.open) return null
    if (this.wholeScreen) return { x: 0, y: 0, width: window.innerWidth, height: window.innerHeight }
    const rect = this.ring.getBoundingClientRect()
    return {
      x: rect.left,
      y: rect.top,
      width: rect.width,
      height: rect.height
    }
  }

  /** Animate away; `quick` when an item was chosen, so the action is not kept waiting. */
  close() {
    const root = this.root
    if (!root || root.classList.contains('cm-leaving')) return
    root.classList.add('cm-leaving')
    const done = () => {
      root.remove()
      if (this.root === root) this.root = null
    }
    root.addEventListener('animationend', (event) => event.target === this.ring && done())
    setTimeout(done, 400)
  }

  remove() {
    if (this.aimFrame) cancelAnimationFrame(this.aimFrame)
    this.aimFrame = 0
    this.root?.remove()
    this.root = null
  }
}

export default { RadialMenu, itemAt, itemFor, ICONS }
