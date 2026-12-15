import assert from "node:assert/strict"
import { existsSync, readFileSync } from "node:fs"
import { join } from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"

import { buildUpdaterManifest } from "../../.github/scripts/build-updater-manifest.mjs"
import {
  CHANNELS,
  buildPackagerConfig,
  expectedUpdaterArtifactName,
  resolveTargetTriple,
} from "../packaging/gpui/packager-config.mjs"
import {
  collectBundledNotices,
  createTextStore,
  extractNormalDepsFromMetadata,
  formatNoticesText,
  normalizeExpression,
  parseCliArgs,
} from "../packaging/gpui/gen-third-party-notices.mjs"

const ROOT = fileURLToPath(new URL("../../", import.meta.url))
const PACKAGING_DIR = join(ROOT, "scripts", "packaging", "gpui")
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

test("production and gpui-dev never share a name or identifier", () => {
  assert.notEqual(CHANNELS.production.name, CHANNELS["gpui-dev"].name)
  assert.notEqual(CHANNELS.production.productName, CHANNELS["gpui-dev"].productName)
  assert.notEqual(CHANNELS.production.identifier, CHANNELS["gpui-dev"].identifier)
  assert.equal(CHANNELS.production.enableSystemIntegration, true)
  assert.equal(CHANNELS["gpui-dev"].enableSystemIntegration, false)
})

test("windows packages carry ConPTY, the notices and the parameterized NSIS hooks", () => {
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
    assert.equal(config.nsis.installMode, "currentUser")
    assert.deepEqual(config.nsis.languages, ["English"])
    assert.ok(
      config.nsis.installerHooks.endsWith(
        join("scripts", "packaging", "gpui", "windows", "hooks.nsh")
      ),
      config.nsis.installerHooks
    )
  }
})

test("macOS packages carry the local-network Info.plist, the notices and a signing identity", () => {
  const infoPlist = join(ROOT, "src-tauri", "Info.plist")

  withSigningIdentity(undefined, () => {
    for (const arch of ["aarch64", "x86_64"]) {
      const config = createConfig({ platform: "macos", arch }, "production")

      assert.deepEqual(config.formats, ["app", "dmg"])
      assert.ok(config.resources.some((resource) => resource.target === "THIRD-PARTY-NOTICES.txt"))
      assert.equal(config.macos.signingIdentity, "-")
      assert.equal(config.macos.infoPlistPath, infoPlist)
      assert.ok(existsSync(config.macos.infoPlistPath))
      assert.match(readFileSync(config.macos.infoPlistPath, "utf8"), /NSLocalNetworkUsageDescription/)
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
})

test("linux packages declare the Wayland, X11, GPU, font and dbus runtime libraries", () => {
  const config = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    formats: ["appimage", "deb", "rpm"],
  })

  assert.deepEqual(config.formats, ["appimage", "deb", "rpm"])
  assert.ok(config.resources.some((resource) => resource.target === "THIRD-PARTY-NOTICES.txt"))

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

  const stable = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    version: "0.8.3",
    formats: ["rpm"],
  })
  assert.equal(stable.version, "0.8.3")
  assert.equal(stable.rpm.release, undefined)

  const explicit = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    version: "0.8.3-beta.1",
    formats: ["rpm"],
    rpmRelease: "7",
  })
  assert.equal(explicit.version, "0.8.3")
  assert.equal(explicit.rpm.release, "7")

  // appimage and deb keep the full prerelease version.
  const multi = createConfig({ platform: "linux", arch: "x86_64" }, "production", {
    version: "0.8.3-beta.1",
    formats: ["appimage", "deb", "rpm"],
  })
  assert.equal(multi.version, "0.8.3-beta.1")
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
    assert.equal(manifest.platforms["linux-x86_64-rpm"].url, `https://github.com/owner/tTerm/releases/download/v${version}/${encodeURIComponent(artifacts[5])}`)
    assert.deepEqual(manifest.platforms["windows-x86_64"], manifest.platforms["windows-x86_64-nsis"])
    assert.deepEqual(manifest.platforms["linux-x86_64"], manifest.platforms["linux-x86_64-appimage"])
  }
})

test("the beta RPM artifact name follows the expected updater pattern", () => {
  const rpm = expectedUpdaterArtifactName({
    productName: "tTerm",
    version: "0.8.3-beta.1",
    platform: "linux",
    arch: "x86_64",
    format: "rpm",
  })
  assert.match(rpm, /\.x86_64\.rpm$/)
  assert.ok(rpm.includes("0.8.3"))
  assert.ok(rpm.includes("beta.1"))
})

const HOOKS = readFileSync(join(PACKAGING_DIR, "windows", "hooks.nsh"), "utf8")

function codeLines(source) {
  return source
    .split("\n")
    .filter((line) => !line.trimStart().startsWith(";"))
}

test("hooks.nsh parameterizes the identity and guards the uninstall hooks", () => {
  for (const define of [
    "PRODUCT_NAME",
    "APP_IDENTIFIER",
    "MAIN_BINARY_NAME",
    "MANUFACTURER",
    "ENABLE_SYSTEM_INTEGRATION",
  ]) {
    assert.ok(HOOKS.includes(`!ifndef ${define}`), define)
  }

  assert.ok(HOOKS.includes("!macro NSIS_HOOK_POSTINSTALL"))
  assert.ok(HOOKS.includes("!macro NSIS_HOOK_PREUNINSTALL"))

  const preuninstall = HOOKS.indexOf("!macro NSIS_HOOK_PREUNINSTALL")
  const updateGuard = HOOKS.indexOf("$UpdateMode <> 1")
  assert.ok(preuninstall >= 0, "preuninstall macro")
  assert.ok(updateGuard > preuninstall, "the update guard must be inside the preuninstall hook")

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

test("the GPUI release workflow runs only on workflow_dispatch", () => {
  assert.match(WORKFLOW, /^name: Release GPUI \(isolated beta\)$/m)
  const triggers = yamlSection(WORKFLOW, "on")
  const triggerKeys = [...triggers.matchAll(/^ {2}([A-Za-z_]+):/gm)].map((match) => match[1])
  assert.deepEqual(triggerKeys, ["workflow_dispatch"])
  assert.doesNotMatch(WORKFLOW, /^ {2}push:/m)
  assert.doesNotMatch(WORKFLOW, /^ {2}pull_request:/m)
  assert.match(triggers, /^ {6}dry_run:/m)
})

test("the GPUI release workflow pins the packager and builds every release target", () => {
  assert.match(WORKFLOW, /cargo install --locked --version 0\.11\.8 cargo-packager/)
  for (const target of TARGETS) {
    assert.ok(WORKFLOW.includes(target.triple), target.triple)
  }
  for (const script of ["build-macos.sh", "build-linux.sh", "build-windows.ps1"]) {
    assert.ok(WORKFLOW.includes(script), script)
  }
  assert.match(WORKFLOW, /ubuntu-24\.04/)
  assert.match(WORKFLOW, /macos-latest/)
  assert.match(WORKFLOW, /windows-latest/)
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

test("normalizeExpression turns cargo aliases into SPDX expressions", () => {
  assert.equal(normalizeExpression("MIT/Apache-2.0"), "MIT OR Apache-2.0")
  assert.equal(normalizeExpression("  MIT  /  Apache-2.0  "), "MIT OR Apache-2.0")
  assert.equal(normalizeExpression("MIT OR\nApache-2.0"), "MIT OR Apache-2.0")
  assert.equal(normalizeExpression("MIT OR Apache-2.0 WITH LLVM-exception"), "MIT OR Apache-2.0 WITH LLVM-exception")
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
