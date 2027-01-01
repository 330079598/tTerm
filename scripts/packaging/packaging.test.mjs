import assert from "node:assert/strict"
import { spawnSync } from "node:child_process"
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"

import { buildUpdaterManifest } from "../../.github/scripts/build-updater-manifest.mjs"
import {
  CHANNELS,
  LINUX_DEB_DEPENDS,
  LINUX_RPM_DEPENDS,
  buildPackagerConfig,
  expectedUpdaterArtifactName,
  resolveTargetTriple,
} from "./packager-config.mjs"
import {
  collectBundledNotices,
  createTextStore,
  extractNormalDepsFromMetadata,
  formatNoticesText,
  normalizeExpression,
  parseCliArgs,
} from "./gen-third-party-notices.mjs"
import { createRpmPlan, preflightRpm } from "./rpm.mjs"
import {
  RELEASE_TARGETS,
  UPDATER_ARTIFACT_SPECS,
  expectedPlatformArtifacts,
  expectedUpdaterArtifacts,
  parsePreflightArgs,
  runPackageInputPreflight,
  runReleasePreflight,
  verifyPlatformArtifacts,
  verifyReleaseAssetNames,
  verifyReleaseArtifacts,
} from "./preflight.mjs"

const ROOT = fileURLToPath(new URL("../../", import.meta.url))
const PACKAGING_DIR = join(ROOT, "scripts", "packaging")
const STAGE_DIR = join(ROOT, "target", "gpui-packaging-test", "stage")
const OUT_DIR = join(ROOT, "target", "gpui-packaging-test", "out")

const TARGETS = [
  { platform: "macos", arch: "aarch64", triple: "aarch64-apple-darwin" },
  { platform: "macos", arch: "x86_64", triple: "x86_64-apple-darwin" },
  { platform: "windows", arch: "x86_64", triple: "x86_64-pc-windows-msvc" },
  { platform: "linux", arch: "x86_64", triple: "x86_64-unknown-linux-gnu" },
]

const CHANNEL_NAMES = Object.keys(CHANNELS)

function createConfig(target, channel, overrides = {}) {
  return buildPackagerConfig({
    platform: target.platform,
    arch: target.arch,
    version: "0.8.3",
    stageDir: STAGE_DIR,
    outDir: OUT_DIR,
    channel,
    ...overrides,
  })
}

function withSigningIdentity(value, run) {
  const previous = process.env.APPLE_SIGNING_IDENTITY
  if (value === undefined) {
    delete process.env.APPLE_SIGNING_IDENTITY
  } else {
    process.env.APPLE_SIGNING_IDENTITY = value
  }
  try {
    return run()
  } finally {
    if (previous === undefined) {
      delete process.env.APPLE_SIGNING_IDENTITY
    } else {
      process.env.APPLE_SIGNING_IDENTITY = previous
    }
  }
}

test("packager-config keeps the channel identity and target triple for all four targets", () => {
  for (const channel of CHANNEL_NAMES) {
    const identity = CHANNELS[channel]
    for (const target of TARGETS) {
      const config = createConfig(target, channel)
      const where = `${channel}/${target.platform}/${target.arch}`

      assert.equal(config.name, identity.name, where)
      assert.equal(config.productName, identity.productName, where)
      assert.equal(config.identifier, identity.identifier, where)
      assert.equal(config.publisher, identity.publisher, where)
      assert.ok(!Object.hasOwn(config, "license"), where)
      assert.equal(config.licenseFile, join(ROOT, "LICENSE"), where)
      assert.ok(existsSync(config.licenseFile), where)
      assert.equal(config.version, "0.8.3", where)
      assert.equal(config.targetTriple, target.triple, where)
      assert.equal(target.triple, resolveTargetTriple(target.platform, target.arch), where)
      assert.deepEqual(config.binaries, [{ path: identity.mainBinary, main: true }], where)
      assert.ok(config.icons.length > 0, where)
      for (const icon of config.icons) {
        assert.ok(existsSync(icon), `${where} icon ${icon}`)
      }
    }
  }
})

test("AppImage, deb and RPM ship native PNGs for every hicolor application size", () => {
  const sizes = [16, 22, 24, 32, 36, 48, 64, 72, 96, 128, 192, 256, 512]
  for (const channel of CHANNEL_NAMES) {
    const config = createConfig({ platform: "linux", arch: "x86_64" }, channel)
    const rpm = createRpmPlan({
      version: config.version,
      channel,
      stageDir: STAGE_DIR,
      outDir: OUT_DIR,
      workDir: OUT_DIR,
    })
    assert.deepEqual(rpm.icons.map((icon) => icon.src), config.icons)
    assert.deepEqual(
      rpm.icons.map((icon) => icon.installPath),
      sizes.map((size) => `/usr/share/icons/hicolor/${size}x${size}/apps/${config.name}.png`)
    )
    for (const [index, path] of config.icons.entries()) {
      const png = readFileSync(path)
      assert.equal(png.readUInt32BE(16), sizes[index], path)
      assert.equal(png.readUInt32BE(20), sizes[index], path)
      assert.equal(png[25], 6, `${path} must use RGBA`)
    }
  }
})

test("production and gpui-dev never share a name or identifier", () => {
  assert.notEqual(CHANNELS.production.name, CHANNELS["gpui-dev"].name)
  assert.notEqual(CHANNELS.production.productName, CHANNELS["gpui-dev"].productName)
  assert.notEqual(CHANNELS.production.identifier, CHANNELS["gpui-dev"].identifier)
  assert.notEqual(CHANNELS.production.mainBinary, CHANNELS["gpui-dev"].mainBinary)
  assert.equal(CHANNELS.production.enableSystemIntegration, true)
  assert.equal(CHANNELS["gpui-dev"].enableSystemIntegration, false)
})

test("channel identities keep the production and development values", () => {
  assert.equal(CHANNELS.production.name, "tterm")
  assert.ok(!existsSync(join(ROOT, "package.json")))
  assert.equal(CHANNELS.production.productName, "tTerm")
  assert.equal(CHANNELS.production.identifier, "com.stone.tTerm")
  assert.equal(CHANNELS.production.mainBinary, "tTerm")
  assert.equal(CHANNELS.production.publisher, "stone")

  assert.equal(CHANNELS["gpui-dev"].productName, "tTerm GPUI Dev")
  assert.equal(CHANNELS["gpui-dev"].identifier, "com.stone.tTerm.gpui-dev")
  assert.equal(CHANNELS["gpui-dev"].mainBinary, "tTerm GPUI Dev")
  assert.equal(CHANNELS["gpui-dev"].publisher, "stone")
})

const NSIS_DIR = join(PACKAGING_DIR, "windows")
const NSIS_TEMPLATE_PATH = join(NSIS_DIR, "installer.nsi")
const NSIS_TEMPLATE = readFileSync(NSIS_TEMPLATE_PATH, "utf8")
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

