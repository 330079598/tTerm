import assert from "node:assert/strict"
import test from "node:test"

import { buildReleaseNotes, classifyCommit } from "./generate-release-notes.mjs"

test("classifies repository Gitmoji subjects", () => {
  assert.deepEqual(classifyCommit(":sparkles: add jump host support"), {
    category: "Features",
    description: "add jump host support",
  })
  assert.deepEqual(classifyCommit(":bug: preserve terminal values"), {
    category: "Fixes",
    description: "preserve terminal values",
  })
  assert.deepEqual(classifyCommit(":art: improve tab scrolling"), {
    category: "UI and usability",
    description: "improve tab scrolling",
  })
})

test("supports Conventional Commits and excludes internal changes", () => {
  assert.deepEqual(classifyCommit("feat(sftp): add path editor"), {
    category: "Features",
    description: "add path editor",
  })
  assert.equal(classifyCommit("chore: update tooling"), null)
  assert.equal(classifyCommit(":green_heart: update CI"), null)
  assert.equal(classifyCommit(":recycle: extract helper"), null)
})

test("builds grouped notes with commit and comparison links", () => {
  const notes = buildReleaseNotes({
    commits: [
      { sha: "a".repeat(40), subject: ":bug: fix [path] handling" },
      { sha: "b".repeat(40), subject: ":sparkles: add path editor" },
      { sha: "c".repeat(40), subject: "test: add coverage" },
    ],
    previousTag: "v0.2.2-beta.1",
    releaseTag: "v0.2.2-beta.2",
    repository: "330079598/tTerm",
  })

  assert.match(notes, /### Features/)
  assert.match(notes, /### Fixes/)
  assert.ok(notes.includes("fix \\[path\\] handling"))
  assert.match(notes, /\/commit\/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/)
  assert.doesNotMatch(notes, /add coverage/)
  assert.match(notes, /compare\/v0\.2\.2-beta\.1\.\.\.v0\.2\.2-beta\.2/)
})

test("explains when all commits are filtered out", () => {
  const notes = buildReleaseNotes({
    commits: [{ sha: "d".repeat(40), subject: "ci: update runner" }],
    previousTag: "v0.2.2-beta.2",
    releaseTag: "v0.2.2-beta.3",
    repository: "330079598/tTerm",
  })

  assert.match(notes, /No user-facing changes were detected/)
})

test("keeps a long history within the GitHub release body limit", () => {
  const commits = Array.from({ length: 2000 }, (_, index) => ({
    sha: index.toString(16).padStart(40, "0"),
    subject: `:bug: fix issue ${index} ${"x".repeat(80)}`,
  }))
  const notes = buildReleaseNotes({
    commits,
    previousTag: "v0.8.3-beta.4",
    releaseTag: "v0.8.3-beta.5",
    repository: "330079598/tTerm",
  })

  assert.ok(Buffer.byteLength(notes, "utf8") <= 100_000)
  assert.match(notes, /fix issue 0 /)
  assert.match(notes, /Some changes were omitted/)
  assert.match(notes, /compare\/v0\.8\.3-beta\.4\.\.\.v0\.8\.3-beta\.5/)
})

test("uses the stable release tag in the comparison link", () => {
  const notes = buildReleaseNotes({
    commits: [],
    previousTag: "v0.1.3",
    releaseTag: "v0.2.1",
    repository: "330079598/tTerm",
  })

  assert.match(notes, /compare\/v0\.1\.3\.\.\.v0\.2\.1/)
})
