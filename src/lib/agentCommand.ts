import type { AgentLogoId } from "@/lib/tabIcons"

/** Unicode control characters; they would hide another command on the line. */
const CONTROL = /\p{Cc}/u

/** Shell syntax that can split one command line into several. */
const SHELL = /[;&|<>`]/u

/** Characters allowed beside a separator in a path read literally. */
const PATH_CHAR = /^[A-Za-z0-9._~+@%:-]+$/

/** The agents this recognizer knows, by the name their reports give. */
const AGENT_IDS: readonly AgentLogoId[] = ["claude", "codex", "opencode", "pi"]

/** OpenCode subcommands that do not open the TUI, as listed by 2.5.0's --help. */
const OPENCODE_HEADLESS: ReadonlySet<string> = new Set(
  (
    "run serve models export import upgrade update uninstall completion help " +
    "acp api debug auth mcp plugin stats session service reload machine pair"
  ).split(" ")
)

/** Codex subcommands that run without the interactive prompt. */
const CODEX_HEADLESS: ReadonlySet<string> = new Set(
  "exec review login logout mcp mcp-server app-server completion update apply debug help".split(" ")
)

/** Claude Code subcommands that manage the install or run without the prompt. */
const CLAUDE_HEADLESS: ReadonlySet<string> = new Set(
  (
    "mcp config doctor update install setup-token agents plugin auth login " +
    "logout migrate-installer rm add help"
  ).split(" ")
)

/** Pi subcommands that manage the install or run without the TUI. */
const PI_HEADLESS: ReadonlySet<string> = new Set(
  "install remove uninstall update list config auth mcp help".split(" ")
)

/** Subcommands that do not open each agent's interactive UI. */
const HEADLESS: Record<AgentLogoId, ReadonlySet<string>> = {
  claude: CLAUDE_HEADLESS,
  codex: CODEX_HEADLESS,
  opencode: OPENCODE_HEADLESS,
  pi: PI_HEADLESS,
}

/** Options that make an agent run one prompt and exit instead of opening its UI. */
const HEADLESS_FLAGS: Record<AgentLogoId, ReadonlySet<string>> = {
  claude: new Set(["-p", "--print"]),
  codex: new Set(),
  opencode: new Set(),
  pi: new Set(["-p", "--print", "--mode", "--export", "--list-models"]),
}

/** Options that consume the token after them as their value. */
const VALUE_OPTIONS: Record<AgentLogoId, ReadonlySet<string>> = {
  claude: new Set(["-m", "--model"]),
  codex: new Set([
    "-m",
    "--model",
    "-c",
    "--config",
    "-p",
    "--profile",
    "-s",
    "--sandbox",
    "-a",
    "--ask-for-approval",
    "-C",
    "--cd",
    "--add-dir",
  ]),
  opencode: new Set(["-s", "--session"]),
  pi: new Set([
    "-m",
    "--model",
    "--provider",
    "--thinking",
    "--session",
    "--session-id",
    "--fork",
    "--agent-dir",
    "--tui-mode",
  ]),
}

/** Packages that install each agent, as `npx` or `bunx` names them. */
const PACKAGES: ReadonlyMap<string, AgentLogoId> = new Map([
  ["opencode", "opencode"],
  ["opencode-ai", "opencode"],
  ["@openai/codex", "codex"],
  ["@anthropic-ai/claude-code", "claude"],
  ["@mariozechner/pi-coding-agent", "pi"],
  ["@earendil-works/pi-coding-agent", "pi"],
])

/** Package runners whose package may be an agent. */
const WRAPPERS: ReadonlySet<string> = new Set(
  "npx npx.exe npx.cmd bunx bunx.exe bunx.cmd".split(" ")
)

/** Switches that ask for help or the version instead of the interactive UI. */
const HELP_OR_VERSION: ReadonlySet<string> = new Set(["-h", "--help", "-v", "-V", "--version"])

/** The only backslash forms read literally: a UNC share, drive path, or dot-relative path. */
const WINDOWS_ROOT = /^(?:\\\\|[A-Za-z]:\\|\.\.?\\)/

/** Whether a token is such a path, with a server and share after UNC and no empty segment. */
function isWindowsPath(token: string): boolean {
  const root = WINDOWS_ROOT.exec(token)?.[0]
  if (!root) return false
  const segments = token.slice(root.length).split("\\")
  const minimum = root === "\\\\" ? 2 : 1
  return segments.length >= minimum && segments.every((segment) => PATH_CHAR.test(segment))
}

/** Whether the recognizer may read a token literally. */
function isSimpleToken(token: string): boolean {
  return (
    token.length > 0 &&
    !token.includes("'") &&
    !token.includes('"') &&
    (!token.includes("\\") || isWindowsPath(token))
  )
}

/** The last segment of an executable or package token. */
function basename(token: string): string | undefined {
  const name = token.split(/[\\/]/).pop()
  return name && !name.startsWith("-") ? name : undefined
}

/** The agent an executable base name starts, ignoring a Windows shim suffix. */
function agentForExecutable(name: string | undefined): AgentLogoId | null {
  if (!name) return null
  const base = name.replace(/\.(?:exe|cmd)$/u, "")
  return AGENT_IDS.find((agent) => agent === base) ?? null
}

/** The agent `npx` or `bunx` starts for a package, or for a path to an executable. */
function agentForPackage(token: string | undefined): AgentLogoId | null {
  if (!token) return null
  const mapped = PACKAGES.get(token)
  if (mapped) return mapped
  if (!token.includes("/") && !token.includes("\\")) {
    // `npx opencode` and its Windows shims worked before packages were mapped.
    return agentForExecutable(token) === "opencode" ? "opencode" : null
  }
  return agentForExecutable(basename(token))
}

/** Whether a token assigns an environment variable. */
function isAssignment(token: string): boolean {
  const equals = token.indexOf("=")
  return equals !== -1 && /^[A-Za-z_][A-Za-z0-9_]*$/.test(token.slice(0, equals))
}

/**
 * Whether the arguments after an agent's name keep it in its interactive UI.
 *
 * Each agent's own flags decide the outcome. Unknown switches are accepted
 * because this list is not meant to exhaust a CLI, but known one-shot flags,
 * headless subcommands, missing option values and more than one positional are
 * rejected. A value that looks like a switch is treated as missing.
 */
function isInteractiveArguments(agent: AgentLogoId, args: readonly string[]): boolean {
  const values = VALUE_OPTIONS[agent]
  const headlessFlags = HEADLESS_FLAGS[agent]
  let positionals = 0
  let firstPositional: string | undefined
  for (let index = 0; index < args.length; index += 1) {
    const token = args[index]
    const equals = token.startsWith("-") ? token.indexOf("=") : -1
    const name = equals > 0 ? token.slice(0, equals) : token
    if (HELP_OR_VERSION.has(token) || HELP_OR_VERSION.has(name)) return false
    if (headlessFlags.has(name)) return false
    if (values.has(name)) {
      if (equals > 0) {
        const inline = token.slice(equals + 1)
        if (!inline || inline.startsWith("-")) return false
        continue
      }
      const value = args[index + 1]
      if (value === undefined || value.startsWith("-")) return false
      index += 1
      continue
    }
    if (token.startsWith("-")) continue
    positionals += 1
    if (positionals > 1) return false
    firstPositional ??= token
  }
  return firstPositional === undefined || !HEADLESS[agent].has(firstPositional)
}

/**
 * The agent `command` starts, if it is one simple command line that launches
 * the interactive Claude Code, Codex, OpenCode or Pi UI, directly or through
 * npx or bunx. Shell syntax, headless subcommands, one-shot flags and help or
 * version requests are rejected, while leading environment assignments and
 * bare `sudo` or `env` prefixes are skipped. A null result never means the
 * command is safe to run.
 */
export function matchedAgentCommand(command: string): AgentLogoId | null {
  const trimmed = command.trim()
  if (!trimmed || CONTROL.test(trimmed) || SHELL.test(trimmed) || trimmed.includes("$(")) {
    return null
  }
  const tokens = trimmed.split(/[ \t\n\r\f\v]+/)
  if (!tokens.every(isSimpleToken)) return null
  let start = 0
  while (
    start < tokens.length &&
    (tokens[start] === "sudo" || tokens[start] === "env" || isAssignment(tokens[start]))
  ) {
    start += 1
  }
  const executable = basename(tokens[start] ?? "")
  const direct = agentForExecutable(executable)
  if (direct) return isInteractiveArguments(direct, tokens.slice(start + 1)) ? direct : null
  if (!WRAPPERS.has(executable ?? "")) return null
  let args = tokens.slice(start + 1)
  if (args[0] === "-y" || args[0] === "--yes") args = args.slice(1)
  else if (args[0]?.startsWith("-")) return null
  const agent = agentForPackage(args[0])
  if (!agent) return null
  return isInteractiveArguments(agent, args.slice(1)) ? agent : null
}
