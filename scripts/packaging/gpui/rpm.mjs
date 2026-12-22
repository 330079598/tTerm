#!/usr/bin/env node
// Renders the RPM spec and drives the system rpmbuild. cargo-packager 0.11.8
// has no RPM backend, so packager-config.mjs supplies the product identity,
// version/release split, epoch, dependencies and updater artifact name while
// this script builds the package with the rpmbuild installed by the rpm
// package on Ubuntu.
//
//   node scripts/packaging/gpui/rpm.mjs \
//     --version 0.8.3-beta.1 --channel production --arch x86_64 \
//     --stage-dir staging --out-dir packages --work-dir rpmbuild

import { spawnSync } from "node:child_process"
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  rmSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs"
import { basename, dirname, join, posix, resolve } from "node:path"
import { pathToFileURL } from "node:url"

import { buildPackagerConfig, expectedUpdaterArtifactName } from "./packager-config.mjs"

const DEFAULT_ARCH = "x86_64"
const DEFAULT_CHANNEL = "production"
const DEFAULT_LICENSE = "MIT"
const DEFAULT_RELEASE = "1"
const DEFAULT_RPMBUILD = "rpmbuild"

const USAGE = `Usage: node scripts/packaging/gpui/rpm.mjs [options]

Builds the Linux RPM with the system rpmbuild.

Options:
  --arch x86_64                    Target architecture (default: x86_64).
  --version <ver>                  Package version (required).
  --channel production|gpui-dev    Product identity (default: production).
  --stage-dir <dir>                Staged binary and resources (required).
  --out-dir <dir>                  Directory for the resulting RPM (required).
  --work-dir <dir>                 rpmbuild topdir and generated files (required).
  --spec <path>                    Override the generated spec path.
  --desktop-file <path>            Override the generated desktop entry path.
  --rpm-release <rel>              RFC 822 RPM release override.
  --rpmbuild-bin <path>            rpmbuild binary (default: rpmbuild).
  --dry-run                        Write the spec and print the command as JSON.
  --preflight                      Check inputs and rpmbuild without building.
  --help                           Print this help and exit.`

function escapeRpmValue(value) {
  return String(value ?? "")
    .replace(/\r?\n/g, " ")
    .replace(/%/g, "%%")
}

function shellQuote(value) {
  const text = String(value)
  if (/^[A-Za-z0-9_./:@%+=,-]+$/.test(text)) {
    return text
  }
  return `'${text.replace(/'/g, "'\\''")}'`
}

function rpmFileListPath(path) {
  const value = escapeRpmValue(path)
  if (/[\s"]/u.test(value)) {
    return `"${value.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`
  }
  return value
}

function escapeDesktopValue(value) {
  return String(value ?? "")
    .replace(/\\/g, "\\\\")
    .replace(/\r?\n/g, "\\n")
    .replace(/%/g, "%%")
}

function desktopExecValue(binaryPath) {
  const escaped = escapeDesktopValue(binaryPath)
  if (/[\s"'\\$`]/u.test(binaryPath)) {
    return `"${escaped.replace(/([\\"`$])/g, "\\$1")}"`
  }
  return escaped
}

function iconSize(iconPath) {
  const match = /^(\d+)x(\d+)(@2x)?\.png$/.exec(basename(iconPath))
  if (!match) {
    return null
  }
  const scale = match[3] ? 2 : 1
  return `${Number(match[1]) * scale}x${Number(match[2]) * scale}`
}

function renderDesktopEntry(config, mainBinary) {
  return [
    "[Desktop Entry]",
    "Type=Application",
    `Name=${escapeDesktopValue(config.productName)}`,
    `Comment=${escapeDesktopValue(config.description)}`,
    `Exec=${desktopExecValue(mainBinary)}`,
    `Icon=${escapeDesktopValue(config.name)}`,
    "Terminal=false",
    "Categories=Network;Utility;TerminalEmulator;",
    "",
  ].join("\n")
}

/**
 * Renders the RPM spec for one prepared build plan. The files are installed
 * from the staging/work directories by absolute path instead of copying them
 * into SOURCES, so rpmbuild -bb only needs the spec and the topdir.
 */