function renderNsisPreamble(config, channel) {
  const identity = CHANNELS[channel]
  const includeIndex = NSIS_TEMPLATE.indexOf('!include "hooks.nsh"')
  assert.ok(includeIndex > 0, "template includes hooks.nsh")
  return NSIS_TEMPLATE.slice(0, includeIndex)
    .replace("{{unescape_newlines preinstall_section}}", config.nsis.preinstallSection)
    .replace(/^\{\{#if preinstall_section\}\}\n/m, "")
    .replace(/^\{\{\/if\}\}\n/m, "")
    .replaceAll("{{manufacturer}}", config.publisher)
    .replaceAll("{{product_name}}", config.productName)
    .replaceAll("{{identifier}}", config.identifier)
    .replaceAll("{{main_binary_name}}", identity.mainBinary)
}

test("windows packages carry ConPTY, the notices and a cargo-packager 0.11.8 NSIS config", () => {
  for (const channel of CHANNEL_NAMES) {
    const config = createConfig({ platform: "windows", arch: "x86_64" }, channel, {
      version: "0.8.3-beta.1",
    })

    assert.deepEqual(config.formats, ["nsis"])
    assert.deepEqual(
      config.resources.map((resource) => resource.target),
      ["conpty.dll", "OpenConsole.exe", "conpty-LICENSE.txt", "THIRD-PARTY-NOTICES.txt"]
    )
    for (const resource of config.resources) {
      assert.ok(resource.src.startsWith(STAGE_DIR), resource.src)
    }
    assert.equal(config.nsis.installMode, "currentUser")
    assert.ok(existsSync(config.nsis.installerIcon), config.nsis.installerIcon)
    assert.deepEqual(config.nsis.languages, ["English"])
    assert.equal("installerHooks" in config.nsis, false)
    assert.equal(config.nsis.template, NSIS_TEMPLATE_PATH)
    assert.ok(existsSync(config.nsis.template), config.nsis.template)
    assert.equal(typeof config.nsis.preinstallSection, "string")
    assert.ok(config.nsis.preinstallSection.length > 0)
    assert.equal("appdataPaths" in config.nsis, false)
    for (const key of Object.keys(config.nsis)) {
      assert.ok(NSIS_0_11_8_KEYS.has(key), `unknown cargo-packager 0.11.8 NSIS key: ${key}`)
    }
  }
})

test("windows NSIS config renders the channel identity, main binary and system integration switch into the template preamble", () => {
  for (const channel of CHANNEL_NAMES) {
    const identity = CHANNELS[channel]
    const config = createConfig({ platform: "windows", arch: "x86_64" }, channel)
    const preamble = renderNsisPreamble(config, channel)
    const expectedDefines = [
      `!define PRODUCT_NAME "${identity.productName}"`,
      `!define APP_IDENTIFIER "${identity.identifier}"`,
      `!define MAIN_BINARY_NAME "${identity.mainBinary}"`,
      `!define MANUFACTURER "${identity.publisher}"`,
      `!define CLI_COMMAND_NAME "${identity.name}"`,
      `!define MENU_VERB_KEY "${
        identity.enableSystemIntegration ? identity.productName : identity.name
      }"`,
      `!define ENABLE_SYSTEM_INTEGRATION ${identity.enableSystemIntegration ? 1 : 0}`,
      `!addincludedir "${NSIS_DIR}"`,
    ]

    for (const definition of expectedDefines) {
      assert.ok(preamble.includes(definition), `${channel}: ${definition}`)
    }

    const otherChannel = channel === "production" ? "gpui-dev" : "production"
    const other = CHANNELS[otherChannel]
    assert.ok(!preamble.includes(`APP_IDENTIFIER "${other.identifier}"`))
    assert.ok(!preamble.includes(`MAIN_BINARY_NAME "${other.mainBinary}"`))
    assert.ok(
      !preamble.includes(`ENABLE_SYSTEM_INTEGRATION ${other.enableSystemIntegration ? 1 : 0}`)
    )
  }
})

test("windows NSIS template includes hooks before use and preserves UpdateMode lifecycle behavior", () => {
  const preinstallIndex = NSIS_TEMPLATE.indexOf("{{unescape_newlines preinstall_section}}")
  const includeIndex = NSIS_TEMPLATE.indexOf('!include "hooks.nsh"')
  assert.ok(preinstallIndex >= 0, "template inserts the generated channel definitions")
  assert.ok(includeIndex > preinstallIndex, "hooks.nsh is included after channel definitions")

  const updateVar = NSIS_TEMPLATE.indexOf("Var UpdateMode")
  const pageReinstall = NSIS_TEMPLATE.indexOf("Function PageReinstall")
  assert.ok(updateVar >= 0 && updateVar < pageReinstall, "UpdateMode is declared before use")

  const installStart = NSIS_TEMPLATE.indexOf("Section Install")
  const installEnd = NSIS_TEMPLATE.indexOf("\nSectionEnd", installStart)
  const installSection = NSIS_TEMPLATE.slice(installStart, installEnd)
  const postHook = installSection.indexOf("!insertmacro NSIS_HOOK_POSTINSTALL")
  assert.ok(postHook >= 0, "postinstall hook is called")
  assert.ok(
    postHook > installSection.indexOf("shortcuts_done:"),
    "postinstall hook runs after shortcuts"
  )
  assert.ok(
    postHook < installSection.indexOf("SetAutoClose true"),
    "postinstall hook runs before section end"
  )

  const uninstallStart = NSIS_TEMPLATE.indexOf("Section Uninstall")
  const uninstallEnd = NSIS_TEMPLATE.indexOf("\nSectionEnd", uninstallStart)
  const uninstallSection = NSIS_TEMPLATE.slice(uninstallStart, uninstallEnd)
  const preHook = uninstallSection.indexOf("!insertmacro NSIS_HOOK_PREUNINSTALL")
  assert.ok(preHook >= 0, "preuninstall hook is called")
  const runningCheck = uninstallSection.indexOf("!insertmacro CheckIfAppIsRunning")
  assert.ok(runningCheck >= 0 && runningCheck < preHook, "cancel before touching MCP settings")
  assert.ok(
    preHook < uninstallSection.indexOf('Delete "$INSTDIR\\${MAINBINARYNAME}.exe"'),
    "preuninstall hook runs before deleting the executable"
  )

  const updateGuard = /\$\{If\} \$UpdateMode <> 1([\s\S]*?)\$\{EndIf\}/.exec(uninstallSection)
  assert.ok(updateGuard, "uninstall Cleanup has an UpdateMode guard")
  assert.match(updateGuard[1], /Delete "\$SMPROGRAMS/)
  assert.match(updateGuard[1], /Delete "\$DESKTOP\\\$\{PRODUCTNAME\}\.lnk"/)
  assert.match(updateGuard[1], /DeleteRegValue HKCU "\$\{MANUPRODUCTKEY\}" "Installer Language"/)

  const onInit = NSIS_TEMPLATE.slice(
    NSIS_TEMPLATE.indexOf("Function .onInit"),
    NSIS_TEMPLATE.indexOf("\nFunctionEnd", NSIS_TEMPLATE.indexOf("Function .onInit"))
  )
  assert.match(onInit, /\$CMDLINE "\/UPDATE" \$UpdateMode/)
  assert.match(onInit, /StrCpy \$UpdateMode 1/)

  const unOnInitStart = NSIS_TEMPLATE.indexOf("Function un.onInit")
  const unOnInit = NSIS_TEMPLATE.slice(
    unOnInitStart,
    NSIS_TEMPLATE.indexOf("\nFunctionEnd", unOnInitStart)
  )
  assert.match(unOnInit, /\$CMDLINE "\/UPDATE" \$UpdateMode/)
  assert.match(unOnInit, /StrCpy \$UpdateMode 1/)

  const pageReinstallStart = NSIS_TEMPLATE.indexOf("Function PageReinstall")
  const pageReinstallBody = NSIS_TEMPLATE.slice(
    pageReinstallStart,
    NSIS_TEMPLATE.indexOf("\nFunctionEnd", pageReinstallStart)
  )
  assert.match(pageReinstallBody, /\$\{If\} \$UpdateMode == 1[\s\S]*?Abort/)

  const pageLeaveStart = NSIS_TEMPLATE.indexOf("Function PageLeaveReinstall")
  const pageLeaveBody = NSIS_TEMPLATE.slice(
    pageLeaveStart,
    NSIS_TEMPLATE.indexOf("\nFunctionEnd", pageLeaveStart)
  )
  assert.match(pageLeaveBody, /StrCpy \$R1 "\$R1 \/UPDATE"/)
  assert.match(
    pageLeaveBody,
    /\$\{If\} \$UpdateMode = 1\s+\$\{OrIf\} \$R5 == "1"\s+StrCpy \$R1 "\$R1 \/UPDATE"/,
    "interactive version changes also preserve MCP setup"
  )

  const templateCode = NSIS_TEMPLATE.split("\n").filter((line) => !line.trimStart().startsWith(";"))
  const appdataDeletes = templateCode.filter(
    (line) =>
      /^\s*(Delete|RMDir|DeleteRegKey|DeleteRegValue)\b/i.test(line) && /appdata/i.test(line)
  )
  assert.deepEqual(appdataDeletes, [])
  assert.ok(!NSIS_TEMPLATE.includes("RmDir /r"))
  assert.ok(!NSIS_TEMPLATE.includes("{{#if appdata_paths}}"))
  assert.ok(!NSIS_TEMPLATE.includes('DeleteRegKey HKCU "${MANUPRODUCTKEY}"'))
})

test("macOS packages carry the local-network Info.plist, the notices and a signing identity", () => {
  const infoPlist = join(ROOT, "crates", "tterm-gpui", "resources", "Info.plist")

  withSigningIdentity(undefined, () => {
    for (const arch of ["aarch64", "x86_64"]) {
      const config = createConfig({ platform: "macos", arch }, "production")

      assert.deepEqual(config.formats, ["app", "dmg"])
      assert.ok(config.resources.some((resource) => resource.target === "THIRD-PARTY-NOTICES.txt"))
      assert.equal(config.macos.signingIdentity, "-")
      assert.equal(config.macos.infoPlistPath, infoPlist)
      assert.ok(existsSync(config.macos.infoPlistPath))
      assert.match(
        readFileSync(config.macos.infoPlistPath, "utf8"),
        /NSLocalNetworkUsageDescription/
      )
    }
  })

  const explicit = withSigningIdentity(undefined, () =>
    createConfig({ platform: "macos", arch: "aarch64" }, "production", {
      signingIdentity: "Developer ID Application: Example (TEAMID)",
    })
  )
  assert.equal(explicit.macos.signingIdentity, "Developer ID Application: Example (TEAMID)")

  const fromEnvironment = withSigningIdentity("Developer ID Application: Env (TEAMID)", () =>
    createConfig({ platform: "macos", arch: "aarch64" }, "production")
  )
  assert.equal(fromEnvironment.macos.signingIdentity, "Developer ID Application: Env (TEAMID)")

  assert.throws(
    () =>
      createConfig({ platform: "macos", arch: "aarch64" }, "production", {
        infoPlistPath: join(ROOT, "crates", "tterm-gpui", "resources", "missing-Info.plist"),
      }),
    /Info\.plist not found/
  )

  const scratch = mkdtempSync(join(tmpdir(), "gpui-packager-plist-"))
  try {
    const invalidPlist = join(scratch, "Info.plist")
    writeFileSync(invalidPlist, "<plist><dict></dict></plist>\n", "utf8")
    assert.throws(
      () =>
        createConfig({ platform: "macos", arch: "aarch64" }, "production", {
          infoPlistPath: invalidPlist,
        }),
      /NSLocalNetworkUsageDescription/
    )
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
})

test("linux packages declare the Wayland, X11, GPU, font and dbus runtime libraries", () => {
  const config = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    formats: ["appimage", "deb", "rpm"],
  })

  assert.deepEqual(config.formats, ["appimage", "deb", "rpm"])
  assert.ok(config.resources.some((resource) => resource.target === "THIRD-PARTY-NOTICES.txt"))
  assert.deepEqual(config.deb.depends, LINUX_DEB_DEPENDS)
  assert.deepEqual(config.rpm.depends, LINUX_RPM_DEPENDS)
  assert.equal(config.rpm.epoch, 1)

  for (const dependency of [
    "libwayland-client0",
    "libwayland-cursor0",
    "libwayland-egl1",
    "libxkbcommon-x11-0",
    "libxcb-shape0",
    "libdbus-1-3",
  ]) {
    assert.ok(config.deb.depends.includes(dependency), dependency)
  }
  for (const dependency of [
    "libwayland-client",
    "libwayland-cursor",
    "libwayland-egl",
    "libxkbcommon-x11",
    "libX11-xcb",
    "dbus-libs",
  ]) {
    assert.ok(config.rpm.depends.includes(dependency), dependency)
  }
  assert.ok(!config.rpm.depends.some((dependency) => dependency.startsWith("wayland-libs-")))

  const groups = [
    { name: "X11", pattern: /x11/i },
    { name: "xcb", pattern: /xcb/i },
    { name: "Wayland", pattern: /wayland/i },
    { name: "xkbcommon", pattern: /xkbcommon/i },
    { name: "fontconfig", pattern: /fontconfig/i },
    { name: "freetype", pattern: /freetype/i },
    { name: "Vulkan", pattern: /vulkan/i },
    { name: "GL/EGL", pattern: /gl|egl|mesa/i },
    { name: "dbus", pattern: /dbus/i },
  ]

  for (const [manager, dependencies] of [
    ["deb", config.deb.depends],
    ["rpm", config.rpm.depends],
  ]) {
    assert.ok(Array.isArray(dependencies) && dependencies.length > 0, manager)
    for (const group of groups) {
      assert.ok(
        dependencies.some((dependency) => group.pattern.test(dependency)),
        `${manager} dependencies miss ${group.name}`
      )
    }
  }
})

test("RPM packages split a SemVer prerelease into version and rpm.release", () => {
  const prerelease = createConfig({ platform: "linux", arch: "x86_64" }, "gpui-dev", {
    version: "0.8.3-beta.1",
    formats: ["rpm"],
  })
  assert.equal(prerelease.version, "0.8.3")
  assert.equal(prerelease.rpm.release, "beta.1")
  assert.equal(prerelease.rpm.epoch, 1)

  const stable = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    version: "0.8.3",
    formats: ["rpm"],
  })
  assert.equal(stable.version, "0.8.3")
  assert.equal(stable.rpm.release, undefined)
  assert.equal(stable.rpm.epoch, 1)

  const explicit = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    version: "0.8.3-beta.1",
    formats: ["rpm"],
    rpmRelease: "7",
  })
  assert.equal(explicit.version, "0.8.3")
  assert.equal(explicit.rpm.release, "7")

  const metadata = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    version: "0.8.3+linux.1",
    formats: ["rpm"],
  })
  assert.equal(metadata.version, "0.8.3")
  assert.equal(metadata.rpm.epoch, 1)

  const prereleaseMetadata = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    version: "0.8.3-beta.1+linux.1",
    formats: ["rpm"],
  })
  assert.equal(prereleaseMetadata.version, "0.8.3")
  assert.equal(prereleaseMetadata.rpm.release, "beta.1")

  for (const invalid of ["0.8", "v0.8.3", "01.8.3", "0.8.3-01", "0.8.3-beta..1", "0.8.3+"]) {
    assert.throws(
      () =>
        createConfig({ platform: "linux", arch: "x86_64" }, "production", {
          version: invalid,
          formats: ["rpm"],
        }),
      /Invalid version/,
      invalid
    )
  }

  // appimage and deb keep the full prerelease version.
  const multi = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    version: "0.8.3-beta.1",
    formats: ["appimage", "deb", "rpm"],
  })
  assert.equal(multi.version, "0.8.3-beta.1")
})

