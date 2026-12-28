// Keeps the top-left corner of a PNG. Every scanline filter refers only to
// bytes left of or above the one it encodes, so dropping columns on the right
// and rows at the bottom needs no unfiltering: the image data is inflated, cut
// down row by row and deflated again.

import { crc32, deflateSync, inflateSync } from "node:zlib"

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])

// Bytes per pixel for the 8-bit colour types a browser screenshot uses.
const BYTES_PER_PIXEL = { 2: 3, 6: 4 }

function chunk(type, data) {
  const typed = Buffer.concat([Buffer.from(type, "latin1"), data])
  const length = Buffer.alloc(4)
  length.writeUInt32BE(data.length)
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(typed))
  return Buffer.concat([length, typed, crc])
}

function readChunks(png) {
  if (png.length < PNG_SIGNATURE.length || !png.subarray(0, 8).equals(PNG_SIGNATURE)) {
    throw new Error("cropTopLeft expects a PNG image.")
  }
  const chunks = []
  let offset = PNG_SIGNATURE.length
  while (offset + 8 <= png.length) {
    const length = png.readUInt32BE(offset)
    const type = png.toString("latin1", offset + 4, offset + 8)
    chunks.push({ type, data: png.subarray(offset + 8, offset + 8 + length) })
    offset += 12 + length
  }
  return chunks
}

/** The top-left `width` by `height` pixels of `png`, which must be at least that large. */
export function cropTopLeft(png, width, height) {
  const chunks = readChunks(png)
  const header = chunks.find((entry) => entry.type === "IHDR")
  if (!header) throw new Error("The PNG has no IHDR chunk.")
  const fullWidth = header.data.readUInt32BE(0)
  const fullHeight = header.data.readUInt32BE(4)
  const [depth, colourType, , , interlace] = header.data.subarray(8, 13)
  const bytes = BYTES_PER_PIXEL[colourType]
  if (depth !== 8 || !bytes || interlace !== 0) {
    throw new Error(`cropTopLeft handles 8-bit RGB or RGBA without interlacing, not depth ${depth} type ${colourType}.`)
  }
  for (const [kept, full, axis] of [[width, fullWidth, "columns"], [height, fullHeight, "rows"]]) {
    if (!Number.isInteger(kept) || kept < 1 || kept > full) {
      throw new Error(`Cannot keep ${kept} ${axis} of a PNG with ${full}.`)
    }
  }
  const pixels = inflateSync(
    Buffer.concat(chunks.filter((entry) => entry.type === "IDAT").map((entry) => entry.data))
  )
  const fullRow = 1 + fullWidth * bytes
  const row = 1 + width * bytes
  const kept = Buffer.alloc(height * row)
  for (let y = 0; y < height; y += 1) {
    pixels.copy(kept, y * row, y * fullRow, y * fullRow + row)
  }
  const croppedHeader = Buffer.from(header.data)
  croppedHeader.writeUInt32BE(width, 0)
  croppedHeader.writeUInt32BE(height, 4)
  const out = [PNG_SIGNATURE, chunk("IHDR", croppedHeader)]
  for (const entry of chunks) {
    if (entry.type === "IHDR" || entry.type === "IDAT" || entry.type === "IEND") continue
    out.push(chunk(entry.type, entry.data))
  }
  out.push(chunk("IDAT", deflateSync(kept)), chunk("IEND", Buffer.alloc(0)))
  return Buffer.concat(out)
}
