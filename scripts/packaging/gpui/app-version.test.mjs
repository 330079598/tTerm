import assert from "node:assert/strict"
import { spawnSync } from "node:child_process"
import { readFileSync } from "node:fs"
import { join } from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"

import {
  baseVersion,
  nextPatchVersion,
  parseCargoPackageVersion,
  readAppVersion,
} from "./app-version.mjs"

const ROOT = fileURLToPath(new URL("../../..", import.meta.url))
const CLI_PATH = fileURLToPath(new URL("./app-version.mjs", import.meta.url))

function runCli(args = []) {
  return spawnSync(process.execPath, [CLI_PATH, ...args], { encoding: "utf8", cwd: ROOT })
}

test("parseCargoPackageVersion reads only the [package] version", () => {
  const toml = `
[workspace]
members = ["crates/a"]

[dependencies]
version = "9.9.9"

[package]
name = "tterm-gpui"
version = "0.8.2"
edition = "2024"

[package.metadata.release]
version = "1.2.3"
`
  assert.equal(parseCargoPackageVersion(toml), "0.8.2")
})

test("parseCargoPackageVersion ignores version lines outside [package]", () => {
  const toml = `
[workspace]
version = "1.0.0"

[package.metadata.demo]
version = "2.0.0"
`
  assert.throws(() => parseCargoPackageVersion(toml), /Missing \[package\] version/)
  assert.throws(
    () => parseCargoPackageVersion("[package]\nname = \"demo\"\n"),
    /Missing \[package\] version/
  )
  assert.throws(() => parseCargoPackageVersion('[package]\nversion = ""\n'), /Empty \[package\] version/)
})

test("readAppVersion reads the real GPUI crate manifest", () => {
  const manifest = readFileSync(
    join(ROOT, "crates", "tterm-gpui", "Cargo.toml"),
    "utf8"
  )
  assert.equal(readAppVersion(), parseCargoPackageVersion(manifest))
  assert.match(readAppVersion(), /^[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?$/)
})

test("baseVersion strips a prerelease suffix and validates numeric semver", () => {
  assert.equal(baseVersion("0.8.2"), "0.8.2")
  assert.equal(baseVersion("0.8.2-beta.1"), "0.8.2")
  assert.equal(baseVersion("1.2.3-rc.10"), "1.2.3")
  for (const invalid of ["", "v0.8.2", "0.8", "0.8.x", "0.8.2-", "0.8.2+meta"]) {
    assert.throws(() => baseVersion(invalid), /Invalid version/, invalid)
  }
})

test("nextPatchVersion increments the patch component of the base version", () => {
  assert.equal(nextPatchVersion("0.8.2"), "0.8.3")
  assert.equal(nextPatchVersion("0.8.2-beta.1"), "0.8.3")
  assert.equal(nextPatchVersion("1.9.9-rc.2"), "1.9.10")
  assert.throws(() => nextPatchVersion("0.8"), /Invalid version/)
})

test("CLI prints the version, base version and next patch version", () => {
  const version = readAppVersion()
  const plain = runCli()
  assert.equal(plain.status, 0, plain.stderr)
  assert.equal(plain.stdout, `${version}\n`)

  const base = runCli(["--base"])
  assert.equal(base.status, 0, base.stderr)
  assert.equal(base.stdout, `${baseVersion(version)}\n`)

  const nextPatch = runCli(["--next-patch"])
  assert.equal(nextPatch.status, 0, nextPatch.stderr)
  assert.equal(nextPatch.stdout, `${nextPatchVersion(version)}\n`)
})

test("CLI rejects unknown flags", () => {
  const result = runCli(["--bogus"])
  assert.notEqual(result.status, 0)
  assert.equal(result.stdout, "")
  assert.match(result.stderr, /Unknown option: --bogus/)
})