function createRpmFixture(channel = "production") {
  const scratch = mkdtempSync(join(tmpdir(), "gpui-rpm-fixture-"))
  const stageDir = join(scratch, "stage")
  const outDir = join(scratch, "out")
  const workDir = join(scratch, "rpmbuild")
  mkdirSync(stageDir, { recursive: true })
  writeFileSync(join(stageDir, CHANNELS[channel].mainBinary), "#!/bin/sh\nexit 0\n", "utf8")
  writeFileSync(join(stageDir, "THIRD-PARTY-NOTICES.txt"), "THIRD-PARTY NOTICES\n", "utf8")
  return {
    scratch,
    stageDir,
    outDir,
    workDir,
    cleanup: () => rmSync(scratch, { recursive: true, force: true }),
  }
}

const RPM_HELPER = join(PACKAGING_DIR, "rpm.mjs")

function runRpmHelper(args) {
  return spawnSync(process.execPath, [RPM_HELPER, ...args], { encoding: "utf8" })
}

test("RPM plan renders an rpmbuild spec with epoch, release, deps, binary, notices and desktop entry", () => {
  const fixture = createRpmFixture("production")
  try {
    const identity = CHANNELS.production
    const version = "0.8.3-beta.1"
    const plan = createRpmPlan({
      version,
      arch: "x86_64",
      channel: "production",
      stageDir: fixture.stageDir,
      outDir: fixture.outDir,
      workDir: fixture.workDir,
    })

    assert.equal(plan.config.version, "0.8.3")
    assert.equal(plan.release, "beta.1")
    assert.equal(plan.epoch, 1)
    assert.equal(
      plan.expectedArtifact,
      expectedUpdaterArtifactName({
        productName: identity.productName,
        version,
        platform: "linux",
        arch: "x86_64",
        format: "rpm",
      })
    )
    assert.equal(plan.expectedArtifact, `${identity.productName}-0.8.3-beta.1.x86_64.rpm`)

    const spec = plan.spec
    assert.ok(spec.includes(`Name: ${identity.name}`))
    assert.ok(spec.includes("Version: 0.8.3"))
    assert.ok(spec.includes("Release: beta.1"))
    assert.ok(spec.includes("Epoch: 1"))
    assert.ok(spec.includes("AutoReqProv: no"))
    for (const dependency of LINUX_RPM_DEPENDS) {
      assert.ok(spec.includes(`Requires: ${dependency}`), dependency)
    }
    assert.ok(spec.includes(`/usr/bin/${identity.mainBinary}`))
    assert.ok(spec.includes(`/usr/lib/${identity.name}/THIRD-PARTY-NOTICES.txt`))
    assert.ok(spec.includes(`/usr/share/applications/${identity.name}.desktop`))
    for (const icon of plan.icons) {
      assert.ok(spec.includes(icon.installPath), icon.installPath)
    }
    assert.ok(spec.includes("install -m 0755"))
    assert.ok(spec.includes("install -m 0644"))
    assert.ok(spec.includes("%{buildroot}/usr/bin/"))
    assert.ok(!spec.includes("%%{buildroot}"))
    assert.ok(spec.includes(plan.binary.src))
    assert.ok(spec.includes(join(fixture.stageDir, "THIRD-PARTY-NOTICES.txt")))

    assert.equal(plan.rpmbuild.command, "rpmbuild")
    assert.deepEqual(plan.rpmbuild.args, [
      "-bb",
      "--define",
      `_topdir ${resolve(fixture.workDir)}`,
      plan.specPath,
    ])
    assert.ok(plan.desktopEntry.includes(`Name=${identity.productName}`))
    assert.ok(plan.desktopEntry.includes(`Exec=${identity.mainBinary}`))
    assert.ok(plan.desktopEntry.includes(`Icon=${identity.name}`))

    const stable = createRpmPlan({
      version: "0.8.3",
      arch: "x86_64",
      channel: "production",
      stageDir: fixture.stageDir,
      outDir: fixture.outDir,
      workDir: fixture.workDir,
    })
    assert.equal(stable.release, "1")
    assert.ok(stable.spec.includes("Release: 1"))
    assert.equal(stable.expectedArtifact, `${identity.productName}-0.8.3-1.x86_64.rpm`)

    const explicit = createRpmPlan({
      version: "0.8.3-beta.1",
      arch: "x86_64",
      channel: "production",
      stageDir: fixture.stageDir,
      outDir: fixture.outDir,
      workDir: fixture.workDir,
      rpmRelease: "7",
    })
    assert.equal(explicit.release, "7")
    assert.ok(explicit.spec.includes("Release: 7"))
    assert.equal(explicit.expectedArtifact, `${identity.productName}-0.8.3-7.x86_64.rpm`)
  } finally {
    fixture.cleanup()
  }
})

test("RPM dry-run writes the spec and command without requiring rpmbuild or staged files", () => {
  const fixture = createRpmFixture("gpui-dev")
  try {
    const identity = CHANNELS["gpui-dev"]
    const missingRpmbuild = join(fixture.scratch, "missing-rpmbuild")
    const result = runRpmHelper([
      "--version",
      "0.8.3-beta.1",
      "--channel",
      "gpui-dev",
      "--arch",
      "x86_64",
      "--stage-dir",
      fixture.stageDir,
      "--out-dir",
      fixture.outDir,
      "--work-dir",
      fixture.workDir,
      "--rpmbuild-bin",
      missingRpmbuild,
      "--dry-run",
    ])
    assert.equal(result.status, 0, result.stderr)
    const summary = JSON.parse(result.stdout)
    assert.equal(summary.name, identity.name)
    assert.equal(summary.productName, identity.productName)
    assert.equal(summary.version, "0.8.3")
    assert.equal(summary.release, "beta.1")
    assert.equal(summary.epoch, 1)
    assert.equal(summary.command, missingRpmbuild)
    assert.deepEqual(summary.args, [
      "-bb",
      "--define",
      `_topdir ${resolve(fixture.workDir)}`,
      summary.specPath,
    ])
    assert.equal(
      summary.expectedArtifact,
      expectedUpdaterArtifactName({
        productName: identity.productName,
        version: "0.8.3-beta.1",
        platform: "linux",
        arch: "x86_64",
        format: "rpm",
      })
    )
    assert.deepEqual(summary.requires, LINUX_RPM_DEPENDS)

    assert.ok(existsSync(summary.specPath))
    const spec = readFileSync(summary.specPath, "utf8")
    assert.ok(spec.includes(`Name: ${identity.name}`))
    assert.ok(spec.includes("Version: 0.8.3"))
    assert.ok(spec.includes("Release: beta.1"))
    assert.ok(spec.includes("Epoch: 1"))
    assert.ok(spec.includes(identity.mainBinary))
    assert.ok(spec.includes(`/usr/lib/${identity.name}/THIRD-PARTY-NOTICES.txt`))

    assert.ok(existsSync(summary.desktopPath))
    const desktop = readFileSync(summary.desktopPath, "utf8")
    assert.ok(desktop.includes(`Name=${identity.productName}`))
    assert.ok(desktop.includes(`Exec=`))
    assert.ok(desktop.includes(identity.mainBinary))

    const withoutStage = mkdtempSync(join(tmpdir(), "gpui-rpm-empty-"))
    try {
      const emptyResult = runRpmHelper([
        "--version",
        "0.8.3",
        "--stage-dir",
        join(withoutStage, "stage"),
        "--out-dir",
        fixture.outDir,
        "--work-dir",
        join(withoutStage, "rpmbuild"),
        "--rpmbuild-bin",
        missingRpmbuild,
        "--dry-run",
      ])
      assert.equal(emptyResult.status, 0, emptyResult.stderr)
      assert.ok(existsSync(JSON.parse(emptyResult.stdout).specPath))
    } finally {
      rmSync(withoutStage, { recursive: true, force: true })
    }
  } finally {
    fixture.cleanup()
  }
})

