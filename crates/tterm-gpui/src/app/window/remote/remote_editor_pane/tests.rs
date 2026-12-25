//! The format rules the remote editor saves by, and the unsaved marker the
//! normalized text produces.

use super::format::{DocumentFormat, LineEnding, UniformLineEnding};
use crate::sftp_drawer::edit_state::{LoadedRemoteFile, RemoteFileEditState, SavedFileVersion};

/// Reads `raw` as the editor does and returns the format with the text the
/// tab would show.
fn open(raw: &str) -> (DocumentFormat, String) {
    DocumentFormat::decode(raw)
}

/// The editor state a load of `raw` leaves, the way the pane builds it: the
/// file's text is normalized before it reaches the state.
fn loaded_state(raw: &str) -> (DocumentFormat, RemoteFileEditState) {
    let (format, normalized) = open(raw);
    let mut state =
        RemoteFileEditState::loading("/srv/file.txt".to_owned(), "file.txt".to_owned(), false);
    state.apply_loaded_file(LoadedRemoteFile {
        path: "/srv/file.txt".to_owned(),
        file_name: "file.txt".to_owned(),
        content: normalized,
        modified_at: Some(1),
        size: raw.len() as u64,
    });
    (format, state)
}

#[test]
fn an_lf_file_round_trips_untouched_and_edited() {
    let raw = "one\ntwo\n";
    let (format, normalized) = open(raw);
    assert_eq!(format.line_ending, LineEnding::Lf);
    assert!(!format.has_bom);
    assert_eq!(normalized, raw);
    assert_eq!(format.encode(&normalized), raw);
    assert_eq!(
        format.encode("one\nchanged\nthree\n"),
        "one\nchanged\nthree\n"
    );
}

#[test]
fn a_crlf_file_keeps_its_carriage_returns_across_a_save() {
    let raw = "one\r\ntwo\r\n";
    let (format, normalized) = open(raw);
    assert_eq!(format.line_ending, LineEnding::Crlf);
    assert_eq!(normalized, "one\ntwo\n");
    assert_eq!(format.encode(&normalized), raw);
    // A line the user adds takes the file's ending rather than the editor's.
    assert_eq!(
        format.encode("one\ntwo\nthree\n"),
        "one\r\ntwo\r\nthree\r\n"
    );
}

#[test]
fn a_cr_file_keeps_its_lone_carriage_returns_across_a_save() {
    let raw = "one\rtwo\r";
    let (format, normalized) = open(raw);
    assert_eq!(format.line_ending, LineEnding::Cr);
    assert_eq!(normalized, "one\ntwo\n");
    assert_eq!(format.encode(&normalized), raw);
    assert_eq!(format.encode("one\ntwo\nthree\n"), "one\rtwo\rthree\r");
}

#[test]
fn a_file_without_a_line_break_stays_lf() {
    let (format, normalized) = open("one line");
    assert_eq!(format.line_ending, LineEnding::Lf);
    assert_eq!(normalized, "one line");
    let (format, normalized) = open("");
    assert_eq!(format.line_ending, LineEnding::Lf);
    assert_eq!(normalized, "");
    assert_eq!(format.encode(&normalized), "");
}

#[test]
fn a_bom_is_hidden_from_the_editor_and_put_back_on_save() {
    for (raw, written) in [
        ("\u{feff}one\ntwo\n", "\u{feff}one\nchanged\n"),
        ("\u{feff}one\r\ntwo\r\n", "\u{feff}one\r\nchanged\r\n"),
        ("\u{feff}one\rtwo\r", "\u{feff}one\rchanged\r"),
    ] {
        let (format, normalized) = open(raw);
        assert!(format.has_bom, "{raw:?} starts with a byte-order mark");
        assert!(
            !normalized.starts_with('\u{feff}'),
            "the editor never shows the mark"
        );
        assert_eq!(format.encode(&normalized), raw);
        let edited = format.encode("one\nchanged\n");
        assert_eq!(edited, written, "an edit keeps the mark and the ending");
        assert!(edited.starts_with('\u{feff}'));
    }
}