export function renderRpmSpec(plan) {
  const { config, release, epoch, binary, resources, icons, desktop } = plan
  const lines = [
    "%global debug_package %{nil}",
    "%global __os_install_post %{nil}",
    "",
    `Name: ${escapeRpmValue(config.name)}`,
    `Version: ${escapeRpmValue(config.version)}`,
    `Release: ${escapeRpmValue(release)}`,
    `Epoch: ${escapeRpmValue(epoch)}`,
    `Summary: ${escapeRpmValue(config.description)}`,
    `License: ${escapeRpmValue(config.license || DEFAULT_LICENSE)}`,
    `Packager: ${escapeRpmValue(config.publisher)}`,
    "AutoReqProv: no",
    "",
    ...config.rpm.depends.map((dependency) => `Requires: ${escapeRpmValue(dependency)}`),
    "",
    "%description",
    escapeRpmValue(config.description),
    "",
    "%prep",
    "%build",
    "%install",
  ]

  const buildrootPath = (path) => `%{buildroot}${escapeRpmValue(path)}`
  const installDirectory = (path) => {
    lines.push(`install -d -- ${shellQuote(buildrootPath(path))}`)
  }
  const installFile = (source, destination, mode) => {
    lines.push(
      `install -m ${mode} -- ${shellQuote(escapeRpmValue(source))} ` +
        shellQuote(buildrootPath(destination))
    )
  }

  installDirectory(posix.dirname(binary.installPath))
  installFile(binary.src, binary.installPath, "0755")

  for (const resource of resources) {
    installDirectory(posix.dirname(resource.installPath))
    installFile(resource.src, resource.installPath, "0644")
  }

  installDirectory(posix.dirname(desktop.installPath))
  installFile(desktop.src, desktop.installPath, "0644")

  for (const icon of icons) {
    installDirectory(posix.dirname(icon.installPath))
    installFile(icon.src, icon.installPath, "0644")
  }

  const ownedDirectories = [
    ...new Set(resources.map((resource) => posix.dirname(resource.installPath))),
  ]
  const fileEntries = [
    `%attr(0755,root,root) ${rpmFileListPath(binary.installPath)}`,
    ...resources.map(
      (resource) => `%attr(0644,root,root) ${rpmFileListPath(resource.installPath)}`
    ),
    `%attr(0644,root,root) ${rpmFileListPath(desktop.installPath)}`,
    ...icons.map((icon) => `%attr(0644,root,root) ${rpmFileListPath(icon.installPath)}`),
  ]

  lines.push("")
  lines.push("%files")
  lines.push("%defattr(-,root,root,-)")
  for (const directory of ownedDirectories) {
    lines.push(`%dir ${rpmFileListPath(directory)}`)
  }
  lines.push(...fileEntries)
  lines.push("")

  return lines.join("\n")
}

/**
 * Resolves one RPM build from the same packager-config metadata used by the
 * AppImage and deb passes. Rendering the spec and command does not touch the
 * filesystem, so tests can inspect both on non-Linux hosts.
 */