test("RPM preflight checks staged inputs, the spec plan and the rpmbuild binary", () => {
  const fixture = createRpmFixture("production")
  const commonArgs = [
    "--version",
    "0.8.3",
    "--arch",
    "x86_64",
    "--stage-dir",
    fixture.stageDir,
    "--out-dir",
    fixture.outDir,
    "--work-dir",
    fixture.workDir,
  ]
  try {
    const ok = runRpmHelper([...commonArgs, "--rpmbuild-bin", process.execPath, "--preflight"])
    assert.equal(ok.status, 0, ok.stderr)
    const summary = JSON.parse(ok.stdout)
    assert.equal(summary.ok, true)
    assert.equal(summary.release, "1")
    assert.equal(summary.command, process.execPath)
    assert.ok(
      summary.files.includes("/usr/lib/" + CHANNELS.production.name + "/THIRD-PARTY-NOTICES.txt")
    )

    const plan = createRpmPlan({
      version: "0.8.3",
      stageDir: fixture.stageDir,
      outDir: fixture.outDir,
      workDir: fixture.workDir,
    })
    assert.deepEqual(preflightRpm(plan, { rpmbuildBin: process.execPath }), {
      ok: true,
      problems: [],
    })

    rmSync(join(fixture.stageDir, "THIRD-PARTY-NOTICES.txt"))
    const missingNotices = runRpmHelper([
      ...commonArgs,
      "--rpmbuild-bin",
      process.execPath,
      "--preflight",
    ])
    assert.notEqual(missingNotices.status, 0)
    assert.match(missingNotices.stderr, /THIRD-PARTY-NOTICES\.txt/)

    writeFileSync(
      join(fixture.stageDir, "THIRD-PARTY-NOTICES.txt"),
      "THIRD-PARTY NOTICES\n",
      "utf8"
    )
    const missingTool = runRpmHelper([
      ...commonArgs,
      "--rpmbuild-bin",
      join(fixture.scratch, "missing-rpmbuild"),
      "--preflight",
    ])
    assert.notEqual(missingTool.status, 0)
    assert.match(missingTool.stderr, /rpmbuild/)
  } finally {
    fixture.cleanup()
  }
})

test("build-linux keeps AppImage/deb on cargo-packager and builds RPM through rpm.mjs", () => {
  const script = readFileSync(join(PACKAGING_DIR, "build-linux.sh"), "utf8")
  assert.ok(script.includes("node scripts/packaging/rpm.mjs"))
  assert.ok(script.includes("--formats appimage,deb"))
  assert.ok(!script.includes("--formats rpm"))
  assert.ok(!script.includes("RPM_CONFIG"))
  assert.ok(script.includes("--rpmbuild-bin"))
  assert.ok(script.includes("--preflight"))
  assert.ok(script.includes("--dry-run"))
})

function createReleaseFixture(channel = "production", version = "0.8.3-beta.1") {
  const scratch = mkdtempSync(join(tmpdir(), "gpui-release-fixture-"))
  const packageDir = join(scratch, "packages")
  mkdirSync(packageDir, { recursive: true })
  for (const target of RELEASE_TARGETS) {
    for (const name of expectedPlatformArtifacts({
      version,
      channel,
      platform: target.platform,
      arch: target.arch,
    })) {
      writeFileSync(join(packageDir, name), `payload for ${name}\n`, "utf8")
    }
  }
  for (const name of expectedUpdaterArtifacts({ version, channel })) {
    writeFileSync(join(packageDir, `${name}.sig`), `signature for ${name}\n`, "utf8")
  }
  return {
    scratch,
    packageDir,
    cleanup: () => rmSync(scratch, { recursive: true, force: true }),
  }
}

test("release preflight validates every target, resource and updater artifact name", () => {
  for (const channel of CHANNEL_NAMES) {
    for (const version of ["0.8.3", "0.8.3-beta.1"]) {
      const result = runReleasePreflight({ version, channel })
      assert.equal(result.ok, true)
      assert.equal(result.version, version)
      assert.equal(result.channel, channel)
      assert.deepEqual(
        result.targets.map(({ platform, arch, targetTriple }) => ({
          platform,
          arch,
          targetTriple,
        })),
        TARGETS.map(({ platform, arch, triple }) => ({
          platform,
          arch,
          targetTriple: triple,
        }))
      )
      assert.equal(result.updaterArtifacts.length, 6)
      assert.equal(result.signatures.length, 6)
      assert.deepEqual(
        result.signatures,
        result.updaterArtifacts.map((name) => `${name}.sig`)
      )
      assert.deepEqual(result.updaterArtifacts, expectedUpdaterArtifacts({ version, channel }))
      assert.equal(UPDATER_ARTIFACT_SPECS.length, 6)
      assert.equal(RELEASE_TARGETS.length, 4)

      const cli = spawnSync(
        process.execPath,
        [
          join(PACKAGING_DIR, "preflight.mjs"),
          "--version",
          version,
          "--channel",
          channel,
          "--json",
        ],
        { encoding: "utf8", cwd: ROOT }
      )
      assert.equal(cli.status, 0, cli.stderr)
      assert.equal(JSON.parse(cli.stdout).ok, true)
    }
  }
})

test("release preflight needs no staging while package input preflight rejects missing resources", () => {
  const version = "0.8.3-beta.1"
  const channel = "production"
  const scratch = mkdtempSync(join(tmpdir(), "gpui-package-input-preflight-"))
  try {
    rmSync(join(ROOT, "target", "gpui-packaging-preflight"), { recursive: true, force: true })
    assert.equal(runReleasePreflight({ version, channel }).ok, true)

    const staticCli = spawnSync(
      process.execPath,
      [join(PACKAGING_DIR, "preflight.mjs"), "--version", version, "--channel", channel, "--json"],
      { encoding: "utf8", cwd: ROOT }
    )
    assert.equal(staticCli.status, 0, staticCli.stderr)
    assert.equal(JSON.parse(staticCli.stdout).ok, true)

    const resourceNames = {
      macos: ["THIRD-PARTY-NOTICES.txt"],
      windows: ["conpty.dll", "OpenConsole.exe", "conpty-LICENSE.txt", "THIRD-PARTY-NOTICES.txt"],
      linux: ["THIRD-PARTY-NOTICES.txt"],
    }
    const identity = CHANNELS[channel]
    for (const target of RELEASE_TARGETS) {
      const stageDir = join(scratch, `${target.platform}-${target.arch}`)
      mkdirSync(stageDir, { recursive: true })
      const binaryName =
        target.platform === "windows" ? `${identity.mainBinary}.exe` : identity.mainBinary
      assert.throws(
        () =>
          runPackageInputPreflight({
            version,
            channel,
            platform: target.platform,
            arch: target.arch,
            stageDir,
          }),
        /staged main binary is missing or empty/
      )

      writeFileSync(join(stageDir, binaryName), `staged ${binaryName}\n`, "utf8")
      assert.throws(
        () =>
          runPackageInputPreflight({
            version,
            channel,
            platform: target.platform,
            arch: target.arch,
            stageDir,
          }),
        /staged resource is missing or empty/
      )

      for (const resource of resourceNames[target.platform]) {
        writeFileSync(join(stageDir, resource), `staged ${resource}\n`, "utf8")
      }
      const result = runPackageInputPreflight({
        version,
        channel,
        platform: target.platform,
        arch: target.arch,
        stageDir,
      })
      assert.equal(result.ok, true)
      assert.ok(result.stagedInputs.length >= 2)
    }

    const missingInputs = spawnSync(
      process.execPath,
      [
        join(PACKAGING_DIR, "preflight.mjs"),
        "--version",
        version,
        "--channel",
        channel,
        "--platform",
        "linux",
        "--arch",
        "x86_64",
        "--stage-dir",
        join(scratch, "missing-stage"),
      ],
      { encoding: "utf8", cwd: ROOT }
    )
    assert.notEqual(missingInputs.status, 0)
    assert.match(missingInputs.stderr, /staged (main binary|resource) is missing or empty/)
  } finally {
    rmSync(scratch, { recursive: true, force: true })
  }
})

test("release preflight rejects bad versions and bad channels", () => {
  assert.throws(
    () => runReleasePreflight({ version: "v0.8.3", channel: "production" }),
    /Invalid version/
  )
  assert.throws(
    () => runReleasePreflight({ version: "0.8.3", channel: "unknown" }),
    /Unknown channel/
  )
})

test("release verification requires all six artifacts, signatures and DMGs", () => {
  const version = "0.8.3-beta.1"
  const channel = "production"
  const fixture = createReleaseFixture(channel, version)
  try {
    for (const target of RELEASE_TARGETS) {
      const result = verifyPlatformArtifacts({
        platform: target.platform,
        arch: target.arch,
        version,
        channel,
        packageDir: fixture.packageDir,
      })
      assert.equal(result.ok, true)
      assert.ok(result.files.length >= 2)
    }

    const release = verifyReleaseArtifacts({
      version,
      channel,
      packageDir: fixture.packageDir,
      includeDmg: true,
    })
    assert.equal(release.ok, true)
    assert.equal(release.files.length, 14)

    const assetNames = release.files
    assert.equal(
      verifyReleaseAssetNames({ version, channel, assetNames, includeDmg: true }).ok,
      true
    )
    assert.throws(
      () =>
        verifyReleaseAssetNames({
          version,
          channel,
          assetNames: assetNames.filter((name) => !name.endsWith(".rpm.sig")),
          includeDmg: true,
        }),
      /\.rpm\.sig/
    )

    const linuxTarget = expectedPlatformArtifacts({
      version,
      channel,
      platform: "linux",
      arch: "x86_64",
    })
    rmSync(join(fixture.packageDir, `${linuxTarget[0]}.sig`))
    assert.throws(
      () =>
        verifyPlatformArtifacts({
          platform: "linux",
          arch: "x86_64",
          version,
          channel,
          packageDir: fixture.packageDir,
        }),
      /AppImage\.sig/
    )
    assert.throws(
      () =>
        verifyReleaseArtifacts({
          version,
          channel,
          packageDir: fixture.packageDir,
          includeDmg: true,
        }),
      /AppImage\.sig/
    )

    const macTarget = expectedPlatformArtifacts({
      version,
      channel,
      platform: "macos",
      arch: "aarch64",
    })
    rmSync(join(fixture.packageDir, macTarget[1]))
    assert.throws(
      () =>
        verifyPlatformArtifacts({
          platform: "macos",
          arch: "aarch64",
          version,
          channel,
          packageDir: fixture.packageDir,
        }),
      /aarch64\.dmg/
    )
  } finally {
    fixture.cleanup()
  }
})