#[test]
fn an_empty_file_with_a_bom_keeps_it() {
    let (format, normalized) = open("\u{feff}");
    assert!(format.has_bom);
    assert_eq!(normalized, "");
    assert_eq!(format.line_ending, LineEnding::Lf);
    assert_eq!(format.encode(&normalized), "\u{feff}");
    assert_eq!(format.encode("new\n"), "\u{feff}new\n");
}

#[test]
fn mixed_line_endings_round_trip_byte_for_byte_when_untouched() {
    let raw = "a\r\nb\nc\r\n";
    let (format, normalized) = open(raw);
    assert_eq!(
        format.line_ending,
        LineEnding::Mixed {
            fallback: UniformLineEnding::Crlf,
        }
    );
    assert_eq!(normalized, "a\nb\nc\n");
    assert_eq!(format.encode(&normalized), raw);
}

#[test]
fn an_edited_mixed_file_is_written_with_one_ending() {
    let raw = "a\r\nb\nc\r\n";
    let (format, _) = open(raw);
    assert_eq!(
        format.encode("a\nb\nc\nd\n"),
        "a\r\nb\r\nc\r\nd\r\n",
        "the fallback is the ending the file used most"
    );
}

#[test]
fn a_mixed_file_with_a_bom_keeps_it_and_falls_back_to_lf_on_a_tie() {
    let raw = "\u{feff}a\r\nb\rc\n";
    let (format, normalized) = open(raw);
    assert!(format.has_bom);
    assert_eq!(
        format.line_ending,
        LineEnding::Mixed {
            fallback: UniformLineEnding::Lf,
        },
        "a tie goes to the editor's own ending"
    );
    assert_eq!(normalized, "a\nb\nc\n");
    assert_eq!(format.encode(&normalized), raw);
    assert_eq!(format.encode("a\nb\nc\nd\n"), "\u{feff}a\nb\nc\nd\n");
}

#[test]
fn a_saved_mixed_file_is_now_the_file_on_the_server() {
    let raw = "a\r\nb\nc\r\n";
    let (mut format, _) = open(raw);
    let sent_normalized = "a\nb\nc\nd\n".to_owned();
    let sent_raw = format.encode(&sent_normalized);
    assert_eq!(sent_raw, "a\r\nb\r\nc\r\nd\r\n");
    format.mark_saved(&sent_normalized, &sent_raw);
    assert_eq!(format.line_ending, LineEnding::Crlf);
    assert_eq!(format.encode(&sent_normalized), sent_raw);
    assert_eq!(format.encode("a\nb\n"), "a\r\nb\r\n");
}

#[test]
fn a_crlf_file_with_a_bom_loads_clean_and_turns_dirty_only_on_an_edit() {
    let (format, mut state) = loaded_state("\u{feff}one\r\ntwo\r\n");
    assert!(!state.is_dirty(), "the normalized text matches the file");
    assert_eq!(state.content, "one\ntwo\n");
    state.set_content("one\ntwo\nthree\n".to_owned());
    assert!(state.is_dirty());
    assert_eq!(
        format.encode(&state.content),
        "\u{feff}one\r\ntwo\r\nthree\r\n"
    );
    state.set_content("one\ntwo\n".to_owned());
    assert!(!state.is_dirty(), "reverting to the loaded text is clean");
}

#[test]
fn a_mixed_file_loads_clean_and_saves_its_own_bytes_until_it_is_edited() {
    let raw = "\u{feff}a\r\nb\nc\r";
    let (format, mut state) = loaded_state(raw);
    assert!(!state.is_dirty());
    assert_eq!(format.encode(&state.content), raw);
    state.set_content("a\nb\nc\nd\n".to_owned());
    assert!(state.is_dirty());
    assert_eq!(format.encode(&state.content), "\u{feff}a\nb\nc\nd\n");
    state.set_content("a\nb\nc\n".to_owned());
    assert!(!state.is_dirty());
    assert_eq!(format.encode(&state.content), raw);
}

// GPUI regressions over the real remote editor view.
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::input::Undo;
use gpui_kit::component::searchable_list::SearchableListDelegate as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, MouseButton,
    TestAppContext, VisualTestContext, Window,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::language::Language;
