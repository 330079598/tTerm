import type { Terminal } from "@xterm/xterm"

/** Drops the history of a retired terminal even if another object still references it. */
export function disposeTerminal(term: Terminal): void {
  try {
    // xterm 6 leaves its line ring intact on dispose. Shrinking scrollback while its
    // option listeners still run releases the cell arrays, including in alternate-screen mode.
    term.options.scrollback = 0
  } finally {
    term.dispose()
  }
}
