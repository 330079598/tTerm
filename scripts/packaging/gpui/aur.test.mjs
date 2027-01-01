import assert from "node:assert/strict"
import { execFileSync, spawnSync } from "node:child_process"
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import test from "node:test"
import { fileURLToPath, pathToFileURL } from "node:url"

const script = fileURLToPath(new URL("./arch/publish-aur.sh", import.meta.url))
const workflow = (name) =>
  readFileSync(new URL(`../../../.github/workflows/release-${name}.yml`, import.meta.url), "utf8")

test("only opted-in stable tags can publish to AUR after the stable release", () => {
  const source = workflow("main")
  const prepare = source.slice(source.indexOf("\n  prepare-aur:"), source.indexOf("\n  publish-aur:"))
  const publish = source.slice(source.indexOf("\n  publish-aur:"))
  assert.match(prepare, /needs: \[prepare, publish\]/)
  assert.ok(prepare.includes("github.repository == '330079598/tTerm'"))
  assert.ok(prepare.includes("vars.AUR_ENABLED == 'true' && !inputs.dry_run"))
  assert.ok(prepare.includes("github.ref == format('refs/tags/{0}', needs.prepare.outputs.release_tag)"))
  assert.ok(prepare.includes(".isDraft == false and .isPrerelease == false"))
  assert.match(prepare, /needs\.publish\.outputs\.recipe_sha256[\s\S]+sha256sum --check[\s\S]+makepkg --verifysource[\s\S]+makepkg --printsrcinfo > \.SRCINFO/)
  assert.match(prepare, /include-hidden-files: true/)
  assert.doesNotMatch(prepare, /AUR_SSH_PRIVATE_KEY|environment: aur/)
  assert.match(publish, /needs: \[prepare, prepare-aur, publish-stable-manifest\]/)
  assert.match(publish, /environment: aur/)
  assert.match(publish, /secrets\.AUR_SSH_PRIVATE_KEY/)
  assert.match(publish, /bash scripts\/packaging\/gpui\/arch\/publish-aur\.sh/)
  assert.doesNotMatch(publish, /makepkg --|contents: write/)
  for (const channel of ["dev-beta", "gpui"]) {
    assert.doesNotMatch(workflow(channel), /publish-aur|AUR_ENABLED|AUR_SSH_PRIVATE_KEY/)
  }
})

function localAur(t) {
  const root = mkdtempSync(join(tmpdir(), "tterm-aur-"))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const remote = join(root, "remote.git")
  // Route the production SSH URL to a disposable bare repository. Deny every
  // network protocol even if the URL changes or the rewrite stops matching.
  const env = {
    ...process.env,
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: join(root, "empty-config"),
    GIT_ALLOW_PROTOCOL: "file",
    GIT_CONFIG_COUNT: "2",
    GIT_CONFIG_KEY_0: `url.${pathToFileURL(remote).href}.insteadOf`,
    GIT_CONFIG_VALUE_0: "ssh://aur@aur.archlinux.org/tterm-bin.git",
    GIT_CONFIG_KEY_1: "core.autocrlf",
    GIT_CONFIG_VALUE_1: "false",
    AUR_SSH_PRIVATE_KEY: "test-placeholder",
    AUR_KNOWN_HOSTS: "test-host",
    AUR_GIT_NAME: "Test maintainer",
    AUR_GIT_EMAIL: "test@example.invalid",
    RUNNER_TEMP: "./scratch",
  }
  const git = (...args) => execFileSync("git", args, { cwd: root, env, encoding: "utf8" }).trim()
  git("init", "--quiet", "--bare", "--initial-branch=master", remote)
  const query = (...args) => git("--git-dir", remote, ...args)
  function run(version, { name = "tterm-bin", hash = "abc", success = true } = {}) {
    const cwd = mkdtempSync(join(root, "run-"))
    const recipe = join(cwd, "recipe")
    mkdirSync(recipe)
    mkdirSync(join(cwd, "scratch"))
    writeFileSync(join(recipe, ".SRCINFO"),
      `pkgbase = tterm-bin\n\tpkgver = ${version}\n\tpkgrel = 1\n\tsha256sums = ${hash}\npkgname = ${name}\n`)
    writeFileSync(join(recipe, "PKGBUILD"), "exit 99\n")
    writeFileSync(join(recipe, "LICENSE"), "MIT\n")
    writeFileSync(join(recipe, "extra.rpm"), "never upload")
    // Hosts without makepkg only need to compare the numeric fixture versions.
    const command = [
      'if ! command -v vercmp >/dev/null; then',
      '  vercmp() { if [[ $1 == "$2" ]]; then echo 0; elif [[ $1 > $2 ]]; then echo 1; else echo -1; fi; }',
      'fi',
      'source "$1"',
    ].join("\n")
    const result = spawnSync("bash", ["-c", command, "aur-test", script.replaceAll("\\", "/")], {
      cwd, env: { ...env, VERSION: version }, encoding: "utf8",
    })
    const output = result.stdout + result.stderr
    assert.equal(result.status === 0, success, output)
    assert.doesNotMatch(output, /test-placeholder/)
    assert.deepEqual(readdirSync(join(cwd, "scratch")), [])
    return output
  }
  return { run, query }
}

test("AUR creates master, advances once per version and rejects stale or inconsistent input", (t) => {
  const { run, query } = localAur(t)
  assert.match(run("1.2.3-beta.1", { success: false }), /stable/)
  assert.match(run("1.2.3", { name: "another", success: false }), /Expected tterm-bin/)
  run("1.2.3")
  assert.deepEqual(query("ls-tree", "--name-only", "master").split(/\r?\n/), [
    ".SRCINFO", "LICENSE", "PKGBUILD",
  ])
  assert.match(run("1.2.3"), /already has/)
  assert.match(run("1.2.3", { hash: "changed", success: false }), /Metadata changed/)
  run("1.2.4")
  assert.match(run("1.2.3"), /newer version/)
  assert.equal(query("rev-list", "--count", "master"), "2")
  assert.match(query("show", "master:.SRCINFO"), /pkgver = 1\.2\.4/)
})
