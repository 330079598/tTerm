//! One input path for every way the client puts bytes into a session.
//!
//! Keyboard typing, clipboard paste, the compose bar, the command library and
//! the SFTP drawer all end up here. A payload is encoded once, honoring the
//! program's bracketed paste mode, and written in bounded chunks so a large
//! script cannot overflow the queue that carries input to the PTY.
//!
//! Each session owns one [`InputPath`]. It notifies the input observer before
//! anything is written, and it asks the live broadcast interceptor first for
//! interactive input, so a broadcasted keystroke and a local `cd` take the
//! same route without either one losing its meaning.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

#[cfg(test)]
mod tests;

/// The most bytes one paced write carries.
///
/// The PTY writer takes a whole message at once, so a large paste is split
/// before it reaches that queue; 4 KiB matches the chunk the SSH query
/// handler already writes.
pub const INJECTION_CHUNK_BYTES: usize = 4096;

/// The markers a program in bracketed paste mode reads.
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// Bytes the user typed, pasted or injected, before they reach the session.
pub(crate) type InputObserver = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// Identifies one extra observer, so it can stop observing its session.
pub(crate) type ObserverId = u64;

/// Every observer one session notifies before it writes anything.
///
/// The first slot belongs to the one owner that replaces its observer, Agent
/// Resume; the rest are extra observers that register beside it and leave
/// again, such as the password prompt's typed-character counter.
#[derive(Default)]
struct Observers {
    primary: Option<InputObserver>,
    extra: Vec<(ObserverId, InputObserver)>,
    next_id: ObserverId,
}

/// Decides whether injected input still goes to the local session.
///
/// Live broadcast installs one so every target, including the source, is
/// written in lockstep; returning `true` means the interceptor delivered the
/// bytes and the session must not write them itself.
pub type InputInterceptor = Arc<dyn Fn(&[u8]) -> bool + Send + Sync>;

/// The writer one session's input path delivers encoded chunks to.
pub(crate) type InputWriter = Arc<dyn Fn(&[u8]) -> Result<(), String> + Send + Sync>;

/// Who may see the bytes the client injects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InjectionScope {
    /// Normal user-facing input, eligible for live broadcast interception.
    Interactive,
    /// Input for this one session only, such as the SFTP drawer's `cd`.
    LocalOnly,
}

/// What the client injects, before it is encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InjectionPayload<'a> {
    /// Bytes the client already encoded, such as Ctrl-C or keyboard input.
    RawBytes(&'a [u8]),
    /// Text inserted at the prompt without an Enter of its own.
    InsertText(&'a str),
    /// A composed command submitted with its Enter.
    ComposedCommand(&'a str),
    /// A `cd` line for the directory the SFTP drawer shows.
    CdDirectory(&'a str),
}

/// What a command composer hears from shell integration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposerPromptEvent {
    /// The shell waits for input again, with the status of the command that
    /// finished just before it.
    Prompt {
        /// The exit status the shell reported, when it reported one.
        exit_code: Option<i64>,
    },
    /// A command started, so the shell no longer waits for a line.
    CommandStarted,
}

/// Encodes `payload` the way keyboard and paste input is encoded.
pub fn encode_injection(payload: InjectionPayload<'_>, bracketed_paste: bool) -> Vec<u8> {
    match payload {
        InjectionPayload::RawBytes(bytes) => bytes.to_vec(),
        InjectionPayload::InsertText(text) => encode_insert_text(text, bracketed_paste),
        InjectionPayload::ComposedCommand(text) => {
            tterm_core::composer::input::composer_input(text, bracketed_paste).into_bytes()
        }
        InjectionPayload::CdDirectory(path) => {
            super::binding::terminal_cd_command(path).into_bytes()
        }
    }
}

/// Encodes text inserted without an Enter, as the command library inserts it.
///
/// Line breaks become CR, exactly as Enter types them and as the compose bar
/// encodes a command. A multiline insert is wrapped in bracketed paste when
/// the program asked for it, so its first line is read as text rather than
/// run, which is what the compose bar does with a multiline command.
fn encode_insert_text(text: &str, bracketed_paste: bool) -> Vec<u8> {
    let text = insert_text(text);
    if !bracketed_paste || !text.contains('\r') {
        return text.into_bytes();
    }
    let mut bytes = Vec::with_capacity(text.len() + PASTE_START.len() + PASTE_END.len());
    bytes.extend_from_slice(PASTE_START);
    bytes.extend_from_slice(text.as_bytes());
    bytes.extend_from_slice(PASTE_END);
    bytes
}

/// The text an insert carries: CR line breaks and no terminal controls.
fn insert_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\n', "\r");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        if ch == '\u{1b}' {
            // A paste marker in the text would end the paste early and let
            // the rest of the line run.
            if let Some(tail) = rest
                .strip_prefix("[200~")
                .or_else(|| rest.strip_prefix("[201~"))
            {
                rest = tail;
                continue;
            }
        }
        if !unsafe_control(ch) {
            out.push(ch);
        }
    }
    out
}

/// Whether `ch` can drive the terminal rather than be read as text.
fn unsafe_control(ch: char) -> bool {
    matches!(ch, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}') && ch != '\r' && ch != '\t'
}

