#!/usr/bin/env node
// Reads the application version from the GPUI crate manifest, the single
// source of truth for releases. The packaging scripts and release workflows
// call this instead of parsing the crate manifest or a JavaScript manifest
// themselves.
//
//   node scripts/packaging/gpui/app-version.mjs
//   node scripts/packaging/gpui/app-version.mjs --base
//   node scripts/packaging/gpui/app-version.mjs --next-patch

import { readFileSync } from "node:fs"
import { join, resolve } from "node:path"
import { fileURLToPath } from "node:url"

const DEFAULT_ROOT = fileURLToPath(new URL("../../..", import.meta.url))

/**
 * Reads the `[package]` version from Cargo.toml text, ignoring every other
 * table such as `[dependencies]` and `[package.metadata.*]`.
 */
export function parseCargoPackageVersion(tomlText) {
  let inPackage = false
  let version = null
  for (const rawLine of tomlText.split(/\r?\n/)) {
    const line = rawLine.trim()
    if (!line || line.startsWith("#")) {
      continue
    }
    const header = /^\[([^\]]+)\]\s*(?:#.*)?$/.exec(line)
    if (header) {
      inPackage = header[1].trim() === "package"
      continue
    }
    if (!inPackage) {
      continue
    }
    const match = /^version\s*=\s*(?:"([^"]*)"|'([^']*)')\s*(?:#.*)?$/.exec(line)
    if (match) {
      version = match[1] ?? match[2]
      break
    }
  }
  if (version === null) {
    throw new Error("Missing [package] version in Cargo.toml")
  }
  if (version.length === 0) {
    throw new Error("Empty [package] version in Cargo.toml")
  }
  return version
}

/** Reads the application version from `crates/tterm-gpui/Cargo.toml`. */
export function readAppVersion(repoRoot = DEFAULT_ROOT) {
  const manifestPath = join(repoRoot, "crates", "tterm-gpui", "Cargo.toml")
  return parseCargoPackageVersion(readFileSync(manifestPath, "utf8"))
}

/** Strips a SemVer prerelease suffix after validating X.Y.Z numeric components. */
export function baseVersion(version) {
  const match = /^([0-9]+)\.([0-9]+)\.([0-9]+)(?:-[0-9A-Za-z.-]+)?$/.exec(version)
  if (!match) {
    throw new Error(`Invalid version: ${version}`)
  }
  return `${match[1]}.${match[2]}.${match[3]}`
}

/** Increments the patch component of the version's base release. */
export function nextPatchVersion(version) {
  const [major, minor, patch] = baseVersion(version).split(".").map(Number)
  return `${major}.${minor}.${patch + 1}`
}

function resolveCliValue(args) {
  if (args.length === 0) {
    return readAppVersion()
  }
  if (args.length === 1 && args[0] === "--base") {
    return baseVersion(readAppVersion())
  }
  if (args.length === 1 && args[0] === "--next-patch") {
    return nextPatchVersion(readAppVersion())
  }
  const unknown = args.find((arg) => arg !== "--base" && arg !== "--next-patch")
  throw new Error(`Unknown option: ${unknown ?? args.join(" ")}`)
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const value = resolveCliValue(process.argv.slice(2))
    process.stdout.write(`${value}\n`)
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    process.stderr.write(`app-version: ${message}\n`)
    process.exitCode = 1
  }
}
