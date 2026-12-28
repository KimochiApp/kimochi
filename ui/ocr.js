/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain JS runtime glue. */
/**
 * The OCR backends, behind one call.
 *
 * Every engine runs natively (`ocr_frame`) and returns positioned text. A result
 * without positions (`geometry: false`) is still reported rather than hidden:
 * the overlay publishes the text and renders no boxes instead of looking broken.
 */

import { getSetting, ocrFrame } from './native.js'
import { languageOf } from './languages.js'
import { normalizeOcrResult } from './ocr-result.js'
import { withoutReadings } from './readings.js'

/** @typedef {{fullText: string, textAnnotations: unknown[], geometry: boolean}} OcrOutcome */

/**
 * Recognise a captured frame using the configured mode.
 *
 * @returns {Promise<OcrOutcome|null>}
 */
export async function recognize(frame, settings) {
  switch (settings.ocrMode) {
    case 'googlelens':
    case 'mangaocr':
    case 'ppocr':
    case 'screenai':
    case 'vocr':
    case 'oneocr':
    case 'livetext':
    case 'meikiocr':
    default: {
      const result = await ocrFrame(
        frame,
        settings.ocrMode === 'local'
          ? 'meikiocr'
          : ['googlelens', 'meikiocr', 'mangaocr', 'ppocr', 'screenai', 'vocr', 'oneocr', 'livetext'].includes(
                settings.ocrMode
              )
            ? settings.ocrMode
            : 'cloud'
      )
      const ocr = result?.ocr
      if (!ocr) return null
      const language = settings.language ?? getSetting('language')
      const readings = languageOf(language).ruby && (getSetting('textOverlayGrouping')?.filterSmallText ?? true)
      return {
        // The language being read (the setting, unless the caller says) decides whether text may
        // be vertical and how words join, and with the small-text filter whether readings are left out.
        ...normalizeOcrResult(
          readings && Array.isArray(ocr.groups) ? { ...ocr, groups: withoutReadings(ocr.groups) } : ocr,
          settings.ocrMode === 'local' ? 'meikiocr' : settings.ocrMode,
          language
        ),
        // Preserve frame identity for the caller's freshness and publication guards.
        nativeScanId: result.id ?? null
      }
    }
  }
}
