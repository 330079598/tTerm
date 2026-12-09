import { describe, expect, it } from "vitest"

import matrix from "@/lib/agentCommand.fixtures.json"
import { matchedAgentCommand } from "@/lib/agentCommand"
import type { AgentLogoId } from "@/lib/tabIcons"

type SharedAccepted = { command: string; agent: AgentLogoId }

const sharedAccepted = matrix.accepted as SharedAccepted[]
const sharedRejected = matrix.rejected

const accepted = [
  // The executable on its own, behind a POSIX or Windows path.
  "opencode",
  "  opencode  ",
  "opencode.exe",
  "./opencode",
  "/opt/opencode/bin/opencode.exe",
  "C:\\tools\\opencode.exe",
  ".\\bin\\opencode",
  "..\\bin\\opencode.exe",
  "\\\\server\\share\\opencode.exe",
  // Options, including unknown ones, and at most one directory.
  "opencode --continue",
  "opencode --model=fast",
  "opencode --wizard",
  "opencode -x",
  "opencode --",
  "opencode project",
  "opencode ./session",
  "opencode C:\\tools\\project",
  "opencode \\\\server\\share\\project",
  "opencode /tmp/project -s abc-123",
  "opencode -s abc-123 /tmp/project",
  "opencode --session=abc-123",
  // Assignments and bare sudo or env, in any order.
  "FOO=1 opencode",
  "FOO=bar BAZ=qux opencode",
  "PATH=/usr/local/bin:/usr/bin opencode",
  "sudo opencode",
  "sudo FOO=1 env BAR=2 opencode",
  "env FOO=1 sudo opencode",
  "sudo env sudo env opencode",
  "sudo C:\\tools\\opencode.exe",
  "env ..\\bin\\opencode",
  // npx and bunx, including .cmd wrappers.
  "npx opencode",
  "npx -y opencode",
  "npx --yes opencode",
  "bunx opencode",
  "bunx -y opencode",
  "npx.exe opencode",
  "npx.cmd opencode",
  "bunx.cmd opencode",
  "/usr/local/bin/npx -y /usr/local/bin/opencode",
  "sudo env npx --yes /opt/bin/opencode.exe --continue",
  "C:\\tools\\npx.cmd C:\\tools\\opencode.exe",
  ".\\bin\\npx --yes ..\\bin\\opencode.exe",
  "\\\\server\\share\\npx.cmd \\\\server\\share\\opencode.exe",
  "C:\\tools\\bunx.exe -y C:\\tools\\opencode.exe --model=fast",
  "npx opencode --wizard",
]

const rejected = [
  // Other executables, bare prefixes and wrapper flags.
  "",
  "   ",
  "echo opencode",
  "sh -c opencode",
  "sudo",
  "env",
  "FOO=1",
  "sudo -E opencode",
  "env -i opencode",
  "sudo --preserve-env opencode",
  "notopencode",
  "my-opencode",
  "OpenCode",
  "opencode/",
  "foo/opencode/bar",
  "opencode=secret",
  "FOO=bar/opencode",
  "npx",
  "npx -y",
  "npx --yes",
  "npx -p opencode",
  "npx --package opencode",
  "npx --package=opencode opencode",
  "npx -- opencode",
  "npx -y -p opencode",
  "npx --yes --yes opencode",
  "npx opencode@latest",
  "bunx --bun opencode",
  "mynpx opencode",
  "npx.sh opencode",
  "npx.cmd.exe opencode",
  "C:\\tools\\npx.cmd C:\\tools\\notopencode.exe",
  // Shell syntax, controls, quotes and literal backslashes.
  "opencode; rm -rf /",
  "opencode && echo ok",
  "opencode || echo ok",
  "opencode | tee out",
  "opencode > out",
  "opencode < in",
  "opencode &",
  "opencode $(id)",
  "opencode `id`",
  "opencode\nrun",
  "opencode\r--help",
  "opencode\t--help",
  "opencode\u0007",
  "opencode\u001b[31m",
  'opencode "--help"',
  "opencode '--help'",
  'FOO="bar" opencode',
  "opencode \\--help",
  "opencode \\\\--help",
  "C:\\\\tools\\\\opencode.exe",
  "\\tools\\opencode.exe",
  "\\\\\\server\\share\\opencode.exe",
  "\\\\server\\share\\\\opencode.exe",
  "C:\\tools\\opencode.exe\\",
  "C:foo\\bar\\opencode.exe",
  "foo\\bar\\opencode.exe",
  "opencode foo\\bar",
  ".\\bin\\\\opencode.exe",
  "..\\bin\\opencode.exe\\",
  "C:\\tools\\op*code.exe",
  "C:\\tools\\opencode.exe --help\\",
  "C:\\tools\\npx.cmd \\--help",
  "C:\\tools\\npx.cmd C:\\tools\\opencode.exe\\",
  // Help and version anywhere, plus missing session values.
  "opencode --help",
  "opencode -h",
  "opencode -v",
  "opencode --version",
  "opencode /tmp/project --help",
  "opencode -s abc-123 --version",
  "opencode -s --help",
  "npx -y opencode --help",
  "bunx opencode -v",
  "C:\\tools\\opencode.exe -h",
  "C:\\tools\\npx.cmd C:\\tools\\opencode.exe --version",
  "opencode -s",
  "opencode --session",
  "opencode /tmp/project -s",
  "opencode --continue --session",
  "npx -y opencode -s",
  // More than one directory, and every headless subcommand first.
  "opencode /tmp/a /tmp/b",
  "opencode /tmp/a --continue /tmp/b",
  "opencode /tmp/a -s abc-123 /tmp/b",
  "opencode C:\\a C:\\b",
  "npx -y opencode /tmp/a /tmp/b",
  "opencode -- . extra",
  "opencode run",
  "opencode serve",
  "opencode models",
  "opencode export",
  "opencode import",
  "opencode upgrade",
  "opencode uninstall",
  "opencode completion",
  "opencode help",
  "opencode update",
  "opencode acp",
  "opencode api",
  "opencode debug",
  "opencode auth",
  "opencode mcp",
  "opencode plugin",
  "opencode stats",
  "opencode session",
  "opencode service",
  "opencode reload",
  "opencode machine",
  "opencode pair",
  "opencode --continue run",
  "opencode -s abc-123 serve",
  "opencode --model run .",
  "npx opencode run",
  "npx -y opencode run",
  "bunx opencode models",
  "npx opencode auth",
  "C:\\tools\\opencode.exe run",
  "C:\\tools\\npx.cmd C:\\tools\\opencode.exe run",
]

describe("matchedAgentCommand OpenCode cases", () => {
  it.each(accepted)("accepts %s", (command) => {
    expect(matchedAgentCommand(command)).toBe("opencode")
  })

  it.each(rejected)("rejects %s", (command) => {
    expect(matchedAgentCommand(command)).toBeNull()
  })
})

describe("matchedAgentCommand shared matrix", () => {
  it.each(sharedAccepted)("accepts $command as $agent", ({ command, agent }) => {
    expect(matchedAgentCommand(command)).toBe(agent)
  })

  it.each(sharedRejected)("rejects %s", (command) => {
    expect(matchedAgentCommand(command)).toBeNull()
  })
})