use tterm_core::workspace::editor_language::LANGUAGES;
use tterm_ui::components::spinner::WorkingStyle;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::palette::DARK;

use super::language::{EditorLanguage, LanguageMode, language_options};
use super::{
    REMOTE_EDITOR_LANGUAGE_ID, REMOTE_EDITOR_RELOAD_ID, RemoteEditorMetadataUpdate,
    RemoteFileEditorInit, RemoteFileEditorView,
};
use crate::locale::Locale;
use crate::sftp_drawer::controller::edit::{
    RemoteFileEditorLoad, RemoteFileEditorOperations, RemoteFileEditorSave,
};
use crate::sftp_drawer::operations::extra::{
    SftpOpenFileForEditRequest, SftpSaveEditedFileRequest,
};

fn memory_operations(
    runtime: tokio::runtime::Handle,
    content: Arc<Mutex<String>>,
) -> RemoteFileEditorOperations {
    let load: RemoteFileEditorLoad = Arc::new(move |request: SftpOpenFileForEditRequest| {
        let content = content
            .lock()
            .expect("the in-memory remote file is available")
            .clone();
        let size = content.len() as u64;
        Box::pin(async move {
            let file_name = request
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned();
            Ok(LoadedRemoteFile {
                path: request.path,
                file_name,
                content,
                modified_at: Some(1),
                size,
            })
        })
    });
    let save: RemoteFileEditorSave = Arc::new(|request: SftpSaveEditedFileRequest| {
        let size = request.content.len() as u64;
        Box::pin(async move {
            Ok(SavedFileVersion {
                modified_at: Some(2),
                size,
            })
        })
    });
    RemoteFileEditorOperations {
        load,
        save,
        runtime,
    }
}

struct Harness<'a> {
    _runtime: tokio::runtime::Runtime,
    _root: Entity<gpui_kit::base::Root>,
    content: Arc<Mutex<String>>,
    view: Entity<RemoteFileEditorView>,
    visual: &'a mut VisualTestContext,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

fn harness<'a>(cx: &'a mut TestAppContext, path: &str, content: &str) -> Harness<'a> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio test runtime");
    let handle = runtime.handle().clone();
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_ui::sync_toolkit_theme(DARK, cx);
    });
    let content = Arc::new(Mutex::new(content.to_owned()));
    let mut built = None;
    let (root, visual) = cx.add_window_view(|window, cx| {
        let locale = cx.new(|_| Locale::new(Language::En));
        let init = RemoteFileEditorInit {
            source_tab_id: "source".to_owned(),
            connection: PtyConnectionOptions::default(),
            path: path.to_owned(),
            file_name: path.rsplit('/').next().unwrap_or(path).to_owned(),
            as_root: false,
            connection_label: None,
            working_style: WorkingStyle::Ring,
            save_shortcut: None,
            locale,
            theme: DARK,
            window_blur: false,
            operations: memory_operations(handle.clone(), content.clone()),
            close: Rc::new(|_: &mut Window, _: &mut App| {}),
            metadata: Rc::new(|_: RemoteEditorMetadataUpdate, _: &mut App| {}),
            toast: Rc::new(|_: ToastVariant, _: String, _: Option<String>, _: &mut App| {}),
        };
        let view = cx.new(|cx| RemoteFileEditorView::new(init, window, cx));
        built = Some(view.clone());
        gpui_kit::base::Root::new(view, window, cx)
    });
    let view = built.expect("the editor view is built with the window");
    let mut harness = Harness {
        _runtime: runtime,
        _root: root,
        content,
        view,
        visual,
    };
    harness.wait_loaded();
    harness
}

