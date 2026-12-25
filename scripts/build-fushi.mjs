/* eslint @typescript-eslint/explicit-function-return-type: "off" -- Plain Node script, no TypeScript build. */
// Packages the Fushi browser extension Kimochi pins (extensions/fushi.source.json), from Fushi's own
// tagged source. Fushi (https://github.com/hajisensai/Fushi) publishes its extension only inside its
// apps' installers (270 MB and up), so Kimochi packs the extension's files itself and hosts the zip,
// with the source, on https://downloads.kimochiapp.com/extensions/fushi/<tag>/.
//
//   node scripts/build-fushi.mjs [--work <dir>] [--out <dir>] [--pin] [--upload]
//
// Needs git and Node, nothing else: the extension has no build step. `--pin` writes the zip's URL,
// sha256 and size into extensions/fushi.source.json; `--upload` puts the zip and the source archive
// in the bucket with Cloudflare's `cf` CLI (signed in, as for `npm run dev-build`). Then
// `node scripts/sync-extension.mjs fushi --replace` records the file hashes from the hosted zip
// (`--from <zip>` before it is uploaded).
//
// Every file is Fushi's own, byte for byte: tools/browser-extension/ at the tag, without the tests,
// maintenance scripts and README that Fushi leaves out of its own bundle too, plus Fushi's LICENSE and
// ADDITIONAL_TERMS.md. Those terms ask a modified version to take another name and icon, so nothing
// here is changed, and host/ext/patches.json must never name this engine
// (scripts/build-fushi.test.mjs checks). Kimochi adapts the extension from its host instead.
import { spawnSync } from 'node:child_process'
import { mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import zlib from 'node:zlib'
import { ACCOUNT_ID, BUCKET, MIRROR } from './download-mirror.mjs'
import { sha256 } from './sync-extension.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const sourceFile = path.join(root, 'extensions', 'fushi.source.json')

/** Where the extension lives in Fushi's repository. */
const EXTENSION = 'tools/browser-extension/'
/** Fushi's licence and its additional terms, which travel with every copy. */
const TERMS = ['LICENSE', 'ADDITIONAL_TERMS.md']

/** The path in the zip of a file of Fushi's repository, or null for one that is not packed. */
export function packedPath(file) {
  if (TERMS.includes(file)) return file
  if (!file.startsWith(EXTENSION)) return null
  const name = file.slice(EXTENSION.length)
  if (name.startsWith('scripts/') || name.endsWith('.test.js') || name === 'README.md') return null
  return name
}

/** The asset's file names for a build: `fushi-<tag>-<commit12>-chrome.zip` and its source. */
export function assetNames(build) {
  const stem = `fushi-${build.tag}-${build.commit.slice(0, 12)}`
  return { zip: `${stem}-chrome.zip`, source: `${stem}-source.tar.gz` }
}

/** Where the files are hosted: the download mirror's bucket, under the tag. */
export const hostedUrl = (build, file) => `${MIRROR}/extensions/fushi/${build.tag}/${file}`

/** A zip of `[{name, data}]`, the same bytes for the same files: sorted, with no real times. */
export function writeZip(files) {
  const sorted = [...files].sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))
  const DOS_DATE = 0x21 // 1980-01-01, the format's first day
  const locals = []
  const central = []
  let offset = 0
  for (const { name, data } of sorted) {
    const encoded = Buffer.from(name, 'utf8')
    const packed = zlib.deflateRawSync(data, { level: 9 })
    // Version 2.0, UTF-8 names, deflate.
    const common = Buffer.alloc(26)
    common.writeUInt16LE(20, 0)
    common.writeUInt16LE(0x800, 2)
    common.writeUInt16LE(8, 4)
    common.writeUInt16LE(0, 6)
    common.writeUInt16LE(DOS_DATE, 8)
    common.writeUInt32LE(zlib.crc32(data) >>> 0, 10)
    common.writeUInt32LE(packed.length, 14)
    common.writeUInt32LE(data.length, 18)
    common.writeUInt16LE(encoded.length, 22)
    const local = Buffer.concat([Buffer.from([0x50, 0x4b, 3, 4]), common, encoded, packed])
    const tail = Buffer.alloc(14)
    tail.writeUInt32LE(offset, 10)
    central.push(Buffer.concat([Buffer.from([0x50, 0x4b, 1, 2, 20, 0]), common, tail, encoded]))
    locals.push(local)
    offset += local.length
  }
  const directory = Buffer.concat(central)
  const end = Buffer.alloc(22)
  end.writeUInt32LE(0x06054b50, 0)
  end.writeUInt16LE(sorted.length, 8)
  end.writeUInt16LE(sorted.length, 10)
  end.writeUInt32LE(directory.length, 12)
  end.writeUInt32LE(offset, 16)
  return Buffer.concat([...locals, directory, end])
}

