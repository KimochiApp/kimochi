/**
 * What's new: each release's feature tour, as the app's What's new dialog
 * (frontend/main/WhatsNewDialog.tsx) and the docs' /whats-new/ pages show it. CHANGELOG.md stays
 * the full text record (the Changelog dialog, GitHub Releases); this is the picture book on top.
 *
 * One release is one folder, `site-docs/public/whats-new/<slug>/`: a `whats-new.md` and the
 * pictures and videos it names. `<slug>` is the version (`1.4.0`) or `next` for the release being
 * written; `npm run release` renames `next` to the version. The folder is deployed with the docs, so
 * the app embeds only the text (this file's parser runs on the bundled markdown) and loads the media
 * from https://docs.kimochiapp.com/whats-new/<slug>/ when the dialog opens.
 *
 * The file:
 *
 *   ---
 *   title: Kimochi 1.4
 *   summary: One line under the title.
 *   ---
 *
 *   ## A slide's title
 *   tag: Text Hooker
 *   image: hook-select.webp
 *   video: hook-select.webm, hook-select.mp4
 *   alt: What the picture shows, for screen readers.
 *   platforms: windows, macos, linux
 *   link: https://docs.kimochiapp.com/reading/text-hooker/
 *   headline: A big line in the banner, for a slide with no picture (the closing thank-you).
 *
 *   The slide's text, in markdown.
 *
 * Each `## ` heading starts a slide. The `key: value` lines straight under it (until the first
 * blank line) are its fields; the rest is its body. `image` is the picture (also the video's poster
 * and the docs' still); `video` (one file or several, best first) plays over it, muted and looping, once it can. `kind: more` marks the
 * closing "Also in this release" slide, whose body is usually a list. Pure: no DOM, no IPC (unit-tested
 * in scripts/whats-new.test.mjs).
 */

export type Platform = 'windows' | 'macos' | 'linux'

export interface WhatsNewSlide {
  /** Stable id from the title (for keys and anchors). */
  id: string
  title: string
  /** The small label above the title ("Text Hooker"), or null. */
  tag: string | null
  /** `feature` (default) or `more` (the closing list of smaller changes). */
  kind: 'feature' | 'more'
  /** File names inside the release's folder, or absolute URLs. */
  image: string | null
  /** The video's sources, best first (`video: a.webm, a.mp4`): WebKitGTK plays WebM, older macOS MP4. */
  video: string[]
  alt: string
  platforms: Platform[]
  link: string | null
  /** A slide without a picture shows this in its banner instead (inline markdown), or null. */
  headline: string | null
  /** Markdown. */
  body: string
}

export interface WhatsNewRelease {
  /** The folder: a version (`1.4.0`) or `next`. */
  slug: string
  title: string
  summary: string
  slides: WhatsNewSlide[]
}

/** The folder of the release being written, before `npm run release` names it. */
export const NEXT = 'next'

/** Where the deployed docs serve each release's folder. */
export const WHATS_NEW_ORIGIN = 'https://docs.kimochiapp.com/whats-new/'

const PLATFORMS: readonly Platform[] = ['windows', 'macos', 'linux']
const PLATFORM_ALIASES: Record<string, Platform> = {
  windows: 'windows',
  win: 'windows',
  macos: 'macos',
  mac: 'macos',
  linux: 'linux'
}

export const PLATFORM_LABELS: Record<Platform, string> = { windows: 'Windows', macos: 'Mac', linux: 'Linux' }

const FIELD = /^([a-z][a-z-]*):\s*(.*)$/i

