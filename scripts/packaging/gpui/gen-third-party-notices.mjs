#!/usr/bin/env node
// Generates the third-party notices that ship with the GPUI build. MIT, BSD,
// ISC and Apache-2.0 all ask that their notice travel with the binary, so the
// packaging step runs this before it bundles the app.
//
//   node scripts/packaging/gpui/gen-third-party-notices.mjs --out <path>
//   node scripts/packaging/gpui/gen-third-party-notices.mjs --json <path>
//   node scripts/packaging/gpui/gen-third-party-notices.mjs --targets aarch64-apple-darwin
//
// Cargo crates come from `cargo metadata` for every release target, following
// normal dependencies only (build and dev dependencies do not ship). The
// workspace members themselves are traversed so their external dependencies
// are found, but they are not listed as third-party packages. Code and assets
// that no package manager reports are added by collectBundledNotices.
//
// The script has no runtime dependencies. When the frontend's dev dependency
// spdx-license-list is installed, its full license texts fill the gaps for
// packages that ship no license file; without it, a declaration naming the
// SPDX expression and the source URL is written instead. Neither case fails.

import { execFileSync } from "node:child_process"
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs"
import { createRequire } from "node:module"
import { basename, dirname, isAbsolute, join, resolve } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"

/** Release targets the GPUI app is packaged for; the same four as the Tauri app. */
export const DEFAULT_TARGETS = [
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "x86_64-pc-windows-msvc",
  "x86_64-unknown-linux-gnu",
]

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url))
const REPOSITORY_ROOT = resolve(SCRIPT_DIR, "..", "..", "..")
const CARGO_MANIFEST = ["crates", "tterm-gpui", "Cargo.toml"]
const LICENSE_FILE = /^(licen[cs]e|copying|notice|copyright|unlicense)/i
const MAX_LICENSE_FILE_BYTES = 256 * 1024
const ALACRITTY_COMMIT = "94e7c8874e526b1e67b349d9ba30ddf81669119e"
// Paths where a checked-in copy of the Apache-2.0 text could live; reusing
// the upstream file keeps its copyright lines intact.
const APACHE_LICENSE_CANDIDATES = [
  "LICENSE-APACHE",
  join("crates", "tterm-terminal-view", "LICENSE-APACHE"),
  join("crates", "tterm-terminal", "LICENSE-APACHE"),
  join("crates", "tterm-gpui", "resources", "LICENSE-APACHE"),
]

const SQLITE_BLESSING = [
  "The author disclaims copyright to this source code. In place of a legal notice, here is a blessing:",
  "",
  "May you do good and not evil.",
  "May you find forgiveness for yourself and forgive others.",
  "May you share freely, never taking more than you give.",
].join("\n")

// The full Apache-2.0 text is long; this is the header the license itself asks
// redistributors to keep, plus a pointer to the canonical text.
const APACHE_2_0_HEADER = `Apache License
Version 2.0, January 2004
http://www.apache.org/licenses/

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.`

const USAGE = `Usage: node scripts/packaging/gpui/gen-third-party-notices.mjs [options]

Collects the third-party notices of the GPUI build.

Options:
  --out <path>      Write the formatted notices to <path>.
  --json <path>     Write the structured notices to <path> as JSON.
  --targets <csv>   Comma-separated target triples to inspect.
                    Defaults to ${DEFAULT_TARGETS.join(", ")}.
  --help            Print this help and exit.

With neither --out nor --json, the formatted notices go to stdout.`

// spdx-license-list is a frontend dev dependency, so the script must also work
// from a checkout that has no node_modules; a missing list only weakens the
// fallback text, it does not stop the notices from being generated.
function loadSpdxLicenseList() {
  try {
    const require = createRequire(import.meta.url)
    const list = require("spdx-license-list/full")
    return list && typeof list === "object" ? list : null
  } catch {
    return null
  }
}

const SPDX_LIST = loadSpdxLicenseList()

/**
 * Turns the slash-separated aliases cargo accepts ("MIT/Apache-2.0") into the
 * SPDX expression form ("MIT OR Apache-2.0") and collapses whitespace.
 */
export function normalizeExpression(expression) {
  return String(expression ?? "")
    .replace(/\s*\/\s*/g, " OR ")
    .replace(/\s+/g, " ")
    .trim()
}

function normalizeLicenseText(text) {
  return String(text ?? "")
    .replace(/^\uFEFF+/, "")
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+$/gm, "")
    .trim()
}

