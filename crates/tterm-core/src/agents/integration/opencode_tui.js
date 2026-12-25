// tTerm agent integration for OpenCode 2. tTerm installs this file from
// Settings > Notifications and removes it from there; edits are overwritten.
//
// Reports what OpenCode is doing to the terminal it runs in, as
// OSC 777 ; tterm-agent ; opencode ; <state> BEL, for tTerm to show on the
// tab and announce. When OpenCode is viewing a real session, the report also
// carries ; <session> ; direct ; <encoded-cwd> so tTerm can resume it
// after a restart. OpenCode 2 runs sessions in a background service shared by
// every terminal, so this is a TUI plugin: it runs in the TUI process, which
// owns the terminal and knows the session on screen.

import { writeSync } from "node:fs";

/** Control characters would split or corrupt the OSC sequence. */
const CONTROL_CHARS = /[\x00-\x1f\x7f-\x9f]/;

/** 1..=64 bytes, ASCII alphanumerics at both ends, `._-` inside, no `..`. */
function validSession(id) {
  return (
    typeof id === "string" &&
    id.length >= 1 &&
    id.length <= 64 &&
    !id.includes("..") &&
    /^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$/.test(id)
  );
}

/** Percent-encodes a working directory, or drops it when it is unusable. */
function encodeCwd(cwd) {
  if (typeof cwd !== "string" || cwd.length === 0 || CONTROL_CHARS.test(cwd)) return "";
  return encodeURIComponent(cwd);
}

/** Synchronous, so the report on exit is out before the process is gone. */
function report(state, session = null, cwd = "") {
  let sequence = validSession(session)
    ? `\x1b]777;tterm-agent;opencode;${state};${session};direct;${encodeCwd(cwd)}\x07`
    : `\x1b]777;tterm-agent;opencode;${state}\x07`;
  // tmux passes it on only wrapped, and with allow-passthrough on.
  if (process.env.TMUX) sequence = `\x1bPtmux;\x1b${sequence}\x1b\\`;
  try {
    writeSync(1, sequence);
  } catch {
    // The terminal is gone.
  }
}

export default {
  id: "tterm-agent",
  setup(ctx) {
    /** The root session on screen, or null. */
    let root = null;
    /** Whether the first refresh has run: it names the agent even on home. */
    let started = false;
    /** The state and session last reported, so a switch still reports. */
    let reportedState = null;
    let reportedSession = null;
    /** Whether the plugin has been disposed: stop pending refreshes. */
    let disposed = false;
    /** How the root session's last run ended: succeeded, failed or interrupted. */
    let outcome = null;

    function currentRoot() {
      const route = ctx.ui.router.current();
      // `--continue` starts on a placeholder session.
      if (route?.type !== "session" || !route.sessionID || route.sessionID === "dummy") {
        return null;
      }
      return ctx.data.session.root(route.sessionID) || route.sessionID;
    }

    /** The session's working directory, or the process directory when unknown. */
    function sessionCwd(id) {
      let cwd;
      try {
        const session = ctx.data?.session;
        const stored = session?.get?.(id)?.directory;
        const fromStore =
          typeof stored === "string" && stored.length > 0 ? stored : session?.directory?.(id);
        if (typeof fromStore === "string") cwd = fromStore;
      } catch {
        // A missing store or getter falls back to the process directory.
      }
      if (typeof cwd !== "string" || cwd.length === 0) {
        try {
          cwd = process.cwd();
        } catch {
          cwd = "";
        }
      }
      return typeof cwd === "string" && cwd.length > 0 && !CONTROL_CHARS.test(cwd) ? cwd : "";
    }

    /** The session and its subagents. */
    function family(id) {
      return [id, ...(ctx.data.session.family(id) ?? []).filter((member) => member !== id)];
    }

    function activity(id) {
      const members = family(id);
      const asking = members.some(
        (member) =>
          (ctx.data.session.permission.list(member)?.length ?? 0) > 0 ||
          (ctx.data.session.form.list(member)?.length ?? 0) > 0
      );
      if (asking) return "waiting";
      return members.some((member) => ctx.data.session.status(member) === "running")
        ? "processing"
        : "idle";
    }

    function send(state, session = null, cwd = "") {
      if (state === reportedState && session === reportedSession) return;
      reportedState = state;
      reportedSession = session;
      report(state, session, cwd);
    }

    function refresh() {
      if (disposed) return;
      const next = currentRoot();
      if (!started || next !== root) {
        started = true;
        root = next;
        outcome = null;
        // Opening or leaving a session finishes nothing. The first refresh on
        // the home screen or its placeholder session names the agent idle.
        const state = root ? activity(root) : "idle";
        send(state, root, root ? sessionCwd(root) : "");
        if (root) {
          // Pending requests are loaded on demand.
          Promise.all(
            family(root).flatMap((member) => [
              ctx.data.session.permission.sync(member),
              ctx.data.session.form.sync(member),
            ])
          )
            .catch(() => {})
            .then(refresh);
        }
        return;
      }
      if (!root) return;
      const state = activity(root);
      if (state === reportedState) return;
      reportedState = state;
      reportedSession = root;
      if (state !== "idle") {
        report(state, root, sessionCwd(root));
        return;
      }
      // An interruption is the user's own doing; it finishes nothing.
      report(
        outcome === "failed" ? "error" : outcome === "interrupted" ? "idle" : "done",
        root,
        sessionCwd(root)
      );
    }

    const stopListening = ctx.data.listen(({ details }) => {
      const type = details?.type ?? "";
      if (type.startsWith("session.execution.") && details.data?.sessionID === root) {
        outcome = type.slice("session.execution.".length);
      }
      if (/^(session\.execution\.|session\.retry\.|permission\.|form\.)/.test(type)) {
        // OpenCode updates its stores from the same event; read them after.
        setTimeout(refresh, 0);
      }
    });
    // The route has no change event a plugin can follow.
    const timer = setInterval(refresh, 500);
    timer.unref?.();
    // OpenCode disposes its plugins as it quits, but may also exit without.
    const ended = () => report("ended", root, root ? sessionCwd(root) : "");
    process.once("exit", ended);
    refresh();

    // A plugin reloaded while the TUI runs reports the state again at once.
    return () => {
      disposed = true;
      clearInterval(timer);
      stopListening();
      process.removeListener("exit", ended);
      ended();
    };
  },
};
