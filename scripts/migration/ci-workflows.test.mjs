import test from "node:test"
import assert from "node:assert/strict"
import fs from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"

// The workflows are YAML, so this file parses the small subset they use
// itself: key blocks, dash lists and run scripts. That keeps the check free
// of npm dependencies and makes a parse failure name the workflow.
const root = fileURLToPath(new URL("../../", import.meta.url))
const core = "tterm-core"
const scalar = /^(\s*)(?:-\s+)?[A-Za-z0-9_.-]+:\s*[|>][+-]?\d?\s*(?:#.*)?$/
const runLine = /^(\s*)(?:-\s+)?run:\s*(.*)$/
const scalarStyle = /^([|>])([+-]?)(\d?)\s*(?:#.*)?$/
const ignoredFunction =
  /#\s*\[\s*ignore\b[^\]]*\]\s*(?:#\s*\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_]\w*)/g

function read(relative) {
  return fs.readFileSync(path.join(root, relative), "utf8")
}

function indentation(line) {
  return line.length - line.trimStart().length
}

/** Returns every YAML hygiene problem: tabs, odd indents and empty run blocks. */
function yamlErrors(source) {
  const errors = []
  let block = null
  source.split(/\r?\n/).forEach((line, index) => {
    const number = index + 1
    if (line.includes("\t")) errors.push(`${number}: tab character`)
    if (!line.trim()) return
    const indent = indentation(line)
    if (block) {
      if (indent > block.indent) {
        block.body += 1
        return
      }
      if (block.body === 0) errors.push(`${block.line}: block scalar has no indented body`)
      block = null
    }
    if (line.trimStart().startsWith("#")) return
    if (indent % 2 !== 0) errors.push(`${number}: ${indent} spaces is not a multiple of 2`)
    if (scalar.test(line)) block = { indent, line: number, body: 0 }
  })
  if (block && block.body === 0) errors.push(`${block.line}: block scalar has no indented body`)
  return errors
}

function unquote(value) {
  const quoted = value.match(/^(['"])([\s\S]*)\1$/)
  return quoted ? quoted[2] : value
}

/** Folds the same-indented lines of a `>` block scalar into one line. */
function fold(lines) {
  const paragraphs = lines.join("\n").split(/\n{2,}/)
  const folded = paragraphs.map((p) =>
    p
      .split("\n")
      .map((line) => line.trim())
      .join(" ")
  )
  return folded.join("\n")
}

/** Reads every `run:` value, inline or from a folded/literal block scalar. */
function runCommands(source) {
  const lines = source.split(/\r?\n/)
  const commands = []
  for (let index = 0; index < lines.length; index += 1) {
    const match = lines[index].match(runLine)
    if (!match) continue
    const headerIndent = match[1].length
    const value = match[2].trim()
    const style = value.match(scalarStyle)
    if (!style) {
      commands.push(unquote(value))
      continue
    }
    const body = []
    let next = index + 1
    for (; next < lines.length; next += 1) {
      if (!lines[next].trim()) body.push("")
      else if (indentation(lines[next]) <= headerIndent) break
      else body.push(lines[next])
    }
    const indents = body.filter((line) => line.trim()).map(indentation)
    const base = indents.length > 0 ? Math.min(...indents) : 0
    const dedented = body.map((line) => line.slice(base))
    while (dedented.length > 0 && !dedented[0].trim()) dedented.shift()
    while (dedented.length > 0 && !dedented[dedented.length - 1].trim()) dedented.pop()
    commands.push(style[1] === ">" ? fold(dedented) : dedented.join("\n"))
    index = next - 1
  }
  return commands
}

function keyIndex(lines, key, start, end, indent) {
  for (let index = start; index < end; index += 1) {
    const line = lines[index]
    if (!line.trim() || line.trimStart().startsWith("#")) continue
    if (indentation(line) === indent && line.trim() === `${key}:`) return index
  }
  return -1
}

function blockEnd(lines, start, indent) {
  for (let index = start; index < lines.length; index += 1) {
    const line = lines[index]
    if (!line.trim() || line.trimStart().startsWith("#")) continue
    if (indentation(line) <= indent) return index
  }
  return lines.length
}

/** Returns the dash-list under a key path such as `on.push.branches`. */
function listAt(source, keys) {
  const lines = source.split(/\r?\n/)
  let start = 0
  let end = lines.length
  let indent = 0
  for (const key of keys) {
    const found = keyIndex(lines, key, start, end, indent)
    if (found < 0) return null
    start = found + 1
    end = blockEnd(lines, start, indent)
    const child = lines
      .slice(start, end)
      .find((line) => line.trim() && !line.trimStart().startsWith("#"))
    if (!child) return []
    indent = indentation(child)
  }
  return lines
    .slice(start, end)
    .map((line) => line.trim())
    .filter((line) => line.startsWith("- "))
    .map((line) => unquote(line.slice(2).trim()))
}

function words(command) {
  return command
    .replace(/\\\r?\n/g, " ")
    .split(/\s+/)
    .filter(Boolean)
}

function isIgnoredCargoTest(command) {
  const parts = words(command)
  const start = parts.findIndex((part, index) => part === "cargo" && parts[index + 1] === "test")
  if (start < 0) return false
  const separator = parts.indexOf("--", start + 2)
  return separator > start && parts.indexOf("--ignored", separator + 1) > separator
}

function packageTarget(command) {
  const parts = words(command)
  for (let index = 0; index < parts.length; index += 1) {
    const flag = parts[index].match(/^(?:-p|--package)(?:=(.+))?$/)
    if (flag) return flag[1] ?? parts[index + 1] ?? null
  }
  return null
}

function filterTokens(command) {
  const parts = words(command)
  const ignored = parts.indexOf("--ignored")
  return ignored < 0 ? [] : parts.slice(ignored + 1).filter((part) => !part.startsWith("-"))
}

/** Returns why an ignored cargo test cannot resolve its package or filters. */
function cargoErrors(command, ignoredTests) {
  const errors = []
  if (!isIgnoredCargoTest(command)) return errors
  if (packageTarget(command) !== core) errors.push(`must select -p ${core}: ${command}`)
  const filters = filterTokens(command)
  if (filters.length === 0) errors.push(`no filter after --ignored: ${command}`)
  for (const filter of filters) {
    if (!ignoredTests.some((name) => name.includes(filter))) {
      errors.push(`no #[ignore] test matches ${filter}: ${command}`)
    }
  }
  return errors
}

function stripComments(source) {
  let code = ""
  let index = 0
  while (index < source.length) {
    const rest = source.slice(index)
    if (rest.startsWith("//")) {
      const end = source.indexOf("\n", index)
      index = end < 0 ? source.length : end
    } else if (rest.startsWith("/*")) {
      let depth = 1
      index += 2
      while (index < source.length && depth > 0) {
        if (source.startsWith("/*", index)) {
          depth += 1
          index += 2
        } else if (source.startsWith("*/", index)) {
          depth -= 1
          index += 2
        } else {
          if (source[index] === "\n") code += "\n"
          index += 1
        }
      }
      code += " "
    } else if (rest.match(/^(?:br|r)(#*)"/) && !/\w/.test(source[index - 1] ?? "")) {
      const [, hashes] = rest.match(/^(?:br|r)(#*)"/)
      const close = `"${hashes}`
      const end = source.indexOf(close, index + 2 + hashes.length)
      index = end < 0 ? source.length : end + close.length
      code += " "
    } else {
      const character = rest.match(/^'(?:\\.|[^'\\\n])'/)
      if (character) {
        index += character[0].length
        code += " "
      } else if (source[index] === '"') {
        index += 1
        while (index < source.length && source[index] !== '"') {
          index += source[index] === "\\" ? 2 : 1
        }
        index += 1
        code += " "
      } else {
        code += source[index]
        index += 1
      }
    }
  }
  return code
}

function ignoredTests(source) {
  return [...stripComments(source).matchAll(ignoredFunction)].map((match) => match[1])
}

function rustFiles(directory) {
  return fs.readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const file = path.join(directory, entry.name)
    return entry.isDirectory() ? rustFiles(file) : entry.name.endsWith(".rs") ? [file] : []
  })
}

const workflows = {
  check: read(".github/workflows/check.yml"),
  sudo: read(".github/workflows/sudo-mode.yml"),
}
const frameBudget = read(".github/workflows/rust-frame-budget.yml")
const releaseWorkflows = {
  "release-main": read(".github/workflows/release-main.yml"),
  "release-dev-beta": read(".github/workflows/release-dev-beta.yml"),
  "release-gpui": read(".github/workflows/release-gpui.yml"),
  "sync-release-notes": read(".github/workflows/sync-release-notes.yml"),
}

const commands = Object.fromEntries(
  Object.entries(workflows).map(([name, source]) => [name, runCommands(source)])
)
const ignored = rustFiles(path.join(root, "crates", core, "src")).flatMap((file) =>
  ignoredTests(fs.readFileSync(file, "utf8"))
)

test("workflows are tab-free, evenly indented and triggered on the shared branches", () => {
  for (const [name, source] of Object.entries({
    ...workflows,
    ...releaseWorkflows,
    "rust-frame-budget": frameBudget,
  })) {
    assert.deepEqual(yamlErrors(source), [], `${name}.yml`)
  }

  for (const [name, source] of Object.entries(workflows)) {
    const branches = listAt(source, ["on", "push", "branches"])
    for (const branch of ["dev", "main"]) {
      assert.ok(branches?.includes(branch), `${name}.yml pushes ${branch}`)
    }
  }
})

test("every ignored cargo test selects core and filters that name ignored tests", () => {
  const ignoredCount = (name) => commands[name].filter(isIgnoredCargoTest).length
  assert.ok(ignoredCount("check") >= 4, "check.yml runs the expected ignored cargo tests")
  assert.ok(ignoredCount("sudo") >= 2, "sudo-mode.yml runs the expected ignored cargo tests")
  for (const [name, list] of Object.entries(commands)) {
    for (const command of list.filter(isIgnoredCargoTest)) {
      assert.deepEqual(cargoErrors(command, ignored), [], `${name}.yml: ${command}`)
    }
  }
})

test("sudo-mode.yml runs when sudo-relevant sources change", () => {
  const paths = [
    `crates/${core}/src/sftp/**`,
    `crates/${core}/src/ssh/auth.rs`,
    `crates/${core}/src/ssh/auth/**`,
    `crates/${core}/src/core/session/**`,
    `crates/${core}/Cargo.toml`,
  ]
  for (const trigger of [
    ["on", "push", "paths"],
    ["on", "pull_request", "paths"],
  ]) {
    const configured = listAt(workflows.sudo, trigger)
    for (const glob of paths) {
      assert.ok(configured?.includes(glob), `${trigger.join(".")} includes ${glob}`)
    }
  }
})

test("check.yml keeps the gates over the GPUI and P2-24 suites", () => {
  for (const command of [
    "cargo clippy --workspace --all-targets -- -D warnings",
    "ulimit -n 65536 || ulimit -n \"$(ulimit -Hn)\" || true\nulimit -n\ncargo test --workspace",
    "node scripts/tokens/generate.mjs --check",
    "node scripts/check-file-size.mjs",
  ]) {
    assert.ok(commands.check.includes(command), `check.yml runs ${command}`)
  }
  assert.equal(
    commands.check.includes("node scripts/perf/gpui-release-frame-budget.mjs"),
    false,
    "check.yml leaves the frame budget to the manual workflow"
  )
  assert.match(
    workflows.check,
    /^\s+if: github\.event_name != 'push' \|\| github\.ref == 'refs\/heads\/main'$/m,
    "check.yml skips the heavy Rust matrix on direct dev pushes"
  )
  assert.match(
    workflows.check,
    /^\s+platform: \[ubuntu-24\.04, windows-latest, macos-15-intel\]$/m,
    "check.yml runs one runner per platform without the unreliable macos-15 pool"
  )
  for (const file of [
    "crates/tterm-terminal/tests/compatibility.rs",
    "crates/tterm-terminal/tests/sustained_memory_self_check.rs",
  ]) {
    assert.ok(fs.existsSync(path.join(root, file)), `${file} exists`)
  }
})

test("rust-frame-budget is manual-only and does not gate release workflows", () => {
  const budgetCommands = runCommands(frameBudget)
  assert.ok(
    budgetCommands.includes("node scripts/perf/gpui-release-frame-budget.mjs"),
    "rust-frame-budget.yml runs the release measurements"
  )
  assert.match(frameBudget, /^on:\n  workflow_dispatch:\n/m)
  assert.doesNotMatch(frameBudget, /^  workflow_call:/m)
  assert.match(frameBudget, /^\s+runs-on: macos-15-intel$/m)
  assert.doesNotMatch(frameBudget, /^\s+runs-on: macos-15$/m)
  for (const [name, source] of Object.entries(releaseWorkflows)) {
    if (name === "sync-release-notes") continue
    assert.doesNotMatch(
      source,
      /rust-frame-budget/,
      `${name}.yml does not call or wait on rust-frame-budget`
    )
    assert.match(
      source,
      /publish:\n    needs:\n      - prepare\n      - package\n/,
      `${name}.yml publishes after prepare and package`
    )
  }
})

test("the workflow validators reject the failures they look for", () => {
  assert.match(yamlErrors("on:\n\tpush: {}").join("\n"), /tab character/)
  assert.match(yamlErrors("on:\n   push: {}").join("\n"), /not a multiple of 2/)
  assert.match(yamlErrors("on:\n  run: |\necho hi").join("\n"), /no indented body/)
  assert.deepEqual(yamlErrors("on:\n  run: |\n    echo hi\n"), [])

  const names = ["real_sudo_password_account_works_as_root"]
  for (const command of [
    "cargo test --lib -- --ignored real_sudo",
    "cargo test -p other --lib -- --ignored real_sudo",
    "cargo test -p tterm-core --lib -- --ignored missing",
    "cargo test -p tterm-core --lib -- --ignored",
  ]) {
    assert.ok(cargoErrors(command, names).length > 0, command)
  }
  assert.deepEqual(cargoErrors("cargo test -p tterm-core --lib -- --ignored real_sudo", names), [])
})