/**
 * Deduplicates license texts after normalizing line endings and trailing
 * whitespace. addText returns the index into texts, which formatNoticesText
 * renders as the L<n> reference in the package index.
 */
export function createTextStore() {
  const texts = []
  const indices = new Map()
  function addText(text) {
    const normalized = normalizeLicenseText(text)
    let index = indices.get(normalized)
    if (index === undefined) {
      index = texts.length
      texts.push(normalized)
      indices.set(normalized, index)
    }
    return index
  }
  return { addText, texts }
}

// Both cargo and the bundled notices name licenses as plain SPDX ids between
// operators, so splitting on whitespace and parentheses is enough.
function licenseIds(expression) {
  const operators = new Set(["OR", "AND", "WITH"])
  return [
    ...new Set(
      normalizeExpression(expression)
        .split(/[\s()]+/)
        .filter((id) => id && !operators.has(id))
    ),
  ]
}

function spdxText(spdx, id) {
  const text = spdx?.[id]?.licenseText
  return typeof text === "string" && text.trim() ? text : null
}

function spdxFiles(textStore, spdx, expression) {
  const files = []
  for (const id of licenseIds(expression)) {
    const text = spdxText(spdx, id)
    if (text) {
      files.push({ name: id, spdx: true, text: textStore.addText(text) })
    }
  }
  return files
}

function readIfPresent(path) {
  try {
    return readFileSync(path, "utf8")
  } catch {
    return null
  }
}

function readNoticeFile(textStore, path, name = basename(path)) {
  try {
    const stat = statSync(path)
    if (!stat.isFile() || stat.size === 0 || stat.size > MAX_LICENSE_FILE_BYTES) {
      return null
    }
    const text = normalizeLicenseText(readFileSync(path, "utf8"))
    if (!text) {
      return null
    }
    return { name, text: textStore.addText(text) }
  } catch {
    return null
  }
}

// Reads every LICENSE*/COPYING*/NOTICE*/COPYRIGHT*/UNLICENSE* file a crate
// ships, plus the manifest's license_file when it points outside that set.
function readLicenseFiles(textStore, dir, extraFiles = []) {
  if (!dir || !existsSync(dir)) {
    return []
  }
  let names
  try {
    names = readdirSync(dir)
  } catch {
    return []
  }
  const paths = names.filter((name) => LICENSE_FILE.test(name)).map((name) => join(dir, name))
  for (const file of extraFiles) {
    if (typeof file === "string" && file) {
      paths.push(isAbsolute(file) ? file : join(dir, file))
    }
  }
  const files = []
  const seen = new Set()
  for (const path of paths.sort()) {
    if (seen.has(path)) {
      continue
    }
    seen.add(path)
    const file = readNoticeFile(textStore, path)
    if (file) {
      files.push(file)
    }
  }
  return files
}

/**
 * Takes parsed `cargo metadata --format-version 1` output and returns the
 * external packages reachable through normal dependencies. Workspace members
 * are walked through but dropped from the result, because they are this
 * repository's own code, not third-party code.
 */
export function extractNormalDepsFromMetadata(metadata) {
  if (!metadata || typeof metadata !== "object") {
    return []
  }
  const packages = Array.isArray(metadata.packages) ? metadata.packages : []
  const byId = new Map(packages.map((pkg) => [pkg.id, pkg]))
  const nodes = new Map((metadata.resolve?.nodes ?? []).map((node) => [node.id, node]))
  const members = new Set(metadata.workspace_members ?? [])

  // Normally resolve.root is the package the manifest names. Without one,
  // start from every member so a virtual workspace still reaches the whole
  // dependency graph.
  const roots = metadata.resolve?.root
    ? [metadata.resolve.root]
    : [...members, ...(metadata.workspace_default_members ?? [])]

  const seen = new Set()
  const pending = [...roots]
  while (pending.length > 0) {
    const id = pending.pop()
    if (seen.has(id) || !nodes.has(id)) {
      continue
    }
    seen.add(id)
    for (const dep of nodes.get(id).deps ?? []) {
      if ((dep.dep_kinds ?? []).some((kind) => kind.kind === null)) {
        pending.push(dep.pkg)
      }
    }
  }

  const excluded = new Set([...members, ...roots])
  return [...seen]
    .filter((id) => !excluded.has(id))
    .map((id) => byId.get(id))
    .filter(Boolean)
    .sort(comparePackages)
}

