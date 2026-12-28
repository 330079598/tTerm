import assert from "node:assert/strict"
import test from "node:test"
import { appIcon, logoDrawing, macIcon, TRAY_ICONS, trayIcon } from "./art.mjs"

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
    for (const draw of [appIcon, macIcon]) {
      const svg = draw(drawing)
      assert.match(svg, /viewBox="0 0 1024 1024" width="1024" height="1024"/)
      drawings.add(svg)
    }
  }
  assert.equal(drawings.size, 6, "each drawing and platform renders differently")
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

test("a tray icon is the crab alone, at its own size, in its own ink", () => {
  assert.deepEqual(Object.keys(TRAY_ICONS).sort(), [
    "tray-macos.png",
    "tray-windows-dark.png",
    "tray-windows-light.png",
  ])
  for (const [file, { ink, width, height }] of Object.entries(TRAY_ICONS)) {
    const svg = trayIcon(file)
    assert.match(svg, new RegExp(`width="${width}" height="${height}"`), file)
    assert.doesNotMatch(svg, /#f1f0ec/, `${file} has no tile`)
    assert.match(svg, new RegExp(`<rect [^>]*fill="${ink}" mask="url\\(#crab\\)"`), file)
    // The view keeps the canvas's shape, so the crab is not stretched.
    const [, , viewWidth, viewHeight] = svg.match(/viewBox="([^"]+)"/)[1].split(" ").map(Number)
    assert.ok(Math.abs(viewWidth / viewHeight - width / height) < 1e-3, file)
  }
  assert.equal(TRAY_ICONS["tray-windows-dark.png"].ink, "#ffffff")
})

test("the larger drawings are scaled to fill the tile and the tiny one stays on its grid", () => {
  const fit = (drawing) => appIcon(drawing).match(/<mask[^>]*>\s*<g([^>]*)>/)?.[1]
  assert.match(fit("full"), /scale\(1\.2727\)/)
  assert.match(fit("small"), /scale\(1\.1053\)/)
  assert.equal(fit("tiny"), "")
})
