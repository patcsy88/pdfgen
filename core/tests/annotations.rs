//! Annotations on the last block (`AnnotKind`, `Document::annotate_last`): validation, the keys and geometry
//! read back from the file with lopdf, appearance streams, Ghostscript pixels, limits, PDF/UA tagging and PDF/A.

use lopdf::{Dictionary, Object};
use pdfgen_core::{
    AnnotKind, Document, Error, Font, FontId, Image, Limits, Link, Metadata, PdfaLevel, PdfuaLevel, Svg, Table, MAX_ANNOT_CONTENTS_BYTES,
};

mod common;
#[path = "common/gs.rs"]
mod gs;
#[path = "common/verapdf.rs"]
mod verapdf;

use common::{annots_of, load, near, nums, page_annots, stream_text};

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");
/// The characters the fixture font has glyphs for.
const TEXT: &str = "ABC DEA BCD ECA";

const ALL: [AnnotKind; 4] = [AnnotKind::Highlight, AnnotKind::Underline, AnnotKind::StrikeOut, AnnotKind::Note];

fn check(name: &str, bytes: &[u8]) {
    common::check_all(&format!("annot_{name}"), bytes);
}

fn para(words: usize) -> String {
    (0..words).map(|i| format!("word{i}")).collect::<Vec<_>>().join(" ")
}

/// One 12 pt Helvetica paragraph annotated with `kinds`.
fn annotated(text: &str, kinds: &[AnnotKind]) -> Document {
    let mut d = Document::new();
    d.add_text(text, Font::Helvetica, 12.0);
    for k in kinds {
        d.annotate_last(*k, &format!("{k:?} note")).unwrap();
    }
    d
}

fn quads(d: &lopdf::Document, a: &Dictionary) -> Vec<[f32; 8]> {
    nums(d, a.get(b"QuadPoints").unwrap()).chunks(8).map(|c| c.try_into().unwrap()).collect()
}

fn rect(d: &lopdf::Document, a: &Dictionary) -> [f32; 4] {
    nums(d, a.get(b"Rect").unwrap()).try_into().unwrap()
}

fn text_of(o: &Object) -> Vec<u8> {
    match o {
        Object::String(s, _) => s.clone(),
        other => panic!("expected a string, got {other:?}"),
    }
}

