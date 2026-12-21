// tTerm agent integration for pi. tTerm installs this file from
// Settings > Notifications and removes it from there; edits are overwritten.
//
// Reports what pi is doing to the terminal it runs in, as
// OSC 777 ; tterm-agent ; pi ; <state> BEL, for tTerm to show on the tab
// and announce. When the session is persisted, the report also carries
// ; <session> ; direct ; <encoded-cwd> so tTerm can resume it after a
// restart. pi draws its interface on stdout, so the report goes there too.

/** Control characters would split or corrupt the OSC sequence. */
const CONTROL_CHARS = /[\x00-\x1f\x7f-\x9f]/;

/** 1..=64 bytes, ASCII alphanumerics at both ends, `._-` inside, no `..`. */
function validSession(id: unknown): id is string {
  return (
    typeof id === "string" &&
    id.length >= 1 &&
    id.length <= 64 &&
    !id.includes("..") &&
    /^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$/.test(id)
  );
}

/** Percent-encodes a working directory, or drops it when it is unusable. */
function encodeCwd(cwd: unknown): string {
  if (typeof cwd !== "string" || cwd.length === 0 || CONTROL_CHARS.test(cwd)) return "";
  return encodeURIComponent(cwd);
}

/**
 * The persisted session's id and working directory. Ephemeral sessions
 * (`--no-session`) have no file and cannot be resumed, so they report neither.
 */
function sessionMeta(ctx: any): { session: string | null; cwd: string } {
  try {
    const manager = ctx?.sessionManager;
    if (!manager?.getSessionFile?.()) return { session: null, cwd: "" };
    const session = manager.getSessionId?.() ?? null;
    if (!validSession(session)) return { session: null, cwd: "" };
    const cwd = manager.getCwd?.() || ctx?.cwd || "";
    return { session, cwd: typeof cwd === "string" ? cwd : "" };
  } catch {
    return { session: null, cwd: "" };
  }
}

export default function (pi) {
  let running = false;
  /** Why the run's last reply stopped: "aborted", "error", or another. */
  let stopReason = null;
  let tui = false;
  /** The active persisted session and its raw working directory. */
  let currentSession: string | null = null;
  let currentCwd = "";
  /** The mode the runtime last announced, for calls that omit the context. */
  let activeMode: string | null = null;

  function sync(ctx: any): void {
    if (ctx?.mode !== undefined) activeMode = ctx.mode;
    tui = activeMode === null || activeMode === "tui";
    if (ctx?.sessionManager) {
      const meta = sessionMeta(ctx);
      currentSession = meta.session;
      currentCwd = meta.cwd;
    }
  }

  function report(state: string): void {
    if (!process.stdout.isTTY) return;
    let sequence = validSession(currentSession)
      ? `\x1b]777;tterm-agent;pi;${state};${currentSession};direct;${encodeCwd(currentCwd)}\x07`
      : `\x1b]777;tterm-agent;pi;${state}\x07`;
    // tmux passes it on only wrapped, and with allow-passthrough on.
    if (process.env.TMUX) sequence = `\x1bPtmux;\x1b${sequence}\x1b\\`;
    try {
      process.stdout.write(sequence);
    } catch {
      // The terminal is gone.
    }
  }

  // A session starts idle, so name the agent before the first prompt. Only the
  // interactive TUI is this terminal: RPC has a UI too, and print and JSON are
  // headless. A reload can find a run already in progress.
  pi.on("session_start", async (_event, ctx) => {
    if (ctx?.mode !== "tui") {
      if (ctx?.mode !== undefined) activeMode = ctx.mode;
      tui = false;
      return;
    }
    sync(ctx);
    if (running || !ctx.isIdle()) return;
    report("idle");
  });
  pi.on("agent_start", async (_event, ctx) => {
    sync(ctx);
    if (!tui) return;
    running = true;
    stopReason = null;
    report("processing");
  });
  // A run may continue after this (a retry, a queued message); it is over at
  // agent_settled.
  pi.on("agent_end", async (event, ctx) => {
    sync(ctx);
    const reply = event.messages?.findLast?.((message) => message?.role === "assistant");
    stopReason = reply?.stopReason ?? null;
  });
  pi.on("agent_settled", async (_event, ctx) => {
    sync(ctx);
    if (!tui) return;
    running = false;
    // An abort is the user's own doing; it finishes nothing.
    report(stopReason === "error" ? "error" : stopReason === "aborted" ? "idle" : "done");
  });
  // An extension asking the user (a confirmation, a choice).
  pi.on("ui_prompt_start", async (_event, ctx) => {
    sync(ctx);
    if (!tui) return;
    report("waiting");
  });
  pi.on("ui_prompt_end", async (_event, ctx) => {
    sync(ctx);
    if (!tui) return;
    report(running ? "processing" : "idle");
  });
  pi.on("session_shutdown", async (event, ctx) => {
    sync(ctx);
    if (tui && event.reason === "quit") report("ended");
  });
}
