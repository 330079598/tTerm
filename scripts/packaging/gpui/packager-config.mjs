#!/usr/bin/env node
// Writes the cargo-packager configuration for one GPUI target. The packaging
// jobs call this instead of checking in one JSON file per platform, channel
// and version: only the product identity differs between production and
// gpui-dev, and the version comes from the release tag.
//
//   node scripts/packaging/gpui/packager-config.mjs \
//     --platform windows --arch x86_64 --version 0.8.3 \
//     --stage-dir staging --out-dir packages --out packager.json
//
// The AppImage, deb, app, dmg and NSIS output targets cargo-packager 0.11.8
// and the layout scripts/packaging/gpui/README.md describes. The Linux rpm
// block is metadata for scripts/packaging/gpui/rpm.mjs, which builds the RPM
// with system rpmbuild because cargo-packager 0.11.8 has no RPM backend.
// expectedUpdaterArtifactName names the files the same way
// .github/scripts/build-updater-manifest.mjs matches them, so a packaging job
// can assert it produced what the updater manifest expects.

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import { LINUX_ICON_SIZES } from "../../app-icon/art.mjs"

/** The cargo-packager release whose JSON schema and NSIS template this emits. */
export const PACKAGER_VERSION = "0.11.8"

/**
 * The identities a GPUI build can have. Production matches the Tauri app
 * exactly, so installing it replaces that app in place. gpui-dev is the
 * isolated development candidate: a different name, identifier and data
 * directory, and no system integration.
 */
export const CHANNELS = {
  production: {
    name: "tterm",
    productName: "tTerm",
    identifier: "com.stone.tTerm",
    mainBinary: "tTerm",
    publisher: "stone",
    enableSystemIntegration: true,
  },
  "gpui-dev": {
    name: "tterm-gpui-dev",
    productName: "tTerm GPUI Dev",
    identifier: "com.stone.tTerm.gpui-dev",
    mainBinary: "tTerm GPUI Dev",
    publisher: "stone",
    enableSystemIntegration: false,
  },
}

// Separate from CHANNELS so the exported channel records stay exactly the
// identity fields the packaging jobs compare against.
const DESCRIPTIONS = {
  production: "tTerm, a desktop SSH terminal.",
  "gpui-dev": "tTerm GPUI Dev, an isolated preview build of the GPUI rewrite.",
}

const TARGET_TRIPLES = {
  macos: {
    aarch64: "aarch64-apple-darwin",
    x86_64: "x86_64-apple-darwin",
  },
  windows: {
    x86_64: "x86_64-pc-windows-msvc",
  },
  linux: {
    x86_64: "x86_64-unknown-linux-gnu",
  },
}

const DEFAULT_FORMATS = {
  macos: ["app", "dmg"],
  windows: ["nsis"],
  linux: ["appimage", "deb"],
}

// rpm is accepted here only so rpm.mjs can reuse the identity, version split,
// epoch and dependency metadata. Callers must not pass it to cargo-packager.
const ALLOWED_FORMATS = {
  macos: ["app", "dmg"],
  windows: ["nsis"],
  linux: ["appimage", "deb", "rpm"],
}

// Ubuntu 24.04 runtime packages for what GPUI links against: Wayland and X11
// with xkbcommon, fontconfig and freetype for text, Vulkan plus the GL/EGL
// fallbacks for wgpu, and dbus. The build side of this list lives in
// .github/workflows/check.yml and crates/tterm-gpui/README.md.
export const LINUX_DEB_DEPENDS = [
  "libfontconfig1",
  "libfreetype6",
  "libwayland-client0",
  "libwayland-cursor0",
  "libwayland-egl1",
  "libxkbcommon0",
  "libxkbcommon-x11-0",
  "libx11-6",
  "libx11-xcb1",
  "libxcb1",
  "libxcb-render0",
  "libxcb-shape0",
  "libxcb-xfixes0",
  "libvulkan1",
  "libgl1",
  "libegl1",
  "libdbus-1-3",
]

// The same runtime libraries under the names distribution packages use.
export const LINUX_RPM_DEPENDS = [
  "fontconfig",
  "freetype",
  "libwayland-client",
  "libwayland-cursor",
  "libwayland-egl",
  "libxkbcommon",
  "libxkbcommon-x11",
  "libX11",
  "libX11-xcb",
  "libxcb",
  "vulkan-loader",
  "mesa-libGL",
  "mesa-libEGL",
  "dbus-libs",
]

