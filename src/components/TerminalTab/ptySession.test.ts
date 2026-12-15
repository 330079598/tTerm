// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest"

import type { TerminalSessionContext } from "@/components/TerminalTab/terminalLifecycleTypes"
import { startPtySession } from "@/components/TerminalTab/ptySession"

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
  channel: vi.fn(),
}))

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {
    constructor(handler: (payload: ArrayBuffer) => void) {
      mocks.channel(handler)
    }
  },
  invoke: mocks.invoke,
}))

vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }))
vi.mock("@/components/TerminalTab/agentResume", () => ({
  startAgentResume: () => ({
    disconnect: vi.fn(),
    dispose: vi.fn(),
    ready: vi.fn(),
  }),
}))

afterEach(() => {
  mocks.invoke.mockReset()
  mocks.listen.mockReset()
  mocks.channel.mockReset()
  vi.unstubAllGlobals()
})

describe("startPtySession", () => {
  it("does not create an output channel when cancelled while waiting for a stable fit", async () => {
    const frames: FrameRequestCallback[] = []
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      frames.push(callback)
      return frames.length
    })
    mocks.listen.mockResolvedValue(() => {})

    const session = {
      disposed: false,
      passwordPromptCheckId: 0,
      commandCaptureState: {},
      commandCaptureSuspended: false,
      lineFeedCount: 0,
      currentPromptKey: null,
      lastPasswordFill: null,
      loginScriptRunner: null,
    }
    const ctx = {
      term: {
        onData: () => ({ dispose: () => {} }),
        rows: 24,
        cols: 80,
      },
      session,
      tabId: "tab",
      sessionNonce: 1,
      fitTerminalOnly: () => true,
      connectionRef: { current: null },
      creatingPtyRef: { current: false },
      isActiveRef: { current: true },
      lastPtySizeRef: { current: null },
      onBackgroundOutputRef: { current: vi.fn() },
      onConnectionProgressRef: { current: vi.fn() },
      onPidChangeRef: { current: vi.fn() },
      onReconnectRequestRef: { current: vi.fn() },
      onSessionUnavailableRef: { current: vi.fn() },
      scrollbackMemory: {
        reserve: () => 0,
        settle: vi.fn(),
      },
      savedContent: { showSaved: vi.fn() },
      setConnectionProgress: vi.fn(),
      setHostKeyPrompt: vi.fn(),
      setStartError: vi.fn(),
      translationRef: { current: vi.fn() },
      waitingForReconnectRef: { current: false },
    } as unknown as TerminalSessionContext
    const deps = {
      applyConnectionState: vi.fn(),
      setConnectionStateIfChanged: vi.fn(),
      checkPasswordPrompt: vi.fn(),
      stopLoginScript: vi.fn(),
      startLoginScript: vi.fn(),
      agentTracker: { reset: vi.fn() },
      commandTimer: { prompt: vi.fn() },
      agentResume: { disconnect: vi.fn() },
    } as unknown as Parameters<typeof startPtySession>[1]

    const { stopListening } = startPtySession(ctx, deps)
    await vi.waitFor(() => expect(frames.length).toBeGreaterThan(0))

    session.disposed = true
    stopListening()
    for (const frame of frames) {
      frame(0)
      await Promise.resolve()
    }
    await Promise.resolve()

    expect(mocks.channel).not.toHaveBeenCalled()
    expect(mocks.invoke).not.toHaveBeenCalled()
  })
})