const slugify = (text: string): string =>
  text
    .toLowerCase()
    .replace(/[*_`[\]()]/g, '')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '') || 'slide'

/** `---` key: value `---` at the very top, if any, and the text after it. */
function frontMatter(text: string): { fields: Record<string, string>; rest: string } {
  const fields: Record<string, string> = {}
  const match = /^---\n([\s\S]*?)\n---\n?/.exec(text)
  if (!match) return { fields, rest: text }
  for (const line of match[1].split('\n')) {
    const field = FIELD.exec(line.trim())
    if (field) fields[field[1].toLowerCase()] = field[2].trim()
  }
  return { fields, rest: text.slice(match[0].length) }
}

function platforms(value: string | undefined): Platform[] {
  if (!value) return []
  const found = value
    .split(/[\s,]+/)
    .map((word) => PLATFORM_ALIASES[word.toLowerCase()])
    .filter((p): p is Platform => !!p)
  return PLATFORMS.filter((p) => found.includes(p))
}

/** One release's `whats-new.md`. A file with no `## ` slides has none (the release has no tour). */
export function parseWhatsNew(text: string | null | undefined, slug: string): WhatsNewRelease {
  const source = typeof text === 'string' ? text.replace(/\r\n?/g, '\n') : ''
  const { fields, rest } = frontMatter(source)
  const slides: WhatsNewSlide[] = []
  const ids = new Set<string>()
  let open: { title: string; lines: string[] } | null = null
  const close = (): void => {
    if (!open) return
    // Fields only straight under the heading: a body that starts after a blank line may say "Note: …".
    const lines = [...open.lines]
    const own: Record<string, string> = {}
    while (lines.length && FIELD.test(lines[0].trim()) && !/^https?:/i.test(lines[0].trim())) {
      const field = FIELD.exec(lines.shift()!.trim())!
      own[field[1].toLowerCase()] = field[2].trim()
    }
    let id = slugify(open.title)
    for (let n = 2; ids.has(id); n++) id = `${slugify(open.title)}-${n}`
    ids.add(id)
    slides.push({
      id,
      title: open.title,
      tag: own.tag || null,
      kind: own.kind?.toLowerCase() === 'more' ? 'more' : 'feature',
      image: own.image || null,
      video: (own.video ?? '')
        .split(',')
        .map((v) => v.trim())
        .filter(Boolean),
      alt: own.alt || '',
      platforms: platforms(own.platforms),
      link: own.link || null,
      headline: own.headline || null,
      body: lines.join('\n').trim()
    })
  }
  for (const line of rest.split('\n')) {
    const heading = /^##\s+(.+?)\s*#*\s*$/.exec(line)
    if (heading && !line.startsWith('###')) {
      close()
      open = { title: heading[1], lines: [] }
    } else if (open) open.lines.push(line)
  }
  close()
  return { slug, title: fields.title ?? '', summary: fields.summary ?? '', slides }
}

/** A media file's URL: as written when absolute, else inside the release's folder under `base`. */
export function mediaUrl(file: string, slug: string, base: string = WHATS_NEW_ORIGIN): string {
  if (/^(https?:|data:|blob:|\/)/i.test(file)) return file
  return `${base.replace(/\/?$/, '/')}${encodeURIComponent(slug)}/${file.split('/').map(encodeURIComponent).join('/')}`
}

/**
 * A still comes in three widths, so the browser scales a picture down from one near the size it
 * shows instead of 1920 pixels (which reads as jagged at a dialog's width): `hook.webp` is 1920
 * wide, `hook-1440.webp` and `hook-960.webp` beside it (scripts/whats-new-media.mjs writes all three).
 */
export const IMAGE_WIDTHS = [960, 1440, 1920] as const
const FULL_WIDTH = 1920

/**
 * The file name of a still or a video at one of IMAGE_WIDTHS: `hook.webp` at 960 → `hook-960.webp`,
 * `hook.webm` → `hook-960.webm`. Videos come in the same three widths, for the same reason.
 */
export function imageVariant(file: string, width: number): string {
  if (width === FULL_WIDTH || !/\.(webp|webm|mp4)$/i.test(file) || /^(https?:|data:|blob:|\/)/i.test(file)) return file
  return file.replace(/\.(webp|webm|mp4)$/i, `-${width}.$1`)
}

/** The narrowest of IMAGE_WIDTHS that still covers `pixels` (device pixels), else the widest. */
export function widthFor(pixels: number): number {
  return IMAGE_WIDTHS.find((w) => w >= pixels) ?? FULL_WIDTH
}

/**
 * Where a still-only slide's notes are: `hook.webp` → `hook.json` (scripts/whats-new-media.mjs). The
 * notes are drawn over the picture by whoever shows it, so their text keeps one size however small
 * the picture is; the leaders stretch to reach the spots they name.
 */
export interface WhatsNewNote {
  text: string
  side: 'left' | 'right' | 'top' | 'bottom'
  /** The dot, on the thing the note names. */
  ax: number
  ay: number
  /** Where the leader meets the label. */
  lx: number
  ly: number
  /** A video's note shows from `from` to `to` seconds into it; a still's always. */
  from?: number
  to?: number
}
export interface WhatsNewLayout {
  /** The picture's size in the units below (its 16:9 canvas). */
  canvas: [number, number]
  /** What matters in the picture: a small banner zooms in on it. */
  focus: { x: number; y: number; width: number; height: number }
  notes: WhatsNewNote[]
  /** A video's: the moment its poster (the still) was taken, so the still shows that moment's notes. */
  poster?: number
}
export function layoutFile(image: string): string | null {
  if (/^(https?:|data:|blob:|\/)/i.test(image) || !/\.webp$/i.test(image)) return null
  return image.replace(/\.webp$/i, '.json')
}

/** A still's `srcset`, every width; empty for a picture given by URL (it has no variants). */
export function imageSrcSet(file: string, slug: string, base: string = WHATS_NEW_ORIGIN): string {
  if (imageVariant(file, IMAGE_WIDTHS[0]) === file) return ''
  return IMAGE_WIDTHS.map((w) => `${mediaUrl(imageVariant(file, w), slug, base)} ${w}w`).join(', ')
}

/** Where the full list of a release's changes lives on GitHub (the releases page for `next`). */
export const RELEASES_URL = 'https://github.com/hamstu/kimochi/releases'
export function changelogUrl(slug: string): string {
  return slug === NEXT ? RELEASES_URL : `${RELEASES_URL}/tag/v${slug}`
}

/** `1.4.0` → [1, 4, 0]; `next` sorts above every version. */
function versionKey(slug: string): number[] {
  if (slug === NEXT) return [Infinity]
  return slug.split(/[.-]/).map((part) => (/^\d+$/.test(part) ? Number(part) : 0))
}

/** Newest first: `next`, then versions high to low. */
export function sortReleases<T extends { slug: string }>(releases: readonly T[]): T[] {
  return [...releases].sort((a, b) => {
    const ka = versionKey(a.slug)
    const kb = versionKey(b.slug)
    for (let i = 0; i < Math.max(ka.length, kb.length); i++) {
      const d = (kb[i] ?? 0) - (ka[i] ?? 0)
      if (d !== 0 && !Number.isNaN(d)) return d
    }
    return 0
  })
}

/** `1.5.1` → [1, 5, 1], or null for non-semver slugs like `next`. */
function semver(version: string): [number, number, number] | null {
  const match = /^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:[-+].*)?$/.exec(version.trim())
  return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null
}

/** Whether `releases` has a What's new tour written specifically for `currentVersion`. */
export function hasOwnTour(releases: readonly WhatsNewRelease[], currentVersion: string): boolean {
  return releases.some((r) => r.slug === currentVersion && r.slides.length > 0)
}

/**
 * The tour for the running version:
 * 1. Its own folder (`1.5.0`), if it has slides.
 * 2. An explicit empty folder for this version means no tour (show the Changelog instead).
 * 3. `next` while unreleased (a development build ahead of the last release).
 * 4. For a patch release (`1.5.1` with no folder of its own), the newest tour in the same
 *    `major.minor` line at or before `currentVersion` (`1.5.0`), so anyone updating directly from
 *    an older minor release still sees the `1.5` tour.
 * 5. Otherwise null: the app shows the Changelog instead.
 */
export function tourFor(releases: readonly WhatsNewRelease[], currentVersion: string): WhatsNewRelease | null {
  const own = releases.find((r) => r.slug === currentVersion && r.slides.length > 0)
  if (own) return own
  if (releases.some((r) => r.slug === currentVersion)) return null
  const next = releases.find((r) => r.slug === NEXT && r.slides.length > 0)
  if (next) return next
  const current = semver(currentVersion)
  if (current && current[2] > 0) {
    const sameMinor = sortReleases(releases).find((r) => {
      if (r.slides.length === 0) return false
      const v = semver(r.slug)
      return v !== null && v[0] === current[0] && v[1] === current[1] && v[2] <= current[2]
    })
    if (sameMinor) return sameMinor
  }
  return null
}

/** The dialog's heading for a release: its own title, else "Kimochi <version>". */
export function releaseTitle(release: WhatsNewRelease, currentVersion = ''): string {
  if (release.title) return release.title
  if (release.slug === NEXT) return currentVersion ? `Kimochi ${currentVersion}` : 'The next Kimochi'
  return `Kimochi ${release.slug}`
}
