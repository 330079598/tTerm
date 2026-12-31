#!/usr/bin/env node
// Regenerates every icon from the drawings in art.mjs: the app icon as
// app-icon.svg and app-icon.png, the mascot as mascot.svg and mascot.png (the
// README), and the bundle icons in crates/tterm-gpui/resources/icons. Each
// bundle size is rendered from the logo drawing art.mjs picks for it, so the
// small sizes have strokes and cut-outs suited to their pixel grid.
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
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs"
import { tmpdir } from "node:os"
import { dirname, join } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import {
  LINUX_ICON_SIZES,
  appIcon,
  linuxIcon,
  logoDrawing,
  macIcon,
  mascotIcon,
  windowsIcon,
} from "./art.mjs"
import { packIcns } from "./icns.mjs"
import { packIco } from "./ico.mjs"
import { cropTopLeft } from "./png.mjs"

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

// Cover 16, 24 and 32 px icons at 100–200% scaling in 25% steps.
const ICO_SIZES = [16, 20, 24, 28, 30, 32, 36, 40, 42, 48, 56, 64, 128, 256]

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

// Headless Chrome screenshots windows of some sizes blank (on Chrome 159,
// square ones from about 88 to 190 px and narrow ones), so every icon is shot
// in this one large window, drawn at its own size in the top-left corner, and
// the rest of the shot is cut off afterwards.
const WINDOW = { width: 1280, height: 1408 }

// The drawings are 1024 x 1024 SVG canvases; an icon sets the root element to
// its own size, so Chrome scales the drawing into the top-left corner.
function fitSvg(svg, size) {
  const viewport = 'width="1024" height="1024"'
  if (!svg.includes(viewport)) throw new Error("Icon SVG has no 1024x1024 viewport to fit.")
  return svg.replace(viewport, `width="${size}" height="${size}"`)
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
      `--window-size=${WINDOW.width},${WINDOW.height}`,
      `--user-data-dir=${join(workDir, "browser-profile")}`,
      `--screenshot=${pngPath}`,
      pathToFileURL(svgPath).href,
    ],
    { stdio: "ignore" }
  )
  if (!existsSync(pngPath)) throw new Error(`${browser} did not write ${pngPath}.`)
  const shot = readFileSync(pngPath)
  if (
    shot.length < 24 ||
    shot.readUInt32BE(16) !== WINDOW.width ||
    shot.readUInt32BE(20) !== WINDOW.height
  ) {
    throw new Error(`${browser} did not render ${pngPath} at ${WINDOW.width}x${WINDOW.height}.`)
  }
  return cropTopLeft(shot, size, size)
}

function writeSvg(workDir, name, svg, size) {
  const svgPath = join(workDir, `${name}.svg`)
  writeFileSync(svgPath, fitSvg(svg, size))
  return svgPath
}

// Render each physical size once even when several bundle entries use it.
function renderSizes(browser, draw, sizes, workDir, prefix) {
  const rendered = new Map()
  for (const size of [...new Set(sizes)].sort((a, b) => a - b)) {
    const svgPath = writeSvg(workDir, `${prefix}-${size}`, draw(size), size)
    const pngPath = join(workDir, `${prefix}-${size}.png`)
    rendered.set(size, renderPng(browser, svgPath, pngPath, workDir, size))
  }
  return rendered
}

function build(workDir) {
  const browser = findBrowser()
  const mascot = mascotIcon()

  const appSizes = [...Object.values(APP_PNG_SIZES), ROOT_ICON_SIZE]
  const macSizes = MAC_ICNS_BLOCKS.map((block) => block.size)
  const byDrawing = (draw) => (size) => draw(logoDrawing(size))
  const appRendered = renderSizes(browser, byDrawing(appIcon), appSizes, workDir, "app")
  const icoRendered = renderSizes(browser, byDrawing(windowsIcon), ICO_SIZES, workDir, "ico")
  const macRendered = renderSizes(browser, byDrawing(macIcon), macSizes, workDir, "mac")
  // Use the exact .icns pixels where both launchers use the full drawing.
  const linuxSizes = LINUX_ICON_SIZES.filter(
    (size) => !macRendered.has(size) || logoDrawing(size) !== "full"
  )
  const linuxRendered = renderSizes(browser, linuxIcon, linuxSizes, workDir, "linux")
  const mascotPng = renderPng(
    browser,
    writeSvg(workDir, "mascot", mascot, ROOT_ICON_SIZE),
    join(workDir, "mascot.png"),
    workDir,
    ROOT_ICON_SIZE
  )

  for (const [file, size] of Object.entries(APP_PNG_SIZES)) {
    writeFileSync(join(ICONS_DIR, file), appRendered.get(size))
  }
  const linuxDir = join(ICONS_DIR, "linux")
  mkdirSync(linuxDir, { recursive: true })
  for (const size of LINUX_ICON_SIZES) {
    writeFileSync(join(linuxDir, `${size}x${size}.png`), linuxRendered.get(size) ?? macRendered.get(size))
  }
  writeFileSync(
    join(ICONS_DIR, "icon.ico"),
    packIco(ICO_SIZES.map((size) => ({ size, png: icoRendered.get(size) })))
  )
  writeFileSync(
    join(ICONS_DIR, MAC_FILE),
    packIcns(MAC_ICNS_BLOCKS.map(({ type, size }) => ({ type, data: macRendered.get(size) })))
  )

  writeFileSync(join(ROOT, "app-icon.svg"), appIcon(logoDrawing(ROOT_ICON_SIZE)))
  writeFileSync(join(ROOT, "app-icon.png"), appRendered.get(ROOT_ICON_SIZE))
  writeFileSync(join(ROOT, "mascot.svg"), mascot)
  writeFileSync(join(ROOT, "mascot.png"), mascotPng)
}

const workDir = mkdtempSync(join(tmpdir(), "tterm-icon-"))
try {
  build(workDir)
  console.log("app-icon, mascot and crates/tterm-gpui/resources/icons are up to date.")
} finally {
  rmSync(workDir, { recursive: true, force: true })
}