/// Splits `bytes` into paced writes of at most `max_chunk_bytes`.
///
/// Concatenating the result returns `bytes` exactly. A split never lands in
/// the middle of a UTF-8 character, nor inside a bracketed paste marker when
/// the limit is at least as long as one, so a large script keeps both its
/// characters and its paste framing whole.
pub fn split_paced_chunks(bytes: &[u8], max_chunk_bytes: usize) -> Vec<&[u8]> {
    let limit = max_chunk_bytes.max(1);
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let mut end = (start + limit).min(bytes.len());
        if end < bytes.len() {
            end = floor_char_boundary(bytes, start, end);
            end = floor_marker_boundary(bytes, start, end);
            if end == start {
                end = next_char_boundary(bytes, start);
            }
        }
        chunks.push(&bytes[start..end]);
        start = end;
    }
    chunks
}

/// The last position at or before `end` that starts a UTF-8 character.
fn floor_char_boundary(bytes: &[u8], start: usize, end: usize) -> usize {
    let mut end = end;
    while end > start && (bytes[end] & 0xc0) == 0x80 {
        end -= 1;
    }
    end
}

/// The first position after `start` that starts a UTF-8 character.
fn next_char_boundary(bytes: &[u8], start: usize) -> usize {
    let mut end = start + 1;
    while end < bytes.len() && (bytes[end] & 0xc0) == 0x80 {
        end += 1;
    }
    end
}

/// The last position at or before `end` that does not split a paste marker.
fn floor_marker_boundary(bytes: &[u8], start: usize, end: usize) -> usize {
    for marker in [PASTE_START, PASTE_END] {
        for back in (1..marker.len()).rev() {
            if end < back || end - back < start {
                continue;
            }
            let candidate = end - back;
            if candidate > start && marker.starts_with(&bytes[candidate..end]) {
                return candidate;
            }
        }
    }
    end
}

/// One session's input, shared by typing and by every injection.
///
/// The observer sees every byte before it is written, the interceptor may
/// take over an interactive delivery, and the writer always receives bounded
/// chunks in order.
#[derive(Clone)]
pub(crate) struct InputPath {
    alive: Arc<AtomicBool>,
    input_open: Arc<AtomicBool>,
    observers: Arc<Mutex<Observers>>,
    interceptor: Arc<Mutex<Option<InputInterceptor>>>,
    write: InputWriter,
}

impl InputPath {
    /// Creates the path for one session generation over `write`.
    pub(crate) fn new(
        alive: Arc<AtomicBool>,
        input_open: Arc<AtomicBool>,
        write: InputWriter,
    ) -> Self {
        Self {
            alive,
            input_open,
            observers: Arc::new(Mutex::new(Observers::default())),
            interceptor: Arc::new(Mutex::new(None)),
            write,
        }
    }

    /// Calls `observer` for the bytes about to be written.
    ///
    /// This replaces the one observer that owns the slot, which is how Agent
    /// Resume installs its own; a caller that must keep another observer
    /// working registers with [`InputPath::add_observer`] instead.
    pub(crate) fn set_observer(&self, observer: InputObserver) {
        self.observers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .primary = Some(observer);
    }

    /// Adds an observer beside the one that already owns the slot.
    ///
    /// Returns the identifier [`InputPath::remove_observer`] stops it with.
    pub(crate) fn add_observer(&self, observer: InputObserver) -> ObserverId {
        let mut observers = self
            .observers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let id = observers.next_id;
        observers.next_id = observers.next_id.saturating_add(1);
        observers.extra.push((id, observer));
        id
    }

    /// Stops one added observer. The slot owner is left in place.
    pub(crate) fn remove_observer(&self, id: ObserverId) {
        self.observers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extra
            .retain(|(observer_id, _)| *observer_id != id);
    }

    /// Installs the interceptor that may take over interactive input.
    pub(crate) fn set_interceptor(&self, interceptor: InputInterceptor) {
        *self
            .interceptor
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(interceptor);
    }

    /// Removes the interceptor, so this session writes its own input again.
    pub(crate) fn clear_interceptor(&self) {
        *self
            .interceptor
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Notifies the observer, then delivers the bytes this session still owns.
    ///
    /// A dead generation reports the same error whether the bytes came from
    /// the keyboard or from an injection, and the observer still runs first so
    /// AgentResume stops before the bytes could reach a prompt.
    pub(crate) fn deliver(&self, bytes: &[u8], scope: InjectionScope) -> Result<(), String> {
        self.notify(bytes);
        if !self.is_live() {
            return Err("The session is no longer running".to_string());
        }
        if scope == InjectionScope::Interactive && self.intercepted(bytes) {
            return Ok(());
        }
        for chunk in split_paced_chunks(bytes, INJECTION_CHUNK_BYTES) {
            (self.write)(chunk)?;
        }
        Ok(())
    }

    fn is_live(&self) -> bool {
        self.alive.load(Ordering::Acquire) && self.input_open.load(Ordering::Acquire)
    }

    /// Calls every observer outside the lock, so an observer may deliver again.
    fn notify(&self, bytes: &[u8]) {
        let (primary, extra) = {
            let observers = self
                .observers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (observers.primary.clone(), observers.extra.clone())
        };
        if let Some(observer) = primary {
            observer(bytes);
        }
        for (_, observer) in extra {
            observer(bytes);
        }
    }

    fn intercepted(&self, bytes: &[u8]) -> bool {
        let interceptor = self
            .interceptor
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        interceptor.is_some_and(|interceptor| interceptor(bytes))
    }
}