const WINDOWS_RESOURCE_FILES = [
  "conpty.dll",
  "OpenConsole.exe",
  "conpty-LICENSE.txt",
  "THIRD-PARTY-NOTICES.txt",
]

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url))
const REPOSITORY_ROOT = resolve(SCRIPT_DIR, "..", "..", "..")

const USAGE = `Usage: node scripts/packaging/gpui/packager-config.mjs [options]

Writes the cargo-packager ${PACKAGER_VERSION} configuration for one GPUI target.

Options:
  --platform macos|windows|linux   Target platform (required).
  --arch aarch64|x86_64            Target architecture (required).
  --version <ver>                  Package version, for example 0.8.3 or
                                   0.8.3-beta.1 (required).
  --stage-dir <dir>                Directory with the staged binaries and
                                   resources (required).
  --out-dir <dir>                  Directory for the built packages (required).
  --channel production|gpui-dev    Product identity (default: production).
  --out <jsonPath>                 Write the JSON there instead of stdout.
  --rpm-release <rel>              RPM release tag, for prerelease builds.
  --formats <csv>                  Override the default formats, for example
                                   "rpm" or "appimage,deb,rpm".
  --signing-identity <id>          macOS signing identity (default:
                                   APPLE_SIGNING_IDENTITY, else "-").
  --info-plist <path>              Override the macOS Info.plist path.
  --help                           Print this help and exit.`

const CLI_FLAGS = new Map([
  ["--platform", "platform"],
  ["--arch", "arch"],
  ["--version", "version"],
  ["--stage-dir", "stageDir"],
  ["--out-dir", "outDir"],
  ["--channel", "channel"],
  ["--out", "out"],
  ["--rpm-release", "rpmRelease"],
  ["--formats", "formats"],
  ["--signing-identity", "signingIdentity"],
  ["--info-plist", "infoPlistPath"],
])

const REQUIRED_FLAGS = [
  ["platform", "--platform"],
  ["arch", "--arch"],
  ["version", "--version"],
  ["stageDir", "--stage-dir"],
  ["outDir", "--out-dir"],
]

/**
 * Maps a platform and architecture to the Rust target triple the packages are
 * built for. Only the combinations the release matrix builds are accepted.
 */
export function resolveTargetTriple(platform, arch) {
  const triple = TARGET_TRIPLES[platform]?.[arch]
  if (!triple) {
    const supported = Object.entries(TARGET_TRIPLES)
      .flatMap(([name, arches]) => Object.keys(arches).map((targetArch) => `${name}/${targetArch}`))
      .join(", ")
    throw new Error(
      `Unsupported platform/arch combination: ${platform ?? "(none)"}/${arch ?? "(none)"}. ` +
        `Supported: ${supported}.`
    )
  }
  return triple
}

