import { describe, expect, it, vi } from "vitest"
import type { Terminal } from "@xterm/xterm"

import { watchAttentionReports } from "@/components/TerminalTab/attentionReports"
import { AgentTracker } from "@/lib/agentStatus"

function tab(cwd?: string) {
  const handlers = new Map<number, (payload: string) => boolean>()
  const term = {
    parser: {
      registerOscHandler: (code: number, listener: (payload: string) => boolean) => {
        handlers.set(code, listener)
        return { dispose() {} }
      },
    },
    onBell: () => ({ dispose() {} }),
  } as unknown as Terminal
  const sessions = vi.fn()
  const accepted = vi.fn()
  const attention = vi.fn()
  const tracker = new AgentTracker({
    shellCwd: () => cwd,
    onStatus: vi.fn(),
    onAgent: vi.fn(),
    onAnnounce: vi.fn(),
  })
  const reports = watchAttentionReports(term, {
    agentTracker: tracker,
    onAgentSession: sessions,
    onAttention: attention,
    onReportAccepted: accepted,
  })
  return {
    accepted,
    attention,
    sessions,
    submit: () => tracker.submit(),
    receive: (payload: string, code = 777) => handlers.get(code)?.(payload) ?? false,
    dispose: () => {
      reports.dispose()
      tracker.dispose()
    },
  }
}

describe("resume metadata through terminal reports", () => {
  it.each(["claude", "codex"])(
    "direct %s reports persist in the receiving tab, broadcasts cannot adopt another session",
    (agent) => {
      const a = tab(),
        b = tab()
      a.receive(`tterm-agent;${agent};processing;session-a;direct;%2Fsame`)
      b.receive(`tterm-agent;${agent};processing;session-b;direct;%2Fsame`)
      const savedAgent = agent === "claude" ? "claudeCode" : "codex"
      expect(a.sessions).toHaveBeenLastCalledWith({
        agent: savedAgent,
        sessionId: "session-a",
        cwd: "/same",
      })
      expect(b.sessions).toHaveBeenLastCalledWith({
        agent: savedAgent,
        sessionId: "session-b",
        cwd: "/same",
      })
      b.sessions.mockClear()
      a.receive(`tterm-agent;${agent};done;session-a;broadcast;%2Fother`)
      b.receive(`tterm-agent;${agent};done;session-a;broadcast;%2Fother`)
      expect(a.sessions).toHaveBeenLastCalledWith({
        agent: savedAgent,
        sessionId: "session-a",
        cwd: "/same",
      })
      expect(b.sessions).not.toHaveBeenCalled()
      b.receive(`tterm-agent;${agent};ended;session-a;broadcast;`)
      expect(b.sessions).not.toHaveBeenCalled()
      a.receive(`tterm-agent;${agent};ended;session-a;broadcast;`)
      expect(a.sessions).toHaveBeenLastCalledWith(null)
      a.dispose()
      b.dispose()
    }
  )

  it("unowned broadcasts and malformed cwd never reach persistence", () => {
    const t = tab()
    t.receive("tterm-agent;codex;processing;unknown;broadcast;%2Ftmp")
    t.receive("tterm-agent;claude;processing;abc-123;direct;%0A")
    expect(t.sessions).not.toHaveBeenCalled()
    t.dispose()
  })

  it("persists a sole claimant but not competing claims through the terminal callback", () => {
    const a = tab("/tmp"),
      b = tab("/tmp")
    a.submit()
    a.receive("tterm-agent;codex;processing;sole;broadcast;%2Ftmp")
    b.receive("tterm-agent;codex;processing;sole;broadcast;%2Ftmp")
    expect(a.sessions).toHaveBeenLastCalledWith({ agent: "codex", sessionId: "sole", cwd: "/tmp" })
    expect(b.sessions).not.toHaveBeenCalled()
    a.sessions.mockClear()
    a.submit()
    b.submit()
    a.receive("tterm-agent;codex;processing;contested;broadcast;%2Ftmp")
    b.receive("tterm-agent;codex;processing;contested;broadcast;%2Ftmp")
    expect(a.sessions).not.toHaveBeenCalled()
    expect(b.sessions).not.toHaveBeenCalled()
    a.dispose()
    b.dispose()
  })
})

describe("accepted agent reports", () => {
  it("reports an accepted idle, processing and ended report once each", () => {
    const idle = tab()
    expect(idle.receive("tterm-agent;claude;idle")).toBe(false)
    expect(idle.accepted).toHaveBeenCalledTimes(1)
    expect(idle.accepted).toHaveBeenCalledWith("claude")
    expect(idle.sessions).toHaveBeenCalledWith(null)
    expect(idle.accepted.mock.invocationCallOrder[0]).toBeLessThan(
      idle.sessions.mock.invocationCallOrder[0]
    )

    const processing = tab()
    expect(processing.receive("tterm-agent;codex;processing;session-a;direct;")).toBe(false)
    expect(processing.accepted).toHaveBeenCalledTimes(1)
    expect(processing.accepted).toHaveBeenCalledWith("codex")
    expect(processing.sessions).toHaveBeenCalledTimes(1)
    expect(processing.accepted.mock.invocationCallOrder[0]).toBeLessThan(
      processing.sessions.mock.invocationCallOrder[0]
    )

    const ended = tab()
    expect(ended.receive("tterm-agent;codex;ended")).toBe(false)
    expect(ended.accepted).toHaveBeenCalledTimes(1)
    expect(ended.accepted).toHaveBeenCalledWith("codex")

    idle.dispose()
    processing.dispose()
    ended.dispose()
  })

  it("does not report malformed agent reports or other OSC notifications", () => {
    const t = tab()
    expect(t.receive("tterm-agent;codex;processing;session-a;bogus;%2Ftmp")).toBe(false)
    expect(t.receive("tterm-agent;codex;unknown")).toBe(false)
    expect(t.receive("build finished", 9)).toBe(false)
    expect(t.attention).toHaveBeenCalledTimes(1)
    expect(t.accepted).not.toHaveBeenCalled()
    t.dispose()
  })

  it("does not report a broadcast for a session another tab owns", () => {
    const owner = tab(),
      competitor = tab()
    owner.submit()
    competitor.submit()
    owner.receive("tterm-agent;codex;processing;shared;broadcast;%2Ftmp")
    expect(owner.accepted).toHaveBeenCalledTimes(1)
    competitor.receive("tterm-agent;codex;processing;shared;broadcast;%2Ftmp")
    expect(competitor.accepted).not.toHaveBeenCalled()
    expect(competitor.sessions).not.toHaveBeenCalled()
    owner.dispose()
    competitor.dispose()
  })
})
