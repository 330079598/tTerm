import assert from "node:assert/strict"
import { execFileSync } from "node:child_process"
import { createHash } from "node:crypto"
import { mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, statSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import test from "node:test"
import { readAppVersion } from "./app-version.mjs"
import { archPlan, archRecipe, verifyArchPackage } from "./arch.mjs"
import { createRpmPlan } from "./rpm.mjs"

const sourceDir = new URL("./arch/source/", import.meta.url)
const license = new URL("../../LICENSE", import.meta.url)

test("the checkout builds tterm with the same runtime requirements as tterm-bin", () => {
  const metadata = execFileSync("bash", ["-ec", [
    'startdir="$PWD"',
    "source ./PKGBUILD",
    'echo "$pkgname $pkgver $arch ${conflicts[*]}"',
    'echo "${depends[*]}"',
    "source ../PKGBUILD",
    'echo "$pkgname ${conflicts[*]}"',
    'echo "${depends[*]}"',
  ].join("\n")], { cwd: sourceDir, encoding: "utf8" })
  const [source, runtime, binary, binaryRuntime] = metadata.trim().split("\n")
  assert.equal(source, `tterm ${archPlan(readAppVersion()).pkgver} x86_64 tterm-bin`)
  assert.equal(binary, "tterm-bin tterm")
  assert.equal(runtime, binaryRuntime)
})

test("makepkg runs Cargo and the notices generator from the checkout root", () => {
  const steps = execFileSync("bash", ["-ec", [
    'startdir="$PWD"',
    "source ./PKGBUILD",
    'srcdir="$(mktemp -d)"',
    "trap 'rmdir \"$srcdir\"' EXIT",
    'cargo() { test -f Cargo.lock && test -f crates/tterm-gpui/Cargo.toml && echo "$1"; }',
    'node() { test -f "$1" && echo "$1"; }',
    '(cd "$srcdir" && prepare)',
    '(cd "$srcdir" && build)',
  ].join("\n")], { cwd: sourceDir, encoding: "utf8" })
  assert.deepEqual(steps.trim().split("\n"), [
    "fetch", "build", "scripts/packaging/gen-third-party-notices.mjs",
  ])
})

// The package needs a case-sensitive filesystem for tTerm and its tterm symlink.
test("the source package installs the Linux launcher, icons and licenses", {
  skip: process.platform !== "linux",
}, (t) => {
  const directory = mkdtempSync(join(tmpdir(), "tterm-arch-source-"))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  const srcdir = join(directory, "src")
  const pkgdir = join(directory, "pkg")
  const dist = join(srcdir, "target", "x86_64-unknown-linux-gnu", "dist")
  mkdirSync(dist, { recursive: true })
  writeFileSync(join(dist, "tterm-gpui"), "local build")
  writeFileSync(join(srcdir, "THIRD-PARTY-NOTICES.txt"), "notices")
  execFileSync("bash", ["-ec", [
    'startdir="$PWD"',
    "source ./PKGBUILD",
    'cd "$srcdir"',
    "package",
  ].join("\n")], { cwd: sourceDir, env: { ...process.env, srcdir, pkgdir } })

  const plan = createRpmPlan({ version: readAppVersion(), stageDir: srcdir, outDir: directory, workDir: directory })
  const binary = join(pkgdir, plan.binary.installPath)
  assert.equal(readFileSync(binary, "utf8"), "local build")
  assert.equal(statSync(binary).mode & 0o777, 0o755)
  assert.equal(readlinkSync(join(pkgdir, "usr/bin/tterm")), "tTerm")
  assert.equal(readFileSync(join(pkgdir, plan.desktop.installPath), "utf8"), plan.desktopEntry)
  for (const icon of plan.icons) {
    assert.deepEqual(readFileSync(join(pkgdir, icon.installPath)), readFileSync(icon.src))
  }
  const licenses = join(pkgdir, "usr/share/licenses/tterm")
  assert.deepEqual(readFileSync(join(licenses, "LICENSE")), readFileSync(license))
  assert.equal(readFileSync(join(licenses, "THIRD-PARTY-NOTICES.txt"), "utf8"), "notices")
})

function fixture(t, version) {
  const directory = mkdtempSync(join(tmpdir(), "tterm-arch-test-"))
  t.after(() => rmSync(directory, { recursive: true, force: true }))
  const plan = archPlan(version)
  writeFileSync(join(directory, plan.rpm), "release RPM")
  writeFileSync(join(directory, "PKGBUILD"), archRecipe(plan, directory))
  return { directory, plan }
}

for (const [version, pkgver, rpm] of [
  ["1.2.3", "1.2.3", "tTerm-1.2.3-1.x86_64.rpm"],
  ["1.2.3-beta.14", "1.2.3beta14", "tTerm-1.2.3-beta.14.x86_64.rpm"],
]) {
  test(`Arch recipe for ${version} resolves the release URLs, hashes and pacman version`, (t) => {
    const { directory, plan } = fixture(t, version)
    assert.equal(plan.archive, `tterm-bin-${pkgver}-1-x86_64.pkg.tar.zst`)
    const metadata = execFileSync("bash", ["-ec", [
      "source ./PKGBUILD",
      'echo "$pkgname-$pkgver-$pkgrel-$arch.pkg.tar.zst"',
      'printf "%s\\n" "${source[@]}" "${sha256sums[@]}" "${provides[@]}" "${conflicts[@]}"',
    ].join("\n")], { cwd: directory, encoding: "utf8" })
    assert.deepEqual(metadata.trim().split("\n"), [
      plan.archive,
      `https://github.com/330079598/tTerm/releases/download/v${version}/${rpm}`,
      `tterm-${version}-LICENSE::https://raw.githubusercontent.com/330079598/tTerm/v${version}/LICENSE`,
      createHash("sha256").update("release RPM").digest("hex"),
      createHash("sha256").update(readFileSync(license)).digest("hex"),
      `tterm=${pkgver}`,
      "tterm",
    ])
  })
}

test("Arch packages reject isolated previews and invalid release versions", () => {
  for (const version of ["0.8.3-gpui-beta.1", "0.8.3-beta", "1.0.0-rc.1", "1.2.3\nexit 1"]) {
    assert.throws(() => archPlan(version), /stable/)
  }
})

test("Arch release verification requires the package and pins the recipe to the RPM", (t) => {
  const { directory, plan } = fixture(t, "1.2.3")
  const verify = () => verifyArchPackage(plan, directory)
  assert.throws(verify, /ENOENT/)
  writeFileSync(join(directory, plan.archive), "")
  assert.throws(verify, /Empty/)
  writeFileSync(join(directory, plan.archive), "package")
  verify()
  writeFileSync(join(directory, plan.rpm), "different RPM")
  assert.throws(verify, /PKGBUILD/)
  writeFileSync(join(directory, plan.rpm), "")
  assert.throws(verify, /Empty/)
})