const SEMVER_PATTERN =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*))?(?:\+([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/

/**
 * Splits a SemVer version into the part a package manager can accept and its
 * prerelease and build metadata parts. RPM rejects the "-" of a prerelease,
 * so the packaging step moves it into the RPM release instead.
 */
function splitVersion(version) {
  const value = String(version ?? "").trim()
  const match = SEMVER_PATTERN.exec(value)
  if (!match) {
    throw new Error(
      `Invalid version: ${version ?? "(none)"}. ` +
        "Expected a SemVer version such as 0.8.3 or 0.8.3-beta.1."
    )
  }
  return {
    version: value,
    base: `${match[1]}.${match[2]}.${match[3]}`,
    prerelease: match[4] ?? null,
    build: match[5] ?? null,
  }
}

function normalizeRelease(release) {
  const value = typeof release === "string" ? release.trim() : ""
  return value || null
}

function normalizeFormats(value) {
  const entries = Array.isArray(value) ? value : String(value ?? "").split(",")
  const formats = [
    ...new Set(entries.map((entry) => String(entry).trim().toLowerCase()).filter(Boolean)),
  ]
  if (formats.length === 0) {
    throw new Error("At least one package format is required.")
  }
  return formats
}

function resolveFormats(platform, formats) {
  const selected =
    formats === null || formats === undefined
      ? [...DEFAULT_FORMATS[platform]]
      : normalizeFormats(formats)
  const allowed = ALLOWED_FORMATS[platform]
  for (const format of selected) {
    if (!allowed.includes(format)) {
      throw new Error(
        `Unsupported ${platform} format: ${format}. Supported: ${allowed.join(", ")}.`
      )
    }
  }
  return selected
}

/**
 * Decides the package version and the RPM release. A build that only produces
 * an RPM moves the prerelease from the version into the release, exactly like
 * .github/workflows/release-dev-beta.yml does: 0.7.2-beta.15 becomes RPM
 * version 0.7.2 with release beta.15, which sorts before the final 0.7.2.
 */
function resolveRpmVersion({ parsedVersion, formats, rpmRelease }) {
  const requested = normalizeRelease(rpmRelease)
  if (!formats.includes("rpm")) {
    return { version: parsedVersion.version, release: null }
  }
  // A mixed pass is only used for AppImage/deb and keeps the full SemVer in
  // the shared config. An RPM-only pass must carry base in the version and
  // any prerelease in the release, and RPM rejects build metadata too.
  if (!parsedVersion.prerelease || formats.length !== 1) {
    return {
      version: formats.length === 1 ? parsedVersion.base : parsedVersion.version,
      release: requested,
    }
  }
  return { version: parsedVersion.base, release: requested ?? parsedVersion.prerelease }
}

function thirdPartyNoticesResource(stageDir) {
  return { src: join(stageDir, "THIRD-PARTY-NOTICES.txt"), target: "THIRD-PARTY-NOTICES.txt" }
}

function escapeNsisString(value) {
  return String(value).replace(/\$/g, "$$$$").replace(/"/g, '$\\"').replace(/`/g, "$\\`")
}

// cargo-packager 0.11.8 rejects an nsis.installerHooks key and its default
// template never calls NSIS_HOOK_POSTINSTALL or NSIS_HOOK_PREUNINSTALL. Pass
// the channel-specific hook defines and the hooks.nsh include directory
// through preinstallSection, which the custom template inserts before
// including hooks.nsh.
function nsisHookSettings(identity, hooksDir) {
  const cliCommandName = identity.name
  const menuVerbKey = identity.enableSystemIntegration ? identity.productName : identity.name
  const definitions = [
    `!define PRODUCT_NAME "${escapeNsisString(identity.productName)}"`,
    `!define APP_IDENTIFIER "${escapeNsisString(identity.identifier)}"`,
    `!define MAIN_BINARY_NAME "${escapeNsisString(identity.mainBinary)}"`,
    `!define MANUFACTURER "${escapeNsisString(identity.publisher)}"`,
    `!define CLI_COMMAND_NAME "${escapeNsisString(cliCommandName)}"`,
    `!define MENU_VERB_KEY "${escapeNsisString(menuVerbKey)}"`,
    `!define ENABLE_SYSTEM_INTEGRATION ${identity.enableSystemIntegration ? 1 : 0}`,
    `!addincludedir "${escapeNsisString(hooksDir)}"`,
  ]
  return definitions.join("\n")
}

function resolveSigningIdentity(signingIdentity) {
  const explicit = typeof signingIdentity === "string" ? signingIdentity.trim() : ""
  if (explicit) {
    return explicit
  }
  const fromEnvironment = process.env.APPLE_SIGNING_IDENTITY?.trim()
  return fromEnvironment || "-"
}

// macOS blocks local-network access unless Info.plist explains it. The Tauri
// build ships the same file (tauri.conf.json bundle.macOS.infoPlist), so a
// GPUI package without it would fail to open SSH and SFTP sessions to hosts on
// the LAN.
function verifyInfoPlist(path) {
  if (!existsSync(path)) {
    throw new Error(
      `macOS Info.plist not found at ${path}. ` +
        "Pass an existing file with --info-plist or check the checkout."
    )
  }
  const contents = readFileSync(path, "utf8")
  const declaration =
    /<key>\s*NSLocalNetworkUsageDescription\s*<\/key>\s*<string>([\s\S]*?)<\/string>/.exec(contents)
  if (!declaration || !declaration[1].trim()) {
    throw new Error(
      `${path} does not declare NSLocalNetworkUsageDescription, ` +
        "so macOS would block local network sessions."
    )
  }
}

/**
 * Builds the cargo-packager 0.11.8 configuration for one target.
 *
 * @param {object} options
 * @param {"macos"|"windows"|"linux"} options.platform
 * @param {"aarch64"|"x86_64"} options.arch
 * @param {string} options.version
 * @param {string} options.stageDir directory holding the main binary and resources
 * @param {string} options.outDir directory the packages are written to
 * @param {"production"|"gpui-dev"} [options.channel]
 * @param {string|string[]|null} [options.formats] override for the platform defaults
 * @param {string|null} [options.rpmRelease] explicit RPM release tag
 * @param {string|null} [options.signingIdentity] macOS signing identity override
 * @param {string|null} [options.infoPlistPath] macOS Info.plist override
 * @param {string} [options.rootDir] checkout root, overridable for tests
 * @returns {object} a configuration cargo-packager accepts with --config
 */
export function buildPackagerConfig({
  platform,
  arch,
  version,
  stageDir,
  outDir,
  channel = "production",
  formats = null,
  rpmRelease = null,
  signingIdentity = null,
  infoPlistPath = null,
  rootDir = REPOSITORY_ROOT,
} = {}) {
  const identity = CHANNELS[channel]
  if (!identity) {
    throw new Error(
      `Unknown channel: ${channel ?? "(none)"}. Use ${Object.keys(CHANNELS).join(" or ")}.`
    )
  }
  if (!version) {
    throw new Error("A package version is required.")
  }
  if (!stageDir) {
    throw new Error("A staging directory is required.")
  }
  if (!outDir) {
    throw new Error("An output directory is required.")
  }

  const targetTriple = resolveTargetTriple(platform, arch)
  const selectedFormats = resolveFormats(platform, formats)
  const root = resolve(rootDir)
  const staging = resolve(stageDir)
  const parsedVersion = splitVersion(version)
  const resolved = resolveRpmVersion({ parsedVersion, formats: selectedFormats, rpmRelease })

  const config = {
    name: identity.name,
    productName: identity.productName,
    version: resolved.version,
    identifier: identity.identifier,
    publisher: identity.publisher,
    licenseFile: join(root, "LICENSE"),
    description: DESCRIPTIONS[channel],
    formats: selectedFormats,
    outDir: resolve(outDir),
    binariesDir: staging,
    binaries: [{ path: identity.mainBinary, main: true }],
    targetTriple,
    icons: [],
    resources: [],
  }

  if (platform === "windows") {
    const icons = join(root, "crates", "tterm-gpui", "resources", "icons")
    const nsisDir = join(root, "scripts", "packaging", "gpui", "windows")
    config.icons = [join(icons, "icon.ico")]
    // ConPTY ships next to the executable, like tauri.windows.conf.json's
    // bundle.resources does, plus the notices every package has to carry.
    config.resources = WINDOWS_RESOURCE_FILES.map((file) => ({
      src: join(staging, file),
      target: file,
    }))
    config.nsis = {
      installMode: "currentUser",
      languages: ["English"],
      installerIcon: join(icons, "icon.ico"),
      template: join(nsisDir, "installer.nsi"),
      preinstallSection: nsisHookSettings(identity, nsisDir),
    }
  } else if (platform === "macos") {
    const icons = join(root, "crates", "tterm-gpui", "resources", "icons")
    const plistPath = infoPlistPath
      ? resolve(infoPlistPath)
      : join(root, "crates", "tterm-gpui", "resources", "Info.plist")
    verifyInfoPlist(plistPath)
    config.icons = [join(icons, "icon.icns")]
    config.resources = [thirdPartyNoticesResource(staging)]
    config.macos = {
      signingIdentity: resolveSigningIdentity(signingIdentity),
      infoPlistPath: plistPath,
    }
  } else {
    const icons = join(root, "crates", "tterm-gpui", "resources", "icons", "linux")
    config.icons = LINUX_ICON_SIZES.map((size) => join(icons, `${size}x${size}.png`))
    config.resources = [thirdPartyNoticesResource(staging)]
    if (selectedFormats.includes("deb")) {
      config.deb = { depends: [...LINUX_DEB_DEPENDS] }
    }
    if (selectedFormats.includes("rpm")) {
      config.rpm = {
        depends: [...LINUX_RPM_DEPENDS],
        // Existing RPM packages shipped with epoch 1; dropping to 0 would
        // block upgrades from the older prerelease builds.
        epoch: 1,
        ...(resolved.release ? { release: resolved.release } : {}),
      }
    }
  }

  return config
}

/**
 * Returns the file name a package of this target is expected to have. The
 * patterns match UPDATER_ARTIFACTS in .github/scripts/build-updater-manifest.mjs,
 * which fails a release when a platform produces no file matching its pattern.
 */
export function expectedUpdaterArtifactName({
  productName,
  version,
  platform,
  arch,
  format,
  rpmRelease = null,
} = {}) {
  if (!productName) {
    throw new Error("A product name is required.")
  }
  if (!version) {
    throw new Error("A package version is required.")
  }
  resolveTargetTriple(platform, arch)
  const parsedVersion = splitVersion(version)
  const normalizedFormat = String(format ?? "")
    .trim()
    .toLowerCase()

  if (platform === "macos") {
    const archName = arch === "aarch64" ? "aarch64" : "x64"
    if (normalizedFormat === "app" || normalizedFormat === "app.tar.gz") {
      return `${productName}_${archName}.app.tar.gz`
    }
    if (normalizedFormat === "dmg") {
      return `${productName}_${parsedVersion.version}_${archName}.dmg`
    }
    throw new Error(`Unsupported macos format: ${format ?? "(none)"}. Use app, app.tar.gz or dmg.`)
  }

  if (platform === "windows") {
    if (normalizedFormat === "nsis") {
      return `${productName}_${parsedVersion.version}_x64-setup.exe`
    }
    throw new Error(`Unsupported windows format: ${format ?? "(none)"}. Use nsis.`)
  }

  if (normalizedFormat === "appimage") {
    return `${productName}_${parsedVersion.version}_amd64.AppImage`
  }
  if (normalizedFormat === "deb") {
    return `${productName}_${parsedVersion.version}_amd64.deb`
  }
  if (normalizedFormat === "rpm") {
    const release = normalizeRelease(rpmRelease) ?? parsedVersion.prerelease ?? "1"
    return `${productName}-${parsedVersion.base}-${release}.x86_64.rpm`
  }
  throw new Error(`Unsupported linux format: ${format ?? "(none)"}. Use appimage, deb or rpm.`)
}

function requireChoice(flag, value, choices) {
  if (!choices.includes(value)) {
    throw new Error(`${flag} must be one of ${choices.join(", ")}; got ${value}.`)
  }
  return value
}

/**
 * Parses the arguments after the script path. Missing required options are
 * left null for main to report together with the usage text; unknown options
 * and invalid values fail here.
 */
export function parseCliArgs(argv) {
  const args = Array.isArray(argv) ? argv : []
  const options = {
    platform: null,
    arch: null,
    version: null,
    stageDir: null,
    outDir: null,
    channel: "production",
    out: null,
    rpmRelease: null,
    formats: null,
    signingIdentity: null,
    infoPlistPath: null,
    help: false,
  }

  for (let index = 0; index < args.length; index += 1) {
    const arg = String(args[index])
    if (arg === "--help" || arg === "-h") {
      options.help = true
      return options
    }

    const equals = arg.indexOf("=")
    const flag = equals === -1 ? arg : arg.slice(0, equals)
    const key = CLI_FLAGS.get(flag)
    if (!key) {
      throw new Error(`Unknown option: ${arg}`)
    }

    let value = equals === -1 ? undefined : arg.slice(equals + 1)
    if (value === undefined) {
      value = args[index + 1]
      if (value === undefined) {
        throw new Error(`${flag} needs a value`)
      }
      index += 1
      value = String(value)
    }
    if (value === "") {
      throw new Error(`${flag} needs a value`)
    }

    switch (key) {
      case "platform":
        options.platform = requireChoice(flag, value, Object.keys(TARGET_TRIPLES))
        break
      case "arch":
        options.arch = requireChoice(flag, value, ["aarch64", "x86_64"])
        break
      case "channel":
        options.channel = requireChoice(flag, value, Object.keys(CHANNELS))
        break
      case "formats":
        options.formats = normalizeFormats(value)
        break
      default:
        options[key] = value
    }
  }

  return options
}

function writeConfig(config, outputPath) {
  const absolute = resolve(outputPath)
  mkdirSync(dirname(absolute), { recursive: true })
  writeFileSync(absolute, `${JSON.stringify(config, null, 2)}\n`, "utf8")
  return absolute
}

function main() {
  let options
  try {
    options = parseCliArgs(process.argv.slice(2))
  } catch (error) {
    console.error(`[packager-config] ${error.message}`)
    console.error("Run with --help for usage.")
    process.exitCode = 2
    return
  }
  if (options.help) {
    process.stdout.write(`${USAGE}\n`)
    return
  }

  const missing = REQUIRED_FLAGS.filter(([key]) => !options[key]).map(([, flag]) => flag)
  if (missing.length > 0) {
    console.error(`[packager-config] missing required option(s): ${missing.join(", ")}`)
    console.error("Run with --help for usage.")
    process.exitCode = 2
    return
  }

  let config
  try {
    config = buildPackagerConfig({
      platform: options.platform,
      arch: options.arch,
      version: options.version,
      stageDir: options.stageDir,
      outDir: options.outDir,
      channel: options.channel,
      formats: options.formats,
      rpmRelease: options.rpmRelease,
      signingIdentity: options.signingIdentity,
      infoPlistPath: options.infoPlistPath,
    })
  } catch (error) {
    console.error(`[packager-config] ${error.message}`)
    process.exitCode = 1
    return
  }

  if (options.out) {
    const written = writeConfig(config, options.out)
    console.error(`[packager-config] wrote ${written}`)
  } else {
    process.stdout.write(`${JSON.stringify(config, null, 2)}\n`)
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  main()
}
