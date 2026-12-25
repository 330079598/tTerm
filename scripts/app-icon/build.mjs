#!/usr/bin/env node
// Regenerates every icon from the drawings in art.mjs: the app icon as
// app-icon.svg and app-icon.png, the mascot as mascot.svg (the About dialog)
// and mascot.png (the README), and the bundle icons in
// crates/tterm-gpui/resources/icons.
//
//   node scripts/app-icon/build.mjs
//
// The drawings are rendered directly to each required size with a headless
// Chrome or Edge, because the sticker filter comes out wrong in resvg. The
// script looks for one in the usual install locations; set TTERM_ICON_BROWSER
// to a browser binary to pick another. The bundle PNGs, icon.ico and icon.icns
// are then packed locally from those renders, with no Tauri CLI involved; the
// .icns images are sorted so the file is the same on every run.

import { execFileSync } from "node:child_process"
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs"
import { tmpdir } from "node:os"
import { dirname, join } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import { appIcon, macIcon, mascotIcon } from "./art.mjs"
import { packIcns } from "./icns.mjs"
import { packIco } from "./ico.mjs"

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..")
const ICONS_DIR = join(ROOT, "crates", "tterm-gpui", "resources", "icons")
const MAC_FILE = "icon.icns"
const ROOT_ICON_SIZE = 1024

// The PNG files the bundle ships, keyed by file name and mapped to their size.
const APP_PNG_SIZES = {
  "32x32.png": 32,
  "64x64.png": 64,
  "128x128.png": 128,
  "128x128@2x.png": 256,
  "icon.png": 512,
  "StoreLogo.png": 50,
  "Square30x30Logo.png": 30,
  "Square44x44Logo.png": 44,
  "Square71x71Logo.png": 71,
  "Square89x89Logo.png": 89,
  "Square107x107Logo.png": 107,
  "Square142x142Logo.png": 142,
  "Square150x150Logo.png": 150,
  "Square284x284Logo.png": 284,
  "Square310x310Logo.png": 310,
}

const ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]

// macOS image blocks, with the type codes the .icns format uses for each size.
const MAC_ICNS_BLOCKS = [
  { type: "icp4", size: 16 },
  { type: "icp5", size: 32 },
  { type: "icp6", size: 64 },
  { type: "ic07", size: 128 },
  { type: "ic08", size: 256 },
  { type: "ic09", size: 512 },
  { type: "ic10", size: 1024 },
  { type: "ic11", size: 32 },
  { type: "ic12", size: 64 },
  { type: "ic13", size: 256 },
  { type: "ic14", size: 512 },
]

const BROWSERS = {
  win32: [
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe",
    "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
    "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
  ],
  darwin: [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
  ],
  linux: [
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/usr/bin/microsoft-edge",
  ],
}

function findBrowser() {
  const chosen = process.env.TTERM_ICON_BROWSER
  if (chosen) {
    if (!existsSync(chosen))
      throw new Error(`TTERM_ICON_BROWSER points at ${chosen}, which does not exist.`)
    return chosen
  }
  const found = (BROWSERS[process.platform] ?? []).find((path) => existsSync(path))
  if (!found) {
    throw new Error(
      "No Chrome or Edge found. Install one, or set TTERM_ICON_BROWSER to a Chromium-based browser binary."
    )
  }
  return found
}

// The drawings are 1024 x 1024 SVG canvases. Letting the root element fill the
// viewport makes Chrome scale the drawing to any window size.
function fitSvg(svg) {
  const fitted = svg.replace('width="1024" height="1024"', 'width="100%" height="100%"')
  if (fitted === svg) throw new Error("Icon SVG has no 1024x1024 viewport to fit.")
  return fitted
}

function renderPng(browser, svgPath, pngPath, workDir, size = 1024) {
  execFileSync(
    browser,
    [
      "--headless=new",
      "--disable-gpu",
      "--hide-scrollbars",
      "--default-background-color=00000000",
      "--force-device-scale-factor=1",
      `--window-size=${size},${size}`,
      `--user-data-dir=${join(workDir, "browser-profile")}`,
      `--screenshot=${pngPath}`,
      pathToFileURL(svgPath).href,
    ],
    { stdio: "ignore" }
  )
  if (!existsSync(pngPath)) throw new Error(`${browser} did not write ${pngPath}.`)
  const png = readFileSync(pngPath)
  if (png.length < 24 || png.readUInt32BE(16) !== size || png.readUInt32BE(20) !== size) {
    throw new Error(`${browser} did not render ${pngPath} at ${size}x${size}.`)
  }
  return png
}

function renderSizes(browser, svgPath, sizes, workDir, prefix) {
  const rendered = new Map()
  for (const size of [...new Set(sizes)].sort((a, b) => a - b)) {
    const pngPath = join(workDir, `${prefix}-${size}.png`)
    rendered.set(size, renderPng(browser, svgPath, pngPath, workDir, size))
  }
  return rendered
}

function build(workDir) {
  const browser = findBrowser()
  const sets = { app: appIcon(), mac: macIcon(), mascot: mascotIcon() }
  const svgPaths = {}
  for (const [name, svg] of Object.entries(sets)) {
    const svgPath = join(workDir, `${name}.svg`)
    writeFileSync(svgPath, fitSvg(svg))
    svgPaths[name] = svgPath
  }

  const appSizes = [...Object.values(APP_PNG_SIZES), ...ICO_SIZES, ROOT_ICON_SIZE]
  const macSizes = MAC_ICNS_BLOCKS.map((block) => block.size)
  const appRendered = renderSizes(browser, svgPaths.app, appSizes, workDir, "app")
  const macRendered = renderSizes(browser, svgPaths.mac, macSizes, workDir, "mac")
  const mascotPng = renderPng(
    browser,
    svgPaths.mascot,
    join(workDir, "mascot.png"),
    workDir,
    ROOT_ICON_SIZE
  )

  for (const [file, size] of Object.entries(APP_PNG_SIZES)) {
    writeFileSync(join(ICONS_DIR, file), appRendered.get(size))
  }
  writeFileSync(
    join(ICONS_DIR, "icon.ico"),
    packIco(ICO_SIZES.map((size) => ({ size, png: appRendered.get(size) })))
  )
  writeFileSync(
    join(ICONS_DIR, MAC_FILE),
    packIcns(MAC_ICNS_BLOCKS.map(({ type, size }) => ({ type, data: macRendered.get(size) })))
  )

  writeFileSync(join(ROOT, "app-icon.svg"), sets.app)
  writeFileSync(join(ROOT, "app-icon.png"), appRendered.get(ROOT_ICON_SIZE))
  writeFileSync(join(ROOT, "mascot.svg"), sets.mascot)
  writeFileSync(join(ROOT, "mascot.png"), mascotPng)
}

const workDir = mkdtempSync(join(tmpdir(), "tterm-icon-"))
try {
  build(workDir)
  console.log("app-icon, mascot and crates/tterm-gpui/resources/icons are up to date.")
} finally {
  rmSync(workDir, { recursive: true, force: true })
}
