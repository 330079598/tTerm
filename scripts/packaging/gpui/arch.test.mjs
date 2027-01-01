import assert from "node:assert/strict"
import { execFileSync } from "node:child_process"
import { createHash } from "node:crypto"
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import test from "node:test"
import { archPlan, archRecipe, verifyArchPackage } from "./arch.mjs"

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
      createHash("sha256").update(readFileSync(new URL("../../../LICENSE", import.meta.url))).digest("hex"),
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
