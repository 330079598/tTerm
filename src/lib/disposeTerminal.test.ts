// @vitest-environment jsdom
import { Terminal } from "@xterm/xterm"
import { expect, it } from "vitest"

import { disposeTerminal } from "@/lib/disposeTerminal"

it.each([false, true])(
  "releases a retained instance's history (alternate screen: %s)",
  async (alternate) => {
    const term = new Terminal({ cols: 80, rows: 24, scrollback: 10_000 })
    const output = "line\r\n".repeat(11_000) + (alternate ? "\x1b[?1049h" : "")
    await new Promise<void>((done) => term.write(output, done))
    const buffer = term.buffer.normal
    expect(buffer.length).toBe(10_024)

    disposeTerminal(term)

    expect(buffer.length).toBe(24)
    // A logical trim alone leaves BufferLines reachable in the ring's unused slots.
    const core = (
      term as unknown as { _core: { buffers: { normal: { lines: { _array: unknown[] } } } } }
    )._core
    expect(core.buffers.normal.lines._array.length).toBe(24)
  }
)