export function createRpmPlan({
  version,
  arch = DEFAULT_ARCH,
  channel = DEFAULT_CHANNEL,
  stageDir,
  outDir,
  workDir,
  specPath = null,
  desktopPath = null,
  rpmRelease = null,
  rpmbuildBin = DEFAULT_RPMBUILD,
  rootDir,
} = {}) {
  if (!version) {
    throw new Error("A package version is required.")
  }
  if (!stageDir) {
    throw new Error("A staging directory is required.")
  }
  if (!outDir) {
    throw new Error("An output directory is required.")
  }
  if (!workDir) {
    throw new Error("An rpmbuild work directory is required.")
  }

  const config = buildPackagerConfig({
    platform: "linux",
    arch,
    version,
    stageDir,
    outDir,
    channel,
    formats: ["rpm"],
    rpmRelease,
    rootDir,
  })

  const staging = resolve(stageDir)
  const output = resolve(outDir)
  const work = resolve(workDir)
  const generatedSpecPath = specPath
    ? resolve(specPath)
    : join(work, "SPECS", `${config.name}.spec`)
  const generatedDesktopPath = desktopPath
    ? resolve(desktopPath)
    : join(work, "SOURCES", `${config.name}.desktop`)

  const mainBinaryEntry = config.binaries.find((binary) => binary.main) ?? config.binaries[0]
  if (!mainBinaryEntry?.path) {
    throw new Error("The RPM configuration has no main binary.")
  }
  const mainBinary = mainBinaryEntry.path
  const release = config.rpm?.release ? String(config.rpm.release) : DEFAULT_RELEASE
  const epoch = config.rpm?.epoch ?? 1
  const expectedArtifact = expectedUpdaterArtifactName({
    productName: config.productName,
    version,
    platform: "linux",
    arch,
    format: "rpm",
    rpmRelease,
  })

  const binary = {
    name: mainBinary,
    src: join(staging, mainBinary),
    installPath: `/usr/bin/${mainBinary}`,
  }
  const resources = config.resources.map((resource) => ({
    src: resolve(resource.src),
    target: resource.target,
    installPath: `/usr/lib/${config.name}/${resource.target}`,
  }))
  const icons = config.icons.map((iconPath) => {
    const absolute = resolve(iconPath)
    const size = iconSize(absolute)
    if (!size) {
      throw new Error(`Unsupported Linux icon file name: ${iconPath}.`)
    }
    return {
      src: absolute,
      size,
      installPath: `/usr/share/icons/hicolor/${size}/apps/${config.name}.png`,
    }
  })
  const desktop = {
    src: generatedDesktopPath,
    installPath: `/usr/share/applications/${config.name}.desktop`,
  }
  const rpmArgs = ["-bb", "--define", `_topdir ${work}`, generatedSpecPath]
  const plan = {
    config,
    arch,
    version,
    release,
    epoch,
    expectedArtifact,
    stageDir: staging,
    outDir: output,
    workDir: work,
    specPath: generatedSpecPath,
    desktopPath: generatedDesktopPath,
    binary,
    resources,
    icons,
    desktop,
    rpmbuild: {
      command: rpmbuildBin || DEFAULT_RPMBUILD,
      args: rpmArgs,
    },
  }
  plan.desktopEntry = renderDesktopEntry(config, mainBinary)
  plan.spec = renderRpmSpec(plan)
  return plan
}

/** Writes the generated spec, desktop entry and the empty rpmbuild topdirs. */
export function writeRpmPlanFiles(plan) {
  for (const subdirectory of ["BUILD", "BUILDROOT", "RPMS", "SOURCES", "SPECS", "SRPMS"]) {
    mkdirSync(join(plan.workDir, subdirectory), { recursive: true })
  }
  mkdirSync(dirname(plan.desktopPath), { recursive: true })
  mkdirSync(dirname(plan.specPath), { recursive: true })
  writeFileSync(plan.desktopPath, plan.desktopEntry, "utf8")
  writeFileSync(plan.specPath, plan.spec, "utf8")
}

function checkRpmbuild(rpmbuildBin) {
  const result = spawnSync(rpmbuildBin, ["--version"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  })
  if (result.error) {
    return (
      `rpmbuild is not available at ${rpmbuildBin}: ${result.error.message}. ` +
      "Install the rpm package (on Ubuntu: sudo apt-get install rpm)."
    )
  }
  if (result.status !== 0) {
    return `rpmbuild at ${rpmbuildBin} failed --version (exit ${result.status ?? "unknown"}).`
  }
  return null
}

function isFileWithContent(path) {
  return existsSync(path) && statSync(path).isFile() && statSync(path).size > 0
}

/**
 * Checks the staged inputs, generated spec and rpmbuild tool before a build.
 * Returns all problems instead of stopping at the first so the CLI can report
 * them together.
 */
