#!/usr/bin/env node
// Captures the first screen from the real GPUI window and the production
// reference components at the same viewport, scale, locale, data and selection.
//
//   node scripts/parity/first-screen.mjs
//   node scripts/parity/first-screen.mjs --skip-gpui
//   node scripts/parity/first-screen.mjs --skip-reference
//
// Evidence is written under target/parity/first-screen/. The native side
// launches disposable numbered instances under that directory and seeds them
// with synthetic configuration, groups and SSH profile metadata. Neither side
// opens a connection, reads a personal database or changes a system setting.

import { execFileSync } from "node:child_process"
import { createHash } from "node:crypto"
import { mkdir, readFile, rm, writeFile } from "node:fs/promises"
import { dirname, join, relative, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..")
const OUTPUT = join(ROOT, "target", "parity", "first-screen")
const THEMES = ["dark", "light"]
const SCREENS = ["workspace.first-screen", "profiles.list.first-screen", "settings.terminal.font"]
const LIMITATIONS = [
  "The GPUI captures are real native windows, not desktop screen grabs. The harness seeds an 800x600 client area for workspace/profiles and 800x636 for settings, then crops the settings page below its 36 px title bar to the logical 800x600 page.",
  "Windows reference captures use Microsoft Edge at the DPR declared by parity/screens.json; macOS reference captures use Playwright WebKit. Neither is a Tauri webview window, so native window tint, blur and traffic lights are outside this comparison.",
  "Reference PNG dimensions must equal the configured logical viewport times the configured DPR. Native PNG dimensions must match the actual reference physical dimensions exactly; no resizing, padding, or scale tolerance is applied.",
  "Both sides use synthetic configuration, four synthetic saved SSH hosts and a fixed local output stream. No SSH connection, keychain read, personal database or system appearance change is involved.",
  "The profiles dialog is the product's own selected-first-row state on both sides. Hover is not captured.",
  "Cursor blink phases are not synchronized between clients. Pixel hashes can differ between captures.",
  "The saved-connections and settings pages have different layout implementations in the two clients; the captures compare the actual surfaces and do not force them into a shared clone.",
  "The workspace reference mounts the production TitleBarTabs, TitleBarActions and xterm surface. The broadcast and transfer tools have no populated state in this fixture, so their title-bar entries are not mounted there.",
]
const PNG_SIGNATURE = "89504e470d0a1a0a"
const DPR_KEYS = [
  "deviceScaleFactor",
  "device_scale_factor",
  "scaleFactor",
  "scale_factor",
  "scale",
  "dpr",
]

export function selectPlatform(platform = process.platform) {
  return platform === "win32" ? "windows" : "macos"
}

export function selectPlatformViewport(screens, platform = process.platform) {
  const selected =
    platform === "windows" || platform === "macos" ? platform : selectPlatform(platform)
  const key = selected === "windows" ? "windowsViewport" : "viewport"
  const viewport = screens?.[key]

  if (!viewport) {
    throw new Error(`parity/screens.json is missing ${key}`)
  }

  return viewport
}

function configuredDpr(viewport) {
  const dpr =
    viewport?.deviceScaleFactor ?? viewport?.dpr ?? viewport?.scaleFactor ?? viewport?.scale_factor

  if (typeof dpr !== "number" || !Number.isFinite(dpr) || dpr <= 0) {
    throw new Error("viewport is missing a positive deviceScaleFactor")
  }

  return dpr
}

export function physicalSize(viewport) {
  if (!viewport || typeof viewport !== "object") {
    throw new TypeError("viewport must be an object")
  }

  const width = viewport.width
  const height = viewport.height

  if (typeof width !== "number" || !Number.isFinite(width) || width <= 0) {
    throw new TypeError("viewport width must be a positive number")
  }
  if (typeof height !== "number" || !Number.isFinite(height) || height <= 0) {
    throw new TypeError("viewport height must be a positive number")
  }

  const dpr = configuredDpr(viewport)

  return {
    width: Math.round(width * dpr),
    height: Math.round(height * dpr),
  }
}

export function validateExactImageSize(actual, expected, label = "image") {
  const expectedWidth = expected?.width
  const expectedHeight = expected?.height

  if (
    !Number.isInteger(expectedWidth) ||
    !Number.isInteger(expectedHeight) ||
    expectedWidth <= 0 ||
    expectedHeight <= 0
  ) {
    throw new Error(`${label}: expected size must be positive integers`)
  }

  if (actual?.width !== expectedWidth || actual?.height !== expectedHeight) {
    throw new Error(
      `${label}: expected ${expectedWidth}x${expectedHeight} physical pixels, got ${actual?.width}x${actual?.height}`
    )
  }
}

function referenceBrowser(platform) {
  return platform === "windows" ? "Microsoft Edge" : "WebKit"
}

function formatDpr(dpr) {
  return Number.isInteger(dpr) ? String(dpr) : String(Number(dpr.toFixed(6)))
}

function sameSize(left, right) {
  return left.width === right.width && left.height === right.height
}

function sameDpr(left, right) {
  return Math.abs(left - right) <= 1e-9
}

function referenceDprFor(physical, logical, label) {
  const dprX = physical.width / logical.width
  const dprY = physical.height / logical.height

  if (!Number.isFinite(dprX) || !Number.isFinite(dprY) || Math.abs(dprX - dprY) > 1e-9) {
    throw new Error(
      `${label}: reference dimensions ${physical.width}x${physical.height} do not imply a single DPR for logical viewport ${logical.width}x${logical.height}`
    )
  }

  return dprX
}

function pngSize(bytes) {
  if (
    bytes.length < 24 ||
    bytes.subarray(0, 8).toString("hex") !== PNG_SIGNATURE ||
    bytes.toString("ascii", 12, 16) !== "IHDR"
  ) {
    throw new Error("not a PNG image")
  }

  return {
    width: bytes.readUInt32BE(16),
    height: bytes.readUInt32BE(20),
  }
}

function gitCommit() {
  try {
    return execFileSync("git", ["rev-parse", "HEAD"], {
      cwd: ROOT,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim()
  } catch {
    return "unknown"
  }
}

function parseArgs(args) {
  const options = {
    skipGpui: false,
    skipReference: false,
  }

  for (const arg of args) {
    if (arg === "--skip-gpui") {
      options.skipGpui = true
    } else if (arg === "--skip-reference") {
      options.skipReference = true
    } else {
      throw new Error(`unknown argument: ${arg}`)
    }
  }

  return options
}

async function describeFiles(directory, screens, expectedPhysical, label, missingHint) {
  const files = {}

  for (const screen of screens) {
    const path = join(directory, `${screen}.png`)
    let bytes

    try {
      bytes = await readFile(path)
    } catch (error) {
      if (error?.code === "ENOENT") {
        throw new Error(
          `${label}: missing ${relative(ROOT, path)}${missingHint ? ` (${missingHint})` : ""}`
        )
      }
      throw error
    }

    let size
    try {
      size = pngSize(bytes)
    } catch (error) {
      throw new Error(`${relative(ROOT, path)}: ${error.message}`)
    }

    validateExactImageSize(size, expectedPhysical, `${label} ${relative(ROOT, path)}`)

    files[screen] = {
      path: relative(ROOT, path),
      width: size.width,
      height: size.height,
      sha256: createHash("sha256").update(bytes).digest("hex"),
    }
  }

  return files
}

function numberField(object, keys) {
  if (!object || typeof object !== "object") {
    return undefined
  }

  for (const key of keys) {
    const value = object[key]
    if (typeof value === "number" && Number.isFinite(value)) {
      return value
    }
  }

  return undefined
}

async function readJson(path) {
  try {
    return JSON.parse(await readFile(path, "utf8"))
  } catch (error) {
    if (error?.code === "ENOENT") {
      throw new Error(`${relative(ROOT, path)}: missing`)
    }
    if (error instanceof SyntaxError) {
      throw new Error(`${relative(ROOT, path)}: invalid JSON`)
    }
    throw error
  }
}

export async function validateGpuiMetadata(gpuiDirectory, theme, logicalViewport, referenceDpr) {
  const path = join(gpuiDirectory, "gpui.json")
  const metadata = await readJson(path)

  const label = `GPUI ${theme} ${relative(ROOT, path)}`
  const viewport =
    metadata.logicalViewport ?? metadata.logical_viewport ?? metadata.viewport ?? metadata
  const width =
    numberField(viewport, ["width"]) ??
    numberField(metadata, ["logicalWidth", "logical_width", "width"])
  const height =
    numberField(viewport, ["height"]) ??
    numberField(metadata, ["logicalHeight", "logical_height", "height"])
  const dpr = numberField(metadata, DPR_KEYS) ?? numberField(viewport, DPR_KEYS)

  if (
    width === undefined ||
    height === undefined ||
    dpr === undefined ||
    width <= 0 ||
    height <= 0 ||
    dpr <= 0
  ) {
    throw new Error(`${label}: expected a logical viewport and a positive deviceScaleFactor`)
  }

  if (width !== logicalViewport.width || height !== logicalViewport.height) {
    throw new Error(
      `${label}: logical viewport ${width}x${height} does not match ${logicalViewport.width}x${logicalViewport.height} from parity/screens.json`
    )
  }

  if (!sameDpr(dpr, referenceDpr)) {
    throw new Error(
      `${label}: deviceScaleFactor ${formatDpr(dpr)} does not match reference DPR ${formatDpr(referenceDpr)}`
    )
  }
}

function readme({ platform, browser, logicalViewport, referenceDpr, physicalViewport }) {
  const logical = `${logicalViewport.width}x${logicalViewport.height}`
  const physical = `${physicalViewport.width}x${physicalViewport.height}`

  return `# First-screen visual parity

Generated by \`node scripts/parity/first-screen.mjs\` for **${platform}**.

- Reference browser: ${browser}
- Logical viewport: ${logical}
- Reference DPR: ${formatDpr(referenceDpr)}
- Physical viewport: ${physical}
- Themes: ${THEMES.join(", ")}

Reference captures are written under \`reference/<theme>\`.
Native GPUI captures are written under \`gpui/<theme>\`.
The exact same screens are captured for each theme:

${SCREENS.map((screen) => `- \`${screen}\``).join("\n")}

Reference PNG dimensions must equal the configured logical viewport multiplied
by the configured DPR. Native PNG dimensions must match the actual reference
physical dimensions exactly. No resizing, padding, or scale tolerance is applied.

Run with \`--skip-reference\` to reuse existing reference PNGs, or with
\`--skip-gpui\` to capture only the reference side.

## Limitations

${LIMITATIONS.map((line) => `- ${line}`).join("\n")}
`
}

async function main() {
  const options = parseArgs(process.argv.slice(2))

  if (options.skipGpui && options.skipReference) {
    throw new Error("both capture sides were skipped")
  }

  await mkdir(OUTPUT, { recursive: true })
  await rm(join(OUTPUT, "capture.json"), { force: true })
  await rm(join(OUTPUT, "heatmaps"), { recursive: true, force: true })

  const platform = selectPlatform()
  const browser = referenceBrowser(platform)
  const screensDocument = JSON.parse(await readFile(join(ROOT, "parity", "screens.json"), "utf8"))
  const platformViewport = selectPlatformViewport(screensDocument, platform)
  const logicalViewport = {
    width: platformViewport.width,
    height: platformViewport.height,
  }
  const expectedPhysical = physicalSize(platformViewport)
  const commit = gitCommit()
  const themes = {}

  let physicalViewport = null
  let referenceDpr = null

  for (const theme of THEMES) {
    const referenceDirectory = join(OUTPUT, "reference", theme)
    const gpuiDirectory = join(OUTPUT, "gpui", theme)

    if (!options.skipReference) {
      await rm(referenceDirectory, { recursive: true, force: true })
      console.log(`first-screen: reference ${theme}`)
      execFileSync(
        process.execPath,
        [
          "scripts/parity/capture.mjs",
          "--platform",
          platform,
          "--theme",
          theme,
          ...SCREENS.flatMap((screen) => ["--screen", screen]),
          "--out",
          referenceDirectory,
        ],
        { cwd: ROOT, stdio: "inherit" }
      )
    } else {
      console.log(`first-screen: reference ${theme} (existing)`)
    }

    const missingHint = options.skipReference
      ? "run without --skip-reference to create the reference captures"
      : undefined
    const referenceFiles = await describeFiles(
      referenceDirectory,
      SCREENS,
      expectedPhysical,
      `reference ${theme}`,
      missingHint
    )
    const firstReference = referenceFiles[SCREENS[0]]
    const themePhysical = {
      width: firstReference.width,
      height: firstReference.height,
    }
    const themeDpr = referenceDprFor(themePhysical, logicalViewport, `reference ${theme}`)

    if (physicalViewport === null) {
      physicalViewport = themePhysical
      referenceDpr = themeDpr
    } else if (!sameSize(physicalViewport, themePhysical)) {
      throw new Error(
        `reference capture dimensions changed between themes: ${physicalViewport.width}x${physicalViewport.height} vs ${themePhysical.width}x${themePhysical.height}`
      )
    } else if (!sameDpr(referenceDpr, themeDpr)) {
      throw new Error(
        `reference capture DPR changed between themes: ${formatDpr(referenceDpr)} vs ${formatDpr(themeDpr)}`
      )
    }

    let gpuiFiles = null

    if (!options.skipGpui) {
      await rm(gpuiDirectory, { recursive: true, force: true })
      console.log(`first-screen: GPUI ${theme}`)
      execFileSync(
        "cargo",
        [
          "run",
          "--locked",
          "-p",
          "tterm-gpui",
          "--example",
          "first_screen_capture",
          "--features",
          "tterm-gpui/automation",
          "--",
          "--theme",
          theme,
          "--output",
          gpuiDirectory,
        ],
        { cwd: ROOT, stdio: "inherit" }
      )

      await validateGpuiMetadata(gpuiDirectory, theme, logicalViewport, referenceDpr)
      gpuiFiles = await describeFiles(gpuiDirectory, SCREENS, physicalViewport, `GPUI ${theme}`)
    }

    themes[theme] = {
      reference: referenceFiles,
      gpui: gpuiFiles,
    }
  }

  const result = {
    version: 1,
    commit,
    platform,
    referenceBrowser: browser,
    viewport: {
      ...logicalViewport,
      deviceScaleFactor: referenceDpr,
    },
    logicalViewport,
    referenceDpr,
    physicalViewport,
    locale: "en-US",
    uiStyle: "classic",
    uiScalePercent: 100,
    commands: {
      all: "node scripts/parity/first-screen.mjs",
      reference: `node scripts/parity/capture.mjs --platform ${platform} --theme <dark|light> --screen workspace.first-screen --screen profiles.list.first-screen --screen settings.terminal.font --out target/parity/first-screen/reference/<dark|light>`,
      gpui: "cargo run --locked -p tterm-gpui --example first_screen_capture --features tterm-gpui/automation -- --theme <dark|light> --output target/parity/first-screen/gpui/<dark|light>",
    },
    themes,
    limitations: LIMITATIONS,
  }

  await writeFile(join(OUTPUT, "capture.json"), `${JSON.stringify(result, null, 2)}\n`)
  await writeFile(
    join(OUTPUT, "README.md"),
    readme({
      platform,
      browser,
      logicalViewport,
      referenceDpr,
      physicalViewport,
    })
  )
  console.log(`first-screen: evidence in ${OUTPUT}`)
}

const isMain =
  process.argv[1] !== undefined && pathToFileURL(resolve(process.argv[1])).href === import.meta.url

if (isMain) {
  await main()
}
