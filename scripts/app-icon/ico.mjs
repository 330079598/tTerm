// Packs Windows .ico files with PNG-encoded frames, which Windows has
// accepted since Vista. Each frame is a PNG buffer and the size it represents.

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
const ICONDIR_SIZE = 6
const ICONDIRENTRY_SIZE = 16

/**
 * Builds an .ico file from `{ size, png }` entries, where `size` is the frame's
 * width and height in pixels and `png` is its PNG-encoded image. A size of
 * 256 is stored as 0 in the directory entry, as the format requires.
 */
export function packIco(entries) {
  if (!Array.isArray(entries)) throw new Error("packIco expects an array of entries.")
  const header = Buffer.alloc(ICONDIR_SIZE)
  header.writeUInt16LE(0, 0)
  header.writeUInt16LE(1, 2)
  header.writeUInt16LE(entries.length, 4)

  const directory = Buffer.alloc(entries.length * ICONDIRENTRY_SIZE)
  let imageOffset = ICONDIR_SIZE + directory.length
  entries.forEach((entry, index) => {
    const { size, png } = entry
    if (!Number.isInteger(size) || size < 1 || size > 256) {
      throw new Error(`ICO frame ${index} has invalid size ${size}; expected 1..256.`)
    }
    if (
      !Buffer.isBuffer(png) ||
      png.length < PNG_SIGNATURE.length ||
      !png.subarray(0, PNG_SIGNATURE.length).equals(PNG_SIGNATURE)
    ) {
      throw new Error(`ICO frame ${index} is not a PNG image.`)
    }
    const at = index * ICONDIRENTRY_SIZE
    directory.writeUInt8(size === 256 ? 0 : size, at)
    directory.writeUInt8(size === 256 ? 0 : size, at + 1)
    directory.writeUInt8(0, at + 2)
    directory.writeUInt8(0, at + 3)
    directory.writeUInt16LE(1, at + 4)
    directory.writeUInt16LE(32, at + 6)
    directory.writeUInt32LE(png.length, at + 8)
    directory.writeUInt32LE(imageOffset, at + 12)
    imageOffset += png.length
  })

  return Buffer.concat([header, directory, ...entries.map((entry) => entry.png)])
}
