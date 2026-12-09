// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest"
import { act, renderHook } from "@testing-library/react"

import {
  AGENT_HINT_TTL_MS,
  clearTabAttention,
  clearTabPendingAgent,
  confirmTabPendingAgent,
  countTabNotification,
  discardTabPendingAgent,
  markTabAttention,
  RUNNING_COMMAND_DELAY_MS,
  setTabAgentStatus,
  setTabPasswordPrompt,
  setTabPendingAgent,
  setTabRunningAgent,
  setTabRunningCommand,
  useRunningCommands,
  useTabAgentStatus,
  useTabPasswordPrompt,
  useTabRunningAgent,
  watchUnseenNotificationTotal,
} from "@/lib/tabAttention"

describe("watchUnseenNotificationTotal", () => {
  afterEach(() => {
    clearTabAttention("tab-1")
    clearTabAttention("tab-2")
  })

  it("counts notifications across tabs until each tab is seen", () => {
    const totals: number[] = []
    const stop = watchUnseenNotificationTotal((total) => totals.push(total))

    countTabNotification("tab-1")
    countTabNotification("tab-1")
    countTabNotification("tab-2")
    clearTabAttention("tab-1")
    clearTabAttention("tab-2")
    stop()

    expect(totals).toEqual([0, 1, 2, 3, 1, 0])
  })

  it("stays quiet when only a tab's mark changes", () => {
    const listener = vi.fn()
    const stop = watchUnseenNotificationTotal(listener)

    markTabAttention("tab-1", "bell")
    clearTabAttention("tab-1")
    stop()

    expect(listener).toHaveBeenCalledTimes(1)
  })

  it("stops hearing once unsubscribed", () => {
    const listener = vi.fn()
    watchUnseenNotificationTotal(listener)()

    countTabNotification("tab-1")

    expect(listener).toHaveBeenCalledTimes(1)
  })
})

describe("setTabRunningCommand", () => {
  afterEach(() => {
    act(() => setTabRunningCommand("tab-1", null))
    vi.useRealTimers()
  })

  it("shows a command once it has run a moment, and hides it when it ends", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useRunningCommands().get("tab-1"))

    act(() => setTabRunningCommand("tab-1", "npm run dev"))
    expect(result.current).toBeUndefined()
    act(() => vi.advanceTimersByTime(RUNNING_COMMAND_DELAY_MS))
    expect(result.current).toBe("npm run dev")

    act(() => setTabRunningCommand("tab-1", null))
    expect(result.current).toBeUndefined()
  })

  it("never shows a command that ends at once", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useRunningCommands().get("tab-1"))

    act(() => setTabRunningCommand("tab-1", "cd src"))
    act(() => setTabRunningCommand("tab-1", null))
    act(() => vi.advanceTimersByTime(RUNNING_COMMAND_DELAY_MS * 2))
    expect(result.current).toBeUndefined()
  })
})

describe("useTabPasswordPrompt", () => {
  it("marks a tab of the bar while any of its panes waits for a password", () => {
    const { result } = renderHook(() => useTabPasswordPrompt(["pane-1", "pane-2"]))
    expect(result.current).toBe(false)

    act(() => setTabPasswordPrompt("pane-2", true))
    expect(result.current).toBe(true)

    act(() => setTabPasswordPrompt("pane-2", false))
    expect(result.current).toBe(false)
  })
})

const PANES = ["pane-1", "pane-2"]

