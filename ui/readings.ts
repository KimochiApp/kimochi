/**
 * Readings (furigana) in what an engine supplies as paragraphs. Google Lens reads the small kana
 * over a word as a line of the paragraph, before the line it is over: "はいたつ\n配達の達人". The
 * small-text filter (`filterSmallTextAnnotations`) goes by boxes of words and lines and never sees
 * inside a paragraph, so those lines are taken out here, before anything is made of the text.
 */
import { getBoundingBox, isReadingOf, type Boxed } from './annotations.js'
import type { OcrGroup } from './ocr-result.js'

/** Readings are about half the size of their text; a name set over what is said is larger than this. */
const LARGEST = 0.6

/** The lines of a group, or none when it does not say where each is. */
function linesOf(group: OcrGroup): Boxed[] {
  const texts = group.text.split('\n')
  const polygons = group.linePolygons ?? []
  if (texts.length !== polygons.length) return []
  return texts.map((description, index) => {
    const annotation = {
      description,
      isVertical: group.orientation === 'vertical',
      boundingPoly: { vertices: polygons[index].map(([x, y]) => ({ x, y })) }
    }
    return { annotation, box: getBoundingBox(annotation) }
  })
}

/** The paragraphs without their lines of readings, and without those that were only readings. */
export function withoutReadings(groups: readonly OcrGroup[]): OcrGroup[] {
  const lines = groups.map(linesOf)
  const all = lines.flat()
  return groups.flatMap((group, index) => {
    const kept = lines[index].map((line) => !all.some((other) => isReadingOf(line, other, LARGEST)))
    if (kept.every(Boolean)) return [group]
    const boxes = lines[index].filter((_, i) => kept[i]).map(({ box }) => box)
    if (!boxes.length) return []
    const keep = <T>(list: T[]): T[] => list.filter((_, i) => kept[i])
    return [
      {
        ...group,
        text: keep(group.text.split('\n')).join('\n'),
        bbox: [
          Math.min(...boxes.map((box) => box.minX)),
          Math.min(...boxes.map((box) => box.minY)),
          Math.max(...boxes.map((box) => box.maxX)),
          Math.max(...boxes.map((box) => box.maxY))
        ],
        linePolygons: keep(group.linePolygons!),
        ...(group.lineSegments?.length === kept.length ? { lineSegments: keep(group.lineSegments) } : {}),
        ...(group.lines?.length === kept.length ? { lines: keep(group.lines) } : {})
      }
    ]
  })
}