function comparePackages(a, b) {
  return (
    String(a.name ?? "").localeCompare(String(b.name ?? ""), "en", { sensitivity: "base" }) ||
    String(a.version ?? "").localeCompare(String(b.version ?? ""), "en", { numeric: true })
  )
}

/**
 * The fallback text for a crate whose manifest declares a license expression
 * but whose source ships no license file, and whose license is not one of the
 * SPDX texts available in this checkout. It names the expression and the
 * repository so the reader can obtain the exact terms.
 */
function licenseDeclaration(name, version, expression, url) {
  const title = version ? `${name} ${version}` : name
  const statement =
    expression && expression !== "See license file"
      ? `Licensed under ${expression}.`
      : "The package manifest refers to its license file."
  return [
    title,
    "",
    statement,
    `The license text is not bundled with this package. It is available with the source at ${url}`,
    "and from https://spdx.org/licenses/.",
  ].join("\n")
}

function cargoNotice(pkg, textStore, spdx) {
  const expression = normalizeExpression(pkg.license)
  const license = expression || "See license file"
  const url = pkg.repository || pkg.homepage || `https://crates.io/crates/${pkg.name}`
  const dir = typeof pkg.manifest_path === "string" ? dirname(pkg.manifest_path) : null
  const extra = pkg.license_file ? [pkg.license_file] : []
  let files = readLicenseFiles(textStore, dir, extra)
  if (files.length === 0) {
    files = spdxFiles(textStore, spdx, license)
  }
  if (files.length === 0) {
    files = [
      {
        name: "License declaration",
        text: textStore.addText(licenseDeclaration(pkg.name, pkg.version ?? "", license, url)),
      },
    ]
  }
  return {
    name: pkg.name,
    version: pkg.version ?? "",
    license,
    source: "cargo",
    url,
    files,
  }
}

function mitLicenseText(copyright) {
  return `MIT License

Copyright (c) ${copyright}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.`
}

function iscLicenseText(copyright) {
  return `ISC License

Copyright (c) ${copyright}

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.`
}

// Used only when neither spdx-license-list nor a checked-in copy supplies the
// ISC text; the Lucide icon notice must still carry the license terms.
function lucideNoticeFiles(textStore, spdx) {
  const files = spdxFiles(textStore, spdx, "ISC")
  if (files.length > 0) {
    return files
  }
  return [{ name: "ISC", text: textStore.addText(iscLicenseText("Lucide Contributors")) }]
}

function searchAddonNoticeFiles(textStore, spdx) {
  const files = spdxFiles(textStore, spdx, "MIT")
  if (files.length > 0) {
    return files
  }
  return [
    { name: "MIT", text: textStore.addText(mitLicenseText("The xterm.js authors")) },
  ]
}

function alacrittyNoticeFiles(rootDir, textStore, spdx) {
  for (const relative of APACHE_LICENSE_CANDIDATES) {
    const file = readNoticeFile(textStore, join(rootDir, relative), "LICENSE-APACHE")
    if (file) {
      return [file]
    }
  }
  const files = spdxFiles(textStore, spdx, "Apache-2.0")
  if (files.length > 0) {
    return files
  }
  return [{ name: "Apache-2.0", text: textStore.addText(APACHE_2_0_HEADER) }]
}

function conptyVersion(rootDir) {
  const script = readIfPresent(join(rootDir, "scripts", "prepare-conpty.ps1"))
  return script?.match(/version\s*=\s*['"]([^'"]+)['"]/)?.[1] ?? ""
}

function ccBy3FallbackFiles(textStore) {
  return [
    {
      name: "CC-BY-3.0",
      text: textStore.addText(
        [
          "Creative Commons Attribution 3.0 Unported (CC-BY-3.0)",
          "",
          "License text: https://creativecommons.org/licenses/by/3.0/legalcode",
        ].join("\n")
      ),
    },
  ]
}

/**
 * Collects the notices for code, runtimes and assets that do not appear in
 * `cargo metadata`: the Rust standard library, the bundled SQLite, the
 * Windows ConPTY package, and the adapted or generated assets.
 */