describe("pending agent hints", () => {
  afterEach(() => {
    act(() => {
      for (const pane of PANES) {
        clearTabPendingAgent(pane)
        setTabRunningAgent(pane, null)
        setTabAgentStatus(pane, null)
      }
    })
    vi.useRealTimers()
  })

  it("shows a shell's agent at once, before it reports", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))
    expect(result.current).toBeUndefined()

    act(() => setTabPendingAgent("pane-2", "claude"))
    expect(result.current).toBe("claude")
  })

  it("forgets a hint once it has lived its time", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => setTabPendingAgent("pane-1", "codex"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS - 1))
    expect(result.current).toBe("codex")

    act(() => vi.advanceTimersByTime(1))
    expect(result.current).toBeUndefined()
  })

  it("restarts the time of a repeated hint", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => setTabPendingAgent("pane-1", "codex"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS / 2))
    act(() => setTabPendingAgent("pane-1", "codex"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS - 1))
    expect(result.current).toBe("codex")

    act(() => vi.advanceTimersByTime(1))
    expect(result.current).toBeUndefined()
  })

  it("drops a hint at once when it is cleared", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => setTabPendingAgent("pane-1", "codex"))
    act(() => clearTabPendingAgent("pane-1"))
    expect(result.current).toBeUndefined()

    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS))
    expect(result.current).toBeUndefined()
  })

  it("prefers a confirmed agent of any pane whatever the order of panes and hints", () => {
    vi.useFakeTimers()
    const ordered = renderHook(() => useTabRunningAgent(["pane-1", "pane-2"]))
    const reversed = renderHook(() => useTabRunningAgent(["pane-2", "pane-1"]))

    act(() => setTabPendingAgent("pane-1", "claude"))
    act(() => setTabRunningAgent("pane-2", "codex"))
    expect(ordered.result.current).toBe("codex")
    expect(reversed.result.current).toBe("codex")

    act(() => setTabPendingAgent("pane-2", "opencode"))
    expect(ordered.result.current).toBe("codex")
    expect(reversed.result.current).toBe("codex")
  })

  it("keeps a confirmed agent when its hint clears", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => setTabRunningAgent("pane-1", "codex"))
    act(() => setTabPendingAgent("pane-2", "claude"))
    expect(result.current).toBe("codex")

    act(() => clearTabPendingAgent("pane-2"))
    expect(result.current).toBe("codex")

    act(() => setTabPendingAgent("pane-2", "claude"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS))
    expect(result.current).toBe("codex")
  })

  it("never turns a hint into an agent status", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabAgentStatus(PANES))
    expect(result.current).toBeUndefined()

    act(() => setTabPendingAgent("pane-1", "claude"))
    expect(result.current).toBeUndefined()

    act(() => confirmTabPendingAgent("pane-1", "pi"))
    expect(result.current).toBeUndefined()

    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS))
    expect(result.current).toBeUndefined()

    act(() => setTabAgentStatus("pane-2", { agent: "codex", activity: "waiting" }))
    expect(result.current).toEqual({ agent: "codex", activity: "waiting" })
  })

  it.each(["claude", "codex", "opencode", "pi"])(
    "keeps a confirmed %s hint beyond the hint time",
    (agent) => {
      vi.useFakeTimers()
      const { result } = renderHook(() => useTabRunningAgent(PANES))

      act(() => confirmTabPendingAgent("pane-1", agent))
      expect(result.current).toBe(agent)

      act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
      expect(result.current).toBe(agent)
    }
  )

  it("promotes a speculative hint when the shell confirms it", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => setTabPendingAgent("pane-1", "claude"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS / 2))
    act(() => confirmTabPendingAgent("pane-1"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBe("claude")
  })

  it("confirms a different agent and keeps it through a discard", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => setTabPendingAgent("pane-1", "codex"))
    act(() => confirmTabPendingAgent("pane-1", "opencode"))
    expect(result.current).toBe("opencode")

    act(() => discardTabPendingAgent("pane-1"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBe("opencode")
  })

  it("discards a speculative hint but not a confirmed one", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => setTabPendingAgent("pane-1", "pi"))
    act(() => discardTabPendingAgent("pane-1"))
    expect(result.current).toBeUndefined()

    act(() => confirmTabPendingAgent("pane-2", "codex"))
    act(() => discardTabPendingAgent("pane-2"))
    expect(result.current).toBe("codex")

    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBe("codex")
  })

  it("clears a confirmed hint for a prompt, exit or accepted report", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => confirmTabPendingAgent("pane-1", "pi"))
    act(() => clearTabPendingAgent("pane-1"))
    expect(result.current).toBeUndefined()

    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBeUndefined()
  })

  it("keeps a confirmed hint through repeated updates and stale expiries", () => {
    vi.useFakeTimers()
    const { result } = renderHook(() => useTabRunningAgent(PANES))

    act(() => setTabPendingAgent("pane-1", "claude"))
    act(() => confirmTabPendingAgent("pane-1"))
    act(() => confirmTabPendingAgent("pane-1", "claude"))
    act(() => setTabPendingAgent("pane-1", "claude"))
    act(() => vi.advanceTimersByTime(AGENT_HINT_TTL_MS * 2))
    expect(result.current).toBe("claude")
  })
})
