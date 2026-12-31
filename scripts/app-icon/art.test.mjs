import assert from "node:assert/strict"
import test from "node:test"
import { LINUX_ICON_SIZES, appIcon, linuxIcon, logoDrawing, macIcon, windowsIcon } from "./art.mjs"

test("Linux launchers use the full macOS artwork from 48 px up", () => {
  for (const size of LINUX_ICON_SIZES.filter((size) => size >= 48)) {
    assert.equal(linuxIcon(size), macIcon("full"), `${size} px`)
  }
})

test("small Linux launchers keep two pupils, two legs per side and the prompt", () => {
  for (const size of LINUX_ICON_SIZES.filter((size) => size < 48)) {
    const svg = linuxIcon(size)
    const label = `${size} px`
    assert.equal(svg.match(/<circle [^>]*fill="#000000"/g)?.length, 2, label)
    // Each stalk shares a path with the two legs on that side.
    assert.equal(svg.match(/<path d="M[^"]+ M[^"]+ M[^"]+"/g)?.length, 2, label)
    assert.match(svg, /<path d="M[^"]+ L[^"]+ L[^"]+ M[^"]+ H[^"]+" fill="none" stroke="#000000"/, label)
  }
})

test("logoDrawing picks the full logo from 48 px, the small one from 20 px and the tiny one below", () => {
  assert.equal(logoDrawing(1024), "full")
  assert.equal(logoDrawing(48), "full")
  assert.equal(logoDrawing(47), "small")
  assert.equal(logoDrawing(32), "small")
  assert.equal(logoDrawing(20), "small")
  assert.equal(logoDrawing(16), "tiny")
})

test("every logo drawing is a 1024 px canvas the build can fit to any size", () => {
  const drawings = new Set()
  for (const drawing of ["full", "small", "tiny"]) {
    for (const draw of [appIcon, macIcon, windowsIcon]) {
      const svg = draw(drawing)
      assert.match(svg, /viewBox="0 0 1024 1024" width="1024" height="1024"/)
      drawings.add(svg)
    }
  }
  assert.equal(drawings.size, 9, "each drawing and platform renders differently")
})

test("the logo uses only its tile and ink colours", () => {
  for (const drawing of ["full", "small", "tiny"]) {
    const svg = appIcon(drawing)
    // The mask's black and white only decide where the ink shows.
    const mask = svg.match(/<mask[\s\S]*<\/mask>/)?.[0] ?? ""
    assert.deepEqual([...new Set(mask.match(/#[0-9a-f]{6}/gi))].sort(), ["#000000", "#ffffff"])
    const colours = new Set(svg.replace(mask, "").match(/#[0-9a-f]{6}/gi))
    colours.delete("#000000")
    assert.deepEqual([...colours].sort(), ["#17181c", "#f1f0ec"], drawing)
  }
})

test("the larger drawings are scaled to fill the tile and the tiny one stays on its grid", () => {
  const fit = (drawing) => appIcon(drawing).match(/<mask[^>]*>\s*<g([^>]*)>/)?.[1]
  assert.match(fit("full"), /scale\(1\.2727\)/)
  assert.match(fit("small"), /scale\(1\.1053\)/)
  assert.equal(fit("tiny"), "")
})
