// The Linux release runner already has the exact binary and desktop files in
// its RPM. Keep a standalone PKGBUILD so Arch users can reproduce the package.
import { execFileSync } from "node:child_process"
import { createHash } from "node:crypto"
import {
  copyFileSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync,
} from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"
import { CHANNELS, expectedUpdaterArtifactName } from "./packager-config.mjs"

const template = new URL("./arch/PKGBUILD", import.meta.url)
const license = fileURLToPath(new URL("../../../LICENSE", import.meta.url))

/** Names for the stable and beta-dev production builds, in pacman's version order. */
export function archPlan(version) {
  if (!/^\d+\.\d+\.\d+(-beta\.\d+)?$/.test(version)) {
    throw new Error("Use a stable X.Y.Z or beta X.Y.Z-beta.N version for Arch Linux.")
  }
  const pkgver = version.replace("-beta.", "beta")
  return {
    version,
    pkgver,
    archive: `tterm-bin-${pkgver}-1-x86_64.pkg.tar.zst`,
    rpm: expectedUpdaterArtifactName({
      productName: CHANNELS.production.productName, version,
      platform: "linux", arch: "x86_64", format: "rpm",
    }),
  }
}

function sha256(path) {
  if (!statSync(path).size) throw new Error(`Empty Arch package input: ${path}`)
  return createHash("sha256").update(readFileSync(path)).digest("hex")
}

/** Pin both downloads to the exact files used for this release, even before its tag exists. */
export function archRecipe(plan, directory) {
  const pins = {
    _version: plan.version,
    _rpm: plan.rpm,
    _rpm_sha256: sha256(join(directory, plan.rpm)),
    _license_sha256: sha256(license),
  }
  let recipe = readFileSync(template, "utf8")
  for (const [key, value] of Object.entries(pins)) {
    const line = new RegExp(`^${key}=.*$`, "m")
    if (!line.test(recipe)) throw new Error(`Missing ${key} in the Arch PKGBUILD.`)
    recipe = recipe.replace(line, `${key}=${value}`)
  }
  return recipe
}

function build(plan, directory) {
  const cwd = mkdtempSync(join(tmpdir(), "tterm-arch-"))
  try {
    copyFileSync(join(directory, plan.rpm), join(cwd, plan.rpm))
    copyFileSync(license, join(cwd, `tterm-${plan.version}-LICENSE`))
    writeFileSync(join(cwd, "PKGBUILD"), archRecipe(plan, cwd))
    // Ubuntu has no Arch package database. The recipe only unpacks files.
    // pacman resolves the declared runtime dependencies on the user's machine.
    execFileSync("makepkg", ["--nodeps"], {
      cwd, stdio: "inherit", env: { ...process.env, PKGEXT: ".pkg.tar.zst" },
    })
    const pkg = execFileSync("pacman", ["-Qp", plan.archive], { cwd, encoding: "utf8" }).trim()
    if (pkg !== `tterm-bin ${plan.pkgver}-1`) throw new Error(`Unexpected Arch package: ${pkg}`)
    for (const name of [plan.archive, "PKGBUILD"]) {
      copyFileSync(join(cwd, name), join(directory, name))
    }
  } finally {
    rmSync(cwd, { recursive: true, force: true })
  }
}

/** Check the downloaded workflow artifacts before opening a GitHub release. */
export function verifyArchPackage(plan, directory) {
  if (!statSync(join(directory, plan.archive)).size) throw new Error(`Empty ${plan.archive}`)
  if (readFileSync(join(directory, "PKGBUILD"), "utf8") !== archRecipe(plan, directory)) {
    throw new Error("The Arch PKGBUILD does not match this release and its RPM.")
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const [action, version, directory] = process.argv.slice(2)
  if (!["build", "verify"].includes(action) || !directory) {
    throw new Error("Usage: node scripts/packaging/gpui/arch.mjs build|verify VERSION PACKAGE_DIR")
  }
  const plan = archPlan(version)
  if (action === "build") build(plan, resolve(directory))
  verifyArchPackage(plan, resolve(directory))
}
