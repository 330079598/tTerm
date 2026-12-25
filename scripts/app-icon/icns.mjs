// Reads and writes .icns files. An .icns file is the magic "icns" and the
// file's length, then one block per image: a four-letter type code, the
// block's length and the image data. Blocks are sorted by their type code so
// icon.icns is identical on every run even when no image changed.

import { readFileSync, writeFileSync } from "node:fs"

const HEADER = 8
const MAGIC = "icns"

/**
 * Builds an .icns file from `{ type, data }` entries, where `type` is the
 * four-character block type code and `data` is the image buffer. Blocks are
 * sorted by type code so identical images always pack to identical bytes.
 */
export function packIcns(entries) {
  if (!Array.isArray(entries)) throw new Error("packIcns expects an array of entries.")
  const sorted = [...entries].sort((a, b) => (a.type < b.type ? -1 : a.type > b.type ? 1 : 0))
  const blocks = sorted.map((entry, index) => {
    const { type, data } = entry
    if (typeof type !== "string" || !/^[\x20-\x7e]{4}$/.test(type)) {
      throw new Error(`ICNS block ${index} has invalid type ${JSON.stringify(type)}.`)
    }
    if (type === "TOC ")
      throw new Error("An ICNS table of contents cannot be packed with sorted blocks.")
    if (!Buffer.isBuffer(data)) throw new Error(`ICNS block ${index} is not a Buffer.`)
    const block = Buffer.alloc(HEADER + data.length)
    block.write(type, 0, 4, "latin1")
    block.writeUInt32BE(block.length, 4)
    data.copy(block, HEADER)
    return block
  })
  const header = Buffer.alloc(HEADER)
  header.write(MAGIC, 0, 4, "latin1")
  header.writeUInt32BE(
    HEADER + blocks.reduce((total, block) => total + block.length, 0),
    4
  )
  return Buffer.concat([header, ...blocks])
}

/**
 * Rewrites the .icns file at `path` with its images sorted by type code.
 */
export function sortIcns(path) {
  const file = readFileSync(path)
  if (file.toString("latin1", 0, 4) !== MAGIC) throw new Error(`${path} is not an .icns file.`)
  const blocks = []
  for (let offset = HEADER; offset < file.length;) {
    const type = file.toString("latin1", offset, offset + 4)
    const length = file.readUInt32BE(offset + 4)
    if (length < HEADER || offset + length > file.length) {
      throw new Error(`${path} has a broken ${type} block at byte ${offset}.`)
    }
    // A table of contents lists the images in file order, and sorting would leave it stale.
    if (type === "TOC ")
      throw new Error(`${path} has a table of contents, which sorting would break.`)
    blocks.push({ type, data: file.subarray(offset, offset + length) })
    offset += length
  }
  blocks.sort((a, b) => (a.type < b.type ? -1 : a.type > b.type ? 1 : 0))
  writeFileSync(
    path,
    Buffer.concat([file.subarray(0, HEADER), ...blocks.map((block) => block.data)])
  )
}
