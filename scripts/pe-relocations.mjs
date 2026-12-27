// Finds base relocations a linker should not have written into a Windows program or DLL.
//
// A base relocation marks an address inside the image, which Windows and Wine move along when they
// load the image away from its preferred address. GNU ld before 2.44 also marks thread-local
// offsets, which are not addresses: moved, they point nowhere, and the first thread-local access
// crashes. Rust 1.101 and later use native thread-locals on the MinGW targets, so with such an ld
// the voice hook DLL crashed every game it was loaded into (#529).

/// The relocations in the code of the PE image `bytes` whose field does not hold an address inside
/// the image, as `{ rva, value }`. Empty for a sound image. Code only: LLD leaves relocated zeros in
/// the unwind data of functions it dropped, which nothing reads.
export function misplacedRelocations(bytes) {
  const pe = bytes.length >= 64 ? bytes.readUInt32LE(0x3c) : 0
  if (bytes.toString('latin1', 0, 2) !== 'MZ' || bytes.toString('latin1', pe, pe + 4) !== 'PE\0\0')
    throw new Error('not a Windows program or DLL')
  const optional = pe + 24
  const wide = bytes.readUInt16LE(optional) === 0x20b
  const base = wide ? bytes.readBigUInt64LE(optional + 24) : BigInt(bytes.readUInt32LE(optional + 28))
  const end = base + BigInt(bytes.readUInt32LE(optional + 56))
  const sections = Array.from({ length: bytes.readUInt16LE(pe + 6) }, (_, i) => {
    const at = optional + bytes.readUInt16LE(pe + 20) + 40 * i
    return {
      rva: bytes.readUInt32LE(at + 12),
      size: bytes.readUInt32LE(at + 16),
      file: bytes.readUInt32LE(at + 20),
      code: (bytes.readUInt32LE(at + 36) & 0x20000000) !== 0
    }
  })
  const sectionAt = (rva) => {
    const section = sections.find((s) => rva >= s.rva && rva < s.rva + s.size)
    if (!section) throw new Error(`no data at ${rva.toString(16)}`)
    return section
  }
  const directory = optional + (wide ? 112 : 96) + 8 * 5
  const size = bytes.readUInt32LE(directory + 4)
  const misplaced = []
  if (!size) return misplaced
  const table = bytes.readUInt32LE(directory)
  let block = table - sectionAt(table).rva + sectionAt(table).file
  const last = block + size
  while (block + 8 <= last) {
    const page = bytes.readUInt32LE(block)
    const length = bytes.readUInt32LE(block + 4)
    if (length < 8) break
    for (let entry = block + 8; entry < block + length; entry += 2) {
      const word = bytes.readUInt16LE(entry)
      const type = word >> 12
      // 0 only pads a block; 3 is a 32-bit address and 10 a 64-bit one, all that x86 and x64 use.
      if (type === 0) continue
      const rva = page + (word & 0xfff)
      const section = sectionAt(rva)
      if (!section.code) continue
      const at = rva - section.rva + section.file
      const value = type === 10 ? bytes.readBigUInt64LE(at) : BigInt(bytes.readUInt32LE(at))
      if (value < base || value >= end) misplaced.push({ rva, value })
    }
    block += length
  }
  return misplaced
}
