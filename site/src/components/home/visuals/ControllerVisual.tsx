import { AppWindow, BookOpenText, History, ScanText, SlidersHorizontal, Zap, type LucideIcon } from 'lucide-react'
import { VisualFrame } from './parts'

/** The controller menu's items, clockwise from the top (ui/radial-items.js). */
const ITEMS: { label: string; Icon: LucideIcon }[] = [
  { label: 'Scan', Icon: ScanText },
  { label: 'Read along', Icon: BookOpenText },
  { label: 'Auto OCR', Icon: Zap },
  { label: 'Recent text', Icon: History },
  { label: 'Kimochi', Icon: AppWindow },
  { label: 'Settings', Icon: SlidersHorizontal }
]

/** The menu's geometry in a 100 × 100 box (the Halo segmented donut in ui/radial-menu.js). */
const C = 50
const HUB = 10
const INNER = 12
const ORBIT = 26
const OUTER = 39
const LIFT = 2

function polar(deg: number, r: number): [number, number] {
  const rad = ((deg - 90) * Math.PI) / 180
  return [C + r * Math.cos(rad), C + r * Math.sin(rad)]
}

function sectorPath(from: number, to: number, outer: number, inner: number): string {
  const [ax, ay] = polar(from, outer)
  const [bx, by] = polar(to, outer)
  const [cx, cy] = polar(to, inner)
  const [dx, dy] = polar(from, inner)
  const large = to - from > 180 ? 1 : 0
  return `M${ax} ${ay}A${outer} ${outer} 0 ${large} 1 ${bx} ${by}L${cx} ${cy}A${inner} ${inner} 0 ${large} 0 ${dx} ${dy}Z`
}

/**
 * Gaming Mode: a handheld drawn in thin outlines, a game on its screen, and Kimochi's controller
 * menu (the Halo ring: an empty hub showing the game through, a track marker, a frosted donut of
 * segments with big icons, and the chosen action's caption pill beneath) open over it with Scan
 * chosen. The device and screen share one coordinate box so the screen sits in the bezel.
 */
