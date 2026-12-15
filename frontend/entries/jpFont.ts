/**
 * Loads the bundled Noto Sans JP variable font only on platforms that do not already ship a
 * system Japanese sans font ahead of it in `--k-font-jp` (macOS always has Hiragino Sans),
 * and defers the 105 KB / 124 `@font-face` stylesheet until after initial paint so it never
 * blocks startup.
 */
let loaded = false

function isMacOS(): boolean {
  const nativeOs = (window as { __KIMOCHI_PLATFORM__?: { os?: string } }).__KIMOCHI_PLATFORM__?.os
  if (nativeOs) return nativeOs === 'macos'
  return /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent)
}

export function ensureJapaneseFont(): void {
  if (loaded || isMacOS()) return
  loaded = true
  const load = (): void => {
    void import('@fontsource-variable/noto-sans-jp/wght.css').catch(() => undefined)
  }
  if (typeof requestAnimationFrame === 'function') {
    requestAnimationFrame(() => setTimeout(load, 0))
  } else {
    setTimeout(load, 0)
  }
}