fn svg() -> Svg {
    Svg::parse(br#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill="red"/></svg>"#).unwrap()
}

// ---------------------------------------------------------------------------------------------------------
// Unchanged defaults
// ---------------------------------------------------------------------------------------------------------

#[test]
fn a_document_without_annotations_has_no_annotation_objects() {
    let mut d = Document::new();
    d.add_text(&para(300), Font::Helvetica, 12.0).add_page_break().add_text("x", Font::Courier, 9.0);
    let b = d.render().unwrap();
    let s = String::from_utf8_lossy(&b);
    for needle in ["/Annots", "/AcroForm", "/Widget", "/AP ", "/Highlight", "/Subtype /Form"] {
        assert!(!s.contains(needle), "unexpected {needle}");
    }
    check("defaults", &b);
}

#[test]
fn annotating_changes_no_other_object() {
    // The annotation objects take the numbers after everything else, so no other object moves or changes (the
    // page dictionaries gain `/Annots`).
    let plain = annotated(&para(40), &[]).render().unwrap();
    let marked = annotated(&para(40), &ALL).render().unwrap();
    let (p, m) = (load(&plain), load(&marked));
    for (id, o) in &p.objects {
        let is_page = o.as_dict().is_ok_and(|d| d.get(b"Type").ok().and_then(|t| t.as_name().ok()) == Some(b"Page".as_slice()));
        if !is_page {
            assert_eq!(m.objects.get(id), Some(o), "object {id:?} moved or changed");
        }
    }
    let highest = |d: &lopdf::Document| d.objects.keys().map(|k| k.0).max().unwrap();
    assert_eq!(highest(&m), highest(&p) + 8, "four annotations and their four appearance streams");
}

// ---------------------------------------------------------------------------------------------------------
// Keys and geometry
// ---------------------------------------------------------------------------------------------------------

#[test]
fn a_highlight_has_the_keys_of_the_note() {
    let b = annotated("ABC highlighted", &[AnnotKind::Highlight]).render().unwrap();
    check("highlight", &b);
    let d = load(&b);
    let a = &page_annots(&d, 1)[0].1;
    assert_eq!(common::name(a.get(b"Type").unwrap()), "Annot");
    assert_eq!(common::name(a.get(b"Subtype").unwrap()), "Highlight");
    assert_eq!(text_of(a.get(b"Contents").unwrap()), b"Highlight note");
    assert_eq!(nums(&d, a.get(b"C").unwrap()), [1.0, 1.0, 0.0]);
    assert_eq!(a.get(b"F").unwrap().as_i64().unwrap(), 4, "Print flag only");
    assert!(a.get(b"M").is_err(), "no date: nothing comes from the clock");
    assert!(a.get(b"Name").is_err());
    assert_eq!(a.get(b"P").unwrap().as_reference().unwrap(), d.get_pages()[&1]);
    // One quad: the line box at the top of the page, from the left margin to the end of the text.
    let q = quads(&d, a);
    assert_eq!(q.len(), 1);
    let w = Font::Helvetica.text_width("ABC highlighted", 12.0);
    let want = [50.0, 792.0, 50.0 + w, 792.0, 50.0, 792.0 - 14.4, 50.0 + w, 792.0 - 14.4];
    assert!(q[0].iter().zip(want).all(|(a, b)| near(*a, b)), "{:?} vs {want:?}", q[0]);
    let r = rect(&d, a);
    assert!(near(r[0], 50.0) && near(r[1], 777.6) && near(r[2], 50.0 + w) && near(r[3], 792.0), "{r:?}");
}

#[test]
fn the_appearance_stream_is_a_form_xobject_over_the_rect() {
    let b = annotated("ABC two lines\nsecond", &ALL).render().unwrap();
    check("all_kinds", &b);
    let d = load(&b);
    let annots = page_annots(&d, 1);
    assert_eq!(annots.len(), 4);
    let ap_of = |a: &Dictionary| d.get_object(a.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap().as_reference().unwrap()).unwrap().as_stream().unwrap().clone();
    for (_, a) in &annots {
        let s = ap_of(a);
        assert_eq!(common::name(s.dict.get(b"Type").unwrap()), "XObject");
        assert_eq!(common::name(s.dict.get(b"Subtype").unwrap()), "Form");
        assert_eq!(nums(&d, s.dict.get(b"BBox").unwrap()), rect(&d, a), "BBox equals Rect");
        assert!(s.dict.get(b"Resources").is_ok(), "PDF 2.0 requires Resources");
    }
    // Only the highlight needs a graphics state, for the blend mode.
    let gs_of = |k: usize| ap_of(&annots[k].1).dict.get(b"Resources").unwrap().as_dict().unwrap().get(b"ExtGState").ok().cloned();
    let eg = gs_of(0).expect("the highlight has an ExtGState");
    let g = eg.as_dict().unwrap().get(b"GS0").unwrap().as_dict().unwrap();
    assert_eq!(common::name(g.get(b"BM").unwrap()), "Multiply");
    assert!(gs_of(1).is_none() && gs_of(2).is_none() && gs_of(3).is_none());
}

#[test]
fn a_paragraph_of_three_lines_has_one_annotation_with_three_quads() {
    let b = annotated(&para(60), &[AnnotKind::Highlight]).render().unwrap();
    let d = load(&b);
    assert_eq!(d.get_pages().len(), 1);
    let a = &page_annots(&d, 1);
    assert_eq!(a.len(), 1);
    let q = quads(&d, &a[0].1);
    assert!(q.len() >= 3, "{} quads", q.len());
    for (i, q) in q.iter().enumerate() {
        // Line `i` is a box 14.4 tall, `i` boxes below the top margin.
        assert!(near(q[1], 792.0 - 14.4 * i as f32) && near(q[5], 792.0 - 14.4 * (i + 1) as f32), "line {i}: {q:?}");
        assert!(q[0] == 50.0 && q[2] > q[0] && q[2] <= 545.01);
    }
    let r = rect(&d, &a[0].1);
    assert!(near(r[1], 792.0 - 14.4 * q.len() as f32) && near(r[3], 792.0), "Rect is the union: {r:?}");
}

#[test]
fn markup_uses_the_quads_of_a_link_on_the_same_block() {
    let mut d = annotated(&para(60), &[]);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.annotate_last(AnnotKind::Highlight, "both").unwrap();
    let b = d.render().unwrap();
    check("link_and_highlight", &b);
    let f = load(&b);
    let annots = page_annots(&f, 1);
    assert_eq!(annots.len(), 2);
    let find = |s: &str| annots.iter().find(|(_, a)| common::name(a.get(b"Subtype").unwrap()) == s).unwrap().1.clone();
    let (link, hl) = (find("Link"), find("Highlight"));
    assert_eq!(quads(&f, &link), quads(&f, &hl));
    assert_eq!(rect(&f, &link), rect(&f, &hl));
}

#[test]
fn a_paragraph_over_two_pages_has_an_annotation_per_page() {
    let long = para(1200);
    let mut d = Document::new();
    d.add_text("first", Font::Helvetica, 12.0);
    d.add_text(&long, Font::Helvetica, 12.0);
    d.annotate_last(AnnotKind::Underline, "across pages").unwrap();
    let b = d.render().unwrap();
    check("two_pages", &b);
    let f = load(&b);
    let pages = f.get_pages().len() as u32;
    assert!(pages >= 2);
    let mut total = 0;
    for n in 1..=pages {
        let a = annots_of(&f, n, "Underline");
        assert_eq!(a.len(), 1, "page {n}");
        let q = quads(&f, &a[0]);
        total += q.len();
        let r = rect(&f, &a[0]);
        assert!(q.iter().all(|q| q[0] >= r[0] - 0.01 && q[2] <= r[2] + 0.01 && q[5] >= r[1] - 0.01 && q[1] <= r[3] + 0.01));
        assert_eq!(a[0].get(b"P").unwrap().as_reference().unwrap(), f.get_pages()[&n]);
    }
    // Every line has a quad: as many as a link on the same block records.
    let mut lk = Document::new();
    lk.add_text("first", Font::Helvetica, 12.0).add_text(&long, Font::Helvetica, 12.0);
    lk.link_last(Link::Uri("https://example.com/".into())).unwrap();
    let lf = load(&lk.render().unwrap());
    let link_quads: usize = (1..=pages).map(|n| annots_of(&lf, n, "Link").iter().map(|a| quads(&lf, a).len()).sum::<usize>()).sum();
    assert_eq!(total, link_quads);
}

fn fmt(v: f32) -> String {
    let mut s = format!("{v:.2}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

#[test]
fn underline_and_strike_out_lines_sit_at_the_baseline_and_mid_height() {
    let b = annotated("ABC", &[AnnotKind::Underline, AnnotKind::StrikeOut]).render().unwrap();
    check("lines", &b);
    let d = load(&b);
    let (top, bottom) = (792.0f32, 792.0 - 14.4);
    let w = Font::Helvetica.text_width("ABC", 12.0);
    for (kind, y) in [("Underline", bottom + 14.4 / 6.0), ("StrikeOut", (top + bottom) / 2.0)] {
        let a = &annots_of(&d, 1, kind)[0];
        let s = stream_text(&d, a.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap());
        assert!(s.contains("1 0 0 RG"), "red: {s}");
        assert!(s.contains("1 w"), "1 pt: {s}");
        let line = format!("50 {} m {} {} l S", fmt(y), fmt(50.0 + w), fmt(y));
        assert!(s.contains(&line), "{kind}: expected `{line}` in `{s}`");
        assert_eq!(nums(&d, a.get(b"C").unwrap()), [1.0, 0.0, 0.0]);
    }
}

#[test]
fn a_note_is_a_20_pt_icon_in_the_margin_level_with_the_top_of_the_block() {
    let mut d = Document::new();
    d.add_text("above", Font::Helvetica, 12.0);
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 100.0);
    d.annotate_last(AnnotKind::Note, "about the picture").unwrap();
    d.add_svg(svg(), 80.0);
    d.annotate_last(AnnotKind::Note, "about the drawing").unwrap();
    d.add_text("on text", Font::Courier, 10.0);
    d.annotate_last(AnnotKind::Note, "about the text").unwrap();
    let b = d.render().unwrap();
    check("notes", &b);
    let f = load(&b);
    let notes = annots_of(&f, 1, "Text");
    assert_eq!(notes.len(), 3);
    // Tops: the image is below a 14.4 pt line and its 4.8 pt gap; the svg 100 + 8 pt below that image, and so on.
    let image_top = 792.0 - 12.0 * 1.2 - 12.0 * 0.4;
    let svg_top = image_top - 100.0 - 8.0;
    let text_top = svg_top - 80.0 - 8.0;
    for (n, top) in notes.iter().zip([image_top, svg_top, text_top]) {
        let r = rect(&f, n);
        assert!(near(r[0], 25.0) && near(r[2], 45.0) && near(r[1], top - 20.0) && near(r[3], top), "{r:?} for top {top}");
        assert!(r[2] <= 50.0, "inside the margin: it never covers content");
        assert_eq!(common::name(n.get(b"Name").unwrap()), "Note");
        assert!(n.get(b"QuadPoints").is_err());
        assert_eq!(n.get(b"F").unwrap().as_i64().unwrap(), 4);
        assert_eq!(nums(&f, n.get(b"C").unwrap()), [1.0, 1.0, 0.0]);
    }
    assert_eq!(text_of(notes[0].get(b"Contents").unwrap()), b"about the picture");
}

#[test]
fn a_note_on_a_block_that_starts_a_new_page_is_on_that_page() {
    let mut d = Document::new();
    d.add_image(Image::gray(1, 1, vec![9]).unwrap(), 400.0);
    d.add_image(Image::gray(1, 1, vec![9]).unwrap(), 400.0);
    d.annotate_last(AnnotKind::Note, "second page").unwrap();
    let f = load(&d.render().unwrap());
    assert_eq!(f.get_pages().len(), 2);
    assert!(annots_of(&f, 1, "Text").is_empty());
    let r = rect(&f, &annots_of(&f, 2, "Text")[0]);
    assert!(near(r[3], 792.0) && near(r[1], 772.0), "{r:?}");
}

#[test]
fn contents_is_a_pdf_text_string() {
    let mut d = Document::new();
    d.add_text("ABC", Font::Helvetica, 12.0);
    d.annotate_last(AnnotKind::Highlight, "a (b) \\ c").unwrap();
    d.annotate_last(AnnotKind::Note, "caf\u{e9} \u{4e2d}\nline two").unwrap();
    let b = d.render().unwrap();
    check("contents", &b);
    let f = load(&b);
    assert_eq!(text_of(annots_of(&f, 1, "Highlight")[0].get(b"Contents").unwrap()), b"a (b) \\ c");
    let note = text_of(annots_of(&f, 1, "Text")[0].get(b"Contents").unwrap());
    assert_eq!(&note[..2], &[0xFE, 0xFF], "UTF-16BE with a byte order mark");
    let units: Vec<u16> = note[2..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    assert_eq!(String::from_utf16(&units).unwrap(), "caf\u{e9} \u{4e2d}\nline two");
}

// ---------------------------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------------------------

fn bad(r: Result<(), Error>) -> String {
    match r {
        Err(Error::BadAnnotation(m)) => m,
        other => panic!("expected BadAnnotation, got {other:?}"),
    }
}

#[test]
fn annotate_last_fails_without_a_block() {
    let mut d = Document::new();
    assert!(bad(d.annotate_last(AnnotKind::Note, "x")).contains("no block"));
}

#[test]
fn markup_needs_a_text_block_and_a_note_needs_text_image_or_svg() {
    type Add = Box<dyn Fn(&mut Document)>;
    let blocks: Vec<(&str, bool, Add)> = vec![
        ("image", true, Box::new(|d: &mut Document| {
            d.add_image(Image::gray(1, 1, vec![0]).unwrap(), 10.0);
        })),
        ("svg", true, Box::new(|d: &mut Document| {
            d.add_svg(svg(), 10.0);
        })),
        ("table", false, Box::new(|d: &mut Document| {
            d.add_table(Table { column_widths: vec![50.0], header: None, rows: vec![vec!["a".into()]], font_size: 10.0 });
        })),
        ("page break", false, Box::new(|d: &mut Document| {
            d.add_page_break();
        })),
        ("anchor", false, Box::new(|d: &mut Document| {
            d.add_anchor("here");
        })),
        ("bookmark", false, Box::new(|d: &mut Document| {
            d.add_bookmark("b", 1);
        })),
    ];
    for (what, note_ok, add) in &blocks {
        for kind in [AnnotKind::Highlight, AnnotKind::Underline, AnnotKind::StrikeOut] {
            let mut d = Document::new();
            add(&mut d);
            let before = d.render().ok();
            bad(d.annotate_last(kind, "x"));
            assert_eq!(d.render().ok(), before, "{what}/{kind:?}: a refused annotation leaves the document unchanged");
        }
        let mut d = Document::new();
        add(&mut d);
        let r = d.annotate_last(AnnotKind::Note, "x");
        if *note_ok {
            r.unwrap_or_else(|e| panic!("{what}: {e}"));
        } else {
            bad(r);
        }
    }
}

#[test]
fn markup_needs_some_text() {
    for t in ["", "   ", "\n\t "] {
        let mut d = Document::new();
        d.add_text(t, Font::Helvetica, 12.0);
        assert!(bad(d.annotate_last(AnnotKind::Highlight, "x")).contains("no text"), "{t:?}");
        d.annotate_last(AnnotKind::Note, "a note needs no text").unwrap();
        check("blank_note", &d.render().unwrap());
    }
}

#[test]
fn contents_rules() {
    let mut d = Document::new();
    d.add_text("ABC", Font::Helvetica, 12.0);
    let long_ok = "x".repeat(MAX_ANNOT_CONTENTS_BYTES);
    let long_bad = "x".repeat(MAX_ANNOT_CONTENTS_BYTES + 1);
    for (c, ok) in [
        ("", false),
        (" ", false),
        ("\n\t\r ", false),
        ("a", true),
        (long_ok.as_str(), true),
        (long_bad.as_str(), false),
        ("tab\there", true),
        ("lf\nhere", true),
        ("cr\rhere", true),
        ("nul\0here", false),
        ("bell\u{7}", false),
        ("del\u{7f}", false),
        ("c1\u{85}", false),
        ("\u{fffe}", false),
        ("\u{ffff}", false),
    ] {
        let mut x = d.clone();
        let r = x.annotate_last(AnnotKind::Highlight, c);
        assert_eq!(r.is_ok(), ok, "{:?}", c.chars().take(12).collect::<String>());
        if r.is_ok() {
            check("contents_rules", &x.render().unwrap());
        } else {
            bad(r);
        }
    }
    // The limit is in bytes, not characters: 1366 three-byte characters are 4098 bytes.
    let wide = "\u{4e2d}".repeat(1366);
    assert!(wide.len() > MAX_ANNOT_CONTENTS_BYTES && wide.chars().count() < MAX_ANNOT_CONTENTS_BYTES);
    bad(d.clone().annotate_last(AnnotKind::Note, &wide));
}

#[test]
fn a_block_takes_one_annotation_of_each_kind() {
    let mut d = annotated("ABC", &[]);
    for (n, k) in ALL.iter().enumerate() {
        d.annotate_last(*k, "x").unwrap_or_else(|e| panic!("{k:?}: {e}"));
        let m = bad(d.annotate_last(*k, "again"));
        assert!(m.contains("already"), "{m}");
        assert_eq!(n + 1, page_annots(&load(&d.render().unwrap()), 1).len());
    }
    // Four kinds exist, so the cap of eight per block cannot be reached; a new block starts again.
    d.add_text("DEF", Font::Helvetica, 12.0);
    d.annotate_last(AnnotKind::Highlight, "next block").unwrap();
    check("one_of_each", &d.render().unwrap());
}

#[test]
fn a_failed_annotation_does_not_count_against_the_block() {
    let mut d = annotated("ABC", &[]);
    bad(d.annotate_last(AnnotKind::Highlight, ""));
    d.annotate_last(AnnotKind::Highlight, "now valid").unwrap();
}

#[test]
fn clones_keep_their_annotations_and_do_not_share_them() {
    let a = annotated(&para(30), &[AnnotKind::Highlight, AnnotKind::Note]);
    let mut b = a.clone();
    assert_eq!(a.render().unwrap(), b.render().unwrap());
    b.annotate_last(AnnotKind::Underline, "only in the clone").unwrap();
    let (fa, fb) = (load(&a.render().unwrap()), load(&b.render().unwrap()));
    assert_eq!(page_annots(&fa, 1).len(), 2);
    assert_eq!(page_annots(&fb, 1).len(), 3);
}

#[test]
fn rendering_twice_gives_the_same_bytes() {
    let mut d = annotated(&para(2000), &ALL);
    d.add_image(Image::gray(1, 1, vec![1]).unwrap(), 50.0);
    d.annotate_last(AnnotKind::Note, "n").unwrap();
    let b = d.render().unwrap();
    assert_eq!(b, d.render().unwrap());
    check("big", &b);
}

// ---------------------------------------------------------------------------------------------------------
// Pixels
// ---------------------------------------------------------------------------------------------------------

fn red(p: [u8; 3]) -> bool {
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

fn yellow(p: [u8; 3]) -> bool {
    p[0] > 240 && p[1] > 240 && p[2] < 40
}

#[test]
fn a_highlight_tints_the_pixels_under_its_quad_and_not_above() {
    let b = annotated("ABC DEF ghi", &[AnnotKind::Highlight]).render().unwrap();
    let Some(r) = gs::render(&b, "annot_px_highlight") else { return };
    let w = Font::Helvetica.text_width("ABC DEF ghi", 12.0);
    // The quad is y 777.6..792. Capitals reach 8.6 pt above the baseline (780): the top 3 pt are clear of glyphs.
    for x in [51.0, 60.0, 50.0 + w / 2.0, 50.0 + w - 2.0] {
        assert!(yellow(r.at(x, 790.5, 842.0)), "yellow under the quad at x={x}: {:?}", r.at(x, 790.5, 842.0));
        assert_eq!(r.at(x, 794.0, 842.0), [255, 255, 255], "white above the quad at x={x}");
        assert_eq!(r.at(x, 775.0, 842.0), [255, 255, 255], "white below the quad at x={x}");
    }
    assert_eq!(r.at(50.0 + w + 4.0, 785.0, 842.0), [255, 255, 255], "white right of the quad");
    assert_eq!(r.at(46.0, 785.0, 842.0), [255, 255, 255], "white left of the quad");
    // Multiply: the glyphs stay dark, they are not painted over.
    let dark = (51..(50.0 + w) as usize).any(|x| (56..66).any(|y| r.px(x, y).iter().all(|c| *c < 90)));
    assert!(dark, "the text is still readable through the highlight");
}

#[test]
fn underline_and_strike_out_are_drawn_at_their_rows() {
    // 24 pt text: a line box 28.8 tall, the baseline 4.8 above its bottom, the middle 14.4 above it.
    let render = |kind| {
        let mut d = Document::new();
        d.add_text("A", Font::Helvetica, 24.0);
        d.annotate_last(kind, "x").unwrap();
        d.render().unwrap()
    };
    let (u, s) = (render(AnnotKind::Underline), render(AnnotKind::StrikeOut));
    let (Some(ru), Some(rs)) = (gs::render(&u, "annot_px_underline"), gs::render(&s, "annot_px_strike")) else { return };
    let w = Font::Helvetica.text_width("A", 24.0);
    let (bottom, baseline, mid) = (792.0 - 28.8, 792.0 - 28.8 + 4.8, 792.0 - 14.4);
    let x = (50.0 + w - 1.5) as usize;
    let rows = |r: &gs::Raster| -> Vec<usize> { (0..842).filter(|&y| red(r.px(x, y))).collect() };
    let (ur, sr) = (rows(&ru), rows(&rs));
    assert!(!ur.is_empty() && !sr.is_empty(), "red pixels: {ur:?} {sr:?}");
    let row_of = |y: f32| (842.0 - y) as usize;
    assert!(ur.iter().all(|&y| y.abs_diff(row_of(baseline)) <= 1), "underline rows {ur:?}, baseline row {}", row_of(baseline));
    assert!(sr.iter().all(|&y| y.abs_diff(row_of(mid)) <= 1), "strike rows {sr:?}, middle row {}", row_of(mid));
    assert!(row_of(baseline) > row_of(mid) && row_of(bottom) > row_of(baseline));
    assert!(!red(ru.px((50.0 + w + 3.0) as usize, row_of(baseline))), "nothing past the end of the line");
}

#[test]
fn the_note_icon_is_drawn_in_the_left_margin() {
    let mut d = Document::new();
    d.add_text("ABC", Font::Helvetica, 12.0);
    d.annotate_last(AnnotKind::Note, "n").unwrap();
    let Some(r) = gs::render(&d.render().unwrap(), "annot_px_note") else { return };
    // The icon box is x 25..45, y 772..792: ink inside it and nothing else in the margin.
    let (x0, y0, x1, y1) = r.ink_bounds(0, 0, 49, 842).expect("the icon has ink");
    assert!(x0 >= 25 && x1 <= 45 && y0 >= 842 - 792 && y1 <= 842 - 772, "ink bounds {:?}", (x0, y0, x1, y1));
    assert!(x1 - x0 >= 10 && y1 - y0 >= 12, "{:?}", (x0, y0, x1, y1));
    assert!(yellow(r.at(29.5, 776.0, 842.0)), "the paper is yellow: {:?}", r.at(29.5, 776.0, 842.0));
}

// ---------------------------------------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------------------------------------

fn with_cap(d: &Document, cap: usize) -> Document {
    let mut x = d.clone();
    let mut l = Limits::default();
    l.max_content_bytes = cap;
    x.set_limits(l).unwrap();
    x
}

/// The smallest `max_content_bytes` with which `d` renders.
fn min_cap(d: &Document) -> usize {
    let ok = |c: usize| with_cap(d, c).render().is_ok();
    let mut hi = 1usize << 16;
    while !ok(hi) {
        hi <<= 1;
        assert!(hi < 1 << 28, "never renders");
    }
    let mut lo = 1usize;
    while lo < hi {
        let mid = (lo + hi) / 2;
        if ok(mid) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo
}

#[test]
fn annotations_are_charged_to_the_content_cap() {
    let build = |marked: bool| {
        let mut d = Document::new();
        for i in 0..30 {
            d.add_text(&format!("paragraph {i} {}", para(60)), Font::Helvetica, 10.0);
            if marked {
                d.annotate_last(AnnotKind::Highlight, &"c".repeat(200)).unwrap();
            }
        }
        d
    };
    let (plain, marked) = (build(false), build(true));
    let (cp, cm) = (min_cap(&plain), min_cap(&marked));
    let grown = marked.render().unwrap().len() - plain.render().unwrap().len();
    // What is charged covers what is written (the streams are deflated, so the file grows by less).
    assert!(cm - cp >= grown, "charged {} for {grown} written bytes", cm - cp);
    assert!(matches!(with_cap(&marked, cm - 1).render(), Err(Error::TooLarge(_))));
    with_cap(&plain, cm - 1).render().expect("without annotations the same cap is enough");
}

#[test]
fn a_note_is_charged_too() {
    let build = |marked: bool| {
        let mut d = Document::new();
        for _ in 0..40 {
            d.add_image(Image::gray(1, 1, vec![0]).unwrap(), 5.0);
            if marked {
                d.annotate_last(AnnotKind::Note, "n").unwrap();
            }
        }
        d
    };
    let (plain, marked) = (build(false), build(true));
    let grown = marked.render().unwrap().len() - plain.render().unwrap().len();
    assert!(min_cap(&marked) - min_cap(&plain) >= grown);
}

#[test]
fn ten_thousand_pages_of_annotations_stay_bounded() {
    let mut d = Document::new();
    for i in 0..10_000 {
        if i > 0 {
            d.add_page_break();
        }
        d.add_text("A page of ABC", Font::Helvetica, 12.0);
        d.annotate_last(AnnotKind::Highlight, "h").unwrap();
        d.annotate_last(AnnotKind::Note, "n").unwrap();
    }
    let t = std::time::Instant::now();
    let b = d.render().unwrap();
    assert!(t.elapsed().as_secs() < 120, "took {:?}", t.elapsed());
    let f = load(&b);
    assert_eq!(f.get_pages().len(), 10_000);
    assert_eq!(page_annots(&f, 10_000).len(), 2);
    assert!(b.len() < 60 << 20, "{} bytes", b.len());
    // One more page is refused, annotations or not.
    let mut x = d.clone();
    x.add_page_break().add_text("one too many", Font::Helvetica, 12.0);
    assert!(matches!(x.render(), Err(Error::TooLarge(_))));
}

// ---------------------------------------------------------------------------------------------------------
// PDF/UA and PDF/A
// ---------------------------------------------------------------------------------------------------------

fn ua() -> (Document, FontId) {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    let mut m = Metadata::default();
    m.title = Some("ABC report".into());
    m.language = Some("en-GB".into());
    d.set_metadata(m).unwrap();
    d.set_pdfua(Some(PdfuaLevel::Ua2));
    (d, f)
}

/// Arlington (without the Type0 font models, decisions 26 and 33), the content check, qpdf, veraPDF ua2 (and
/// PDF/A-4 when on), and equal renders.
fn validated(name: &str, d: &Document) -> Vec<u8> {
    let b = d.render().unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut errs = if d.pdfa().is_none() { common::arlington_without_fonts(&b) } else { Vec::new() };
    errs.extend(common::content::content_errors(&b));
    assert!(errs.is_empty(), "{name}: {errs:#?}");
    common::qpdf_check(&format!("annot_{name}"), &b);
    let mut flavours = vec!["ua2"];
    if d.pdfa().is_some() {
        flavours.push("4");
    }
    for fl in flavours {
        let failed = verapdf::validate(&b, fl, &format!("annot_{name}_{fl}"));
        assert!(failed.is_empty(), "{name}: veraPDF ({fl}): {failed:#?}");
    }
    assert_eq!(b, d.render().unwrap(), "{name}: renders differ");
    b
}

#[test]
fn tagged_annotations_are_annot_elements_holding_object_references() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 14.0);
    d.heading_last(1).unwrap();
    d.annotate_last(AnnotKind::Highlight, "important").unwrap();
    d.annotate_last(AnnotKind::Note, "see the appendix").unwrap();
    d.add_text(TEXT, f, 12.0);
    d.annotate_last(AnnotKind::StrikeOut, "remove").unwrap();
    let b = validated("ua_annots", &d);
    let doc = load(&b);
    let kids = common::document_children(&doc);
    // An annotation's element follows the block it belongs to.
    let kinds: Vec<&str> = kids.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(kinds, ["H1", "Annot", "Annot", "P", "Annot"]);
    let refs = common::objr_refs(&doc);
    let annots = page_annots(&doc, 1);
    assert_eq!(refs.len(), 3);
    let pt = common::parent_tree_elements(&doc);
    let page = doc.get_pages()[&1];
    for (id, a) in &annots {
        let r = refs.iter().find(|r| r.2 == *id).expect("every annotation has an OBJR");
        assert_eq!(r.1, "Annot");
        assert_eq!(r.3, page);
        let key = a.get(b"StructParent").unwrap().as_i64().unwrap();
        assert_eq!(pt[&key], r.0, "the parent tree maps the annotation back to its element");
        assert!(a.get(b"Contents").is_ok());
        assert_eq!(a.get(b"F").unwrap().as_i64().unwrap(), 4);
    }
}

#[test]
fn a_tagged_paragraph_over_two_pages_has_an_object_reference_per_annotation() {
    let (mut d, f) = ua();
    d.add_text("ABC", f, 12.0);
    d.add_text(&TEXT.repeat(900), f, 12.0);
    d.annotate_last(AnnotKind::Highlight, "spans pages").unwrap();
    let b = validated("ua_two_pages", &d);
    let doc = load(&b);
    let pages = doc.get_pages().len();
    assert!(pages >= 2);
    let refs = common::objr_refs(&doc);
    assert_eq!(refs.len(), pages, "one annotation per page");
    assert!(refs.iter().all(|r| r.0 == refs[0].0), "all held by the one Annot element");
    let keys: std::collections::BTreeSet<i64> =
        (1..=pages as u32).map(|n| page_annots(&doc, n)[0].1.get(b"StructParent").unwrap().as_i64().unwrap()).collect();
    assert_eq!(keys.len(), pages, "a key per annotation");
}

#[test]
fn a_tagged_link_and_markup_on_one_block() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.annotate_last(AnnotKind::Underline, "linked").unwrap();
    let b = validated("ua_link_markup", &d);
    let mut parents: Vec<String> = common::objr_refs(&load(&b)).iter().map(|r| r.1.clone()).collect();
    parents.sort();
    assert_eq!(parents, ["Annot", "Link"]);
}

#[test]
fn a_tagged_note_on_an_image_and_a_decorative_block() {
    let (mut d, f) = ua();
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 100.0);
    d.alt_last("a gradient").unwrap();
    d.annotate_last(AnnotKind::Note, "about the gradient").unwrap();
    d.add_text(TEXT, f, 12.0);
    d.artifact_last().unwrap();
    d.annotate_last(AnnotKind::Highlight, "decorative but annotated").unwrap();
    validated("ua_image_note", &d);
}

#[test]
fn annotations_validate_as_pdfa4() {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    let mut m = Metadata::default();
    m.language = Some("en".into());
    d.set_metadata(m).unwrap();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_text(&TEXT.repeat(60), f, 12.0);
    for k in ALL {
        d.annotate_last(k, &format!("{k:?} in PDF/A")).unwrap();
    }
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    d.annotate_last(AnnotKind::Note, "image note").unwrap();
    let b = d.render().unwrap();
    common::qpdf_check("annot_pdfa", &b);
    let failed = verapdf::validate(&b, "4", "annot_pdfa_4");
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn annotations_validate_as_pdfa4_and_ua2_together() {
    let (mut d, f) = ua();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_text(&TEXT.repeat(60), f, 12.0);
    for k in ALL {
        d.annotate_last(k, &format!("{k:?} in both")).unwrap();
    }
    validated("ua_pdfa", &d);
}

#[test]
fn annotations_are_accepted_whatever_the_modes() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.annotate_last(AnnotKind::Highlight, "x").unwrap();
    d.render().unwrap();
    d.set_pdfua(None);
    d.render().unwrap();
}
