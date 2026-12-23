#!/usr/bin/env node
// Validates the GPUI release contract before any package build and verifies
// the files uploaded by the release workflow. It shares the identity, naming
// and target rules with packager-config.mjs, rpm.mjs and the updater manifest
// builder so a missing resource or a renamed artifact fails before packaging.

import { readFileSync, statSync } from "node:fs"
import { join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"

import { buildUpdaterManifest } from "../../../.github/scripts/build-updater-manifest.mjs"
import {
  CHANNELS,
  LINUX_DEB_DEPENDS,
  LINUX_RPM_DEPENDS,
  buildPackagerConfig,
  expectedUpdaterArtifactName,
} from "./packager-config.mjs"
import { createRpmPlan } from "./rpm.mjs"

const SCRIPT_DIR = fileURLToPath(new URL(".", import.meta.url))
const DEFAULT_ROOT = resolve(SCRIPT_DIR, "..", "..", "..")

/** The four platform/architecture targets every release builds. */
export const RELEASE_TARGETS = [
  { platform: "macos", arch: "aarch64", targetTriple: "aarch64-apple-darwin" },
  { platform: "macos", arch: "x86_64", targetTriple: "x86_64-apple-darwin" },
  { platform: "windows", arch: "x86_64", targetTriple: "x86_64-pc-windows-msvc" },
  { platform: "linux", arch: "x86_64", targetTriple: "x86_64-unknown-linux-gnu" },
]

/** The six artifacts the updater manifest requires, with their signatures. */
export const UPDATER_ARTIFACT_SPECS = [
  { platform: "macos", arch: "aarch64", format: "app.tar.gz" },
  { platform: "macos", arch: "x86_64", format: "app.tar.gz" },
  { platform: "windows", arch: "x86_64", format: "nsis" },
  { platform: "linux", arch: "x86_64", format: "appimage" },
  { platform: "linux", arch: "x86_64", format: "deb" },
  { platform: "linux", arch: "x86_64", format: "rpm" },
]

const MANIFEST_PLATFORM_KEYS = [
  "darwin-aarch64",
  "darwin-aarch64-app",
  "darwin-x86_64",
  "darwin-x86_64-app",
  "linux-x86_64",
  "linux-x86_64-appimage",
  "linux-x86_64-deb",
  "linux-x86_64-rpm",
  "windows-x86_64",
  "windows-x86_64-nsis",
]

const NSIS_0_11_8_KEYS = new Set([
  "compression",
  "template",
  "preinstallSection",
  "headerImage",
  "sidebarImage",
  "installerIcon",
  "installMode",
  "languages",
  "customLanguageFiles",
  "displayLanguageSelector",
  "appdataPaths",
])

const WINDOWS_RESOURCE_TARGETS = [
  "conpty.dll",
  "OpenConsole.exe",
  "conpty-LICENSE.txt",
  "THIRD-PARTY-NOTICES.txt",
]

function isNonEmptyFile(path) {
  try {
    const stat = statSync(path)
    return stat.isFile() && stat.size > 0
  } catch {
    return false
  }
}

function expectedUpdaterName(productName, version, platform, arch, format) {
  return expectedUpdaterArtifactName({ productName, version, platform, arch, format })
}

/** Returns every file a platform's packaging script must produce. */
export function expectedPlatformArtifacts({ version, channel, platform, arch }) {
  const identity = CHANNELS[channel]
  if (!identity) {
    throw new Error(`Unknown channel: ${channel ?? "(none)"}.`)
  }
  if (platform === "macos") {
    return [
      expectedUpdaterName(identity.productName, version, platform, arch, "app.tar.gz"),
      expectedUpdaterName(identity.productName, version, platform, arch, "dmg"),
    ]
  }
  if (platform === "windows") {
    return [expectedUpdaterName(identity.productName, version, platform, arch, "nsis")]
  }
  if (platform === "linux") {
    return [
      expectedUpdaterName(identity.productName, version, platform, arch, "appimage"),
      expectedUpdaterName(identity.productName, version, platform, arch, "deb"),
      expectedUpdaterName(identity.productName, version, platform, arch, "rpm"),
    ]
  }
  throw new Error(`Unsupported platform: ${platform}.`)
}

function signedUpdaterFormats(platform) {
  if (platform === "macos") return ["app.tar.gz"]
  if (platform === "windows") return ["nsis"]
  if (platform === "linux") return ["appimage", "deb", "rpm"]
  return []
}

/** Returns the six updater artifact names in manifest order. */
export function expectedUpdaterArtifacts({ version, channel }) {
  const identity = CHANNELS[channel]
  if (!identity) {
    throw new Error(`Unknown channel: ${channel ?? "(none)"}.`)
  }
  return UPDATER_ARTIFACT_SPECS.map(({ platform, arch, format }) =>
    expectedUpdaterName(identity.productName, version, platform, arch, format)
  )
}

function expectedDmgArtifacts({ version, channel }) {
  return RELEASE_TARGETS.filter((target) => target.platform === "macos").map((target) =>
    expectedUpdaterName(CHANNELS[channel].productName, version, "macos", target.arch, "dmg")
  )
}

function expectedReleaseFiles({ version, channel }) {
  const updater = expectedUpdaterArtifacts({ version, channel })
  return {
    updater,
    signatures: updater.map((artifact) => `${artifact}.sig`),
    dmgs: expectedDmgArtifacts({ version, channel }),
  }
}

function checkPackagerConfig({ config, target, identity, stageDir, problems }) {
  const where = `${target.platform}/${target.arch}`
  if (config.name !== identity.name) {
    problems.push(`${where}: package name ${config.name} does not match ${identity.name}.`)
  }
  if (config.productName !== identity.productName) {
    problems.push(
      `${where}: product name ${config.productName} does not match ${identity.productName}.`
    )
  }
  if (config.identifier !== identity.identifier) {
    problems.push(
      `${where}: identifier ${config.identifier} does not match ${identity.identifier}.`
    )
  }
  if (config.publisher !== identity.publisher) {
    problems.push(`${where}: publisher ${config.publisher} does not match ${identity.publisher}.`)
  }
  if (config.targetTriple !== target.targetTriple) {
    problems.push(
      `${where}: target triple ${config.targetTriple} does not match ${target.targetTriple}.`
    )
  }
  if (
    config.binaries.length !== 1 ||
    config.binaries[0].path !== identity.mainBinary ||
    config.binaries[0].main !== true
  ) {
    problems.push(`${where}: main binary must be ${identity.mainBinary}.`)
  }
  if (!config.binariesDir || resolve(config.binariesDir) !== resolve(stageDir)) {
    problems.push(`${where}: binaries directory must be ${resolve(stageDir)}.`)
  }
  for (const icon of config.icons) {
    if (!isNonEmptyFile(icon)) {
      problems.push(`${where}: missing or empty icon ${icon}.`)
    }
  }
  const expectedFormats = {
    macos: ["app", "dmg"],
    windows: ["nsis"],
    linux: ["appimage", "deb"],
  }[target.platform]
  const expectedResourceTargets =
    target.platform === "windows" ? WINDOWS_RESOURCE_TARGETS : ["THIRD-PARTY-NOTICES.txt"]
  if (JSON.stringify(config.formats) !== JSON.stringify(expectedFormats)) {
    problems.push(
      `${where}: formats ${JSON.stringify(config.formats)} do not match ${JSON.stringify(expectedFormats)}.`
    )
  }
  const resourceTargets = config.resources.map((resource) => resource.target)
  if (JSON.stringify(resourceTargets) !== JSON.stringify(expectedResourceTargets)) {
    problems.push(
      `${where}: resources ${JSON.stringify(resourceTargets)} do not match ` +
        `${JSON.stringify(expectedResourceTargets)}.`
    )
  }
  for (const resource of config.resources) {
    const expectedSource = resolve(stageDir, resource.target)
    if (!resource.src || resolve(resource.src) !== expectedSource) {
      problems.push(`${where}: resource ${resource.target} must be staged at ${expectedSource}.`)
    }
  }
}

function checkWindowsResources({ config, root, problems }) {
  const nsis = config.nsis ?? {}
  for (const key of Object.keys(nsis)) {
    if (!NSIS_0_11_8_KEYS.has(key)) {
      problems.push(`windows: unsupported cargo-packager 0.11.8 NSIS key ${key}.`)
    }
  }
  if ("installerHooks" in nsis) {
    problems.push("windows: NSIS config must not contain installerHooks for cargo-packager 0.11.8.")
  }
  if (!isNonEmptyFile(nsis.installerIcon)) {
    problems.push(`windows: missing installer icon ${nsis.installerIcon}.`)
  }
  if (!nsis.template || !isNonEmptyFile(nsis.template)) {
    problems.push(`windows: custom NSIS template is missing: ${nsis.template ?? "(none)"}.`)
    return
  }
  const template = readFileSync(nsis.template, "utf8")
  for (const marker of [
    '!include "hooks.nsh"',
    "!insertmacro NSIS_HOOK_POSTINSTALL",
    "!insertmacro NSIS_HOOK_PREUNINSTALL",
  ]) {
    if (!template.includes(marker)) {
      problems.push(`windows: NSIS template is missing ${marker}.`)
    }
  }
  const hooks = join(root, "scripts", "packaging", "gpui", "windows", "hooks.nsh")
  if (!isNonEmptyFile(hooks)) {
    problems.push(`windows: hooks.nsh is missing: ${hooks}.`)
  }
  const preinstall = String(nsis.preinstallSection ?? "")
  for (const marker of [
    "!define PRODUCT_NAME",
    "!define APP_IDENTIFIER",
    "!define MAIN_BINARY_NAME",
    "!define MANUFACTURER",
    "!define CLI_COMMAND_NAME",
    "!define MENU_VERB_KEY",
    "!define ENABLE_SYSTEM_INTEGRATION",
    "!addincludedir",
  ]) {
    if (!preinstall.includes(marker)) {
      problems.push(`windows: NSIS preinstallSection is missing ${marker}.`)
    }
  }
  for (const path of [
    join(root, "crates", "tterm-gpui", "resources", "conpty-LICENSE.txt"),
    join(root, "scripts", "prepare-conpty.ps1"),
  ]) {
    if (!isNonEmptyFile(path)) {
      problems.push(`windows: required resource is missing: ${path}.`)
    }
  }
}

function checkLinuxContract({
  config,
  root,
  version,
  channel,
  arch,
  stageDir,
  outDir,
  workDir,
  problems,
}) {
  if (!config.deb || JSON.stringify(config.deb.depends) !== JSON.stringify(LINUX_DEB_DEPENDS)) {
    problems.push("linux: deb dependencies do not match LINUX_DEB_DEPENDS.")
  }
  if (config.rpm) {
    problems.push("linux: AppImage/deb cargo-packager config must not include the RPM backend.")
  }
  const rpmStageDir = stageDir ?? join(root, "target", "gpui-packaging-preflight", "linux-stage")
  const rpmOutDir = outDir ?? join(root, "target", "gpui-packaging-preflight", "linux-out")
  const rpmWorkDir = workDir ?? join(root, "target", "gpui-packaging-preflight", "rpmbuild")
  let rpmConfig
  try {
    rpmConfig = buildPackagerConfig({
      platform: "linux",
      arch,
      version,
      stageDir: rpmStageDir,
      outDir: rpmOutDir,
      channel,
      formats: ["rpm"],
      rootDir: root,
    })
  } catch (error) {
    problems.push(`linux: RPM configuration failed: ${error.message}`)
    return
  }
  if (JSON.stringify(rpmConfig.rpm?.depends) !== JSON.stringify(LINUX_RPM_DEPENDS)) {
    problems.push("linux: RPM dependencies do not match LINUX_RPM_DEPENDS.")
  }
  if (rpmConfig.rpm?.epoch !== 1) {
    problems.push(`linux: RPM epoch must be 1, got ${rpmConfig.rpm?.epoch}.`)
  }
  let plan
  try {
    plan = createRpmPlan({
      version,
      arch,
      channel,
      stageDir: rpmStageDir,
      outDir: rpmOutDir,
      workDir: rpmWorkDir,
      rootDir: root,
    })
  } catch (error) {
    problems.push(`linux: RPM plan failed: ${error.message}`)
    return
  }
  const expected = expectedUpdaterName(CHANNELS[channel].productName, version, "linux", arch, "rpm")
  if (plan.expectedArtifact !== expected) {
    problems.push(`linux: RPM output ${plan.expectedArtifact} does not match ${expected}.`)
  }
  if (plan.epoch !== 1) {
    problems.push(`linux: RPM plan epoch must be 1, got ${plan.epoch}.`)
  }
  if (!plan.release) {
    problems.push("linux: RPM release is empty.")
  }
  for (const dependency of LINUX_RPM_DEPENDS) {
    if (!plan.spec.includes(`Requires: ${dependency}`)) {
      problems.push(`linux: RPM spec is missing Requires: ${dependency}.`)
    }
  }
  for (const fragment of [
    `Name: ${CHANNELS[channel].name}`,
    `Version: ${plan.config.version}`,
    `Release: ${plan.release}`,
    `Epoch: ${plan.epoch}`,
    "License: MIT",
    `/usr/bin/${CHANNELS[channel].mainBinary}`,
    `/usr/lib/${CHANNELS[channel].name}/THIRD-PARTY-NOTICES.txt`,
    `/usr/share/applications/${CHANNELS[channel].name}.desktop`,
  ]) {
    if (!plan.spec.includes(fragment)) {
      problems.push(`linux: RPM spec is missing ${fragment}.`)
    }
  }
  const emptyTag = plan.spec
    .split(/\r?\n/)
    .find((line) => /^(?:Name|Version|Release|Epoch|Summary|License|Packager):\s*$/.test(line))
  if (emptyTag) {
    problems.push(`linux: RPM spec has an empty header tag (${emptyTag.trim()}).`)
  }
  if (plan.rpmbuild.command === "cargo-packager") {
    problems.push("linux: RPM must be built by rpmbuild, not cargo-packager.")
  }
}

function checkManifestContract({ version, channel, problems }) {
  const expected = expectedReleaseFiles({ version, channel })
  if (expected.updater.length !== 6 || new Set(expected.updater).size !== 6) {
    problems.push("release contract does not describe exactly six unique updater artifacts.")
    return
  }
  if (new Set(expected.dmgs).size !== 2) {
    problems.push("release contract does not describe exactly two unique macOS DMG artifacts.")
  }
  const assetNames = [...expected.updater, ...expected.signatures, ...expected.dmgs]
  try {
    const manifest = buildUpdaterManifest({
      releaseTag: `v${version}`,
      repository: "owner/repository",
      releaseNotes: "GPUI preflight",
      pubDate: "2026-01-01T00:00:00.000Z",
      assetNames,
      readSignature: (name) => `preflight signature for ${name}`,
    })
    const keys = Object.keys(manifest.platforms).sort()
    if (JSON.stringify(keys) !== JSON.stringify([...MANIFEST_PLATFORM_KEYS].sort())) {
      problems.push(
        `manifests platform keys ${JSON.stringify(keys)} do not match the updater contract.`
      )
    }
  } catch (error) {
    problems.push(`updater manifest contract failed: ${error.message}`)
  }
}

function checkScripts({ root, problems }) {
  const linuxPath = join(root, "scripts", "packaging", "gpui", "build-linux.sh")
  if (!isNonEmptyFile(linuxPath)) {
    problems.push(`packaging script is missing: ${linuxPath}.`)
  } else {
    const linuxScript = readFileSync(linuxPath, "utf8")
    if (!linuxScript.includes("node scripts/packaging/gpui/rpm.mjs")) {
      problems.push("build-linux.sh must build RPM through rpm.mjs.")
    }
    if (!linuxScript.includes("--formats appimage,deb")) {
      problems.push("build-linux.sh must keep AppImage and deb on cargo-packager.")
    }
    if (linuxScript.includes("--formats rpm")) {
      problems.push("build-linux.sh must not pass rpm to cargo-packager.")
    }
  }
  for (const [name, flags] of [
    ["build-linux.sh", ["--preflight", "--dry-run", "--require-signing"]],
    ["build-macos.sh", ["--preflight", "--dry-run", "--require-signing"]],
    ["build-windows.ps1", ["-Preflight", "-DryRun", "-RequireSigning"]],
  ]) {
    const path = join(root, "scripts", "packaging", "gpui", name)
    if (!isNonEmptyFile(path)) {
      problems.push(`packaging script is missing: ${path}.`)
      continue
    }
    const contents = readFileSync(path, "utf8")
    for (const flag of flags) {
      if (!contents.includes(flag)) {
        problems.push(`${name} does not support ${flag}.`)
      }
    }
    checkBuildIdentityPropagation(name, contents, problems)
  }
}

function checkBuildIdentityPropagation(name, contents, problems) {
  const versionName = "TTERM_APP_VERSION"
  const channelName = "TTERM_APP_CHANNEL"
  const cargoIndex = contents.indexOf("cargo build --locked --workspace --profile dist")
  if (cargoIndex < 0) {
    problems.push(`${name} does not invoke cargo build.`)
    return
  }
  const expected =
    name.endsWith(".sh")
      ? [`${versionName}="$VERSION"`, `${channelName}="$CHANNEL"`]
      : [`$env:${versionName} = $Version`, `$env:${channelName} = $Channel`]
  for (const assignment of expected) {
    const index = contents.indexOf(assignment)
    if (index < 0 || index > cargoIndex) {
      problems.push(`${name} does not pass ${assignment} to cargo build.`)
    }
  }
}

function checkTargetContract({
  target,
  version,
  channel,
  identity,
  root,
  stageDir,
  outDir,
  problems,
}) {
  let config
  try {
    config = buildPackagerConfig({
      platform: target.platform,
      arch: target.arch,
      version,
      stageDir,
      outDir,
      channel,
      rootDir: root,
    })
  } catch (error) {
    problems.push(`${target.platform}/${target.arch}: ${error.message}`)
    return null
  }
  checkPackagerConfig({ config, target, identity, stageDir, problems })

  if (target.platform === "macos") {
    if (!config.macos?.infoPlistPath || !isNonEmptyFile(config.macos.infoPlistPath)) {
      problems.push("macos: Info.plist is missing.")
    }
    if (
      !isNonEmptyFile(join(root, "scripts", "packaging", "gpui", "gen-third-party-notices.mjs"))
    ) {
      problems.push("third-party notice generator is missing.")
    }
  } else if (target.platform === "windows") {
    checkWindowsResources({ config, root, problems })
  } else if (target.platform === "linux") {
    checkLinuxContract({
      config,
      root,
      version,
      channel,
      arch: target.arch,
      stageDir,
      outDir,
      problems,
    })
    if (!isNonEmptyFile(join(root, "scripts", "packaging", "gpui", "rpm.mjs"))) {
      problems.push("linux: rpm.mjs is missing.")
    }
  }

  for (const artifact of expectedPlatformArtifacts({
    version,
    channel,
    platform: target.platform,
    arch: target.arch,
  })) {
    if (!artifact || artifact.includes("undefined")) {
      problems.push(`${target.platform}/${target.arch}: invalid output name ${artifact}.`)
    }
  }
  return config
}

function stagedBinaryPath(config, target, binary) {
  const needsExe = target.platform === "windows" && !binary.path.toLowerCase().endsWith(".exe")
  return resolve(config.binariesDir, needsExe ? `${binary.path}.exe` : binary.path)
}

function checkStagedInputs({ config, target, problems }) {
  const where = `${target.platform}/${target.arch}`
  for (const binary of config.binaries) {
    const path = stagedBinaryPath(config, target, binary)
    if (!isNonEmptyFile(path)) {
      problems.push(`${where}: staged main binary is missing or empty: ${path}.`)
    }
  }
  for (const resource of config.resources) {
    if (!isNonEmptyFile(resource.src)) {
      problems.push(`${where}: staged resource is missing or empty: ${resource.src}.`)
    }
  }
}

/**
 * Runs every static preflight check for one version/channel: all four target
 * configs, resource paths, RPM plan, packaging scripts and the six-artifact
 * updater naming contract. It does not require a staging directory; staged
 * package inputs are checked by runPackageInputPreflight after a build.
 */
export function runReleasePreflight({
  version,
  channel = "production",
  rootDir = DEFAULT_ROOT,
} = {}) {
  if (!version) {
    throw new Error("A package version is required for the release preflight.")
  }
  const identity = CHANNELS[channel]
  if (!identity) {
    throw new Error(
      `Unknown channel: ${channel ?? "(none)"}. Use ${Object.keys(CHANNELS).join(" or ")}.`
    )
  }
  const root = resolve(rootDir)
  const problems = []
  const stageDir = join(root, "target", "gpui-packaging-preflight", "stage")
  const outDir = join(root, "target", "gpui-packaging-preflight", "out")

  for (const target of RELEASE_TARGETS) {
    checkTargetContract({
      target,
      version,
      channel,
      identity,
      root,
      stageDir,
      outDir,
      problems,
    })
  }

  const allPackageArtifacts = RELEASE_TARGETS.flatMap((target) =>
    expectedPlatformArtifacts({
      version,
      channel,
      platform: target.platform,
      arch: target.arch,
    })
  )
  if (new Set(allPackageArtifacts).size !== allPackageArtifacts.length) {
    problems.push("package output names collide across targets.")
  }
  checkManifestContract({ version, channel, problems })
  checkScripts({ root, problems })

  if (problems.length > 0) {
    throw new Error(`GPUI release preflight failed:\n- ${problems.join("\n- ")}`)
  }

  const releaseFiles = expectedReleaseFiles({ version, channel })
  return {
    ok: true,
    version,
    channel,
    targets: RELEASE_TARGETS.map((target) => ({ ...target })),
    updaterArtifacts: releaseFiles.updater,
    signatures: releaseFiles.signatures,
    dmgs: releaseFiles.dmgs,
  }
}

/**
 * Checks one target's config and the binary/resources already placed in its
 * staging directory by the platform build script. Throws with every missing
 * or empty staged input.
 */
export function runPackageInputPreflight({
  version,
  channel = "production",
  platform,
  arch,
  stageDir,
  outDir,
  rootDir = DEFAULT_ROOT,
} = {}) {
  if (!version) {
    throw new Error("A package version is required for the package input preflight.")
  }
  const identity = CHANNELS[channel]
  if (!identity) {
    throw new Error(
      `Unknown channel: ${channel ?? "(none)"}. Use ${Object.keys(CHANNELS).join(" or ")}.`
    )
  }
  const target = RELEASE_TARGETS.find((item) => item.platform === platform && item.arch === arch)
  if (!target) {
    throw new Error(`Unsupported release target: ${platform ?? "(none)"}/${arch ?? "(none)"}.`)
  }
  if (!stageDir) {
    throw new Error("A staging directory is required for the package input preflight.")
  }
  const root = resolve(rootDir)
  const staging = resolve(stageDir)
  const output = outDir ? resolve(outDir) : join(root, "target", "gpui-packaging-preflight", "out")
  const problems = []
  const config = checkTargetContract({
    target,
    version,
    channel,
    identity,
    root,
    stageDir: staging,
    outDir: output,
    problems,
  })
  if (config) {
    checkStagedInputs({ config, target, problems })
  }
  if (problems.length > 0) {
    throw new Error(`GPUI package input preflight failed:\n- ${problems.join("\n- ")}`)
  }
  const stagedInputs = [
    ...config.binaries.map((binary) => stagedBinaryPath(config, target, binary)),
    ...config.resources.map((resource) => resource.src),
  ]
  return {
    ok: true,
    version,
    channel,
    platform,
    arch,
    stageDir: staging,
    stagedInputs,
  }
}

/** Alias that names the check after the platform whose inputs it verifies. */
export const runPlatformPreflight = runPackageInputPreflight

/** Checks one platform's output directory before its workflow artifact upload. */
export function verifyPlatformArtifacts({
  platform,
  arch,
  version,
  channel = "production",
  packageDir,
  requireSignatures = true,
} = {}) {
  if (!packageDir) {
    throw new Error("A package directory is required.")
  }
  const identity = CHANNELS[channel]
  if (!identity) {
    throw new Error(`Unknown channel: ${channel ?? "(none)"}.`)
  }
  const target = RELEASE_TARGETS.find((item) => item.platform === platform && item.arch === arch)
  if (!target) {
    throw new Error(`Unsupported release target: ${platform ?? "(none)"}/${arch ?? "(none)"}.`)
  }
  const directory = resolve(packageDir)
  const required = expectedPlatformArtifacts({ version, channel, platform, arch })
  if (requireSignatures) {
    for (const format of signedUpdaterFormats(platform)) {
      required.push(
        `${expectedUpdaterName(identity.productName, version, platform, arch, format)}.sig`
      )
    }
  }
  const missing = required.filter((name) => !isNonEmptyFile(join(directory, name)))
  if (missing.length > 0) {
    throw new Error(
      `The ${platform}/${arch} package set is incomplete in ${directory}:\n- ${missing.join("\n- ")}`
    )
  }
  return { ok: true, platform, arch, files: required }
}

/** Checks a directory holding all downloaded workflow artifacts. */
export function verifyReleaseArtifacts({
  version,
  channel = "production",
  packageDir,
  includeDmg = false,
} = {}) {
  if (!packageDir) {
    throw new Error("A package directory is required.")
  }
  const expected = expectedReleaseFiles({ version, channel })
  const required = [...expected.updater, ...expected.signatures]
  if (includeDmg) {
    required.push(...expected.dmgs)
  }
  const directory = resolve(packageDir)
  const missing = required.filter((name) => !isNonEmptyFile(join(directory, name)))
  if (missing.length > 0) {
    throw new Error(
      `The release artifact set is incomplete in ${directory}:\n- ${missing.join("\n- ")}`
    )
  }
  return { ok: true, files: required }
}

/** Checks the asset names listed on a GitHub release before manifest publication. */
export function verifyReleaseAssetNames({
  version,
  channel = "production",
  assetNames,
  includeDmg = false,
} = {}) {
  if (!Array.isArray(assetNames)) {
    throw new Error("A release asset name list is required.")
  }
  const expected = expectedReleaseFiles({ version, channel })
  const required = [...expected.updater, ...expected.signatures]
  if (includeDmg) {
    required.push(...expected.dmgs)
  }
  const names = new Set(assetNames)
  const missing = required.filter((name) => !names.has(name))
  if (missing.length > 0) {
    throw new Error(`The release is missing required assets:\n- ${missing.join("\n- ")}`)
  }
  return { ok: true, files: required }
}

const USAGE = `Usage:
  node scripts/packaging/gpui/preflight.mjs --version <ver> [--channel production|gpui-dev]
  node scripts/packaging/gpui/preflight.mjs --version <ver> --channel <channel> \\
    --platform <platform> --arch <arch> --stage-dir <dir> [--out-dir <dir>]
  node scripts/packaging/gpui/preflight.mjs --version <ver> --channel <channel> \\
    --verify-platform <platform/arch> --package-dir <dir>
  node scripts/packaging/gpui/preflight.mjs --version <ver> --channel <channel> \\
    --verify-release --package-dir <dir> [--include-dmg]
  node scripts/packaging/gpui/preflight.mjs --version <ver> --channel <channel> \\
    --verify-asset-list <file> [--include-dmg]

Options:
  --version <ver>          Release version to validate (required).
  --channel <name>         production or gpui-dev (default: production).
  --root <dir>             Checkout root override for contract checks.
  --platform <name>        Package input preflight target platform.
  --arch <arch>            Package input preflight target architecture.
  --stage-dir <dir>        Staged binary/resource directory for package inputs.
  --out-dir <dir>          Package output directory for package inputs.
  --verify-platform <p/a>  Check one platform's package output directory.
  --verify-release         Check a directory of downloaded release artifacts.
  --verify-asset-list <f>  Check newline-separated GitHub release asset names.
  --include-dmg            Require the two macOS DMG files as well.
  --package-dir <dir>      Directory holding packaged artifacts.
  --json                   Print the result as JSON.
  --help                   Print this help and exit.`

/** Parses the CLI options without touching the filesystem. */
export function parsePreflightArgs(argv) {
  const args = Array.isArray(argv) ? argv : []
  const options = {
    version: null,
    channel: "production",
    rootDir: null,
    platform: null,
    arch: null,
    stageDir: null,
    outDir: null,
    verifyPlatform: null,
    verifyRelease: false,
    verifyAssetList: null,
    includeDmg: false,
    packageDir: null,
    json: false,
    help: false,
  }
  const valueFlags = new Map([
    ["--version", "version"],
    ["--channel", "channel"],
    ["--root", "rootDir"],
    ["--platform", "platform"],
    ["--arch", "arch"],
    ["--stage-dir", "stageDir"],
    ["--out-dir", "outDir"],
    ["--verify-platform", "verifyPlatform"],
    ["--verify-asset-list", "verifyAssetList"],
    ["--package-dir", "packageDir"],
  ])
  for (let index = 0; index < args.length; index += 1) {
    const arg = String(args[index])
    if (arg === "--help" || arg === "-h") {
      options.help = true
      return options
    }
    if (arg === "--verify-release") {
      options.verifyRelease = true
      continue
    }
    if (arg === "--include-dmg") {
      options.includeDmg = true
      continue
    }
    if (arg === "--json") {
      options.json = true
      continue
    }
    const equals = arg.indexOf("=")
    const flag = equals === -1 ? arg : arg.slice(0, equals)
    const key = valueFlags.get(flag)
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
    options[key] = value
  }
  if (!["production", "gpui-dev"].includes(options.channel)) {
    throw new Error(`--channel must be production or gpui-dev, got ${options.channel}.`)
  }
  return options
}

function main() {
  let options
  try {
    options = parsePreflightArgs(process.argv.slice(2))
  } catch (error) {
    console.error(`[gpui-preflight] ${error.message}`)
    console.error("Run with --help for usage.")
    process.exitCode = 2
    return
  }
  if (options.help) {
    process.stdout.write(`${USAGE}\n`)
    return
  }
  if (!options.version) {
    console.error("[gpui-preflight] --version is required.")
    process.exitCode = 2
    return
  }

  try {
    let result
    if (options.verifyPlatform) {
      const [platform, arch, extra] = options.verifyPlatform.split("/")
      if (!platform || !arch || extra) {
        throw new Error("--verify-platform must use <platform>/<arch>, for example macos/aarch64.")
      }
      result = verifyPlatformArtifacts({
        platform,
        arch,
        version: options.version,
        channel: options.channel,
        packageDir: options.packageDir,
      })
    } else if (options.verifyRelease) {
      result = verifyReleaseArtifacts({
        version: options.version,
        channel: options.channel,
        packageDir: options.packageDir,
        includeDmg: options.includeDmg,
      })
    } else if (options.verifyAssetList) {
      const names = readFileSync(resolve(options.verifyAssetList), "utf8")
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean)
      result = verifyReleaseAssetNames({
        version: options.version,
        channel: options.channel,
        assetNames: names,
        includeDmg: options.includeDmg,
      })
    } else if (options.platform || options.arch || options.stageDir || options.outDir) {
      if (!options.platform || !options.arch) {
        throw new Error("--platform and --arch are required for the package input preflight.")
      }
      if (!options.stageDir) {
        throw new Error("--stage-dir is required for the package input preflight.")
      }
      result = runPackageInputPreflight({
        version: options.version,
        channel: options.channel,
        platform: options.platform,
        arch: options.arch,
        stageDir: options.stageDir,
        outDir: options.outDir,
        rootDir: options.rootDir || DEFAULT_ROOT,
      })
    } else {
      result = runReleasePreflight({
        version: options.version,
        channel: options.channel,
        rootDir: options.rootDir || DEFAULT_ROOT,
      })
    }
    if (options.json) {
      process.stdout.write(`${JSON.stringify(result, null, 2)}\n`)
    } else if (result.files) {
      process.stdout.write(`GPUI package verification passed: ${result.files.length} files.\n`)
    } else if (result.stagedInputs) {
      process.stdout.write(
        `GPUI package input preflight passed for ${result.platform}/${result.arch}: ` +
          `${result.stagedInputs.length} staged inputs.\n`
      )
    } else {
      process.stdout.write(
        `GPUI release preflight passed for ${result.version} (${result.channel}): ` +
          `${result.targets.length} targets, ${result.updaterArtifacts.length} updater artifacts with signatures.\n`
      )
    }
  } catch (error) {
    console.error(`[gpui-preflight] ${error.message}`)
    process.exitCode = 1
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  main()
}
