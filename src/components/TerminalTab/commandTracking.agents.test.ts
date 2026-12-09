// @vitest-environment jsdom

import { act, renderHook } from "@testing-library/react"
import type { Terminal } from "@xterm/xterm"
import { afterEach, describe, expect, it, vi } from "vitest"

import { createCommandTracking } from "@/components/TerminalTab/commandTracking"
import { attachTerminalInput } from "@/components/TerminalTab/terminalInput"
import type { TerminalSessionContext } from "@/components/TerminalTab/terminalLifecycleTypes"
import { EMPTY_COMMAND_CAPTURE_STATE } from "@/lib/terminalCommandCapture"
import {
  AGENT_HINT_TTL_MS,
  clearTabPendingAgent,
  setTabAgentStatus,
  setTabRunningAgent,
  setTabRunningCommand,
  useTabRunningAgent,
} from "@/lib/tabAttention"

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}))

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => false),
}))

const TAB_ID = "tab-command-tracking"
const TAB_IDS = [TAB_ID] as const
const AGENTS = ["claude", "codex", "opencode", "pi"] as const

type OscHandler = (data: string) => boolean
type DataHandler = (data: string) => void

function disposable() {
  return { dispose: vi.fn() }
}

function fakeMarker() {
  return {
    line: 0,
    isDisposed: false,
    onDispose: () => disposable(),
    dispose: vi.fn(),
  }
}

function fakeTerminal() {
  const handlers = new Map<number, OscHandler[]>()
  const dataHandlers: DataHandler[] = []
  const term = {
    buffer: { active: { type: "normal" } },
    parser: {
      registerOscHandler: (code: number, handler: OscHandler) => {
        handlers.set(code, [...(handlers.get(code) ?? []), handler])
        return disposable()
      },
    },
    registerMarker: () => fakeMarker(),
    registerDecoration: () => undefined,
    onData: (handler: DataHandler) => {
      dataHandlers.push(handler)
      return disposable()
    },
    onLineFeed: () => disposable(),
    onWriteParsed: () => disposable(),
    onBell: () => disposable(),
    modes: { mouseTrackingMode: "none" },
    write: vi.fn(),
  } as unknown as Terminal
  /** Sends keys as the terminal's own input event would. */
  const sendInput = (data: string) => {
    for (const handler of dataHandlers) handler(data)
  }
  return { term, handlers, sendInput }
}

let tracking: ReturnType<typeof createCommandTracking> | null = null

function setup() {
  const { term, handlers, sendInput } = fakeTerminal()
  const ctx = {
    term,
    session: {
      disposed: false,
      passwordPromptCheckId: 0,
      commandCaptureState: EMPTY_COMMAND_CAPTURE_STATE,
      commandCaptureSuspended: false,
      lineFeedCount: 0,
      currentPromptKey: null,
      lastPasswordFill: null,
      loginScriptRunner: null,
    },
    tabId: TAB_ID,
    sessionNonce: 1,
    onAttentionRef: { current: vi.fn() },
    connectionRef: { current: null },
    onCommandExecutedRef: { current: vi.fn() },
    commandMarksEnabledRef: { current: true },
    commandMarksRef: { current: null },
    onCwdChangeRef: { current: vi.fn() },
    onDistroChangeRef: { current: vi.fn() },
    onAgentSessionChangeRef: { current: vi.fn() },
    waitingForReconnectRef: { current: false },
    onReconnectRequestRef: { current: vi.fn() },
    // The input callback is awaited by the handler, so it must be a promise.
    onInputRef: { current: vi.fn(async () => {}) },
  } as unknown as TerminalSessionContext
  tracking = createCommandTracking(ctx)
  const created = tracking
  // The shell integration handler registers first for OSC 133 and 633; the
  // later one is the mouse guard, which this test leaves alone.
  const shellReport = (data: string, osc = 133) => {
    const handler = handlers.get(osc)?.[0]
    if (!handler) throw new Error(`No shell integration handler for OSC ${osc}`)
    handler(data)
  }
  // Reports about AI agents arrive as OSC 777 (`tterm-agent;...`).
  const attentionReport = (data: string) => {
    const handler = handlers.get(777)?.[0]
    if (!handler) throw new Error("No attention report handler for OSC 777")
    handler(data)
  }
  const attachInput = () => {
    attachTerminalInput(ctx, {
      applyConnectionState: vi.fn(),
      predictiveEcho: { noteInput: vi.fn() },
      agentTracker: created.agentTracker,
      discardAgentHint: created.discardAgentHint,
      stopLoginScript: vi.fn(),
      typeAtPrompt: vi.fn(),
      commandMarks: created.commandMarks,
      commandTimer: created.commandTimer,
      emitTypedCommand: created.emitTypedCommand,
    })
  }
  return { tracking: created, shellReport, attentionReport, sendInput, attachInput }
}

afterEach(() => {
  act(() => {
    tracking?.lineFeedDisposable.dispose()
    for (const report of tracking?.shellIntegrationDisposables ?? []) report.dispose()
    tracking?.attentionReports.dispose()
    tracking?.agentTracker.reset()
    tracking?.clearAgentHint()
    tracking?.commandTimer.prompt()
    tracking?.commandMarks.dispose()
    tracking?.cwdReports.dispose()
    tracking?.osReports.dispose()
    tracking?.mouseReportingGuard.dispose()
    tracking?.agentTracker.dispose()
    clearTabPendingAgent(TAB_ID)
    setTabRunningCommand(TAB_ID, null)
    setTabRunningAgent(TAB_ID, null)
    setTabAgentStatus(TAB_ID, null)
  })
  tracking = null
  vi.useRealTimers()
})