function run(command, args, options = {}) {
  console.log(`$ ${command} ${args.join(' ')}`)
  const result = spawnSync(command, args, { stdio: 'inherit', ...options })
  if (result.status !== 0) throw Error(`${command} ${args.join(' ')} failed (${result.status ?? result.signal})`)
}

function output(command, args, options = {}) {
  const result = spawnSync(command, args, { maxBuffer: 256 * 1024 * 1024, ...options })
  if (result.status !== 0) throw Error(`${command} ${args.join(' ')} failed: ${result.stderr}`)
  return result.stdout
}

function parseArgs(argv) {
  const options = { work: null, out: path.join(os.tmpdir(), 'kimochi-fushi-out'), pin: false, upload: false }
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--work') options.work = path.resolve(argv[++i])
    else if (argv[i] === '--out') options.out = path.resolve(argv[++i])
    else if (argv[i] === '--pin') options.pin = true
    else if (argv[i] === '--upload') options.upload = true
    else throw Error(`Unknown argument ${argv[i]}`)
  }
  return options
}

async function main() {
  const options = parseArgs(process.argv.slice(2))
  const source = JSON.parse(await readFile(sourceFile, 'utf8'))
  const { build } = source
  // `--work` names an existing checkout to read (never written to); otherwise the tag is fetched.
  const temp = options.work ? null : await mkdtemp(path.join(os.tmpdir(), 'kimochi-fushi-'))
  const cwd = options.work ?? temp
  try {
    if (temp) {
      run('git', ['init', '--quiet'], { cwd })
      run(
        'git',
        ['fetch', '--quiet', '--depth', '1', build.repository, `refs/tags/${build.tag}:refs/tags/${build.tag}`],
        {
          cwd
        }
      )
    }
    const tagged = output('git', ['rev-parse', `refs/tags/${build.tag}^{commit}`], { cwd })
      .toString()
      .trim()
    if (tagged !== build.commit) throw Error(`${build.tag} is ${tagged}, not the pinned ${build.commit}`)

    // Read from the commit, not the work tree, so no local change or line-ending setting gets in.
    const files = []
    const listed = output('git', ['ls-tree', '-r', '-z', '--name-only', build.commit, EXTENSION, ...TERMS], { cwd })
    for (const file of listed.toString('utf8').split('\0').filter(Boolean)) {
      const name = packedPath(file)
      if (name) files.push({ name, data: output('git', ['cat-file', 'blob', `${build.commit}:${file}`], { cwd }) })
    }
    const names = assetNames(build)
    await mkdir(options.out, { recursive: true })
    const bytes = writeZip(files)
    await writeFile(path.join(options.out, names.zip), bytes)
    // The corresponding source (GPL-3.0): the same directory at the tag, tests and scripts included.
    run(
      'git',
      [
        'archive',
        '--format=tar.gz',
        `--prefix=fushi-${build.tag}/`,
        '-o',
        path.join(options.out, names.source),
        build.commit,
        EXTENSION,
        ...TERMS
      ],
      { cwd }
    )

    const asset = { url: hostedUrl(build, names.zip), sha256: sha256(bytes), size: bytes.length }
    console.log(`\n${names.zip}: ${files.length} files, ${asset.size} bytes, sha256 ${asset.sha256}`)
    console.log(`${names.source}: ${(await stat(path.join(options.out, names.source))).size} bytes`)
    if (options.pin) {
      const pinned = { ...source, asset, sourceArchive: hostedUrl(build, names.source) }
      await writeFile(sourceFile, JSON.stringify(pinned, null, 2) + '\n')
      console.log('Pinned in extensions/fushi.source.json.')
    }
    if (options.upload) {
      if (asset.sha256 !== source.asset.sha256) throw Error('The zip is not the pinned one: run with --pin first')
      process.env.CLOUDFLARE_ACCOUNT_ID ||= ACCOUNT_ID
      for (const [file, type] of [
        [names.zip, 'application/zip'],
        [names.source, 'application/gzip']
      ]) {
        const key = new URL(hostedUrl(build, file)).pathname.slice(1)
        const upload = ['--file', path.join(options.out, file), '--content-type', type, '--quiet']
        run('cf', ['r2', 'objects', 'put', key, '--bucket-name', BUCKET, ...upload])
      }
    }
  } finally {
    if (temp) await rm(temp, { recursive: true, force: true })
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  main().catch((error) => {
    console.error(error.message ?? error)
    process.exit(1)
  })
}
