import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdir, readFile, stat } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { load } from './load.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const FOLDER = path.join(root, 'site-docs/public/whats-new')

const { IMAGE_WIDTHS, NEXT, hasOwnTour, imageVariant, mediaUrl, parseWhatsNew, releaseTitle, sortReleases, tourFor } =
  await load('whats-new.ts')

const SAMPLE = `---
title: Kimochi 9.9
summary: The short version.
---

## Hook speaks **Agent** scripts
tag: Text Hooker
image: hook.webp
video: hook.webm, hook.mp4
alt: The Hook select.
platforms: Mac, windows, beos
link: https://docs.kimochiapp.com/reading/text-hooker/

Pick the **script**.

Second paragraph.

## Plain slide

Note: this line is body, not a field.

## Also in this release
kind: more
headline: Thank you for **reading**

- One fix.
- Two fixes.
`

test('parses front matter, fields and bodies', () => {
  const release = parseWhatsNew(SAMPLE, '9.9.0')
  assert.equal(release.slug, '9.9.0')
  assert.equal(release.title, 'Kimochi 9.9')
  assert.equal(release.summary, 'The short version.')
  assert.equal(release.slides.length, 3)
  const [hook, plain, more] = release.slides
  assert.deepEqual(
    { ...hook, body: undefined },
    {
      id: 'hook-speaks-agent-scripts',
      title: 'Hook speaks **Agent** scripts',
      tag: 'Text Hooker',
      kind: 'feature',
      image: 'hook.webp',
      video: ['hook.webm', 'hook.mp4'],
      alt: 'The Hook select.',
      platforms: ['windows', 'macos'],
      link: 'https://docs.kimochiapp.com/reading/text-hooker/',
      headline: null,
      body: undefined
    }
  )
  assert.equal(hook.body, 'Pick the **script**.\n\nSecond paragraph.')
  assert.equal(plain.tag, null)
  assert.equal(plain.body, 'Note: this line is body, not a field.')
  assert.equal(more.kind, 'more')
  assert.equal(more.headline, 'Thank you for **reading**')
  assert.equal(more.body, '- One fix.\n- Two fixes.')
})

test('no file, or no slides, is an empty tour', () => {
  assert.deepEqual(parseWhatsNew(null, NEXT).slides, [])
  assert.deepEqual(parseWhatsNew('Just text', NEXT).slides, [])
})

test('duplicate titles get distinct ids', () => {
  const { slides } = parseWhatsNew('## Fix\n\na\n\n## Fix\n\nb', NEXT)
  assert.deepEqual(
    slides.map((s) => s.id),
    ['fix', 'fix-2']
  )
})

test('media URLs resolve inside the release folder', () => {
  assert.equal(mediaUrl('a b.webp', '1.4.0'), 'https://docs.kimochiapp.com/whats-new/1.4.0/a%20b.webp')
  assert.equal(mediaUrl('x.webp', 'next', '/__whats-new'), '/__whats-new/next/x.webp')
  assert.equal(mediaUrl('https://example.com/x.mp4', '1.4.0'), 'https://example.com/x.mp4')
})

test('releases sort newest first, next on top', () => {
  const sorted = sortReleases([{ slug: '1.4.0' }, { slug: NEXT }, { slug: '1.10.0' }, { slug: '1.9.2' }])
  assert.deepEqual(
    sorted.map((r) => r.slug),
    [NEXT, '1.10.0', '1.9.2', '1.4.0']
  )
})

