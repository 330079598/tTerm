# Synthetic replay recordings

All bytes were constructed for this test. No application, PTY, real session log,
connection, credential or user data is used. `session.bin` is the permitted
synthetic replacement for a timed tTerm recording. It follows the replay IPC
format in `crates/tterm-terminal/tests/support/recording.rs` and
`crates/tterm-core/src/session_log/library.rs`, rather than the on-disk JSONL
envelope:

- Output: kind `0`, little-endian `u64` elapsed microseconds, `u32` byte count, bytes.
- Resize: kind `1`, little-endian `u64` elapsed microseconds, `u16` columns, `u16` rows.
- First frame is the initial size. All fixtures use scrollback 12. No input frames.

From the repository root:

```sh
cargo test -p tterm-terminal --test replay -- --nocapture
```

The fixtures were generated from the earlier Tauri version of tTerm, with
xterm.js as the reference terminal. The generator no longer exists in this
tree; to check or regenerate the fixtures, run it from commit `e8151d61`:

```sh
node scripts/terminal-reference/generate.mjs --check
```

Without `--check` it regenerates `.bin`, `.ansi` and `.screen` from
`scripts/terminal-reference/fixtures.mjs`. It requires the installed xterm 6.0.0,
SerializeAddon 0.14.0 and Unicode11Addon 0.9.0; versions are checked. It constructs
Terminal in Node, never calls `open()` and starts no application or DOM. Unicode
11 matched that tree's `openTerminal.ts`. No dependency is installed or changed.
The checked-in fixtures are authoritative; this tree only tests against them.

`.ansi` is SerializeAddon's final serialization (`scrollback: 0`). `.screen`
is the authoritative semantic sidecar: the serializer does not retain OSC 8
destinations. xterm 6's internal extended attributes and OSC link service are
read only to export underline style/color and link metadata absent from the
public buffer API. Package checks protect those version-specific accesses.
The generator never updates `.diff`.

Each `.screen` has grid, zero-based cursor, active screen, then one TSV record per
visible cell: row, column, UTF-8 hex text, width, foreground, background, six
flags (bold/dim/italic/inverse/hidden/strikeout), underline style (0–5), underline
color, UTF-8 hex OSC id and URI. `-` means empty. Empty cells normalize to space;
wide spacers have empty text and width 0. Named ANSI and indexed colors normalize
to `index:N`; RGB stays exact; default stays semantic, independent of themes.
Inactive underline colors normalize to default. Parser replies are concatenated
in order as a final hex record; they are never fed back as screen output.

`.diff` contains every differing record as adjacent `xterm` and `tterm` lines.
Empty files mean equality. These are exact reviewed differences, not counts or
wildcards: any change fails the test, including a fix that makes a known
difference disappear. All production behavior stays untouched. Diagnostic export
uses `TTERM_REPLAY_EXPORT` (prefer an absolute path under the repository's
`target/`); it never updates checked-in expectations.

| Fixture | Coverage | Different records | Classification |
| --- | --- | --- | --- |
| session | Timestamped progress redraw, resize, fragmented UTF-8 and CSI | 0 | Equal |
| unicode | CJK/fullwidth, accents, Jamo, emoji/VS16/ZWJ/skin/flag, U+1FAE0 | 4 | Unicode version (U+1FAE0 width and resulting cursor/cells) |
| alternate-restored | Main screen and cursor restored after alternate screen | 0 | Equal |
| alternate-active | Alternate screen still active at the end | 0 | Equal |
| scroll-region | Bounded history overflow and partial scrolling region | 0 | Equal |
| margin-motion | CUU/CUD from inside a region without origin mode | 5 | Implementation defect: movement crosses margins |
| attributes | Six flags, ANSI/index/RGB, five underlines, underline RGB, OSC 8 | 0 | Equal |
| charset-replies | UK/DEC mapping, DA1/DA2/DSR/CPR | 2 | UK mapping defect; DA identity values are acceptable behavior differences |
| reflow | Soft wrap past 40 columns, CRLF newlines, 24→50 resize reflow, CJK wrap at the right margin | 0 | Equal |
| hyperlinks | OSC 8 across wraps, ST/BEL, explicit ids and an id-less probe cleared before the snapshot, adjacent switch/clear, links preserved across a 24↔50 resize | 0 | Equal |

Each fixture's `.diff` lists its differences record by record. Grid equality
does not test font shaping, emoji composition or pixels, so Jamo, which is
known to paint incorrectly, can still compare equal here. The model test also
replays every byte separately to catch parser state loss.