describe("agent hints while tracking commands", () => {
  it.each(AGENTS)("hints %s when the typed line is its command", (agent) => {
    const { tracking } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))
    expect(result.current).toBeUndefined()

    act(() => tracking.emitTypedCommand(agent))
    expect(result.current).toBe(agent)

    // Another typed line drops a hint the shell never confirmed.
    act(() => tracking.emitTypedCommand("cd src"))
    expect(result.current).toBeUndefined()
  })

  it("expires a speculative hint after the hint time", () => {
    vi.useFakeTimers()
    const { tracking } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => tracking.emitTypedCommand("claude"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS - 1))
    expect(result.current).toBe("claude")

    act(() => vi.advanceTimersByTime(1))
    expect(result.current).toBeUndefined()
  })

  it.each(AGENTS)("confirms the %s line the shell reports with OSC 133 E", (agent) => {
    vi.useFakeTimers()
    const { shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => shellReport(`E;${agent}`))
    expect(result.current).toBe(agent)

    // The shell's word outlives the guess's time.
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBe(agent)
  })

  it("confirms through OSC 633 E too", () => {
    vi.useFakeTimers()
    const { shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => shellReport("E;opencode", 633))
    expect(result.current).toBe("opencode")

    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBe("opencode")
  })

  it("drops the hint when the shell reports a line naming no agent", () => {
    const { tracking, shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => tracking.emitTypedCommand("claude"))
    act(() => shellReport("E;ls"))
    expect(result.current).toBeUndefined()

    // A confirmed hint goes too: the shell says what it runs.
    act(() => shellReport("E;codex"))
    expect(result.current).toBe("codex")
    act(() => shellReport("E;ls"))
    expect(result.current).toBeUndefined()
  })

  it("promotes the typed hint when the shell reports the command's output", () => {
    vi.useFakeTimers()
    const { tracking, shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => tracking.emitTypedCommand("codex"))
    act(() => shellReport("C"))
    expect(result.current).toBe("codex")

    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBe("codex")
  })

  it("does not invent a hint from an output mark alone", () => {
    const { shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => shellReport("C"))
    expect(result.current).toBeUndefined()
  })

  it("keeps a confirmed hint when a later typed line names no agent", () => {
    const { tracking, shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => shellReport("E;pi"))
    act(() => tracking.emitTypedCommand("cd src"))
    expect(result.current).toBe("pi")
  })

  it("discards the guess but not the shell's word through discardAgentHint", () => {
    const { tracking, shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => tracking.emitTypedCommand("opencode"))
    act(() => tracking.discardAgentHint())
    expect(result.current).toBeUndefined()

    act(() => shellReport("E;claude"))
    expect(result.current).toBe("claude")
    act(() => tracking.discardAgentHint())
    expect(result.current).toBe("claude")
  })

  it("discards a guess on Ctrl+C but keeps a confirmed hint past the hint time", () => {
    vi.useFakeTimers()
    const { tracking, shellReport, sendInput, attachInput } = setup()
    attachInput()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => tracking.emitTypedCommand("claude"))
    act(() => sendInput("\x03"))
    expect(result.current).toBeUndefined()

    act(() => shellReport("E;codex"))
    expect(result.current).toBe("codex")
    act(() => sendInput("\x03"))
    expect(result.current).toBe("codex")

    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBe("codex")
  })

  it("clears the hint at the next prompt", () => {
    const { tracking, shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => tracking.emitTypedCommand("codex"))
    act(() => shellReport("A"))
    expect(result.current).toBeUndefined()

    act(() => shellReport("E;codex"))
    act(() => shellReport("A"))
    expect(result.current).toBeUndefined()
  })

  it("clears the hint when the command ends", () => {
    const { tracking, shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => tracking.emitTypedCommand("pi"))
    act(() => shellReport("D;0"))
    expect(result.current).toBeUndefined()

    act(() => shellReport("E;pi"))
    act(() => shellReport("D;0"))
    expect(result.current).toBeUndefined()
  })

  it("clears the hint once the agent reports for itself", () => {
    const { shellReport, attentionReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => shellReport("E;claude"))
    expect(result.current).toBe("claude")

    act(() => attentionReport("tterm-agent;opencode;idle"))
    expect(result.current).toBe("opencode")

    // The accepted report cleared the hint, so dropping the reported agent
    // must not fall back to the stale Claude hint.
    act(() => setTabRunningAgent(TAB_ID, null))
    expect(result.current).toBeUndefined()
  })

  it("clears a confirmed hint through clearAgentHint, as exit and dispose do", () => {
    const { tracking, shellReport } = setup()
    const { result } = renderHook(() => useTabRunningAgent(TAB_IDS))

    act(() => shellReport("E;codex"))
    expect(result.current).toBe("codex")

    act(() => tracking.clearAgentHint())
    expect(result.current).toBeUndefined()
  })
})
