import { MiniWindow, VisualFrame } from './parts'

const ENGINES = [
  { name: 'Google Lens', meta: 'Default · online', selected: true },
  { name: 'Screen AI', meta: 'Chrome · on device' },
  { name: 'PaddleOCR', meta: 'On device · GPU' },
  { name: 'Apple Live Text', meta: 'macOS · built in' },
  { name: 'OneOCR', meta: 'Windows · built in' },
  { name: 'MeikiOCR', meta: 'On device · GPU' },
  { name: 'Manga OCR', meta: 'On device · manga' },
  { name: 'VOCR6', meta: 'Fastest · VN dialogue' }
]

/** The OCR engine picker. */
export function EnginesVisual() {
  return (
    <VisualFrame>
      <MiniWindow title="Settings · OCR" className="w-full max-w-[18rem]">
        <ul className="py-1 text-[12px]">
          {ENGINES.map((e) => (
            <li key={e.name} className={`flex h-[1.55rem] items-center gap-2.5 px-3 ${e.selected ? 'bg-press' : ''}`}>
              <span
                className={`grid size-3 shrink-0 place-items-center rounded-full border ${
                  e.selected ? 'border-accent bg-accent' : 'border-line-strong'
                }`}
              >
                {e.selected && <span className="size-1 rounded-full bg-accent-contrast" />}
              </span>
              <span className="font-medium text-ink">{e.name}</span>
              <span className="ml-auto truncate text-[11px] text-ink-3">{e.meta}</span>
            </li>
          ))}
        </ul>
      </MiniWindow>
    </VisualFrame>
  )
}
