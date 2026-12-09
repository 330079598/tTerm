/// <reference types="node" />

import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest"

type PiMode = "tui" | "rpc" | "json" | "print"

interface PiContext {
  mode: PiMode
  hasUI: boolean
  isIdle(): boolean
}

type PiHandler = (event: unknown, context: PiContext) => unknown

interface PiAPI {
  on(event: string, handler: PiHandler): () => void
}

interface PiOptions {
  mode?: PiMode
  hasUI?: boolean
  idle?: boolean
}

const originalTmux = process.env.TMUX
const originalIsTTY = process.stdout.isTTY
const originalWrite = process.stdout.write

let extension: (pi: PiAPI) => void
let writes: string[]

beforeAll(async () => {
  // Load the file tTerm installs rather than a copy of its behavior.
  const path = "../../crates/tterm-core/src/agent_integration/pi_extension.ts"
  extension = ((await import(/* @vite-ignore */ path)) as { default: (pi: PiAPI) => void }).default
})

beforeEach(() => {
  writes = []
  delete process.env.TMUX
  setTTY(true)
  process.stdout.write = ((chunk: string | Uint8Array) => {
    writes.push(String(chunk))
    return true
  }) as typeof process.stdout.write
})

afterEach(() => {
  process.stdout.write = originalWrite
  setTTY(originalIsTTY)
  if (originalTmux === undefined) delete process.env.TMUX
  else process.env.TMUX = originalTmux
})

function setTTY(value: boolean | undefined) {
  Object.defineProperty(process.stdout, "isTTY", { configurable: true, value })
}

function start({
  mode = "tui",
  hasUI = mode === "tui" || mode === "rpc",
  idle = true,
}: PiOptions = {}) {
  const handlers = new Map<string, PiHandler>()
  extension({
    on(event, handler) {
      handlers.set(event, handler)
      return () => {
        handlers.delete(event)
      }
    },
  })
  return {
    async emit(event: string, payload: unknown) {
      await handlers.get(event)?.(payload, { mode, hasUI, isIdle: () => idle })
    },
  }
}

function reports() {
  return writes
}

function report(state: string) {
  return `\x1b]777;tterm-agent;pi;${state}\x07`
}

function tmuxReport(state: string) {
  return `\x1bPtmux;\x1b${report(state)}\x1b\\`
}

describe("pi extension startup identity", () => {
  it("reports idle on interactive startup, before any prompt", async () => {
    const pi = start()
    await pi.emit("session_start", { type: "session_start", reason: "startup" })
    expect(reports()).toEqual([report("idle")])
  })

  it.each([
    { mode: "rpc", hasUI: true },
    { mode: "json", hasUI: false },
    { mode: "print", hasUI: false },
  ] as const)("does not claim identity on startup in $mode mode", async ({ mode, hasUI }) => {
    const pi = start({ mode, hasUI })
    await pi.emit("session_start", { type: "session_start", reason: "startup" })
    expect(reports()).toEqual([])
  })

  it("does not claim identity on startup without a TTY", async () => {
    setTTY(undefined)
    const pi = start()
    await pi.emit("session_start", { type: "session_start", reason: "startup" })
    expect(reports()).toEqual([])
  })

  it("does not report idle when the run is already going", async () => {
    const pi = start()
    await pi.emit("agent_start", { type: "agent_start" })
    await pi.emit("session_start", { type: "session_start", reason: "reload" })
    expect(reports()).toEqual([report("processing")])
  })

  it("keeps ending the identity on quit after startup", async () => {
    const pi = start()
    await pi.emit("session_start", { type: "session_start", reason: "startup" })
    await pi.emit("session_shutdown", { type: "session_shutdown", reason: "quit" })
    expect(reports()).toEqual([report("idle"), report("ended")])
  })

  it("keeps tmux wrapping on startup and quit", async () => {
    process.env.TMUX = "/tmp/tmux-1000/default,1,0"
    const pi = start()
    await pi.emit("session_start", { type: "session_start", reason: "startup" })
    await pi.emit("session_shutdown", { type: "session_shutdown", reason: "quit" })
    expect(reports()).toEqual([tmuxReport("idle"), tmuxReport("ended")])
  })
})