export function collectBundledNotices({
  rootDir = REPOSITORY_ROOT,
  textStore = createTextStore(),
  spdx = SPDX_LIST,
} = {}) {
  const root = resolve(rootDir)
  const notices = []

  {
    const files = spdxFiles(textStore, spdx, "MIT OR Apache-2.0")
    notices.push({
      name: "Rust standard library",
      version: "",
      license: "MIT OR Apache-2.0",
      source: "bundled",
      url: "https://github.com/rust-lang/rust",
      files:
        files.length > 0
          ? files
          : [
              {
                name: "MIT",
                text: textStore.addText(mitLicenseText("the Rust Project Developers")),
              },
              { name: "Apache-2.0", text: textStore.addText(APACHE_2_0_HEADER) },
            ],
    })
  }

  notices.push({
    name: "SQLite",
    version: "",
    license: "Public Domain",
    source: "bundled",
    url: "https://sqlite.org/copyright.html",
    files: [{ name: "Blessing", text: textStore.addText(SQLITE_BLESSING) }],
  })

  {
    const file = readNoticeFile(
      textStore,
      join(root, "crates", "tterm-gpui", "resources", "conpty-LICENSE.txt"),
      "conpty-LICENSE.txt"
    )
    notices.push({
      name: "Microsoft.Windows.Console.ConPTY",
      version: conptyVersion(root),
      license: "MIT",
      source: "bundled",
      url: "https://github.com/microsoft/terminal",
      files: file
        ? [file]
        : [
            {
              name: "MIT",
              text: textStore.addText(
                [
                  mitLicenseText("Microsoft Corporation."),
                  "",
                  "Bundled from the Microsoft Windows Terminal ConPTY package:",
                  "https://github.com/microsoft/terminal",
                ].join("\n")
              ),
            },
          ],
    })
  }

  notices.push({
    name: "Alacritty",
    version: "",
    license: "Apache-2.0",
    source: "bundled",
    url: "https://github.com/alacritty/alacritty",
    files: alacrittyNoticeFiles(root, textStore, spdx),
    notes: [
      `Adapted from commit ${ALACRITTY_COMMIT}; the copied input, glyph and hint files are listed in docs/gpui-migration/third-party.md.`,
    ],
  })

  notices.push({
    name: "Lucide",
    version: "1.48.0",
    license: "ISC",
    source: "bundled",
    url: "https://github.com/lucide-icons/lucide",
    files: lucideNoticeFiles(textStore, spdx),
    notes: [
      "Icons in crates/tterm-ui/assets/icons are generated from lucide-react 1.48.0.",
    ],
  })

  notices.push({
    name: "xterm.js (@xterm/addon-search)",
    version: "0.16.0",
    license: "MIT",
    source: "bundled",
    url: "https://github.com/xterm/xterm",
    files: searchAddonNoticeFiles(textStore, spdx),
    notes: [
      "Reuses the NON_WORD_CHARACTERS set in crates/tterm-terminal/src/search/query.rs; the search engine itself is this repository's own code.",
    ],
  })

  {
    const file = readNoticeFile(
      textStore,
      join(root, "crates", "tterm-core", "assets", "themes", "LICENSE"),
      "LICENSE"
    )
    notices.push({
      name: "iTerm2-Color-Schemes",
      version: "",
      license: "MIT",
      source: "bundled",
      url: "https://github.com/mbadolato/iTerm2-Color-Schemes",
      files: file
        ? [file]
        : [{ name: "MIT", text: textStore.addText(mitLicenseText("the iTerm2-Color-Schemes contributors")) }],
      notes: [
        "Individual themes keep their authors' copyright; they are credited in crates/tterm-core/assets/themes/CREDITS.md.",
      ],
    })
  }

  {
    const file = readNoticeFile(
      textStore,
      join(root, "crates", "tterm-ui", "assets", "brand-logos", "LICENSE-bash"),
      "LICENSE-bash"
    )
    notices.push({
      name: "Bash logo",
      version: "",
      license: "MIT",
      source: "bundled",
      url: "https://github.com/odb/official-bash-logo",
      files: file
        ? [file]
        : [{ name: "MIT", text: textStore.addText(mitLicenseText("2016 ol' dirty bashnerds")) }],
    })
  }

  {
    const attribution = {
      name: "Attribution",
      text: textStore.addText(
        "Git Logo by Jason Long is licensed under the Creative Commons Attribution 3.0 Unported License."
      ),
    }
    const ccFiles = spdxFiles(textStore, spdx, "CC-BY-3.0")
    notices.push({
      name: "Git logo",
      version: "",
      license: "CC-BY-3.0",
      source: "bundled",
      url: "https://git-scm.com/downloads/logos",
      files: [attribution, ...(ccFiles.length > 0 ? ccFiles : ccBy3FallbackFiles(textStore))],
    })
  }

  return notices
}

