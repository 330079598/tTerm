#!/usr/bin/env node
// Runs the P2-25 self-checks one after another and prints one summary.
//
//   node scripts/perf/gpui-p2-25-self-check.mjs
//
// The release frame and throughput fixtures need the machine to themselves, so
// the steps run in sequence and nothing else here competes with that
// measurement. Each step streams its output to this terminal while capturing
// it, so a failure is readable as it happens and the evidence lines are still
// collected for the summary.
//
// This gate fails closed. A non-zero exit, a signal, a spawn error or a missing
// expected evidence line marks the whole run as failed.

import { spawn } from "node:child_process"
import { availableParallelism } from "node:os"
import { dirname, join } from "node:path"
import { fileURLToPath, pathToFileURL } from "node:url"

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..")

const FRAME_EVIDENCE = "P2-02 foreground frames:"
const THROUGHPUT_EVIDENCE = "P2-02 background throughput:"
const MEMORY_EVIDENCE = "p2-25-memory:"
const RESIZE_EVIDENCE = "p2-25-resize:"
// Libtest's own count line: one per suite the run started.
const TEST_RESULT = "test result:"

/**
 * The three checks, in the order they run.
 *
 * Each `evidence` entry is a prefix that must appear in the step's output. The
 * frame and throughput lines come from the release gate, the memory and resize
 * lines from the allocator-backed self-check, and the result line from every
 * libtest run.
 */
export const STEPS = [
  {
    name: "release frame budget and background throughput",
    command: process.execPath,
    args: [join(ROOT, "scripts", "perf", "gpui-release-frame-budget.mjs")],
    evidence: [FRAME_EVIDENCE, THROUGHPUT_EVIDENCE, TEST_RESULT],
  },
  {
    name: "sustained memory and resize self-check",
    command: "cargo",
    args: [
      "test",
      "-p",
      "tterm-terminal",
      "--test",
      "sustained_memory_self_check",
      "--",
      "--nocapture",
    ],
    evidence: [MEMORY_EVIDENCE, RESIZE_EVIDENCE, TEST_RESULT],
  },
  {
    name: "view-layer self-check",
    command: "cargo",
    args: ["test", "-p", "tterm-terminal-view", "self_check_tests", "--", "--nocapture"],
    evidence: [TEST_RESULT],
  },
]

/** Collects the evidence lines of one output, in the order they were printed. */
export function evidenceLines(output, prefixes) {
  const found = []
  for (const line of output.split("\n")) {
    const trimmed = line.trim()
    if (trimmed === "") continue
    if (prefixes.some((prefix) => trimmed.startsWith(prefix))) {
      found.push(trimmed)
    }
  }
  return found
}

/** Turns one finished child process into the result the summary reports. */
export function stepResult(step, index, outcome) {
  const evidence = evidenceLines(outcome.output, step.evidence)
  const missing = step.evidence.filter((prefix) => !outcome.output.includes(prefix))
  const reasons = []
  if (outcome.error) {
    reasons.push(`could not start ${step.command}: ${outcome.error.message}`)
  }
  if (outcome.signal) {
    reasons.push(`killed by ${outcome.signal}`)
  }
  if (outcome.code !== 0 && !outcome.error) {
    reasons.push(`exit code ${outcome.code}`)
  }
  for (const prefix of missing) {
    reasons.push(`no "${prefix}" line in the output`)
  }
  return {
    name: step.name,
    index,
    code: outcome.code,
    elapsedSeconds: outcome.elapsedSeconds,
    evidence,
    missing,
    reasons,
    ok: reasons.length === 0,
  }
}

/**
 * Runs one step, forwarding its stdout and stderr to this terminal as it
 * arrives while keeping a copy for the evidence summary.
 */
function runStep(step, index) {
  return new Promise((resolve) => {
    const started = process.hrtime.bigint()
    const chunks = []
    let error = null
    const child = spawn(step.command, step.args, {
      cwd: ROOT,
      stdio: ["ignore", "pipe", "pipe"],
      // Cargo colours its own progress; a pipe plus a summary would otherwise
      // collect escape sequences in the evidence lines.
      env: { ...process.env, CARGO_TERM_COLOR: "never", NO_COLOR: "1" },
    })
    const forward = (source, target) => {
      if (!source) return
      source.setEncoding("utf8")
      source.on("data", (chunk) => {
        chunks.push(chunk)
        target.write(chunk)
      })
    }
    forward(child.stdout, process.stdout)
    forward(child.stderr, process.stderr)
    child.on("error", (spawnError) => {
      error = spawnError
    })
    child.on("close", (code, signal) => {
      const nanoseconds = process.hrtime.bigint() - started
      resolve(
        stepResult(step, index, {
          code,
          signal,
          error,
          elapsedSeconds: Number(nanoseconds) / 1e9,
          output: chunks.join(""),
        })
      )
    })
  })
}

function printSummary(results) {
  console.log("\nP2-25 self-check summary")
  console.log("========================")
  for (const result of results) {
    const status = result.ok ? "PASS" : "FAIL"
    console.log(
      `${result.index + 1}/${results.length} ${result.name}: ${status} in ${result.elapsedSeconds.toFixed(1)}s`
    )
    for (const reason of result.reasons) {
      console.log(`  ${reason}`)
    }
    if (result.evidence.length === 0) {
      console.log("  no evidence lines")
    }
    for (const line of result.evidence) {
      console.log(`  ${line}`)
    }
  }

  const failed = results.filter((result) => !result.ok)
  if (failed.length > 0) {
    console.log(`\nP2-25 self-check: FAILED, ${failed.length} of ${results.length} steps`)
    return false
  }
  console.log(`\nP2-25 self-check: PASS, ${results.length} of ${results.length} steps`)
  return true
}

async function main() {
  console.log(
    `P2-25 self-check: ${STEPS.length} steps in sequence\n` +
      `platform: ${process.platform} ${process.arch}, ${availableParallelism()} cpus\n` +
      "The release fixtures need the machine to themselves; do not run other work alongside them."
  )

  const results = []
  for (const [index, step] of STEPS.entries()) {
    console.log(
      `\nP2-25 self-check: step ${index + 1}/${STEPS.length} ${step.name}\n$ ${step.command} ${step.args.join(" ")}`
    )
    results.push(await runStep(step, index))
  }

  if (!printSummary(results)) {
    process.exitCode = 1
  }
}

// Importing this file only exposes its checks; the gate runs when node is
// pointed at it.
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main()
}
