import assert from "node:assert/strict"
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import test from "node:test"
import { packIcns, sortIcns } from "./icns.mjs"
import { packIco } from "./ico.mjs"
import { cropTopLeft } from "./png.mjs"
import { crc32, deflateSync, inflateSync } from "node:zlib"

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])

function fakePng(payload) {
  return Buffer.concat([PNG_SIGNATURE, Buffer.from(payload)])
}

test("the full-size Linux PNGs shared with macOS match the bundled ICNS frames byte for byte", () => {
  const icons = new URL("../../crates/tterm-gpui/resources/icons/", import.meta.url)
  const icns = readFileSync(new URL("icon.icns", icons))
  for (const size of [64, 128, 256, 512]) {
    const png = readFileSync(new URL(`linux/${size}x${size}.png`, icons))
    assert.ok(icns.includes(png), `${size} px differs from the macOS image`)
  }
})

test("the bundled ICO has native taskbar frames at 100% through 200% scaling", () => {
  const ico = readFileSync(new URL("../../crates/tterm-gpui/resources/icons/icon.ico", import.meta.url))
  const sizes = new Set()
  for (let i = 0; i < ico.readUInt16LE(4); i++) {
    const entry = 6 + i * 16
    const size = ico[entry] || 256
    const offset = ico.readUInt32LE(entry + 12)
    assert.equal(ico.readUInt32BE(offset + 16), size, "PNG width matches ICO entry")
    assert.equal(ico.readUInt32BE(offset + 20), size, "PNG height matches ICO entry")
    sizes.add(size)
  }
  for (const base of [16, 24, 32]) {
    for (const scale of [1, 1.25, 1.5, 1.75, 2]) {
      assert.ok(sizes.has(base * scale), `missing ${base * scale} px frame`)
    }
  }
})

test("packIco writes a valid directory and concatenates the PNG frames", () => {
  const small = fakePng("small")
  const large = fakePng("large")
  const ico = packIco([
    { size: 16, png: small },
    { size: 256, png: large },
  ])

  assert.equal(ico.readUInt16LE(0), 0)
  assert.equal(ico.readUInt16LE(2), 1)
  assert.equal(ico.readUInt16LE(4), 2)

  const firstOffset = 6 + 2 * 16
  const secondOffset = firstOffset + small.length
  assert.equal(ico.readUInt8(6), 16)
  assert.equal(ico.readUInt8(7), 16)
  assert.equal(ico.readUInt8(8), 0)
  assert.equal(ico.readUInt8(9), 0)
  assert.equal(ico.readUInt16LE(10), 1)
  assert.equal(ico.readUInt16LE(12), 32)
  assert.equal(ico.readUInt32LE(14), small.length)
  assert.equal(ico.readUInt32LE(18), firstOffset)

  assert.equal(ico.readUInt8(22), 0)
  assert.equal(ico.readUInt8(23), 0)
  assert.equal(ico.readUInt8(24), 0)
  assert.equal(ico.readUInt8(25), 0)
  assert.equal(ico.readUInt16LE(26), 1)
  assert.equal(ico.readUInt16LE(28), 32)
  assert.equal(ico.readUInt32LE(30), large.length)
  assert.equal(ico.readUInt32LE(34), secondOffset)

  assert.deepEqual(ico.subarray(firstOffset, firstOffset + small.length), small)
  assert.deepEqual(ico.subarray(secondOffset, secondOffset + large.length), large)
  assert.equal(ico.length, secondOffset + large.length)
})

test("packIco rejects invalid sizes and non-PNG frames", () => {
  assert.throws(() => packIco([{ size: 0, png: fakePng("x") }]), /invalid size/)
  assert.throws(() => packIco([{ size: 257, png: fakePng("x") }]), /invalid size/)
  assert.throws(() => packIco([{ size: 16, png: Buffer.from("not a png") }]), /not a PNG/)
  assert.throws(() => packIco([{ size: 16, png: Buffer.alloc(0) }]), /not a PNG/)
})