function textReference(index) {
  return `L${index + 1}`
}

function collectTextUsage(packages, texts) {
  const usage = new Map()
  for (const pkg of packages) {
    for (const file of pkg.files ?? []) {
      if (!Number.isInteger(file.text) || file.text < 0 || file.text >= texts.length) {
        continue
      }
      let entry = usage.get(file.text)
      if (!entry) {
        entry = { names: new Set(), packages: new Set() }
        usage.set(file.text, entry)
      }
      if (file.name) {
        entry.names.add(file.name)
      }
      entry.packages.add(pkg.version ? `${pkg.name} ${pkg.version}` : pkg.name)
    }
  }
  return usage
}

function summarizeUsedBy(labels, limit = 8) {
  if (labels.length <= limit) {
    return labels.join(", ")
  }
  return `${labels.slice(0, limit).join(", ")} and ${labels.length - limit} more`
}

/**
 * Renders the human-readable notices: a summary, the sorted package index
 * with L<n> references, then every distinct license or notice text once.
 */
export function formatNoticesText({ packages = [], texts = [], targets = [] } = {}) {
  const sortedPackages = [...packages].sort(comparePackages)
  const usage = collectTextUsage(sortedPackages, texts)
  const lines = []
  const blank = () => {
    if (lines.length > 0 && lines[lines.length - 1] !== "") {
      lines.push("")
    }
  }

  lines.push("THIRD-PARTY NOTICES", "===================")
  blank()
  lines.push(
    "This file lists the third-party software included in the GPUI build of tTerm,",
    "the license each package is used under, and the full license and notice",
    "texts the distribution has to carry. It is generated by",
    "scripts/packaging/gpui/gen-third-party-notices.mjs; do not edit it by hand."
  )
  blank()
  lines.push(`Release targets: ${targets.length > 0 ? targets.join(", ") : "(not recorded)"}`)
  lines.push(`Packages: ${sortedPackages.length}`)
  lines.push(`License and notice texts: ${texts.length}`)
  blank()
  lines.push("Text references such as L1 in the index below point to the numbered")
  lines.push("texts in LICENSE AND NOTICE TEXTS; identical texts are printed once.")
  blank()
  lines.push("PACKAGE INDEX", "-------------")
  blank()

  if (sortedPackages.length === 0) {
    lines.push("(no packages were collected)")
    blank()
  }
  sortedPackages.forEach((pkg, index) => {
    lines.push(`${index + 1}. ${pkg.name}${pkg.version ? ` ${pkg.version}` : ""}`)
    lines.push(`   License: ${pkg.license || "See license text"}`)
    lines.push(`   URL: ${pkg.url || "(not recorded)"}`)
    const refs = [
      ...new Set(
        (pkg.files ?? [])
          .filter(
            (file) => Number.isInteger(file.text) && file.text >= 0 && file.text < texts.length
          )
          .map((file) => textReference(file.text))
      ),
    ]
    lines.push(`   Text: ${refs.length > 0 ? refs.join(", ") : "none"}`)
    for (const note of pkg.notes ?? []) {
      lines.push(`   Note: ${note}`)
    }
    blank()
  })

  lines.push("LICENSE AND NOTICE TEXTS", "------------------------")
  blank()
  if (texts.length === 0) {
    lines.push("(no license texts were collected)")
    blank()
  }
  texts.forEach((text, index) => {
    const entry = usage.get(index)
    const title = entry && entry.names.size > 0 ? [...entry.names].join(", ") : "License text"
    lines.push(`[${textReference(index)}] ${title}`)
    if (entry && entry.packages.size > 0) {
      lines.push(`Used by: ${summarizeUsedBy([...entry.packages])}`)
    }
    lines.push("-".repeat(78))
    blank()
    lines.push(text)
    blank()
  })

  return `${lines.join("\n").trimEnd()}\n`
}

/**
 * Parses the arguments after the script path. Returns null for options that
 * were not given; --targets is already split into an array.
 */