test('the tour for a version: its own, else next while unreleased, else its minor line on patch releases', () => {
  const one = parseWhatsNew('## A\n\nx', '1.4.0')
  const oneFive = parseWhatsNew('## C\n\nz', '1.5.0')
  const oneFiveTwo = parseWhatsNew('## D\n\nw', '1.5.2')
  const next = parseWhatsNew('## B\n\ny', NEXT)
  assert.equal(tourFor([one, next], '1.4.0')?.slug, '1.4.0')
  assert.equal(tourFor([one, next], '1.4.1')?.slug, NEXT)
  assert.equal(tourFor([one], '1.3.0'), null)
  // A released version whose folder has no slides shows the Changelog, not next's tour.
  assert.equal(tourFor([parseWhatsNew('', '1.5.0'), next], '1.5.0'), null)
  assert.equal(releaseTitle(next, '1.4.1'), 'Kimochi 1.4.1')
  // Patch releases without their own folder inherit the newest tour in the same minor line at or before them.
  assert.equal(tourFor([oneFive, one], '1.5.1')?.slug, '1.5.0')
  assert.equal(tourFor([oneFive, one], '1.5.2')?.slug, '1.5.0')
  assert.equal(tourFor([oneFiveTwo, oneFive], '1.5.1')?.slug, '1.5.0')
  assert.equal(tourFor([oneFiveTwo, oneFive], '1.5.2')?.slug, '1.5.2')
  assert.equal(tourFor([oneFive, one], '1.6.0'), null)
  // hasOwnTour distinguishes an explicit tour for a version from an inherited one.
  assert.equal(hasOwnTour([oneFive], '1.5.0'), true)
  assert.equal(hasOwnTour([oneFive], '1.5.1'), false)
  assert.equal(hasOwnTour([parseWhatsNew('', '1.5.1')], '1.5.1'), false)
})

test('every release folder parses and names only files it has', async () => {
  for (const slug of await readdir(FOLDER)) {
    const dir = path.join(FOLDER, slug)
    if (!(await stat(dir)).isDirectory()) continue
    assert.match(slug, /^(next|\d+\.\d+\.\d+)$/, `${slug}: a version or "next"`)
    const release = parseWhatsNew(await readFile(path.join(dir, 'whats-new.md'), 'utf8'), slug)
    assert.ok(release.slides.length > 0, `${slug}/whats-new.md has slides`)
    for (const slide of release.slides) {
      const stills = slide.image ? IMAGE_WIDTHS.map((w) => imageVariant(slide.image, w)) : []
      const videos = slide.video.flatMap((v) => IMAGE_WIDTHS.map((w) => imageVariant(v, w)))
      for (const file of [...stills, ...videos]) {
        if (!file || /^https?:/.test(file)) continue
        await assert.doesNotReject(stat(path.join(dir, file)), `${slug}/${file} (${slide.title}) exists`)
      }
    }
  }
})

test('a still or video comes at every width, its notes beside it; a URL has neither', async () => {
  const { imageSrcSet, changelogUrl } = await load('whats-new.ts')
  assert.equal(imageVariant('hook.webp', 960), 'hook-960.webp')
  assert.equal(imageVariant('hook.webp', 1920), 'hook.webp')
  assert.equal(
    imageSrcSet('hook.webp', '1.4.0', '/m/'),
    '/m/1.4.0/hook-960.webp 960w, /m/1.4.0/hook-1440.webp 1440w, /m/1.4.0/hook.webp 1920w'
  )
  assert.equal(imageSrcSet('https://x.test/a.webp', '1.4.0'), '')
  assert.equal(imageVariant('hook.webm', 1440), 'hook-1440.webm')
  assert.equal(imageVariant('https://x.test/a.mp4', 960), 'https://x.test/a.mp4')
  const { widthFor, layoutFile } = await load('whats-new.ts')
  assert.equal(widthFor(700), 960)
  assert.equal(widthFor(1300), 1440)
  assert.equal(widthFor(4000), 1920)
  assert.equal(layoutFile('hook.webp'), 'hook.json')
  assert.equal(layoutFile('https://x.test/a.webp'), null)
  assert.equal(changelogUrl('1.4.0'), 'https://github.com/hamstu/kimochi/releases/tag/v1.4.0')
  assert.equal(changelogUrl(NEXT), 'https://github.com/hamstu/kimochi/releases')
})