test("packIcns sorts blocks alphabetically by type code and writes the length", () => {
  const icp4 = fakePng("icp4")
  const ic07 = fakePng("ic07")
  const ic09 = fakePng("ic09")
  const icns = packIcns([
    { type: "icp4", data: icp4 },
    { type: "ic09", data: ic09 },
    { type: "ic07", data: ic07 },
  ])

  assert.equal(icns.toString("latin1", 0, 4), "icns")
  assert.equal(icns.readUInt32BE(4), icns.length)

  const expected = [
    ["ic07", ic07],
    ["ic09", ic09],
    ["icp4", icp4],
  ]
  let offset = 8
  for (const [type, data] of expected) {
    assert.equal(icns.toString("latin1", offset, offset + 4), type)
    const length = icns.readUInt32BE(offset + 4)
    assert.equal(length, 8 + data.length)
    assert.deepEqual(icns.subarray(offset + 8, offset + length), data)
    offset += length
  }
  assert.equal(offset, icns.length)
})

test("packIcns is deterministic regardless of entry order", () => {
  const entries = [
    { type: "ic14", data: fakePng("ic14") },
    { type: "icp4", data: fakePng("icp4") },
    { type: "ic07", data: fakePng("ic07") },
  ]
  const forward = packIcns(entries)
  const reversed = packIcns([...entries].reverse())
  assert.deepEqual(forward, reversed)
})

function pngChunk(type, data) {
  const typed = Buffer.concat([Buffer.from(type, "latin1"), data])
  const length = Buffer.alloc(4)
  length.writeUInt32BE(data.length)
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(typed))
  return Buffer.concat([length, typed, crc])
}

// A 2 px wide RGBA image whose row `y` is filled with the byte `y`, each row
// filtered with "sub" so the crop has to keep filter bytes as they are.
function stripedPng(width, height) {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.set([8, 6, 0, 0, 0], 8)
  const rows = []
  for (let y = 0; y < height; y += 1) {
    rows.push(Buffer.from([1]), Buffer.alloc(width * 4, y))
  }
  const idat = deflateSync(Buffer.concat(rows))
  // Two IDAT chunks, as a large screenshot would have.
  const half = Math.floor(idat.length / 2)
  return Buffer.concat([
    PNG_SIGNATURE,
    pngChunk("IHDR", header),
    pngChunk("IDAT", idat.subarray(0, half)),
    pngChunk("IDAT", idat.subarray(half)),
    pngChunk("IEND", Buffer.alloc(0)),
  ])
}

test("cropTopLeft keeps the top-left corner of a PNG with valid chunks", () => {
  const cropped = cropTopLeft(stripedPng(5, 6), 2, 4)
  assert.deepEqual(cropped.subarray(0, 8), PNG_SIGNATURE)
  assert.equal(cropped.readUInt32BE(16), 2)
  assert.equal(cropped.readUInt32BE(20), 4)
  let offset = 8
  const types = []
  let pixels = Buffer.alloc(0)
  while (offset < cropped.length) {
    const length = cropped.readUInt32BE(offset)
    const typed = cropped.subarray(offset + 4, offset + 8 + length)
    assert.equal(cropped.readUInt32BE(offset + 8 + length), crc32(typed))
    const type = typed.toString("latin1", 0, 4)
    types.push(type)
    if (type === "IDAT") pixels = inflateSync(typed.subarray(4))
    offset += 12 + length
  }
  assert.deepEqual(types, ["IHDR", "IDAT", "IEND"])
  const rowBytes = 1 + 2 * 4
  assert.equal(pixels.length, 4 * rowBytes)
  for (let y = 0; y < 4; y += 1) {
    assert.equal(pixels[y * rowBytes], 1)
    assert.equal(pixels[y * rowBytes + 1], y)
  }
})

test("cropTopLeft rejects other images and impossible sizes", () => {
  assert.throws(() => cropTopLeft(Buffer.from("not a png"), 1, 1), /expects a PNG/)
  assert.throws(() => cropTopLeft(stripedPng(2, 3), 2, 4), /Cannot keep 4 rows/)
  assert.throws(() => cropTopLeft(stripedPng(2, 3), 3, 1), /Cannot keep 3 columns/)
  assert.throws(() => cropTopLeft(stripedPng(2, 3), 2, 0), /Cannot keep 0 rows/)
})

test("sortIcns keeps a packed .icns file byte-identical", () => {
  const packed = packIcns([
    { type: "ic09", data: fakePng("ic09") },
    { type: "icp4", data: fakePng("icp4") },
    { type: "ic07", data: fakePng("ic07") },
  ])
  const dir = mkdtempSync(join(tmpdir(), "icns-test-"))
  try {
    const path = join(dir, "icon.icns")
    writeFileSync(path, packed)
    sortIcns(path)
    assert.deepEqual(readFileSync(path), packed)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})