export function preflightRpm(plan, { rpmbuildBin = plan.rpmbuild.command, checkTool = true } = {}) {
  const problems = []
  if (!isFileWithContent(plan.binary.src)) {
    problems.push(`Staged main binary is missing or empty: ${plan.binary.src}`)
  }
  for (const resource of plan.resources) {
    if (!isFileWithContent(resource.src)) {
      problems.push(`Staged resource is missing or empty: ${resource.src}`)
    }
  }
  for (const icon of plan.icons) {
    if (!isFileWithContent(icon.src)) {
      problems.push(`Linux icon is missing or empty: ${icon.src}`)
    }
  }
  if (!plan.config.rpm?.depends?.length) {
    problems.push("The RPM configuration has no runtime dependencies.")
  }
  if (!plan.release) {
    problems.push("The RPM release is empty.")
  }
  if (String(plan.epoch) !== "1") {
    problems.push(`The RPM epoch must be 1, got ${plan.epoch}.`)
  }
  if (!plan.spec.includes("Name: ") || !plan.spec.includes("Requires: ")) {
    // The spec is rendered in memory; checking it here catches a broken
    // renderer before rpmbuild writes anything.
    problems.push("The generated RPM spec is missing required fields.")
  }
  if (checkTool) {
    const toolProblem = checkRpmbuild(rpmbuildBin)
    if (toolProblem) {
      problems.push(toolProblem)
    }
  }
  return { ok: problems.length === 0, problems }
}

function findRpms(directory) {
  if (!existsSync(directory)) {
    return []
  }
  const found = []
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name)
    if (entry.isDirectory()) {
      found.push(...findRpms(path))
    } else if (entry.isFile() && entry.name.endsWith(".rpm")) {
      found.push(path)
    }
  }
  return found
}

function moveFile(source, destination) {
  copyFileSync(source, destination)
  unlinkSync(source)
}

/**
 * Runs the real rpmbuild and places the single resulting RPM at the updater
 * artifact name.
 */
export function buildRpm(plan, { rpmbuildBin = plan.rpmbuild.command } = {}) {
  const preflight = preflightRpm(plan, { rpmbuildBin })
  if (!preflight.ok) {
    throw new Error(`RPM preflight failed:\n- ${preflight.problems.join("\n- ")}`)
  }

  writeRpmPlanFiles(plan)
  rmSync(join(plan.workDir, "BUILDROOT"), { recursive: true, force: true })
  rmSync(join(plan.workDir, "RPMS"), { recursive: true, force: true })
  mkdirSync(join(plan.workDir, "BUILDROOT"), { recursive: true })
  mkdirSync(join(plan.workDir, "RPMS"), { recursive: true })

  process.stderr.write(`[linux-rpm] Running ${rpmbuildBin} ${plan.rpmbuild.args.join(" ")}\n`)
  const result = spawnSync(rpmbuildBin, plan.rpmbuild.args, { stdio: "inherit" })
  if (result.error) {
    throw new Error(`Could not start rpmbuild: ${result.error.message}`)
  }
  if (result.status !== 0) {
    throw new Error(`rpmbuild exited with status ${result.status ?? "unknown"}.`)
  }

  const built = findRpms(join(plan.workDir, "RPMS"))
  if (built.length !== 1) {
    throw new Error(
      `Expected exactly one rpmbuild output under ${join(plan.workDir, "RPMS")}, found ${built.length}.`
    )
  }
  mkdirSync(plan.outDir, { recursive: true })
  const destination = join(plan.outDir, plan.expectedArtifact)
  moveFile(built[0], destination)
  process.stderr.write(`[linux-rpm] Wrote ${destination}\n`)
  return { path: destination, plan }
}

/** The machine-readable summary printed by --dry-run and --preflight. */
export function describeRpmPlan(plan) {
  return {
    name: plan.config.name,
    productName: plan.config.productName,
    version: plan.config.version,
    release: plan.release,
    epoch: plan.epoch,
    arch: plan.arch,
    specPath: plan.specPath,
    desktopPath: plan.desktopPath,
    expectedArtifact: plan.expectedArtifact,
    outPath: join(plan.outDir, plan.expectedArtifact),
    requires: [...plan.config.rpm.depends],
    files: [
      plan.binary.installPath,
      ...plan.resources.map((resource) => resource.installPath),
      plan.desktop.installPath,
      ...plan.icons.map((icon) => icon.installPath),
    ],
    command: plan.rpmbuild.command,
    args: [...plan.rpmbuild.args],
  }
}

