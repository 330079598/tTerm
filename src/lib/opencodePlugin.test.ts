/// <reference types="node" />

import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest"

const mocks = vi.hoisted(() => ({ writeSync: vi.fn() }))

vi.mock("node:fs", () => ({ writeSync: mocks.writeSync }))

interface Route {
  type: string
  sessionID?: string
}

interface TuiEvent {
  details?: { type?: string; data?: { sessionID?: string } }
}

interface TuiContext {
  ui: { router: { current(): Route | undefined } }
  data: {
    listen(listener: (event: TuiEvent) => void): () => void
    session: {
      root(sessionID: string): string | undefined
      family(sessionID: string): string[] | undefined
      status(sessionID: string): string | undefined
      permission: {
        list(sessionID: string): unknown[] | undefined
        sync(sessionID: string): Promise<unknown>
      }
      form: {
        list(sessionID: string): unknown[] | undefined
        sync(sessionID: string): Promise<unknown>
      }
    }
  }
}

interface Plugin {
  setup(context: TuiContext): () => void
}

interface TuiOptions {
  route?: Route
  running?: boolean
  waiting?: boolean
}

const HOME: Route = { type: "home" }
const DUMMY: Route = { type: "session", sessionID: "dummy" }
const SESSION: Route = { type: "session", sessionID: "ses_1" }
const initialTmux = process.env.TMUX

let plugin: Plugin
let disposers: Array<() => void>

beforeAll(async () => {
  // Load the file tTerm installs rather than a copy of its behavior.
  const path = "../../crates/tterm-core/src/agent_integration/opencode_tui.js"
  plugin = ((await import(/* @vite-ignore */ path)) as { default: Plugin }).default
})

function createTui({
  route: initialRoute = HOME,
  running: initialRunning = false,
  waiting = false,
}: TuiOptions = {}) {
  let route = initialRoute
  let running = initialRunning
  let notify: ((event: TuiEvent) => void) | null = null
  let unsubscribed = false

  const context: TuiContext = {
    ui: { router: { current: () => route } },
    data: {
      listen: (listener) => {
        notify = listener
        return () => {
          unsubscribed = true
        }
      },
      session: {
        root: (sessionID) => sessionID,
        family: () => [],
        status: (sessionID) => (sessionID === SESSION.sessionID && running ? "running" : "idle"),
        permission: {
          list: () => (waiting ? [{}] : []),
          sync: async () => {},
        },
        form: {
          list: () => [],
          sync: async () => {},
        },
      },
    },
  }

  return {
    context,
    show(next: Route) {
      route = next
    },
    setRunning(next: boolean) {
      running = next
    },
    emit(type: string) {
      notify?.({ details: { type, data: { sessionID: SESSION.sessionID } } })
    },
    unsubscribed: () => unsubscribed,
  }
}

function start(options?: TuiOptions) {
  const tui = createTui(options)
  const dispose = plugin.setup(tui.context)
  let stopped = false
  const stop = () => {
    if (stopped) return
    stopped = true
    dispose()
  }
  disposers.push(stop)
  return { ...tui, dispose: stop }
}

function reports() {
  return mocks.writeSync.mock.calls.map((call) => String(call[1]))
}

function report(state: string) {
  return `\x1b]777;tterm-agent;opencode;${state}\x07`
}

function tmuxReport(state: string) {
  return `\x1bPtmux;\x1b${report(state)}\x1b\\`
}

beforeEach(() => {
  vi.useFakeTimers()
  mocks.writeSync.mockReset()
  delete process.env.TMUX
  disposers = []
})

afterEach(() => {
  for (const dispose of disposers.splice(0)) dispose()
  if (initialTmux === undefined) delete process.env.TMUX
  else process.env.TMUX = initialTmux
  mocks.writeSync.mockReset()
  vi.useRealTimers()
})

describe("OpenCode TUI plugin startup identity", () => {
  it.each([
    { name: "home", route: HOME },
    { name: "the dummy session", route: DUMMY },
  ])("reports idle once at startup on $name", ({ route }) => {
    start({ route })
    expect(reports()).toEqual([report("idle")])
  })

  it("does not repeat the startup idle on later refreshes", () => {
    const tui = start({ route: HOME })
    vi.advanceTimersByTime(1000)
    tui.show(DUMMY)
    vi.advanceTimersByTime(1000)
    expect(reports()).toEqual([report("idle")])
  })

  it("sends a running session's activity at the first refresh", () => {
    start({ route: SESSION, running: true })
    expect(reports()).toEqual([report("processing")])
    vi.advanceTimersByTime(1000)
    expect(reports()).toEqual([report("processing")])
  })

  it("sends a waiting session's activity at the first refresh", () => {
    start({ route: SESSION, waiting: true })
    expect(reports()).toEqual([report("waiting")])
  })

  it("sends activity when a session opens after the startup idle", () => {
    const tui = start({ route: HOME })
    tui.show(SESSION)
    tui.setRunning(true)
    vi.advanceTimersByTime(500)
    expect(reports()).toEqual([report("idle"), report("processing")])
  })

  it("reports done when a running session finishes its turn", async () => {
    const tui = start({ route: SESSION, running: true })
    tui.setRunning(false)
    tui.emit("session.execution.succeeded")
    await vi.advanceTimersByTimeAsync(0)
    expect(reports()).toEqual([report("processing"), report("done")])
  })

  it("reports ended once on teardown and stops listening and refreshing", () => {
    const exitListeners = process.listenerCount("exit")
    const tui = start({ route: HOME })
    expect(process.listenerCount("exit")).toBe(exitListeners + 1)

    tui.dispose()
    expect(reports()).toEqual([report("idle"), report("ended")])
    expect(process.listenerCount("exit")).toBe(exitListeners)
    expect(tui.unsubscribed()).toBe(true)

    tui.show(SESSION)
    tui.setRunning(true)
    mocks.writeSync.mockClear()
    vi.advanceTimersByTime(1000)
    expect(mocks.writeSync).not.toHaveBeenCalled()
  })

  it("keeps tmux wrapping for startup and teardown reports", () => {
    process.env.TMUX = "/tmp/tmux-1000/default,1,0"
    const tui = start({ route: HOME })
    expect(reports()).toEqual([tmuxReport("idle")])
    tui.dispose()
    expect(reports()).toEqual([tmuxReport("idle"), tmuxReport("ended")])
  })
})
