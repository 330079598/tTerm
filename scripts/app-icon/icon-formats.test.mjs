import assert from "node:assert/strict"
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import test from "node:test"
import { packIcns, sortIcns } from "./icns.mjs"
import { packIco } from "./ico.mjs"

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])

function fakePng(payload) {
  return Buffer.concat([PNG_SIGNATURE, Buffer.from(payload)])
}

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
