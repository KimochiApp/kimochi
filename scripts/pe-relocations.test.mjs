import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { misplacedRelocations } from './pe-relocations.mjs'

const CODE = 0x1000
const DATA = 0x2000

/// A PE image with a code and a data section, whose relocated `fields` are `[rva, value]`.
function image(wide, fields) {
  const base = wide ? 0x180000000n : 0x10000000n
  const bytes = Buffer.alloc(0x800)
  bytes.write('MZ', 0, 'latin1')
  bytes.writeUInt32LE(0x40, 0x3c)
  bytes.write('PE\0\0', 0x40, 'latin1')
  bytes.writeUInt16LE(3, 0x46)
  const optionalSize = wide ? 240 : 224
  bytes.writeUInt16LE(optionalSize, 0x54)
  const optional = 0x58
  bytes.writeUInt16LE(wide ? 0x20b : 0x10b, optional)
  if (wide) bytes.writeBigUInt64LE(base, optional + 24)
  else bytes.writeUInt32LE(Number(base), optional + 28)
  bytes.writeUInt32LE(0x4000, optional + 56)
  const directory = optional + (wide ? 112 : 96) + 40
  const sections = [
    [CODE, 0x200, 0x60000020],
    [DATA, 0x400, 0x40000040],
    [0x3000, 0x600, 0x42000040]
  ]
  sections.forEach(([rva, file, flags], i) => {
    const at = optional + optionalSize + 40 * i
    bytes.writeUInt32LE(rva, at + 12)
    bytes.writeUInt32LE(0x200, at + 16)
    bytes.writeUInt32LE(file, at + 20)
    bytes.writeUInt32LE(flags, at + 36)
  })
  let block = 0x600
  for (const [rva, value, type] of fields) {
    const file = rva >= DATA ? rva - DATA + 0x400 : rva - CODE + 0x200
    if (type === 10) bytes.writeBigUInt64LE(base + BigInt(value), file)
    else bytes.writeUInt32LE(value, file)
    bytes.writeUInt32LE(rva & ~0xfff, block)
    bytes.writeUInt32LE(12, block + 4)
    // The second entry pads the block.
    bytes.writeUInt16LE((type << 12) | (rva & 0xfff), block + 8)
    block += 12
  }
  bytes.writeUInt32LE(0x3000, directory)
  bytes.writeUInt32LE(block - 0x600, directory + 4)
  return bytes
}

test('addresses inside the image may be relocated', () => {
  assert.deepEqual(misplacedRelocations(image(true, [[CODE + 8, 0x2010, 10]])), [])
  assert.deepEqual(misplacedRelocations(image(false, [[CODE + 8, 0x10002010, 3]])), [])
  assert.deepEqual(misplacedRelocations(image(true, [])), [])
})

test('a relocated thread-local offset is found, on x64 and x86 (#529)', () => {
  const good = [CODE + 0x20, 0x2010, 10]
  assert.deepEqual(misplacedRelocations(image(true, [good, [CODE + 4, 0x58, 3]])), [{ rva: CODE + 4, value: 0x58n }])
  assert.deepEqual(misplacedRelocations(image(false, [[CODE + 4, 0x3c, 3]])), [{ rva: CODE + 4, value: 0x3cn }])
})

test("LLD's relocated zeros in unwind data are not taken for one", () => {
  assert.deepEqual(misplacedRelocations(image(false, [[DATA + 4, 0, 3]])), [])
})

test('something else than a Windows program is refused', () => {
  assert.throws(() => misplacedRelocations(Buffer.from('ELF')), /not a Windows program/)
})

test("Linux release builds pin the helpers' Rust, and every staged helper is checked", async () => {
  const ci = await readFile(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8')
  assert.match(ci, /KIMOCHI_HOOKD_TOOLCHAIN=\$TOOLCHAIN" >> "\$GITHUB_ENV"/)
  const prepare = await readFile(new URL('./prepare-hookd.mjs', import.meta.url), 'utf8')
  assert.match(prepare, /RUSTUP_TOOLCHAIN: process\.env\.KIMOCHI_HOOKD_TOOLCHAIN/)
  assert.doesNotMatch(prepare, /copyFile\(\s*path\.join\(cargoTargetDir/)
})