test("preflight CLI options reject values that break the release contract", () => {
  const parsed = parsePreflightArgs(["--version", "0.8.3", "--channel", "gpui-dev"])
  assert.equal(parsed.version, "0.8.3")
  assert.equal(parsed.channel, "gpui-dev")
  assert.equal(parsePreflightArgs(["--help"]).help, true)
  assert.throws(() => parsePreflightArgs(["--unknown"]), /Unknown option/)
  assert.throws(() => parsePreflightArgs(["--channel", "beta"]), /--channel must be/)
  assert.throws(() => parsePreflightArgs(["--version"]), /needs a value/)
})

test("all three packaging scripts expose preflight, dry-run and required signing", () => {
  const scripts = {
    "build-linux.sh": ["--preflight", "--dry-run", "--require-signing"],
    "build-macos.sh": ["--preflight", "--dry-run", "--require-signing"],
    "build-windows.ps1": ["-Preflight", "-DryRun", "-RequireSigning"],
  }
  for (const [name, flags] of Object.entries(scripts)) {
    const source = readFileSync(join(PACKAGING_DIR, name), "utf8")
    for (const flag of flags) {
      assert.ok(source.includes(flag), `${name} missing ${flag}`)
    }
    assert.ok(source.includes("preflight.mjs"), `${name} runs the release preflight`)
  }

  const windows = readFileSync(join(PACKAGING_DIR, "build-windows.ps1"), "utf8")
  assert.ok(windows.includes("cargo-packager 0.11.8 rejects nsis.installerHooks"))
  assert.ok(windows.includes("NSIS_HOOK_POSTINSTALL"))
  assert.ok(windows.includes("NSIS_HOOK_PREUNINSTALL"))
})

test("build-macos dry-run validates the contract without tools, builds or signing", () => {
  const fixture = mkdtempSync(join(tmpdir(), "gpui-macos-dry-run-"))
  const configPath = join(
    ROOT,
    "target",
    "gpui-packaging",
    "macos-aarch64",
    "packager-production.json"
  )
  const previousConfig = existsSync(configPath) ? readFileSync(configPath, "utf8") : null
  try {
    const result = spawnSync(
      "bash",
      [
        join(PACKAGING_DIR, "build-macos.sh"),
        "--dry-run",
        "--arch",
        "aarch64",
        "--version",
        "0.8.3-beta.1",
        "--channel",
        "production",
        "--stage-dir",
        join(fixture, "stage"),
        "--out-dir",
        join(fixture, "out"),
        "--packager-bin",
        join(fixture, "missing-cargo-packager"),
      ],
      { encoding: "utf8", cwd: ROOT }
    )
    assert.equal(result.status, 0, result.stderr)
    assert.match(result.stdout, /Dry run complete/)
    assert.match(result.stdout, /Dry run complete; no build, packaging or signing/)
    const config = JSON.parse(readFileSync(configPath, "utf8"))
    assert.deepEqual(config.formats, ["app", "dmg"])
    assert.equal(config.targetTriple, "aarch64-apple-darwin")
  } finally {
    if (previousConfig === null) {
      rmSync(configPath, { force: true })
    } else {
      writeFileSync(configPath, previousConfig, "utf8")
    }
    rmSync(fixture, { recursive: true, force: true })
  }
})

test("build-linux dry-run validates the release contract and prints the RPM plan", () => {
  const fixture = mkdtempSync(join(tmpdir(), "gpui-linux-dry-run-"))
  try {
    const result = spawnSync(
      "bash",
      [
        join(PACKAGING_DIR, "build-linux.sh"),
        "--dry-run",
        "--arch",
        "x86_64",
        "--version",
        "0.8.3-beta.1",
        "--channel",
        "production",
        "--stage-dir",
        join(fixture, "stage"),
        "--out-dir",
        join(fixture, "out"),
        "--rpmbuild-bin",
        join(fixture, "missing-rpmbuild"),
      ],
      { encoding: "utf8", cwd: ROOT }
    )
    assert.equal(result.status, 0, result.stderr)
    const plan = JSON.parse(result.stdout)
    assert.equal(plan.release, "beta.1")
    assert.equal(
      plan.expectedArtifact,
      expectedUpdaterArtifactName({
        productName: CHANNELS.production.productName,
        version: "0.8.3-beta.1",
        platform: "linux",
        arch: "x86_64",
        format: "rpm",
      })
    )
    assert.equal(plan.command, join(fixture, "missing-rpmbuild"))
  } finally {
    rmSync(fixture, { recursive: true, force: true })
  }
})

