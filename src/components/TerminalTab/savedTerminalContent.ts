import { SerializeAddon } from "@xterm/addon-serialize"
import type { IDisposable, Terminal } from "@xterm/xterm"
import { invoke } from "@tauri-apps/api/core"
import { listen, type UnlistenFn } from "@tauri-apps/api/event"
import type { TFunction } from "i18next"

import {
  formatSavedAt,
  restoredContentText,
  serializeTerminal,
} from "@/components/TerminalTab/terminalSnapshot"

/**
 * Keeps what each terminal tab shows on disk, when "Restore terminal
 * content" is on, so that the next launch shows it again above the tab's new
 * session. Terminals that changed are saved every few seconds, and all of
 * them once more when the app quits; the backend waits for that save.
 */

/** How often the terminals that changed are saved. */
export const SAVE_INTERVAL_MS = 10_000
const WILL_QUIT_EVENT = "app-will-quit"

/** A tab's content as the last launch saved it. */
export interface SavedTerminalContent {
  tabId: string
  content: string
  /** Milliseconds since the Unix epoch. */
  savedAt: number
}

interface TrackedTerminal {
  term: Terminal
  serializer: SerializeAddon
  /** Whether it changed since it was last saved. */
  dirty: boolean
}

const tracked = new Map<string, TrackedTerminal>()
const restored = new Map<string, SavedTerminalContent>()
let enabled = false
let suspended = false
let saveTimer: ReturnType<typeof setInterval> | null = null
let stopQuitListener: UnlistenFn | null = null
/** Bumped on each change of `enabled`, so a listener that comes late knows it is stale. */
let generation = 0
let pendingSave: Promise<void> = Promise.resolve()

/** Whether "Restore terminal content" is on. */
export function isTerminalContentRestoreEnabled(): boolean {
  return enabled
}

/** Saves the terminals that changed since they were last saved. */
export function saveTerminalContent(): Promise<void> {
  // Saves run one after another, so an older one never lands last.
  pendingSave = pendingSave.then(saveChanged).catch((error) => {
    console.error("Failed to save terminal content:", error)
  })
  return pendingSave
}

async function saveChanged(): Promise<void> {
  if (!enabled || suspended) return
  const snapshots: { tabId: string; content: string }[] = []
  for (const [tabId, entry] of tracked) {
    if (!entry.dirty) continue
    entry.dirty = false
    snapshots.push({ tabId, content: serializeTerminal(entry.term, entry.serializer) })
  }
  if (snapshots.length === 0) return
  try {
    await invoke("save_scrollback_snapshots", { snapshots })
  } catch (error) {
    console.error("Failed to save terminal content:", error)
    // The next save tries them again.
    for (const { tabId } of snapshots) {
      const entry = tracked.get(tabId)
      if (entry) entry.dirty = true
    }
  }
}

function answerQuit() {
  void saveTerminalContent().finally(() => {
    invoke("ready_to_quit").catch((error) => {
      console.error("Failed to tell the app it may quit:", error)
    })
  })
}

/**
 * Turns the saving on or off. Turning it off deletes what was saved, and so
 * does a launch with it off, since files of an earlier launch may remain.
 */
export function setTerminalContentRestore(next: boolean): void {
  if (!next) {
    if (enabled) {
      enabled = false
      generation += 1
      setSaveBeforeQuit(false)
      stopSaving()
      restored.clear()
    }
    void clearSavedContent()
    return
  }
  if (enabled) return
  enabled = true
  generation += 1
  setSaveBeforeQuit(true)
  // What the terminals show from before it was turned on is saved too.
  for (const entry of tracked.values()) entry.dirty = true
  saveTimer = setInterval(() => void saveTerminalContent(), SAVE_INTERVAL_MS)
  const current = generation
  listen(WILL_QUIT_EVENT, answerQuit)
    .then((unlisten) => {
      if (current === generation) stopQuitListener = unlisten
      else unlisten()
    })
    .catch((error) => {
      console.error("Failed to listen for the app quitting:", error)
    })
}