impl Harness<'_> {
    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut RemoteFileEditorView, &mut Window, &mut Context<RemoteFileEditorView>) -> R,
    ) -> R {
        let view = self.view.clone();
        self.visual
            .update(|window, cx| view.update(cx, |view, cx| f(view, window, cx)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&RemoteFileEditorView, &App) -> R) -> R {
        let view = self.view.clone();
        self.visual.update(|_, cx| f(view.read(cx), cx))
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn settle(&mut self) {
        self.visual.run_until_parked();
        self.render();
        self.visual.run_until_parked();
        self.render();
    }

    fn wait_loaded(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if self.read(|view, _| !view.is_loading()) {
                self.render();
                return;
            }
            assert!(Instant::now() < deadline, "the remote editor should load");
            self.visual.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn bounds(&mut self, selector: &'static str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn click(&mut self, selector: &'static str) -> bool {
        let Some(center) = self.bounds(selector).map(|bounds| bounds.center()) else {
            return false;
        };
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.settle();
        true
    }

    fn type_text(&mut self, text: &str) {
        self.render();
        self.visual.simulate_input(text);
        self.settle();
    }

    fn press(&mut self, chord: &str) {
        self.render();
        self.visual.simulate_keystrokes(chord);
        self.settle();
    }

    fn undo(&mut self) {
        self.visual
            .update(|window, cx| window.dispatch_action(Box::new(Undo), cx));
        self.settle();
    }

    fn editor_focused(&mut self) -> bool {
        let view = self.view.clone();
        self.visual.update(|window, cx| {
            let editor = view.read(cx).editor().clone();
            editor.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    fn editor_value(&mut self) -> String {
        self.read(|view, cx| view.editor().read(cx).value().to_string())
    }

    fn language_name(&mut self) -> String {
        self.read(|view, cx| view.editor().read(cx).language_name().to_string())
    }

    fn mode(&mut self) -> LanguageMode {
        self.read(|view, _| view.language().mode().clone())
    }

    fn detected(&mut self) -> &'static str {
        self.read(|view, _| view.language().detected())
    }

    fn selection(&mut self) -> std::ops::Range<usize> {
        self.read(|view, cx| view.editor().read(cx).selected_range())
    }

    fn set_selection(&mut self, range: std::ops::Range<usize>) {
        self.update(|view, _, cx| {
            let editor = view.editor().clone();
            editor.update(cx, |editor, cx| editor.set_selected_range(range, cx));
        });
    }

    fn dirty(&mut self) -> bool {
        self.read(|view, _| view.is_dirty())
    }

    fn replace_remote_content(&self, content: &str) {
        *self
            .content
            .lock()
            .expect("the in-memory remote file is available") = content.to_owned();
    }

    fn reload(&mut self) {
        assert!(
            self.click(REMOTE_EDITOR_RELOAD_ID),
            "the reload button is shown"
        );
        self.wait_loaded();
    }

    fn focused(&mut self, handle: &FocusHandle) -> bool {
        let handle = handle.clone();
        self.visual.update(|window, _| handle.is_focused(window))
    }
}

#[gpui_kit::test]
fn the_language_menu_detects_switch_and_preserve_editor_state(cx: &mut TestAppContext) {
    let content = "#!/usr/bin/env python3\nprint('hi')\n";
    let mut harness = harness(cx, "/srv/tool", content);
    assert_eq!(harness.language_name(), "python", "the shebang is detected");
    assert_eq!(harness.detected(), "python");
    assert_eq!(harness.mode(), LanguageMode::Auto);
    let language = harness
        .bounds("remote-editor-language")
        .expect("the language menu is shown");
    let reload = harness
        .bounds("remote-editor-reload")
        .expect("the reload button is shown");
    let save = harness
        .bounds("remote-editor-save")
        .expect("the save button is shown");
    assert_eq!(
        language.size.height, reload.size.height,
        "the language menu matches the reload button height"
    );
    assert_eq!(
        language.size.height, save.size.height,
        "the language menu matches the save button height"
    );

    harness.update(|view, window, cx| view.activate(window, cx));
    harness.render();
    assert!(harness.editor_focused());

    harness.set_selection(content.len()..content.len());
    harness.type_text("x");
    let edited = harness.editor_value();
    assert_ne!(edited, content);
    assert!(harness.dirty(), "typing marks the file unsaved");
    harness.set_selection(1..4);
    let selection = harness.selection();
    assert_eq!(selection, 1..4);

    // Open with a click, search, and choose Plain Text with a click on the row.
    assert!(harness.click(REMOTE_EDITOR_LANGUAGE_ID), "the menu opens");
    harness.type_text("plain");
    assert!(
        harness
            .bounds("remote-editor-language-option-text")
            .is_some(),
        "the search leaves the Plain Text row visible"
    );
    assert!(harness.click("remote-editor-language-option-text"));
    assert_eq!(harness.mode(), LanguageMode::Fixed("text"));
    assert_eq!(harness.language_name(), "text");
    assert_eq!(harness.editor_value(), edited, "the text stays as it was");
    assert_eq!(harness.selection(), selection, "the selection stays");
    assert!(harness.dirty(), "the unsaved marker stays");
    assert!(
        harness.editor_focused(),
        "the editor gets the keyboard back"
    );

    // Escape closes the menu without choosing and returns to the editor.
    assert!(harness.click(REMOTE_EDITOR_LANGUAGE_ID));
    harness.press("escape");
    assert_eq!(harness.mode(), LanguageMode::Fixed("text"));
    assert_eq!(harness.language_name(), "text");
    assert!(harness.editor_focused());
    assert!(
        harness
            .bounds("remote-editor-language-option-text")
            .is_none(),
        "the dismissed menu is gone"
    );

    // Search for Auto with the keyboard and confirm it; it rechecks the text.
    assert!(harness.click(REMOTE_EDITOR_LANGUAGE_ID));
    harness.type_text("auto");
    harness.press("enter");
    assert_eq!(harness.mode(), LanguageMode::Auto);
    assert_eq!(
        harness.language_name(),
        "python",
        "Auto rechecks the shebang"
    );
    assert_eq!(harness.editor_value(), edited);
    assert_eq!(harness.selection(), selection);
    assert!(harness.dirty());
    assert!(harness.editor_focused());

    // The undo history survived every switch: undo returns to the loaded text.
    harness.undo();
    assert_eq!(harness.editor_value(), content);
    assert!(!harness.dirty(), "undoing back to the loaded text is clean");
    assert_eq!(harness.language_name(), "python");
    assert!(harness.editor_focused());
}

#[gpui_kit::test]
fn the_language_menu_chooses_a_specific_language_and_keeps_editor_state(cx: &mut TestAppContext) {
    let content = "#!/usr/bin/env python3\nprint('hi')\n";
    let mut harness = harness(cx, "/srv/tool", content);
    harness.update(|view, window, cx| view.activate(window, cx));
    harness.render();
    harness.type_text("x");
    let edited = harness.editor_value();
    harness.set_selection(1..4);
    let selection = harness.selection();

    assert!(harness.click(REMOTE_EDITOR_LANGUAGE_ID));
    harness.type_text("sql");
    assert!(
        harness
            .bounds("remote-editor-language-option-sql")
            .is_some()
    );
    assert!(harness.click("remote-editor-language-option-sql"));

    assert_eq!(harness.mode(), LanguageMode::Fixed("sql"));
    assert_eq!(harness.language_name(), "sql");
    assert_eq!(
        harness.read(|view, cx| { view.language_select().read(cx).selected_value().cloned() }),
        Some(LanguageMode::Fixed("sql"))
    );
    assert_eq!(harness.editor_value(), edited);
    assert_eq!(harness.selection(), selection);
    assert!(harness.dirty());
    assert!(harness.editor_focused());
}

#[gpui_kit::test]
fn dismissing_the_language_menu_never_steals_focus_from_a_new_target(cx: &mut TestAppContext) {
    let content = "#!/usr/bin/env python3\nprint('hi')\n";
    let mut harness = harness(cx, "/srv/tool", content);
    harness.update(|view, window, cx| view.activate(window, cx));
    harness.render();
    let view = harness.view.clone();
    let decoy = harness.read(|view, _| view.focus.clone());

    // Dismissing schedules the return to the editor, but a tab switch between
    // the cancel and that deferred focus wins.
    assert!(harness.click(REMOTE_EDITOR_LANGUAGE_ID));
    harness.visual.update(|window, cx| {
        let escape = gpui_kit::Keystroke::parse("escape").expect("escape parses");
        window.dispatch_keystroke(escape, cx);
        let view = view.clone();
        let decoy = decoy.clone();
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| view.deactivate(cx));
            decoy.focus(window, cx);
        });
    });
    harness.settle();
    assert!(!harness.editor_focused());
    assert!(harness.focused(&decoy), "the new tab keeps the keyboard");

    // Still active, but focus moved to another control before the deferred
    // editor focus runs.
    harness.update(|view, window, cx| view.activate(window, cx));
    harness.render();
    assert!(harness.editor_focused());
    assert!(harness.click(REMOTE_EDITOR_LANGUAGE_ID));
    harness.visual.update(|window, cx| {
        let escape = gpui_kit::Keystroke::parse("escape").expect("escape parses");
        window.dispatch_keystroke(escape, cx);
        let decoy = decoy.clone();
        window.defer(cx, move |window, cx| {
            decoy.focus(window, cx);
        });
    });
    harness.settle();
    assert!(!harness.editor_focused());
    assert!(
        harness.focused(&decoy),
        "the clicked control keeps the keyboard"
    );
}

#[test]
fn the_language_menu_offers_auto_plain_text_and_every_language() {
    let locale = Locale::new(Language::En);
    let options = language_options(&locale, "python");
    assert_eq!(LANGUAGES.len(), 41);
    assert_eq!(options.items_count(0), LANGUAGES.len() + 2);
}

#[gpui_kit::test]
fn reloading_rechecks_auto_detection_and_keeps_a_manual_choice(cx: &mut TestAppContext) {
    let mut harness = harness(cx, "/srv/tool", "#!/usr/bin/env python3\nprint('hi')\n");
    harness.update(|view, window, cx| view.activate(window, cx));
    harness.render();
    assert_eq!(harness.language_name(), "python");

    harness.replace_remote_content("#!/bin/bash\necho hi\n");
    harness.reload();
    assert_eq!(harness.mode(), LanguageMode::Auto);
    assert_eq!(
        harness.language_name(),
        "bash",
        "Auto rechecks the new shebang"
    );
    assert_eq!(harness.editor_value(), "#!/bin/bash\necho hi\n");

    assert!(harness.click(REMOTE_EDITOR_LANGUAGE_ID));
    harness.type_text("sql");
    assert!(harness.click("remote-editor-language-option-sql"));
    assert_eq!(harness.mode(), LanguageMode::Fixed("sql"));
    assert_eq!(harness.language_name(), "sql");

    harness.replace_remote_content("#!/usr/bin/env python3\nprint('again')\n");
    harness.reload();
    assert_eq!(harness.mode(), LanguageMode::Fixed("sql"));
    assert_eq!(
        harness.language_name(),
        "sql",
        "a manual choice survives reload"
    );
    assert_eq!(
        harness.editor_value(),
        "#!/usr/bin/env python3\nprint('again')\n"
    );
}

#[test]
fn language_choices_and_detection_are_per_editor() {
    let mut first = EditorLanguage::new("/srv/app");
    let mut second = EditorLanguage::new("/srv/notes");
    assert_eq!(first.resolved(), "text");
    assert_eq!(second.resolved(), "text");
    second.refresh_detection("/srv/notes", "#!/bin/bash\necho hi\n");
    assert_eq!(second.resolved(), "bash");
    first.refresh_detection("/srv/app", "#!/usr/bin/env python3\n");
    assert_eq!(first.resolved(), "python");
    assert_eq!(
        first.choose(
            LanguageMode::Fixed("json"),
            "/srv/app",
            "#!/usr/bin/env python3\n"
        ),
        "json"
    );
    assert_eq!(first.mode(), &LanguageMode::Fixed("json"));
    assert_eq!(second.mode(), &LanguageMode::Auto);
    // A load keeps the manual override, and choosing Auto rechecks the text.
    first.refresh_detection("/srv/app", "#!/bin/bash\n");
    assert_eq!(first.resolved(), "json");
    assert_eq!(
        first.choose(LanguageMode::Auto, "/srv/app", "#!/bin/bash\n"),
        "bash"
    );
    assert_eq!(first.resolved(), "bash");
}
