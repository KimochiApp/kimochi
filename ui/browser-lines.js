import { groupTextAnnotations, visibleAnnotations } from './annotations.js'
import { boxBreaks, lookaheadTexts, lookbehindTexts, readingSuccessors } from './render.js'
import { brokenWordStart } from './script-text.js'

/** The extension draws each line in picture coordinates, with adjacent text for its dictionary scanner. */
export function browserLines(result, grouping, info, language) {
  if (result.geometry === false) return []
  const width = info?.width || 1
  const height = info?.height || 1
  const round = (value) => Math.round(value * 10000) / 10000
  const visible = visibleAnnotations(result.textAnnotations ?? [], grouping)
  const groupOf = new Map()
  if (grouping?.enabled) {
    groupTextAnnotations(visible, grouping.proximityThreshold).forEach((group, index) => {
      for (const annotation of group.annotations) groupOf.set(annotation, index)
    })
  }
  const lines = []
  const boxes = []
  visible.forEach((annotation, index) => {
    const vertical = annotation.isVertical === true || annotation.orientation === 'vertical'
    const group = groupOf.get(annotation) ?? `a${index}`
    const groupId = annotation.groupId || `a${index}`
    const { bubble, granularity, inkMargin, surface, lineTexts, linePolygons } = annotation
    const append = (text, polygon) => {
      if (!text?.trim()) return
      const xs = polygon.map(([x]) => x)
      const ys = polygon.map(([, y]) => y)
      const x = Math.min(...xs)
      const y = Math.min(...ys)
      boxes.push({
        text,
        x,
        y,
        width: Math.max(...xs) - x,
        height: Math.max(...ys) - y,
        isVertical: vertical,
        groupId,
        granularity,
        bubble,
        inkMargin
      })
      const points = polygon.map(([px, py]) => [round(px / width), round(py / height)])
      lines.push({ text, points, vertical, group, surface })
    }
    if (linePolygons?.length && lineTexts?.length === linePolygons.length) {
      linePolygons.forEach((polygon, line) => append(lineTexts[line], polygon))
    } else {
      append(
        annotation.description,
        annotation.boundingPoly.vertices.map(({ x = 0, y = 0 }) => [x, y])
      )
    }
  })
  const next = readingSuccessors(boxes)
  const breaks = boxBreaks(boxes, next, language)
  const before = lookbehindTexts(boxes, next, language, breaks)
  const after = lookaheadTexts(boxes, next, undefined, language, breaks)
  return lines.map((line, i) => ({
    ...line,
    ...(before[i] && { before: before[i] }),
    ...(after[i] && { after: after[i] }),
    ...(breaks[i] === 'drop' && { scanText: brokenWordStart(line.text, 'drop') })
  }))
}