function setSaveBeforeQuit(value: boolean) {
  invoke("set_save_before_quit", { enabled: value }).catch((error) => {
    console.error("Failed to set up saving terminal content on quit:", error)
  })
}

function stopSaving() {
  if (saveTimer !== null) clearInterval(saveTimer)
  saveTimer = null
  stopQuitListener?.()
  stopQuitListener = null
}

function clearSavedContent(): Promise<void> {
  return invoke<void>("clear_scrollback_snapshots").catch((error) => {
    console.error("Failed to delete saved terminal content:", error)
  })
}

/**
 * Stops saving until the next launch. An imported session reuses the ids of
 * the tabs open now, and must not get their content.
 */
export function suspendTerminalContentSaving(): void {
  suspended = true
  restored.clear()
  if (saveTimer !== null) clearInterval(saveTimer)
  saveTimer = null
  // A quit no longer has anything to wait for.
  setSaveBeforeQuit(false)
}

/** Reads what the last launch saved of `tabIds`, for their terminals to show. */
export async function loadSavedTerminalContent(tabIds: string[]): Promise<void> {
  try {
    const saved = await invoke<SavedTerminalContent[]>("load_scrollback_snapshots", { tabIds })
    for (const content of saved) restored.set(content.tabId, content)
  } catch (error) {
    console.error("Failed to load saved terminal content:", error)
  }
}

/**
 * What the terminal of `tabId` shows now, as {@link serializeTerminal} keeps
 * it, whether or not the setting is on; null when it shows nothing.
 */
export function captureTerminalContent(tabId: string): string | null {
  const entry = tracked.get(tabId)
  if (!entry) return null
  const content = serializeTerminal(entry.term, entry.serializer)
  return content.trim() ? content : null
}

/**
 * Has the terminal of `tabId`, not yet made, show `saved` when it opens, as
 * a restored launch does. A collapsed tab opened again is given its content
 * this way.
 */
export function showContentWhenOpened(tabId: string, saved: Omit<SavedTerminalContent, "tabId">) {
  restored.set(tabId, { ...saved, tabId })
}

/** A terminal tracked for the next save, which can show the tab's saved content. */
export interface TrackedTerminalContent extends IDisposable {
  /**
   * Shows the tab's saved content, once per launch. Call it once the
   * terminal has settled on its size, so the content is laid out at the
   * terminal's width, and before the session writes anything.
   */
  showSaved(t: TFunction): void
}

/** Keeps track of a tab's new terminal for the next save. */
export function trackTerminalContent(tabId: string, term: Terminal): TrackedTerminalContent {
  // Disposed with the terminal.
  const serializer = new SerializeAddon()
  term.loadAddon(serializer)
  const entry: TrackedTerminal = { term, serializer, dirty: false }
  const markDirty = () => {
    entry.dirty = true
  }
  const writes = term.onWriteParsed(() => {
    // Full-screen redraws leave the saved main buffer alone. Avoid repeatedly
    // serializing thousands of unchanged lines while a program like top runs.
    if (term.buffer.active.type === "normal") markDirty()
  })
  // A write can change the main screen and enter the alternate one in the same
  // chunk. Resizing can also reflow the main buffer while it is out of sight.
  const switches = term.buffer.onBufferChange(markDirty)
  const resizes = term.onResize(markDirty)
  tracked.set(tabId, entry)
  return {
    showSaved(t) {
      const saved = restored.get(tabId)
      if (!saved) return
      restored.delete(tabId)
      const banner = t("sessionHeader.contentRestored", {
        time: formatSavedAt(saved.savedAt),
        defaultValue: "Restored · saved {{time}}",
      })
      term.write(restoredContentText(saved.content, banner))
    },
    dispose() {
      writes.dispose()
      switches.dispose()
      resizes.dispose()
      if (tracked.get(tabId) === entry) tracked.delete(tabId)
    },
  }
}
