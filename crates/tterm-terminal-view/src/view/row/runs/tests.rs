use gpui_kit::TestAppContext;

use super::{FrameShaper, MAX_FIELD_BYTES, MAX_FIELDS_PER_FACE, field_start};
use crate::view::input_tests::Harness;
use crate::view::row::{TextRunSpec, plan_row, row_hash, shape_row};

#[gpui_kit::test]
fn repeated_fields_keep_their_face_ink_offsets_and_decorations(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(
        cx,
        concat!(
            "          field fi -> ffi >= 42\r\n",
            "    id=01  id=02 id=03 id=04    id=05  != => <= ...\r\n",
            "field  aa   fi bb   cc  >= dd   field  ee 42\r\n",
            "  x1 x2 x3 x4  x5 x6   x7    x8\r\n",
            "field \x1b[31mfield\x1b[0m \x1b[4mfield\x1b[0m \x1b[9mfield\x1b[0m\r\n",
            "\x1b[1mfield field\x1b[0m \x1b[3mfield field\x1b[0m \x1b[1;3mfield field\x1b[0m\r\n",
            "中文 field 😀 e\u{301} ffi ->\r\n",
            "\x1b[7mfield\x1b[0m ─┐ \x1b[32;44mfield\x1b[0m >= 42\r\n"
        )
        .as_bytes(),
    );

    h.update(cx, |v, window, _| {
        let frame = v.last_frame.as_ref().unwrap();
        let metrics = frame.metrics;
        let text = window.text_system();
        let mut cached = FrameShaper::new(text, &v.fonts, metrics.font_size);
        for (i, row) in frame.snapshot.rows().iter().enumerate() {
            let plan = plan_row(row.cells(), &v.palette, metrics.device_metrics());
            let expected = shape_row(plan, text, &v.fonts, metrics.font_size);
            assert_eq!(
                cached.shape(row.cells(), &v.palette, metrics.device_metrics()),
                expected
            );
            assert_eq!(frame.rows[i].as_ref(), &expected);
        }
        for face in &cached.fields {
            assert!(face.contains_key("field"));
        }
    });
}

#[gpui_kit::test]
fn decorated_or_clustered_rows_do_not_use_the_plain_line_path(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(
        cx,
        concat!(
            "one two three four five\r\n",
            "\x1b[41mone two three four five\x1b[0m\r\n",
            "\x1b[8mhidden\x1b[0m two three four five\r\n",
            "\x1b[4mone two three four five\x1b[0m\r\n",
            "one two three four e\u{301}\r\n",
            "one two 中文 four five\r\n",
            "one two \x1b[31mred\x1b[0m four five\r\n"
        )
        .as_bytes(),
    );
    h.update(cx, |v, window, _| {
        let frame = v.last_frame.as_ref().unwrap();
        let mut shaper = FrameShaper::new(window.text_system(), &v.fonts, frame.metrics.font_size);
        for (i, row) in frame.snapshot.rows().iter().take(7).enumerate() {
            assert_eq!(
                shaper.plain_row(row.cells(), &v.palette).is_some(),
                i == 0,
                "row {i}"
            );
        }
    });
}

#[gpui_kit::test]
fn retained_keys_track_damage_scrolling_and_style_changes(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let verify = |cx: &mut TestAppContext| {
        h.view.read_with(cx, |v, _| {
            let frame = v.last_frame.as_ref().unwrap();
            assert_eq!(frame.row_keys.len(), frame.snapshot.line_count());
            for (row, &key) in frame.snapshot.rows().iter().zip(&frame.row_keys) {
                assert_eq!(row_hash(row.cells(), frame.style_epoch), key);
            }
        });
    };
    h.output(cx, b"error\r\nline\r\nlast");
    verify(cx);
    h.output(cx, b"\x1b[2;1H\x1b[31mtest\x1b[0m");
    verify(cx);
    h.output(cx, &b"shifted\r\n".repeat(80));
    verify(cx);
    h.update(cx, |v, _, cx| {
        let mut palette = v.palette.clone();
        std::mem::swap(&mut palette.red, &mut palette.green);
        v.set_palette(palette, cx);
    });
    h.draw(cx);
    verify(cx);
}

fn field(s: &str) -> TextRunSpec {
    TextRunSpec {
        text: s.into(),
        bytes_to_columns: s
            .char_indices()
            .enumerate()
            .map(|(col, (byte, _))| (byte, col + 5))
            .collect(),
        style: Default::default(),
    }
}

#[test]
fn only_contiguous_cell_maps_can_move_between_columns() {
    assert_eq!(field_start(&field("abc")), Some(5));
    assert_eq!(field_start(&field("")), None);
    assert_eq!(field_start(&field("中文")), None);
    assert_eq!(field_start(&field("e\u{301}")), None);
    assert_eq!(field_start(&field(&"x".repeat(MAX_FIELD_BYTES + 1))), None);
    let mut run = field("abc");
    run.bytes_to_columns[2].1 = 6;
    assert_eq!(field_start(&run), None);
}

#[gpui_kit::test]
fn unique_fields_are_bounded_and_still_render_when_the_cache_fills(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |v, window, _| {
        let text = window.text_system();
        let mut cached = FrameShaper::new(text, &v.fonts, 14.0);
        for i in 0..MAX_FIELDS_PER_FACE * 2 {
            let mut glyphs = Vec::new();
            cached.place(field(&format!("worker={i}")), &mut glyphs);
            assert!(!glyphs.is_empty());
        }
        assert_eq!(cached.fields[0].len(), MAX_FIELDS_PER_FACE);
    });
}