const CLI_FLAGS = new Map([
  ["--arch", "arch"],
  ["--version", "version"],
  ["--channel", "channel"],
  ["--stage-dir", "stageDir"],
  ["--out-dir", "outDir"],
  ["--work-dir", "workDir"],
  ["--spec", "specPath"],
  ["--desktop-file", "desktopPath"],
  ["--rpm-release", "rpmRelease"],
  ["--rpmbuild-bin", "rpmbuildBin"],
])

const REQUIRED_OPTIONS = [
  ["version", "--version"],
  ["stageDir", "--stage-dir"],
  ["outDir", "--out-dir"],
  ["workDir", "--work-dir"],
]

/** Parses the CLI options without running rpmbuild. */
export function parseRpmCliArgs(argv) {
  const args = Array.isArray(argv) ? argv : []
  const options = {
    arch: DEFAULT_ARCH,
    version: null,
    channel: DEFAULT_CHANNEL,
    stageDir: null,
    outDir: null,
    workDir: null,
    specPath: null,
    desktopPath: null,
    rpmRelease: null,
    rpmbuildBin: DEFAULT_RPMBUILD,
    dryRun: false,
    preflight: false,
    help: false,
  }

  for (let index = 0; index < args.length; index += 1) {
    const arg = String(args[index])
    if (arg === "--help" || arg === "-h") {
      options.help = true
      return options
    }
    if (arg === "--dry-run") {
      options.dryRun = true
      continue
    }
    if (arg === "--preflight") {
      options.preflight = true
      continue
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
    options[key] = value
  }

  if (options.arch !== "x86_64") {
    throw new Error(`--arch must be x86_64, got ${options.arch}.`)
  }
  if (!["production", "gpui-dev"].includes(options.channel)) {
    throw new Error(`--channel must be production or gpui-dev, got ${options.channel}.`)
  }
  return options
}

function main() {
  let options
  try {
    options = parseRpmCliArgs(process.argv.slice(2))
  } catch (error) {
    console.error(`[linux-rpm] ${error.message}`)
    console.error("Run with --help for usage.")
    process.exitCode = 2
    return
  }
  if (options.help) {
    process.stdout.write(`${USAGE}\n`)
    return
  }

  const missing = REQUIRED_OPTIONS.filter(([key]) => !options[key]).map(([, flag]) => flag)
  if (missing.length > 0) {
    console.error(`[linux-rpm] missing required option(s): ${missing.join(", ")}`)
    console.error("Run with --help for usage.")
    process.exitCode = 2
    return
  }

  let plan
  try {
    plan = createRpmPlan({
      version: options.version,
      arch: options.arch,
      channel: options.channel,
      stageDir: options.stageDir,
      outDir: options.outDir,
      workDir: options.workDir,
      specPath: options.specPath,
      desktopPath: options.desktopPath,
      rpmRelease: options.rpmRelease,
      rpmbuildBin: options.rpmbuildBin,
    })
  } catch (error) {
    console.error(`[linux-rpm] ${error.message}`)
    process.exitCode = 1
    return
  }

  if (options.dryRun) {
    writeRpmPlanFiles(plan)
    process.stdout.write(`${JSON.stringify(describeRpmPlan(plan), null, 2)}\n`)
    return
  }

  if (options.preflight) {
    const result = preflightRpm(plan)
    if (!result.ok) {
      console.error(`[linux-rpm] preflight failed:\n- ${result.problems.join("\n- ")}`)
      process.exitCode = 1
      return
    }
    process.stdout.write(`${JSON.stringify({ ...describeRpmPlan(plan), ok: true }, null, 2)}\n`)
    return
  }

  try {
    buildRpm(plan)
  } catch (error) {
    console.error(`[linux-rpm] ${error.message}`)
    process.exitCode = 1
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  main()
}
