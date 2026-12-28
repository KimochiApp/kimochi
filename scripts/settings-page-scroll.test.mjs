import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'

const css = await readFile(new URL('../frontend/kit/components.css', import.meta.url), 'utf8')

test('a settings page contains its absolutely positioned content (#526)', () => {
  // The radial menu's `.sr-only` list escaped to the window's content box with reduced motion on,
  // and gave the window a second scroll past the end of the page.
  const rule = css.match(/^\.k-settings-page \{([^}]*)\}/m)?.[1]
  assert.ok(rule, '.k-settings-page has no rule')
  assert.match(rule, /^\s*position: relative;/m)
})