const EXPECTED_PLATFORM_KEYS = [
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

function releaseArtifacts(version) {
  const productName = CHANNELS.production.productName
  const artifact = (platform, arch, format) =>
    expectedUpdaterArtifactName({ productName, version, platform, arch, format })

  return [
    artifact("macos", "aarch64", "app.tar.gz"),
    artifact("macos", "x86_64", "app.tar.gz"),
    artifact("windows", "x86_64", "nsis"),
    artifact("linux", "x86_64", "appimage"),
    artifact("linux", "x86_64", "deb"),
    artifact("linux", "x86_64", "rpm"),
  ]
}

test("the six updater artifacts satisfy build-updater-manifest for stable and beta", () => {
  for (const version of ["0.8.2", "0.8.3-beta.1"]) {
    const artifacts = releaseArtifacts(version)
    assert.equal(artifacts.length, 6)
    assert.equal(new Set(artifacts).size, 6)

    const manifest = buildUpdaterManifest({
      releaseTag: `v${version}`,
      repository: "owner/tTerm",
      releaseNotes: `GPUI beta ${version}`,
      pubDate: "2026-12-01T00:00:00.000Z",
      assetNames: [...artifacts, ...artifacts.map((artifact) => `${artifact}.sig`)],
      readSignature: (name) => `signature of ${name}`,
    })

    assert.equal(manifest.version, version)
    assert.deepEqual(Object.keys(manifest.platforms).sort(), EXPECTED_PLATFORM_KEYS)
    assert.equal(
      manifest.platforms["darwin-aarch64"].url,
      `https://github.com/owner/tTerm/releases/download/v${version}/${encodeURIComponent(artifacts[0])}`
    )
    assert.equal(
      manifest.platforms["linux-x86_64-rpm"].url,
      `https://github.com/owner/tTerm/releases/download/v${version}/${encodeURIComponent(artifacts[5])}`
    )
    assert.deepEqual(
      manifest.platforms["windows-x86_64"],
      manifest.platforms["windows-x86_64-nsis"]
    )
    assert.deepEqual(
      manifest.platforms["linux-x86_64"],
      manifest.platforms["linux-x86_64-appimage"]
    )
  }
})

test("the updater artifact names follow the release manifest contract", () => {
  const productName = "tTerm"
  const artifacts = (version) => [
    expectedUpdaterArtifactName({
      productName,
      version,
      platform: "macos",
      arch: "aarch64",
      format: "app.tar.gz",
    }),
    expectedUpdaterArtifactName({
      productName,
      version,
      platform: "macos",
      arch: "x86_64",
      format: "app.tar.gz",
    }),
    expectedUpdaterArtifactName({
      productName,
      version,
      platform: "windows",
      arch: "x86_64",
      format: "nsis",
    }),
    expectedUpdaterArtifactName({
      productName,
      version,
      platform: "linux",
      arch: "x86_64",
      format: "appimage",
    }),
    expectedUpdaterArtifactName({
      productName,
      version,
      platform: "linux",
      arch: "x86_64",
      format: "deb",
    }),
    expectedUpdaterArtifactName({
      productName,
      version,
      platform: "linux",
      arch: "x86_64",
      format: "rpm",
    }),
  ]

  assert.deepEqual(artifacts("0.8.3-beta.1"), [
    "tTerm_aarch64.app.tar.gz",
    "tTerm_x64.app.tar.gz",
    "tTerm_0.8.3-beta.1_x64-setup.exe",
    "tTerm_0.8.3-beta.1_amd64.AppImage",
    "tTerm_0.8.3-beta.1_amd64.deb",
    "tTerm-0.8.3-beta.1.x86_64.rpm",
  ])
  assert.deepEqual(artifacts("0.8.3"), [
    "tTerm_aarch64.app.tar.gz",
    "tTerm_x64.app.tar.gz",
    "tTerm_0.8.3_x64-setup.exe",
    "tTerm_0.8.3_amd64.AppImage",
    "tTerm_0.8.3_amd64.deb",
    "tTerm-0.8.3-1.x86_64.rpm",
  ])
  assert.equal(
    expectedUpdaterArtifactName({
      productName,
      version: "0.8.3-beta.1",
      platform: "linux",
      arch: "x86_64",
      format: "rpm",
      rpmRelease: "7",
    }),
    "tTerm-0.8.3-7.x86_64.rpm"
  )
  assert.equal(
    expectedUpdaterArtifactName({
      productName,
      version: "0.8.3-beta.1",
      platform: "macos",
      arch: "aarch64",
      format: "dmg",
    }),
    "tTerm_0.8.3-beta.1_aarch64.dmg"
  )
})

const HOOKS = readFileSync(join(PACKAGING_DIR, "windows", "hooks.nsh"), "utf8")

function codeLines(source) {
  return source.split("\n").filter((line) => !line.trimStart().startsWith(";"))
}

test("hooks.nsh parameterizes the identity and guards the uninstall hooks", () => {
  for (const define of [
    "PRODUCT_NAME",
    "APP_IDENTIFIER",
    "MAIN_BINARY_NAME",
    "MANUFACTURER",
    "CLI_COMMAND_NAME",
    "MENU_VERB_KEY",
    "ENABLE_SYSTEM_INTEGRATION",
  ]) {
    assert.ok(HOOKS.includes(`!ifndef ${define}`), define)
  }
  assert.ok(HOOKS.includes("!ifdef MAINBINARYNAME"))
  assert.equal(HOOKS.match(/!if "\$\{ENABLE_SYSTEM_INTEGRATION\}" == "1"/g)?.length, 2)

  assert.ok(HOOKS.includes("!macro NSIS_HOOK_POSTINSTALL"))
  assert.ok(HOOKS.includes("!macro NSIS_HOOK_PREUNINSTALL"))

  const preuninstall = HOOKS.indexOf("!macro NSIS_HOOK_PREUNINSTALL")
  const updateGuard = HOOKS.indexOf("$UpdateMode <> 1")
  assert.ok(preuninstall >= 0, "preuninstall macro")
  assert.ok(updateGuard > preuninstall, "the update guard must be inside the preuninstall hook")
  assert.match(
    HOOKS.slice(updateGuard),
    /^\$UpdateMode <> 1\s+!if "\$\{ENABLE_SYSTEM_INTEGRATION\}" == "1"(?:(?!\$\{EndIf\}|!endif)[\s\S])*?ExecWait '"\$INSTDIR\\\$\{MAIN_BINARY_NAME\}\.exe" --uninstall-mcp'/,
    "only a production uninstall may clean MCP"
  )

  assert.ok(HOOKS.includes('Delete "$SMPROGRAMS\\${PRODUCT_NAME}.lnk"'))
  assert.ok(HOOKS.includes('Delete "$SMPROGRAMS\\${PRODUCT_NAME}\\${PRODUCT_NAME}.lnk"'))

  assert.ok(HOOKS.includes("ApplicationID::Set"))
  assert.ok(HOOKS.includes('"${APP_IDENTIFIER}"'))

  assert.ok(HOOKS.includes('DeleteRegKey HKCU "Software\\${MANUFACTURER}\\${PRODUCT_NAME}"'))
})

test("hooks.nsh never deletes %APPDATA%", () => {
  const offenders = codeLines(HOOKS).filter(
    (line) => /^\s*(Delete|RMDir)\b/i.test(line) && /appdata/i.test(line)
  )
  assert.deepEqual(offenders, [])
})

const WORKFLOW = readFileSync(join(ROOT, ".github", "workflows", "release-gpui.yml"), "utf8")

function yamlSection(source, key) {
  const lines = source.split("\n")
  const start = lines.findIndex((line) => line.trimEnd() === `${key}:`)
  if (start === -1) {
    return ""
  }
  const section = []
  for (const line of lines.slice(start + 1)) {
    if (line && !line.startsWith(" ")) {
      break
    }
    section.push(line)
  }
  return section.join("\n")
}

function workflowJob(source, name) {
  const lines = source.split("\n")
  const jobsIndex = lines.findIndex((line) => line.trimEnd() === "jobs:")
  if (jobsIndex < 0) {
    return ""
  }
  const start = lines.findIndex(
    (line, index) => index > jobsIndex && line.trimEnd() === `  ${name}:`
  )
  if (start < 0) {
    return ""
  }
  const block = [lines[start]]
  for (const line of lines.slice(start + 1)) {
    if (line && !line.startsWith("    ")) {
      break
    }
    block.push(line)
  }
  return block.join("\n")
}

function jobFieldBlock(job, key) {
  const lines = job.split("\n")
  const prefix = `    ${key}:`
  const index = lines.findIndex((line) => line.startsWith(prefix))
  if (index < 0) {
    return ""
  }
  const inline = lines[index].slice(prefix.length).trim()
  if (inline) {
    return inline
  }
  const values = []
  for (const line of lines.slice(index + 1)) {
    if (!line.trim()) {
      continue
    }
    if (!line.startsWith("      ")) {
      break
    }
    values.push(line.trim())
  }
  return values.join("\n")
}

function jobNeeds(job) {
  const value = jobFieldBlock(job, "needs")
  if (!value) {
    return []
  }
  if (!value.includes("\n") && !value.startsWith("- ")) {
    return [value.replace(/^["']|["']$/g, "")]
  }
  return value
    .split("\n")
    .map((line) => line.replace(/^-\s*/, "").trim())
    .filter(Boolean)
}

function jobIf(job) {
  return jobFieldBlock(job, "if")
}

function workflowConditionHolds(condition, inputs) {
  const inner = condition
    .trim()
    .replace(/^\$\{\{\s*/, "")
    .replace(/\s*\}\}$/, "")
  return inner.split("&&").every((rawPart) => {
    const part = rawPart.trim()
    if (part === "!inputs.dry_run") return !inputs.dry_run
    if (part === "inputs.dry_run") return inputs.dry_run
    if (part === "inputs.dry_run == false") return inputs.dry_run === false
    if (part === "inputs.dry_run == true") return inputs.dry_run === true
    const equals = /^inputs\.channel == ['"]([^'"]+)['"]$/.exec(part)
    if (equals) return inputs.channel === equals[1]
    const differs = /^inputs\.channel != ['"]([^'"]+)['"]$/.exec(part)
    if (differs) return inputs.channel !== differs[1]
    throw new Error(`Unsupported workflow condition: ${part}`)
  })
}

test("the GPUI release workflow runs only on workflow_dispatch", () => {
  assert.match(WORKFLOW, /^name: Release GPUI \(isolated beta\)$/m)
  const triggers = yamlSection(WORKFLOW, "on")
  const triggerKeys = [...triggers.matchAll(/^ {2}([A-Za-z_]+):/gm)].map((match) => match[1])
  assert.deepEqual(triggerKeys, ["workflow_dispatch"])
  assert.doesNotMatch(WORKFLOW, /^ {2}push:/m)
  assert.doesNotMatch(WORKFLOW, /^ {2}pull_request:/m)
  assert.match(triggers, /^ {6}dry_run:/m)
  const dryRun = triggers.slice(triggers.indexOf("dry_run:"))
  assert.match(dryRun, /^ {8}default: true$/m)
})

test("the GPUI release workflow pins the packager and builds every release target", () => {
  assert.match(WORKFLOW, /cargo install --locked --force --version 0\.11\.8 cargo-packager/)
  for (const target of TARGETS) {
    assert.ok(WORKFLOW.includes(target.triple), target.triple)
  }
  for (const script of ["build-macos.sh", "build-linux.sh", "build-windows.ps1"]) {
    assert.ok(WORKFLOW.includes(script), script)
  }
  assert.match(WORKFLOW, /ubuntu-24\.04/)
  assert.match(
    WORKFLOW,
    /- runner: macos-26\n\s+platform: macos\n\s+arch: aarch64\n/,
    "the aarch64 slice builds on the arm64 runner"
  )
  assert.match(
    WORKFLOW,
    /- runner: macos-15-intel\n\s+platform: macos\n\s+arch: x86_64\n/,
    "the x86_64 slice builds on the Intel runner"
  )
  assert.match(WORKFLOW, /windows-latest/)
})

test("the prepare job runs the preflight for dry runs and real builds before packaging", () => {
  assert.equal(workflowJob(WORKFLOW, "preflight"), "", "preflight is folded into prepare")
  const preflightJob = workflowJob(WORKFLOW, "prepare")
  assert.ok(preflightJob, "prepare job exists")
  assert.deepEqual(jobNeeds(preflightJob), [])
  assert.equal(jobIf(preflightJob), "", "prepare job is not skipped by dry_run")
  assert.match(preflightJob, /node scripts\/packaging\/preflight\.mjs/)
  assert.match(preflightJob, /--version "\$PACKAGE_VERSION"/)
  assert.match(preflightJob, /--channel "\$PACKAGER_CHANNEL"/)
  assert.match(preflightJob, /build-linux\.sh/)
  assert.match(preflightJob, /--dry-run/)
  assert.match(preflightJob, /TAURI_SIGNING_PRIVATE_KEY/)
  assert.match(preflightJob, /APPLE_ID/)
})

test("the package jobs preflight and verify every target before uploading artifacts", () => {
  const packageJob = workflowJob(WORKFLOW, "package")
  assert.ok(packageJob, "package job exists")
  assert.deepEqual(jobNeeds(packageJob), ["prepare"])
  assert.equal(jobIf(packageJob), "", "package job runs for dry runs and real builds")
  assert.ok(!packageJob.includes("gh release"))
  assert.ok(!packageJob.includes(".github/scripts/build-updater-manifest.mjs"))
  assert.ok(!packageJob.includes("!inputs.dry_run"))
  assert.ok(!/contents:\s*write/.test(packageJob))

  assert.match(packageJob, /build-macos\.sh[\s\S]*?--preflight/)
  assert.match(packageJob, /build-linux\.sh[\s\S]*?--dry-run/)
  assert.match(packageJob, /build-windows\.ps1[\s\S]*?-Preflight/)
  assert.match(packageJob, /--require-signing/)
  assert.match(packageJob, /-RequireSigning/)
  assert.match(packageJob, /--verify-platform "macos\/\$\{\{ matrix\.arch \}\}"/)
  assert.match(packageJob, /--verify-platform "linux\/\$\{\{ matrix\.arch \}\}"/)
  assert.match(packageJob, /--verify-platform "windows\/\$\{\{ matrix\.arch \}\}"/)
  assert.match(packageJob, /if: \$\{\{ success\(\) \}\}/)
  assert.ok(!packageJob.includes("always()"))
  assert.ok(!packageJob.includes("failure()"))

  const firstBuild = packageJob.indexOf("Build and package (macOS)")
  const lastVerify = packageJob.lastIndexOf("--verify-platform")
  const upload = packageJob.indexOf("actions/upload-artifact@v4")
  assert.ok(packageJob.indexOf("--preflight") < firstBuild, "preflight precedes the build")
  assert.ok(firstBuild >= 0 && lastVerify > firstBuild, "verification follows the build")
  assert.ok(upload > lastVerify, "artifact upload follows verification")

  assert.ok(!WORKFLOW.includes("--skip-rpm"))
  assert.ok(!WORKFLOW.includes("--skip-build"))
  assert.ok(!WORKFLOW.includes("-SkipBuild"))
  assert.ok(!WORKFLOW.includes("--formats rpm"))
})

test("dry_run skips both the release publication and the updater manifest", () => {
  const publishJob = workflowJob(WORKFLOW, "publish")
  const manifestJob = workflowJob(WORKFLOW, "publish-gpui-manifest")
  assert.ok(publishJob, "publish job exists")
  assert.ok(manifestJob, "manifest job exists")

  for (const name of ["prepare", "preflight", "package"]) {
    const job = workflowJob(WORKFLOW, name)
    assert.ok(!job.includes("gh release create"))
    assert.ok(!job.includes("gh release upload"))
    assert.ok(!job.includes("update/gpui-beta/latest.json"))
  }

  const publishNeeds = jobNeeds(publishJob)
  assert.ok(publishNeeds.includes("prepare"))
  assert.ok(!publishNeeds.includes("preflight"))
  assert.ok(publishNeeds.includes("package"))
  assert.match(publishJob, /actions\/download-artifact@v4/)
  assert.match(publishJob, /--verify-release/)
  assert.match(publishJob, /--include-dmg/)
  assert.match(publishJob, /gh release create/)
  assert.match(publishJob, /--draft/)
  assert.match(publishJob, /gh release upload/)
  assert.match(publishJob, /--draft=false/)

  const manifestNeeds = jobNeeds(manifestJob)
  assert.ok(manifestNeeds.includes("prepare"))
  assert.ok(manifestNeeds.includes("package"))
  assert.ok(manifestNeeds.includes("publish"), "manifest waits for the package upload job")
  assert.match(manifestJob, /--verify-asset-list/)
  assert.match(manifestJob, /--include-dmg/)
  assert.match(manifestJob, /build-updater-manifest\.mjs/)

  const publishIf = jobIf(publishJob)
  const manifestIf = jobIf(manifestJob)
  const cases = [
    {
      inputs: { dry_run: true, channel: "gpui-beta" },
      publish: false,
      manifest: false,
    },
    {
      inputs: { dry_run: true, channel: "gpui-dev" },
      publish: false,
      manifest: false,
    },
    {
      inputs: { dry_run: false, channel: "gpui-dev" },
      publish: true,
      manifest: false,
    },
    {
      inputs: { dry_run: false, channel: "gpui-beta" },
      publish: true,
      manifest: true,
    },
  ]
  for (const entry of cases) {
    const where = JSON.stringify(entry.inputs)
    assert.equal(
      workflowConditionHolds(publishIf, entry.inputs),
      entry.publish,
      `publish condition for ${where}`
    )
    assert.equal(
      workflowConditionHolds(manifestIf, entry.inputs),
      entry.manifest,
      `manifest condition for ${where}`
    )
  }
})

test("the GPUI manifest job publishes only to update/gpui-beta", () => {
  assert.ok(WORKFLOW.includes(".github/scripts/build-updater-manifest.mjs"))
  assert.ok(!WORKFLOW.includes("update/stable/"))
  assert.ok(!WORKFLOW.includes("update/beta-dev/"))

  const updatePaths = [...WORKFLOW.matchAll(/update\/[A-Za-z0-9._-]+\/latest\.json/g)].map(
    (match) => match[0]
  )
  assert.ok(updatePaths.length > 0)
  for (const path of updatePaths) {
    assert.equal(path, "update/gpui-beta/latest.json")
  }
  assert.match(WORKFLOW, /group: github-pages-updater-manifest/)
  assert.match(WORKFLOW, /!inputs\.dry_run/)
})

test("only verified complete packages are uploaded", () => {
  const uploads = [...WORKFLOW.matchAll(/uses: actions\/upload-artifact@v4/g)]
  assert.equal(uploads.length, 1)
  assert.ok(!/\balways\(\)/.test(WORKFLOW))
  assert.ok(!/if:\s*\$\{\{\s*failure\(\)/.test(WORKFLOW))
  const packageJob = workflowJob(WORKFLOW, "package")
  assert.match(packageJob, /if: \$\{\{ success\(\) \}\}/)
  assert.match(packageJob, /if-no-files-found: error/)
  assert.match(packageJob, /--verify-platform/)
})

test("normalizeExpression turns cargo aliases into SPDX expressions", () => {
  assert.equal(normalizeExpression("MIT/Apache-2.0"), "MIT OR Apache-2.0")
  assert.equal(normalizeExpression("  MIT  /  Apache-2.0  "), "MIT OR Apache-2.0")
  assert.equal(normalizeExpression("MIT OR\nApache-2.0"), "MIT OR Apache-2.0")
  assert.equal(
    normalizeExpression("MIT OR Apache-2.0 WITH LLVM-exception"),
    "MIT OR Apache-2.0 WITH LLVM-exception"
  )
  assert.equal(normalizeExpression(null), "")
  assert.equal(normalizeExpression(undefined), "")
})

test("createTextStore deduplicates texts and normalizes line endings", () => {
  const store = createTextStore()
  const first = store.addText("Line one\r\nLine two\r\n")
  const second = store.addText("Line one\nLine two")
  const third = store.addText("Line one   \nLine two  \n")
  const fourth = store.addText("\uFEFFAnother text")

  assert.equal(first, 0)
  assert.equal(second, 0)
  assert.equal(third, 0)
  assert.equal(fourth, 1)
  assert.deepEqual(store.texts, ["Line one\nLine two", "Another text"])
})

function metadataFixture() {
  const packages = [
    {
      id: "member-root",
      name: "tterm-gpui",
      version: "0.1.0",
      license: "MIT",
      manifest_path: "/checkout/crates/tterm-gpui/Cargo.toml",
    },
    {
      id: "member-core",
      name: "tterm-core",
      version: "0.1.0",
      license: "MIT",
      manifest_path: "/checkout/crates/tterm-core/Cargo.toml",
    },
    {
      id: "serde",
      name: "serde",
      version: "1.0.200",
      license: "MIT OR Apache-2.0",
      manifest_path: "/cargo/serde/Cargo.toml",
    },
    {
      id: "tokio",
      name: "tokio",
      version: "1.38.0",
      license: "MIT",
      manifest_path: "/cargo/tokio/Cargo.toml",
    },
    {
      id: "build-helper",
      name: "build-helper",
      version: "0.3.0",
      license: "MIT",
      manifest_path: "/cargo/build-helper/Cargo.toml",
    },
    {
      id: "dev-helper",
      name: "dev-helper",
      version: "0.4.0",
      license: "MIT",
      manifest_path: "/cargo/dev-helper/Cargo.toml",
    },
  ]
  const nodes = [
    {
      id: "member-root",
      deps: [
        { pkg: "serde", dep_kinds: [{ kind: null }] },
        { pkg: "member-core", dep_kinds: [{ kind: null }] },
        { pkg: "build-helper", dep_kinds: [{ kind: "build" }] },
        { pkg: "dev-helper", dep_kinds: [{ kind: "dev" }] },
      ],
    },
    {
      id: "member-core",
      deps: [
        { pkg: "tokio", dep_kinds: [{ kind: null }] },
        { pkg: "build-helper", dep_kinds: [{ kind: "build" }] },
      ],
    },
    { id: "serde", deps: [] },
    { id: "tokio", deps: [] },
    { id: "build-helper", deps: [] },
    { id: "dev-helper", deps: [] },
  ]
  return {
    packages,
    resolve: { root: "member-root", nodes },
    workspace_members: ["member-root", "member-core"],
    workspace_default_members: ["member-root"],
  }
}

test("extractNormalDepsFromMetadata walks workspace members but lists only normal dependencies", () => {
  const dependencies = extractNormalDepsFromMetadata(metadataFixture())
  assert.deepEqual(
    dependencies.map((dependency) => dependency.name),
    ["serde", "tokio"]
  )

  const virtual = metadataFixture()
  virtual.resolve.root = null
  assert.deepEqual(
    extractNormalDepsFromMetadata(virtual).map((dependency) => dependency.name),
    ["serde", "tokio"]
  )

  const mixed = metadataFixture()
  mixed.resolve.nodes[0].deps[2].dep_kinds = [{ kind: "build" }, { kind: null }]
  assert.deepEqual(
    extractNormalDepsFromMetadata(mixed).map((dependency) => dependency.name),
    ["build-helper", "serde", "tokio"]
  )

  assert.deepEqual(extractNormalDepsFromMetadata(null), [])
  assert.deepEqual(extractNormalDepsFromMetadata({}), [])
})

test("collectBundledNotices covers ConPTY, Alacritty, Lucide, iTerm2-Color-Schemes, Rust and SQLite", () => {
  const store = createTextStore()
  const notices = collectBundledNotices({ rootDir: ROOT, textStore: store, spdx: {} })
  const names = notices.map((notice) => notice.name)

  for (const name of [
    "Microsoft.Windows.Console.ConPTY",
    "Alacritty",
    "Lucide",
    "iTerm2-Color-Schemes",
    "Rust standard library",
    "SQLite",
  ]) {
    assert.ok(names.includes(name), name)
  }
  assert.equal(new Set(names).size, names.length)
  for (const notice of notices) {
    assert.ok(notice.files.length > 0, `${notice.name} has no license text`)
    assert.ok(notice.license, `${notice.name} has no license expression`)
  }

  const conpty = notices.find((notice) => notice.name === "Microsoft.Windows.Console.ConPTY")
  assert.match(conpty.url, /github\.com\/microsoft\/terminal/)
  assert.equal(conpty.version, "1.25.260930003")
  assert.equal(notices.find((notice) => notice.name === "Lucide").license, "ISC")
  assert.equal(notices.find((notice) => notice.name === "SQLite").license, "Public Domain")
})

test("formatNoticesText writes the package index and prints each license text once", () => {
  const store = createTextStore()
  const mit = store.addText("MIT license text")
  const packages = [
    {
      name: "Bravo",
      version: "2.0.0",
      license: "MIT",
      url: "https://example.test/bravo",
      files: [{ name: "MIT", text: mit }],
    },
    {
      name: "Alpha",
      version: "1.0.0",
      license: "MIT",
      url: "https://example.test/alpha",
      files: [{ name: "MIT", text: mit }],
    },
  ]

  const output = formatNoticesText({
    packages,
    texts: store.texts,
    targets: ["x86_64-unknown-linux-gnu"],
  })

  assert.match(output, /THIRD-PARTY NOTICES/)
  assert.match(output, /PACKAGE INDEX/)
  assert.ok(output.indexOf("1. Alpha") < output.indexOf("2. Bravo"))
  assert.match(output, /\[L1\] MIT/)
  assert.match(output, /Used by: Alpha 1\.0\.0, Bravo 2\.0\.0/)
  assert.equal(output.match(/MIT license text/g).length, 1)
})

test("parseCliArgs accepts the documented options and rejects the rest", () => {
  assert.deepEqual(
    parseCliArgs([
      "--out",
      "notices.txt",
      "--json",
      "notices.json",
      "--targets",
      "aarch64-apple-darwin, x86_64-pc-windows-msvc",
    ]),
    {
      out: "notices.txt",
      json: "notices.json",
      targets: ["aarch64-apple-darwin", "x86_64-pc-windows-msvc"],
      help: false,
    }
  )
  assert.equal(parseCliArgs(["--help"]).help, true)
  assert.equal(parseCliArgs([]).out, null)
  assert.throws(() => parseCliArgs(["--unknown"]), /Unknown option/)
  assert.throws(() => parseCliArgs(["--out"]), /needs a value/)
  assert.throws(() => parseCliArgs(["--targets", " , "]), /at least one target/)
})

const APP_VERSION_ENV = "TTERM_APP_VERSION"
const APP_CHANNEL_ENV = "TTERM_APP_CHANNEL"

test("build scripts inject the release version and channel into cargo builds", () => {
  for (const name of ["build-macos.sh", "build-linux.sh"]) {
    const source = readFileSync(join(PACKAGING_DIR, name), "utf8")
    const cargo = source.indexOf("cargo build --locked --workspace --profile dist")
    assert.ok(cargo >= 0, `${name} runs cargo build`)
    const version = source.indexOf(`${APP_VERSION_ENV}="$VERSION"`)
    const channel = source.indexOf(`${APP_CHANNEL_ENV}="$CHANNEL"`)
    assert.ok(version >= 0, `${name} sets ${APP_VERSION_ENV}`)
    assert.ok(channel >= 0, `${name} sets ${APP_CHANNEL_ENV}`)
    assert.ok(version < cargo, `${name} sets ${APP_VERSION_ENV} before cargo build`)
    assert.ok(channel < cargo, `${name} sets ${APP_CHANNEL_ENV} before cargo build`)
  }

  const windows = readFileSync(join(PACKAGING_DIR, "build-windows.ps1"), "utf8")
  assert.ok(windows.includes(`$env:${APP_VERSION_ENV} = $Version`))
  assert.ok(windows.includes(`$env:${APP_CHANNEL_ENV} = $Channel`))
  assert.ok(windows.includes("try {"))
  assert.ok(windows.includes("} finally {"))
  assert.ok(windows.includes(`Remove-Item -Path 'Env:${APP_VERSION_ENV}'`))
  assert.ok(windows.includes(`Remove-Item -Path 'Env:${APP_CHANNEL_ENV}'`))
})

test("every release workflow installs libudev-dev and pins cargo-packager 0.11.8", () => {
  for (const name of ["release-gpui.yml", "release-main.yml", "release-dev-beta.yml"]) {
    const source = readFileSync(join(ROOT, ".github", "workflows", name), "utf8")
    assert.match(source, /sudo apt-get install -y[\s\S]*?libudev-dev/, name)
    assert.match(source, /cache-bin: false/, name)
    assert.match(source, /cargo install --locked --force --version 0\.11\.8 cargo-packager/, name)
  }
})

test("build-macos requires macOS SDK 26 before building and in the staged binary", () => {
  const source = readFileSync(join(PACKAGING_DIR, "build-macos.sh"), "utf8")
  assert.match(source, /^MIN_MACOS_SDK_MAJOR=26$/m)
  assert.match(source, /xcrun --sdk macosx --show-sdk-version/)
  assert.match(source, /xcrun vtool -show-build/)
  assert.match(source, /if \(\( PREFLIGHT \)\); then\n\s+require_selected_sdk/)

  const cargo = source.indexOf("cargo build --locked --workspace --profile dist")
  const selected = source.lastIndexOf("require_selected_sdk", cargo)
  const staged = source.indexOf('require_binary_sdk "$STAGED_BINARY"')
  const packager = source.indexOf('"$PACKAGER_BIN" --config')
  assert.ok(selected >= 0 && selected < cargo, "the SDK is checked before cargo build")
  assert.ok(staged > cargo && staged < packager, "the staged binary is checked before packaging")
})

test("build-macos retries cargo-packager when hdiutil is briefly busy", () => {
  const source = readFileSync(join(PACKAGING_DIR, "build-macos.sh"), "utf8")
  assert.match(source, /^PACKAGER_ATTEMPTS=3$/m)
  const loop = source.indexOf("until run_packager; do")
  assert.ok(loop >= 0, "cargo-packager runs in a retry loop")
  const body = source.slice(loop, source.indexOf("\ndone\n", loop))
  assert.match(body, /packager_attempt >= PACKAGER_ATTEMPTS[\s\S]*?fail /)
  assert.match(body, /rm -f "\$OUT_DIR"\/\*\.dmg/)
  assert.match(body, /sleep /)
  assert.ok(loop < source.indexOf('ensure_dmg "$DMG_NAME"'), "the retry finishes before the DMG check")
})

test("every release workflow pins an Xcode 26 per macOS runner before the preflight", () => {
  for (const name of ["release-gpui.yml", "release-main.yml", "release-dev-beta.yml"]) {
    const source = readFileSync(join(ROOT, ".github", "workflows", name), "utf8")
    assert.match(source, /arch: aarch64\n\s+target: aarch64-apple-darwin\n\s+xcode: "26\.6"\n/, name)
    assert.match(source, /arch: x86_64\n\s+target: x86_64-apple-darwin\n\s+xcode: "26\.3"\n/, name)
    const select = source.indexOf("- name: Select Xcode ${{ matrix.xcode }}")
    assert.ok(select >= 0, `${name} selects the matrix Xcode`)
    assert.match(
      source.slice(select),
      /^- name: Select Xcode \$\{\{ matrix\.xcode \}\}\n\s+if: matrix\.platform == 'macos'\n\s+run: sudo xcode-select -s "\/Applications\/Xcode_\$\{\{ matrix\.xcode \}\}\.app"$/m,
      name
    )
    const preflight = source.indexOf("Preflight the macOS package contract")
    assert.ok(preflight > select, `${name} selects Xcode before the macOS preflight`)
  }
})

test("release workflows and packaging scripts sign artifacts with Node instead of pnpm", () => {
  for (const name of ["release-gpui.yml", "release-main.yml", "release-dev-beta.yml"]) {
    const source = readFileSync(join(ROOT, ".github", "workflows", name), "utf8")
    assert.ok(!source.includes("pnpm/action-setup"), `${name} installs pnpm`)
    assert.ok(!source.includes("pnpm install"), `${name} runs pnpm install`)
    assert.ok(source.includes("actions/setup-node@v6"), `${name} sets up Node`)
    assert.match(source, /node-version: lts\/\*/, `${name} pins Node lts/*`)
  }

  for (const name of ["build-macos.sh", "build-linux.sh", "build-windows.ps1"]) {
    const source = readFileSync(join(PACKAGING_DIR, name), "utf8")
    assert.ok(
      source.includes("node scripts/packaging/sign-artifact.mjs"),
      `${name} calls sign-artifact.mjs`
    )
    assert.ok(!source.includes("pnpm tauri signer"), `${name} still calls pnpm tauri signer`)
    assert.ok(!source.includes("pnpm"), `${name} still references pnpm`)
  }
})

test("release-main publishes stable releases and the stable updater manifest", () => {
  const source = readFileSync(
    join(ROOT, ".github", "workflows", "release-main.yml"),
    "utf8"
  )
  assert.match(source, /^name: Release Main/m)
  assert.match(source, /tags: \['v\*', '!v\*-\*'\]/)
  assert.match(source, /workflow_dispatch:[\s\S]*?dry_run:[\s\S]*?default: true/)
  assert.match(source, /group: release-production/)
  assert.ok(source.includes("scripts/packaging/app-version.mjs"))
  assert.ok(!source.includes("package.json"))
  assert.ok(source.includes("git merge-base --is-ancestor"))
  assert.ok(source.includes(".github/scripts/generate-release-notes.mjs"))
  assert.match(source, /--prerelease=false/)
  assert.ok(source.includes("update/stable/latest.json"))
  assert.ok(!source.includes("update/beta-dev/"))
  assert.ok(!source.includes("beta-dev"))
  assert.ok(!source.includes("gpui-beta"))
})

test("release-dev-beta computes the next beta tag and publishes both beta-dev manifests", () => {
  const source = readFileSync(
    join(ROOT, ".github", "workflows", "release-dev-beta.yml"),
    "utf8"
  )
  assert.match(source, /^name: Release Dev Beta/m)
  assert.match(source, /branches: \['dev-beta'\]/)
  assert.match(source, /workflow_dispatch:[\s\S]*?dry_run:[\s\S]*?default: true/)
  assert.match(source, /group: release-dev-beta/)
  assert.ok(source.includes("scripts/packaging/app-version.mjs"))
  assert.ok(!source.includes("package.json"))
  assert.match(source, /git ls-remote --refs --tags origin "v\$\{BETA_BASE\}-beta\.\*"/)
  assert.ok(source.includes('BETA_VERSION="${BETA_BASE}-beta.$(( ${LATEST_BETA:-0} + 1 ))"'))
  assert.ok(source.includes("git merge-base --is-ancestor"))
  assert.ok(source.includes(".github/scripts/generate-release-notes.mjs"))
  assert.match(source, /--prerelease\b/)
  assert.ok(source.includes("update/beta-dev/latest.json"))
  assert.ok(source.includes("pages/beta-dev/latest.json"))
  assert.ok(!source.includes("update/stable/"))
})