export function parseCliArgs(argv) {
  const args = Array.isArray(argv) ? argv : []
  const options = { out: null, json: null, targets: null, help: false }
  if (args.includes("--help") || args.includes("-h")) {
    options.help = true
    return options
  }
  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index]
    if (arg !== "--out" && arg !== "--json" && arg !== "--targets") {
      throw new Error(`Unknown option: ${arg}`)
    }
    const value = args[index + 1]
    if (value === undefined || value === "") {
      throw new Error(`${arg} needs a value`)
    }
    index += 1
    if (arg === "--targets") {
      const targets = value
        .split(",")
        .map((target) => target.trim())
        .filter(Boolean)
      if (targets.length === 0) {
        throw new Error("--targets needs at least one target triple")
      }
      options.targets = targets
    } else {
      options[arg.slice(2)] = value
    }
  }
  return options
}

// Not --locked: the release job may rewrite the version in Cargo.toml without
// touching Cargo.lock, and cargo only has to update this workspace's own entry.
function cargoMetadata(rootDir, target) {
  const manifest = join(rootDir, ...CARGO_MANIFEST)
  let output
  try {
    output = execFileSync(
      "cargo",
      [
        "metadata",
        "--format-version",
        "1",
        "--filter-platform",
        target,
        "--manifest-path",
        manifest,
      ],
      {
        cwd: rootDir,
        encoding: "utf8",
        maxBuffer: 1 << 28,
        stdio: ["ignore", "pipe", "inherit"],
      }
    )
  } catch (error) {
    throw new Error(`cargo metadata failed for ${target}: ${error.message}`)
  }
  try {
    return JSON.parse(output)
  } catch (error) {
    throw new Error(`cargo metadata returned invalid JSON for ${target}: ${error.message}`)
  }
}

/**
 * Builds the complete notices data: the deduplicated third-party packages
 * reachable from the GPUI crate on every target, plus the bundled notices.
 */
export function generateThirdPartyNotices({
  rootDir = REPOSITORY_ROOT,
  targets = DEFAULT_TARGETS,
} = {}) {
  const root = resolve(rootDir)
  const requested = Array.isArray(targets) ? targets : String(targets).split(",")
  const selected = [
    ...new Set(
      requested
        .map((target) => String(target).trim())
        .filter(Boolean)
    ),
  ]
  if (selected.length === 0) {
    throw new Error("at least one target triple is required")
  }

  const textStore = createTextStore()
  const packages = new Map()
  for (const target of selected) {
    const metadata = cargoMetadata(root, target)
    for (const pkg of extractNormalDepsFromMetadata(metadata)) {
      const key = `${pkg.name}@${pkg.version}`
      if (!packages.has(key)) {
        packages.set(key, cargoNotice(pkg, textStore, SPDX_LIST))
      }
    }
  }
  for (const notice of collectBundledNotices({
    rootDir: root,
    textStore,
    spdx: SPDX_LIST,
  })) {
    const key = `${notice.name}@${notice.version}`
    if (!packages.has(key)) {
      packages.set(key, notice)
    }
  }

  return {
    targets: selected,
    packages: [...packages.values()].sort(comparePackages),
    texts: textStore.texts,
  }
}

function writeOutput(path, contents) {
  const absolute = resolve(path)
  mkdirSync(dirname(absolute), { recursive: true })
  writeFileSync(absolute, contents)
  return absolute
}

function main() {
  let options
  try {
    options = parseCliArgs(process.argv.slice(2))
  } catch (error) {
    console.error(`[notices] ${error.message}`)
    console.error(USAGE)
    process.exitCode = 2
    return
  }
  if (options.help) {
    process.stdout.write(`${USAGE}\n`)
    return
  }

  const started = Date.now()
  let result
  try {
    result = generateThirdPartyNotices({ targets: options.targets ?? DEFAULT_TARGETS })
  } catch (error) {
    console.error(`[notices] ${error.message}`)
    process.exitCode = 1
    return
  }

  const text = formatNoticesText(result)
  if (options.out) {
    const written = writeOutput(options.out, text)
    console.error(`[notices] wrote ${written}`)
  }
  if (options.json) {
    const written = writeOutput(options.json, `${JSON.stringify(result, null, 2)}\n`)
    console.error(`[notices] wrote ${written}`)
  }
  if (!options.out && !options.json) {
    process.stdout.write(text)
  }

  const seconds = ((Date.now() - started) / 1000).toFixed(1)
  console.error(
    `[notices] ${result.packages.length} packages, ${result.texts.length} texts across ${result.targets.length} targets in ${seconds}s`
  )
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  main()
}