export function ControllerVisual() {
  const span = 360 / ITEMS.length
  return (
    <VisualFrame>
      <div className="relative aspect-[400/168] w-full max-w-[30rem]">
        <svg viewBox="0 0 400 168" className="absolute inset-0 size-full" fill="none" strokeWidth={1.25}>
          {/* Body, then the screen's bezel. */}
          <rect x="1.5" y="1.5" width="397" height="165" rx="44" className="fill-raised stroke-line-strong" />
          <rect x="98" y="16" width="204" height="136" rx="8" className="fill-bar stroke-hairline" />
          {/* Left: stick, D-pad, trackpad. */}
          <circle cx="62" cy="44" r="17" className="stroke-line-strong" />
          <circle cx="62" cy="44" r="11" className="fill-bar stroke-hairline" />
          <path
            d="M33 72h8v-8h8v8h8v8h-8v8h-8v-8h-8z"
            transform="translate(-6 0)"
            className="fill-bar stroke-line-strong"
            strokeLinejoin="round"
          />
          <rect x="44" y="104" width="36" height="36" rx="7" className="stroke-hairline" />
          {/* Right: face buttons, stick, trackpad. */}
          {[
            [358, 62],
            [370, 74],
            [358, 86],
            [346, 74]
          ].map(([x, y]) => (
            <circle key={`${x}-${y}`} cx={x} cy={y} r="5.5" className="fill-bar stroke-line-strong" />
          ))}
          <circle cx="324" cy="44" r="13" className="stroke-line-strong" />
          <circle cx="324" cy="44" r="8" className="fill-bar stroke-hairline" />
          <rect x="320" y="104" width="36" height="36" rx="7" className="stroke-hairline" />
        </svg>

        {/* The screen: a game, with the controller menu over it. */}
        <div className="overlay-scene absolute top-[11.3%] left-[25.9%] h-[77.4%] w-[48.2%] overflow-hidden rounded-[3px]">
          <div className="absolute inset-x-0 bottom-[30%] h-[45%] opacity-50">
            <div className="absolute bottom-0 left-[14%] h-full w-[16%] rounded-t-full bg-[var(--scene-shape)]" />
            <div className="absolute bottom-0 left-[70%] h-[85%] w-[17%] rounded-t-full bg-[var(--scene-shape)]" />
          </div>
          <div className="absolute inset-x-[5%] bottom-[6%] flex h-[22%] items-center rounded-[3px] bg-[var(--scene-box)] px-[4%] ring-1 ring-[var(--scene-box-ring)]">
            <p lang="ja" className="truncate text-[9px] text-[var(--scene-ink)] sm:text-[11px]">
              「容赦なく進めるぞ」
            </p>
          </div>

          <svg viewBox="0 0 100 104" className="absolute top-[1%] left-1/2 h-[78%] -translate-x-1/2">
            {/* Frosted donut ring with an empty hub so the game shows through. */}
            <path
              d={`M${C} ${C - OUTER}A${OUTER} ${OUTER} 0 1 1 ${C} ${C + OUTER}A${OUTER} ${OUTER} 0 1 1 ${C} ${C - OUTER}ZM${C} ${C - INNER}A${INNER} ${INNER} 0 1 0 ${C} ${C + INNER}A${INNER} ${INNER} 0 1 0 ${C} ${C - INNER}Z`}
              fill="var(--scene-box)"
              fillRule="evenodd"
              opacity={0.78}
            />
            <circle
              cx={C}
              cy={C}
              r={(HUB + INNER) / 2}
              fill="none"
              stroke="var(--scene-box)"
              strokeWidth={INNER - HUB}
              opacity={0.7}
            />
            <circle
              cx={C}
              cy={C}
              r={OUTER}
              fill="none"
              className="stroke-accent"
              strokeOpacity={0.55}
              strokeWidth={0.8}
            />
            <circle
              cx={C}
              cy={C}
              r={INNER}
              fill="none"
              className="stroke-accent"
              strokeOpacity={0.55}
              strokeWidth={0.8}
            />

            {/* Spokes between segments. */}
            {ITEMS.map(({ label }, i) => {
              const [x1, y1] = polar(i * span - span / 2, INNER)
              const [x2, y2] = polar(i * span - span / 2, OUTER)
              return (
                <line
                  key={`spoke-${label}`}
                  x1={x1}
                  y1={y1}
                  x2={x2}
                  y2={y2}
                  className="stroke-accent"
                  strokeOpacity={0.4}
                  strokeWidth={0.6}
                />
              )
            })}

            {/* Chosen segment (Scan) standing proud past the rim, lit in the accent. */}
            <path
              d={sectorPath(-span / 2, span / 2, OUTER + LIFT, INNER)}
              className="fill-accent stroke-accent-contrast/70"
              fillOpacity={0.8}
              strokeWidth={0.9}
              strokeLinejoin="round"
            />
            {/* Track marker pointing into Scan. */}
            <path d={sectorPath(-span / 2, span / 2, INNER, HUB)} className="fill-accent-ink" />
            <path
              d={`M${C - 2.2} ${C - INNER + 0.3}L${C} ${C - INNER - 2.6}L${C + 2.2} ${C - INNER + 0.3}Z`}
              className="fill-accent-ink"
            />

            {/* Icons in each segment. */}
            {ITEMS.map(({ label, Icon }, i) => {
              const chosen = i === 0
              const [x, y] = polar(i * span, chosen ? ORBIT + 1.4 : ORBIT)
              const size = chosen ? 9.5 : 8.5
              return (
                <Icon
                  key={label}
                  x={x - size / 2}
                  y={y - size / 2}
                  width={size}
                  height={size}
                  strokeWidth={chosen ? 2.1 : 1.8}
                  className={chosen ? 'text-accent-contrast' : 'text-[var(--scene-ink)]'}
                  opacity={chosen ? 1 : 0.72}
                  aria-hidden
                />
              )
            })}

            {/* Caption pill beneath the ring naming the chosen action. */}
            <rect
              x={C - 13}
              y={C + OUTER + 3}
              width={26}
              height={10.5}
              rx={5.25}
              fill="var(--scene-box)"
              className="stroke-accent"
              strokeOpacity={0.65}
              strokeWidth={0.75}
            />
            <text
              x={C}
              y={C + OUTER + 8.3}
              textAnchor="middle"
              dominantBaseline="central"
              fill="var(--scene-ink)"
              className="text-[5.5px] font-semibold"
            >
              Scan
            </text>
          </svg>
        </div>
      </div>
    </VisualFrame>
  )
}
