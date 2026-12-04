//! SVG blocks (`Svg`, `Document::add_svg`): the box and clip a block writes, layout like an image, anchors,
//! bookmarks and links on an SVG, opacity resources and their object ids, the rejection of everything outside
//! the supported subset, limits and determinism. PDFs are read back with lopdf; every PDF that is rendered
//! also goes through the Arlington, content-stream and `qpdf --check` checks. Pixels are in `svg_pixels.rs`,
//! hostile input and memory in `svg_hostile.rs`.

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Object};
use pdfgen_core::{Document, Error, Font, Image, Limits, Link, Svg, Table};
use std::path::PathBuf;
use std::process::Command;

mod common;

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");

fn qpdf(name: &str, bytes: &[u8]) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("svg_{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let r = Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check failed for {name}: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
}

/// Arlington and content-stream conformance plus `qpdf --check`.
fn check(name: &str, bytes: &[u8]) {
    common::assert_conformant(&format!("svg_{name}"), bytes);
    qpdf(name, bytes);
}

fn load(bytes: &[u8]) -> lopdf::Document {
    lopdf::Document::load_mem(bytes).expect("lopdf loads the PDF")
}

fn f(o: &Object) -> f32 {
    match o {
        Object::Integer(i) => *i as f32,
        Object::Real(r) => *r,
        other => panic!("expected a number, got {other:?}"),
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.011
}

fn nears(got: &[f32], want: &[f32]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(a, b)| near(*a, *b))
}

fn deref<'a>(d: &'a lopdf::Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(id) => d.get_object(*id).unwrap(),
        o => o,
    }
}

fn svg(s: &str) -> Svg {
    Svg::parse(s.as_bytes()).unwrap_or_else(|e| panic!("{e}: {s}"))
}

/// A document with one SVG block of `width` points.
fn one(s: &str, width: f32) -> Vec<u8> {
    let mut d = Document::new();
    d.add_svg(svg(s), width);
    d.render().unwrap()
}

fn ops(d: &lopdf::Document, n: u32) -> Vec<Operation> {
    let id = d.get_pages()[&n];
    Content::decode(&d.get_page_content(id).unwrap()).unwrap().operations
}

fn operands(op: &Operation) -> Vec<f32> {
    op.operands.iter().map(f).collect()
}

/// Operands of every `name` operator on page `n`, in order.
fn all(d: &lopdf::Document, n: u32, name: &str) -> Vec<Vec<f32>> {
    ops(d, n).iter().filter(|o| o.operator == name).map(operands).collect()
}

fn page_dict(d: &lopdf::Document, n: u32) -> Dictionary {
    d.get_object(d.get_pages()[&n]).unwrap().as_dict().unwrap().clone()
}

fn annots(d: &lopdf::Document, n: u32) -> Vec<Dictionary> {
    match page_dict(d, n).get(b"Annots") {
        Ok(a) => a.as_array().unwrap().iter().map(|r| deref(d, r).as_dict().unwrap().clone()).collect(),
        Err(_) => Vec::new(),
    }
}

fn rect(a: &Dictionary) -> [f32; 4] {
    let r = a.get(b"Rect").unwrap().as_array().unwrap();
    [f(&r[0]), f(&r[1]), f(&r[2]), f(&r[3])]
}

/// `(page number, y)` of an `[page /XYZ 0 y null]` destination.
fn dest(d: &lopdf::Document, o: &Object) -> (u32, f32) {
    let a = o.as_array().unwrap();
    let id = a[0].as_reference().unwrap();
    let page = d.get_pages().into_iter().find(|(_, p)| *p == id).expect("destination names a page").0;
    (page, f(&a[3]))
}

fn bad(s: &str) -> String {
    match Svg::parse(s.as_bytes()) {
        Err(Error::BadSvg(m)) => m,
        Err(e) => panic!("{e:?} is not BadSvg for {s}"),
        Ok(_) => panic!("accepted: {s}"),
    }
}

// ---- the box -------------------------------------------------------------------------------------------

/// The clip (`x y w h re W n`) and the mapping (`cm`) a lone block writes, for a block at the top margin.
#[test]
fn the_box_clip_and_view_box_mapping() {
    // (root attributes, block width, clip rectangle, cm). The block is at x = 50 and its top is at y = 792.
    let cases: &[(&str, f32, [f32; 4], [f32; 6])] = &[
        (r#"viewBox="0 0 100 50""#, 200.0, [50.0, 692.0, 200.0, 100.0], [2.0, 0.0, 0.0, -2.0, 50.0, 792.0]),
        (r#"viewBox="10 20 100 50""#, 100.0, [50.0, 742.0, 100.0, 50.0], [1.0, 0.0, 0.0, -1.0, 40.0, 812.0]),
        (r#"width="200" height="100""#, 300.0, [50.0, 642.0, 300.0, 150.0], [1.5, 0.0, 0.0, -1.5, 50.0, 792.0]),
        (r#"width="2in" height="1in" viewBox="0 0 10 5""#, 100.0, [50.0, 742.0, 100.0, 50.0], [10.0, 0.0, 0.0, -10.0, 50.0, 792.0]),
        // A viewBox only: the box takes its aspect ratio.
        (r#"viewBox="0 0 40 10""#, 80.0, [50.0, 772.0, 80.0, 20.0], [2.0, 0.0, 0.0, -2.0, 50.0, 792.0]),
        // Box 200 x 200 (width/height are square), viewBox twice as wide as tall: free space is vertical.
        (r#"width="100" height="100" viewBox="0 0 100 50""#, 200.0, [50.0, 592.0, 200.0, 200.0], [2.0, 0.0, 0.0, -2.0, 50.0, 742.0]),
        (r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="xMidYMin""#, 200.0, [50.0, 592.0, 200.0, 200.0], [2.0, 0.0, 0.0, -2.0, 50.0, 792.0]),
        (r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="xMaxYMax meet""#, 200.0, [50.0, 592.0, 200.0, 200.0], [2.0, 0.0, 0.0, -2.0, 50.0, 692.0]),
        // Slice: scale 4, the sides are cropped by the clip; the clip stays the box.
        (r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="xMidYMid slice""#, 200.0, [50.0, 592.0, 200.0, 200.0], [4.0, 0.0, 0.0, -4.0, -50.0, 792.0]),
        (r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="xMinYMid slice""#, 200.0, [50.0, 592.0, 200.0, 200.0], [4.0, 0.0, 0.0, -4.0, 50.0, 792.0]),
        (r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="xMaxYMid slice""#, 200.0, [50.0, 592.0, 200.0, 200.0], [4.0, 0.0, 0.0, -4.0, -150.0, 792.0]),
        // `none` stretches each axis.
        (r#"width="100" height="100" viewBox="0 0 100 50" preserveAspectRatio="none""#, 200.0, [50.0, 592.0, 200.0, 200.0], [2.0, 0.0, 0.0, -4.0, 50.0, 792.0]),
        // Origin offset together with slice alignment.
        (r#"width="100" height="100" viewBox="20 10 100 50" preserveAspectRatio="xMinYMin slice""#, 200.0, [50.0, 592.0, 200.0, 200.0], [4.0, 0.0, 0.0, -4.0, -30.0, 832.0]),
    ];
    for (attrs, width, clip, cm) in cases {
        let bytes = one(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {attrs}><rect width="1" height="1"/></svg>"#), *width);
        check("box", &bytes);
        let d = load(&bytes);
        let o = ops(&d, 1);
        let names: Vec<&str> = o.iter().take(5).map(|o| o.operator.as_str()).collect();
        assert_eq!(names, ["q", "re", "W", "n", "cm"], "{attrs}");
        assert!(nears(&operands(&o[1]), clip), "{attrs}: clip {:?}, expected {clip:?}", operands(&o[1]));
        assert!(nears(&operands(&o[4]), cm), "{attrs}: cm {:?}, expected {cm:?}", operands(&o[4]));
        // The block ends with its closing Q and nothing else follows.
        assert_eq!(o.last().unwrap().operator, "Q", "{attrs}");
        let (q, big_q) = (o.iter().filter(|o| o.operator == "q").count(), o.iter().filter(|o| o.operator == "Q").count());
        assert_eq!(q, big_q, "{attrs}: q and Q balance");
    }
}

#[test]
fn paths_are_written_in_user_coordinates() {
    let bytes = one(r#"<svg viewBox="0 0 100 100"><path d="M10 20 L30 40 C 50 60 70 80 90 10 Z" fill="none" stroke="black"/></svg>"#, 100.0);
    check("path", &bytes);
    let d = load(&bytes);
    assert_eq!(all(&d, 1, "m"), [[10.0, 20.0]]);
    assert_eq!(all(&d, 1, "l"), [[30.0, 40.0]]);
    assert_eq!(all(&d, 1, "c"), [[50.0, 60.0, 70.0, 80.0, 90.0, 10.0]]);
    assert_eq!(all(&d, 1, "h").len(), 1);
    assert_eq!(all(&d, 1, "S").len(), 1);
}

#[test]
fn a_clip_path_writes_a_path_then_w_n_inside_the_items_q() {
    let bytes = one(
        r##"<svg viewBox="0 0 100 100"><clipPath id="c" clip-rule="evenodd"><circle cx="50" cy="50" r="20"/></clipPath>
        <g clip-path="url(#c)"><rect width="100" height="100" fill="red"/><path d="M0 0L9 9" stroke="blue"/></g></svg>"##,
        100.0,
    );
    check("clip", &bytes);
    let d = load(&bytes);
    let names: Vec<String> = ops(&d, 1).into_iter().map(|o| o.operator).collect();
    // The viewport clip, then one clip per item, each followed by that item's own operators.
    assert_eq!(names.iter().filter(|n| *n == "W*").count(), 2);
    assert_eq!(names.iter().filter(|n| *n == "W").count(), 1);
    assert_eq!(names.iter().filter(|n| *n == "n").count(), 3);
    let q = names.iter().filter(|n| *n == "q").count();
    assert_eq!(q, names.iter().filter(|n| *n == "Q").count());
    // The circle is four cubics, written before the item's fill.
    let first_w = names.iter().position(|n| n == "W*").unwrap();
    assert_eq!(&names[first_w - 6..first_w], ["m", "c", "c", "c", "c", "h"]);
}

#[test]
fn a_block_wider_than_the_text_area_is_scaled_down() {
    let bytes = one(r#"<svg viewBox="0 0 100 50"/>"#, 1000.0);
    let d = load(&bytes);
    assert!(nears(&all(&d, 1, "re")[0], &[50.0, 792.0 - 247.5, 495.0, 247.5]));
}

#[test]
fn a_block_taller_than_a_page_is_scaled_to_the_text_area() {
    let bytes = one(r#"<svg viewBox="0 0 100 400"/>"#, 400.0);
    let d = load(&bytes);
    // Text area height is 742; the width follows the aspect ratio: 742 / 4.
    assert!(nears(&all(&d, 1, "re")[0], &[50.0, 50.0, 185.5, 742.0]), "{:?}", all(&d, 1, "re"));
}

#[test]
fn size_accessors_report_the_root_viewport_in_points() {
    let s = svg(r#"<svg width="200" height="100" viewBox="0 0 10 10"/>"#);
    assert_eq!((s.width(), s.height()), (150.0, 75.0));
    let s = svg(r#"<svg viewBox="0 0 40 20"/>"#);
    assert_eq!((s.width(), s.height()), (30.0, 15.0));
}

// ---- layout ------------------------------------------------------------------------------------------

#[test]
fn blocks_stack_with_an_8_pt_gap_and_move_to_a_new_page_when_they_do_not_fit() {
    let mut d = Document::new();
    d.add_svg(svg(r#"<svg viewBox="0 0 400 300"/>"#), 400.0); // 400 x 300: 792 .. 492
    d.add_svg(svg(r#"<svg viewBox="0 0 400 200"/>"#), 400.0); // 484 .. 284
    d.add_svg(svg(r#"<svg viewBox="0 0 400 300"/>"#), 400.0); // 276 - 300 < 50: next page
    d.add_svg(svg(r#"<svg viewBox="0 0 400 100"/>"#), 400.0); // 484 .. 384 on page 2
    let bytes = d.render().unwrap();
    check("stack", &bytes);
    let doc = load(&bytes);
    assert_eq!(doc.get_pages().len(), 2);
    let r1 = all(&doc, 1, "re");
    assert_eq!(r1.len(), 2);
    assert!(nears(&r1[0], &[50.0, 492.0, 400.0, 300.0]), "{:?}", r1[0]);
    assert!(nears(&r1[1], &[50.0, 284.0, 400.0, 200.0]), "{:?}", r1[1]);
    let r2 = all(&doc, 2, "re");
    assert!(nears(&r2[0], &[50.0, 492.0, 400.0, 300.0]), "{:?}", r2[0]);
    assert!(nears(&r2[1], &[50.0, 384.0, 400.0, 100.0]), "{:?}", r2[1]);
}

#[test]
fn an_svg_follows_text_and_never_splits_across_pages() {
    let mut d = Document::new();
    // 51 lines of 14.4 pt end at y = 57.6, and the 4.8 pt paragraph gap leaves 52.8: a 100 pt svg does not fit.
    d.add_text(&"line\n".repeat(50), Font::Helvetica, 12.0);
    d.add_svg(svg(r#"<svg viewBox="0 0 100 100"/>"#), 100.0);
    let bytes = d.render().unwrap();
    check("after_text", &bytes);
    let doc = load(&bytes);
    assert_eq!(doc.get_pages().len(), 2);
    assert!(all(&doc, 1, "re").is_empty());
    let r = &all(&doc, 2, "re")[0];
    assert!(nears(r, &[50.0, 692.0, 100.0, 100.0]), "{r:?}");
}

#[test]
fn a_zero_sized_side_is_a_bad_dimension_and_the_width_is_checked() {
    // The width underflows f32 to nothing: 1e-40 / 1e9 is 0.
    let mut d = Document::new();
    d.add_svg(svg(r#"<svg viewBox="0 0 1000000000 1"/>"#), 1e-40);
    assert!(matches!(d.render(), Err(Error::BadDimension(m)) if m.contains("svg")));
    for w in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut d = Document::new();
        d.add_svg(svg(r#"<svg viewBox="0 0 1 1"/>"#), w);
        assert!(matches!(d.render(), Err(Error::BadDimension(m)) if m.contains("svg width")), "width {w}");
    }
}

#[test]
fn an_extreme_aspect_ratio_still_lays_out() {
    // Very wide: 1e6 : 1. Height is 495 / 1e6 pt.
    let bytes = one(r#"<svg viewBox="0 0 1000000 1"/>"#, 495.0);
    check("wide", &bytes);
    // Very tall: scaled to the text area height; the width is 742 / 1e6 pt.
    let bytes = one(r#"<svg viewBox="0 0 1 1000000"/>"#, 100.0);
    let doc = load(&bytes);
    assert!(near(all(&doc, 1, "re")[0][3], 742.0));
}

// ---- anchors, bookmarks, links ---------------------------------------------------------------------------

#[test]
fn a_link_on_an_svg_covers_its_box() {
    let mut d = Document::new();
    d.add_text("intro", Font::Helvetica, 12.0);
    d.add_svg(svg(r#"<svg viewBox="0 0 200 100"/>"#), 100.0);
    d.link_last(Link::Uri("https://example.com/x".into())).unwrap();
    let bytes = d.render().unwrap();
    check("link", &bytes);
    let doc = load(&bytes);
    let a = annots(&doc, 1);
    assert_eq!(a.len(), 1);
    let re = &all(&doc, 1, "re")[0];
    let r = rect(&a[0]);
    assert!(nears(&r, &[re[0], re[1], re[0] + re[2], re[1] + re[3]]), "link {r:?} box {re:?}");
    assert!(near(r[2] - r[0], 100.0) && near(r[3] - r[1], 50.0));
}

#[test]
fn anchors_and_bookmarks_resolve_to_the_top_of_an_svg() {
    let mut d = Document::new();
    d.add_text("a", Font::Helvetica, 600.0); // one line fills page 1 and the paragraph gap passes the margin
    d.add_anchor("fig");
    d.add_bookmark("Figure", 1);
    d.add_svg(svg(r#"<svg viewBox="0 0 100 100"/>"#), 100.0);
    d.add_text("see the figure", Font::Helvetica, 12.0);
    d.link_last(Link::Anchor("fig".into())).unwrap();
    let bytes = d.render().unwrap();
    check("anchor", &bytes);
    let doc = load(&bytes);
    // The svg starts a new page; the anchor and the bookmark point at its top (792).
    let link = annots(&doc, 2).remove(0);
    let (page, y) = dest(&doc, link.get(b"Dest").unwrap());
    assert_eq!((page, near(y, 792.0)), (2, true), "anchor at ({page}, {y})");
    let outlines = deref(&doc, doc.trailer.get(b"Root").unwrap()).as_dict().unwrap().get(b"Outlines").unwrap();
    let root = deref(&doc, outlines).as_dict().unwrap();
    let item = deref(&doc, root.get(b"First").unwrap()).as_dict().unwrap();
    let (page, y) = dest(&doc, item.get(b"Dest").unwrap());
    assert_eq!((page, near(y, 792.0)), (2, true), "bookmark at ({page}, {y})");
}

#[test]
fn link_last_accepts_an_svg_and_only_once() {
    let mut d = Document::new();
    d.add_svg(svg(r#"<svg viewBox="0 0 10 10"/>"#), 50.0);
    d.link_last(Link::Uri("http://example.com".into())).unwrap();
    assert!(matches!(d.link_last(Link::Uri("http://example.com".into())), Err(Error::BadLink(m)) if m.contains("already")));
    d.add_page_break();
    assert!(matches!(d.link_last(Link::Uri("http://example.com".into())), Err(Error::BadLink(m)) if m.contains("svg")));
}

// ---- opacity resources ---------------------------------------------------------------------------------

fn object_ids(bytes: &[u8]) -> Vec<u32> {
    let mut v: Vec<u32> = load(bytes).objects.keys().map(|k| k.0).collect();
    v.sort_unstable();
    v
}

#[test]
fn a_document_without_opacity_has_no_extgstate() {
    let mut d = Document::new();
    d.add_svg(svg(r#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill="red" stroke="blue"/></svg>"#), 50.0);
    let bytes = d.render().unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("ExtGState"));
    assert!(!String::from_utf8_lossy(&bytes).contains("/GS"));
}

/// The same blocks with and without opacity: every object the plain document has keeps its id, and the
/// `ExtGState` objects are numbered after the outline items.
#[test]
fn extgstate_objects_follow_the_outline_items_and_no_id_moves() {
    let build = |opacity: bool| {
        let (a, b) = if opacity { (r#" fill-opacity="0.5""#, r#" stroke-opacity="0.25""#) } else { ("", "") };
        let mut d = Document::new();
        d.add_bookmark("One", 1);
        d.add_bookmark("Two", 2);
        d.add_text("see page two", Font::Helvetica, 12.0);
        d.link_last(Link::Uri("https://example.com".into())).unwrap();
        d.add_svg(svg(&format!(r#"<svg viewBox="0 0 10 10"><rect width="5" height="5"{a}/></svg>"#)), 50.0);
        d.add_page_break();
        d.add_svg(svg(&format!(r#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill="none" stroke="red"{b}/></svg>"#)), 50.0);
        d.add_page_break();
        // The first pair again: the same state, not a new one.
        d.add_svg(svg(&format!(r#"<svg viewBox="0 0 10 10"><rect width="9" height="9"{a}/></svg>"#)), 50.0);
        d.render().unwrap()
    };
    let plain = build(false);
    let with = build(true);
    check("gs_ids_plain", &plain);
    check("gs_ids", &with);
    let (p, w) = (object_ids(&plain), object_ids(&with));
    let top = *p.last().unwrap();
    assert_eq!(p.len() as u32, top, "ids are contiguous");
    assert_eq!(&w[..p.len()], &p[..], "no existing object id moves");
    assert_eq!(w[p.len()..], [top + 1, top + 2], "two distinct pairs, numbered after the outline items");

    let doc = load(&with);
    let gs = |n: u32| -> Vec<(String, u32)> {
        let page = page_dict(&doc, n);
        let res = deref(&doc, page.get(b"Resources").unwrap()).as_dict().unwrap().clone();
        match res.get(b"ExtGState") {
            Ok(e) => e.as_dict().unwrap().iter().map(|(k, v)| (String::from_utf8(k.clone()).unwrap(), v.as_reference().unwrap().0)).collect(),
            Err(_) => Vec::new(),
        }
    };
    // Numbered in order of first use across the document; a page lists only the ones it uses.
    assert_eq!(gs(1), [("GS1".to_string(), top + 1)]);
    assert_eq!(gs(2), [("GS2".to_string(), top + 2)]);
    assert_eq!(gs(3), [("GS1".to_string(), top + 1)]);
    for (id, ca, cap) in [(top + 1, 0.5, 1.0), (top + 2, 1.0, 0.25)] {
        let o = doc.get_object((id, 0)).unwrap().as_dict().unwrap();
        assert_eq!(o.get(b"Type").unwrap().as_name().unwrap(), b"ExtGState");
        assert!(near(f(o.get(b"ca").unwrap()), ca) && near(f(o.get(b"CA").unwrap()), cap), "{o:?}");
    }
    assert!(all(&doc, 1, "re").len() == 1);
    let names: Vec<Object> = ops(&doc, 1).into_iter().filter(|o| o.operator == "gs").flat_map(|o| o.operands).collect();
    assert_eq!(names, [Object::Name(b"GS1".to_vec())]);
}

#[test]
fn distinct_opacity_pairs_are_limited_to_256() {
    let doc_with = |n: usize| {
        let rects: String = (1..=n).map(|k| format!(r#"<rect width="1" height="1" fill-opacity="{}"/>"#, k as f64 / 1000.0)).collect();
        let mut d = Document::new();
        d.add_svg(svg(&format!(r#"<svg viewBox="0 0 10 10">{rects}</svg>"#)), 50.0);
        d
    };
    let bytes = doc_with(256).render().unwrap();
    check("gs_256", &bytes);
    let n_objects = object_ids(&bytes).len();
    assert_eq!(load(&bytes).objects.iter().filter(|(_, o)| o.as_dict().is_ok_and(|d| d.get(b"Type").is_ok_and(|t| t.as_name().is_ok_and(|n| n == b"ExtGState")))).count(), 256);
    assert!(n_objects > 256);
    match doc_with(257).render() {
        Err(Error::TooLarge(m)) => assert!(m.contains("256"), "{m}"),
        other => panic!("expected TooLarge, got {:?}", other.map(|b| b.len())),
    }
    // The same pair used again does not count.
    let rects = r#"<rect width="1" height="1" fill-opacity="0.5"/>"#.repeat(1000);
    let mut d = Document::new();
    d.add_svg(svg(&format!(r#"<svg viewBox="0 0 10 10">{rects}</svg>"#)), 50.0);
    assert!(d.render().is_ok());
}

#[test]
fn opacity_pairs_are_shared_between_blocks_and_pages() {
    let mut d = Document::new();
    for _ in 0..3 {
        d.add_svg(svg(r#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill-opacity="0.5"/></svg>"#), 400.0);
    }
    let bytes = d.render().unwrap();
    check("gs_shared", &bytes);
    let n = load(&bytes).objects.values().filter(|o| o.as_dict().is_ok_and(|d| d.get(b"ca").is_ok())).count();
    assert_eq!(n, 1);
}

// ---- limits --------------------------------------------------------------------------------------------

#[test]
fn the_content_cap_fails_an_svg_with_too_large() {
    let rects = r#"<rect width="1" height="1" fill="red" stroke="blue"/>"#.repeat(2000);
    let s = svg(&format!(r#"<svg viewBox="0 0 10 10">{rects}</svg>"#));
    let uncapped = {
        let mut d = Document::new();
        d.add_svg(s.clone(), 100.0);
        d.render().unwrap()
    };
    check("capped_ok", &uncapped);
    let mut limits = Limits::default();
    limits.max_content_bytes = 4096;
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    d.add_svg(s.clone(), 100.0);
    assert!(matches!(d.render(), Err(Error::TooLarge(_))));
    // Even a tiny cap: the box alone does not fit.
    limits.max_content_bytes = 20;
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    d.add_svg(s, 100.0);
    assert!(matches!(d.render(), Err(Error::TooLarge(_))));
}

// ---- rejection -----------------------------------------------------------------------------------------

fn wrap(body: &str) -> String {
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\">\n{body}</svg>")
}

#[test]
fn every_rejected_element_is_named_with_its_line() {
    for el in [
        "style", "image", "filter", "mask", "pattern", "marker", "symbol", "switch",
        "foreignObject", "script", "a", "tspan", "textPath", "animate", "animateMotion", "animateTransform", "set", "svg", "stop", "view",
        "cursor", "font", "glyph", "feBlend", "mpath",
    ] {
        let m = bad(&wrap(&format!("<{el}/>\n")));
        assert!(m.contains(&format!("<{el}>")) && m.starts_with("line 2:"), "{el}: {m}");
    }
}

#[test]
fn every_rejected_property_names_itself_and_its_line() {
    let cases: &[(&str, &[&str])] = &[
        (r#"<rect width="5" height="5" fill="url(#g)"/>"#, &["fill", "names no element"]),
        (r#"<rect width="5" height="5" stroke="url(#g)"/>"#, &["stroke", "names no element"]),
        (r#"<rect width="5" height="5" stroke-width="2em"/>"#, &["stroke-width", "em"]),
        (r#"<rect width="5" height="5" stroke-width="10%"/>"#, &["stroke-width", "%"]),
        (r#"<rect width="5" height="5" stroke-width="-1"/>"#, &["stroke-width", "negative"]),
        (r#"<rect width="5" height="5" stroke-miterlimit="0"/>"#, &["stroke-miterlimit"]),
        (r#"<rect width="5" height="5" stroke-linecap="triangle"/>"#, &["stroke-linecap"]),
        (r#"<rect width="5" height="5" stroke-linejoin="arcs"/>"#, &["stroke-linejoin"]),
        (r#"<rect width="5" height="5" fill-rule="even"/>"#, &["fill-rule"]),
        (r##"<rect width="5" height="5" fill="#12"/>"##, &["fill"]),
        (r#"<rect width="5" height="5" fill="rgb(1,2)"/>"#, &["fill", "rgb"]),
        (r#"<rect width="5" height="5" fill="hsl(1,2%,3%)"/>"#, &["fill"]),
        (r#"<rect width="5" height="5" fill-opacity="x"/>"#, &["fill-opacity"]),
        (r#"<rect width="5" height="5" opacity="1" display="grid"/>"#, &["display"]),
        (r#"<rect width="5" height="5" clip-path="url(#c)"/>"#, &["clip-path"]),
        (r#"<rect width="5" height="5" mask="url(#c)"/>"#, &["mask"]),
        (r#"<rect width="5" height="5" filter="url(#c)"/>"#, &["filter"]),
        (r#"<path d="M0 0L1 1" marker-start="url(#m)"/>"#, &["marker-start"]),
        (r#"<rect width="5" height="5" style="stroke:url(#g)"/>"#, &["stroke", "names no element"]),
        (r#"<rect width="5" height="5" style="mask:url(#m)"/>"#, &["style", "mask"]),
        (r#"<rect width="5" height="5" style="fill"/>"#, &["style"]),
        (r#"<rect width="5" height="5" onclick="x()"/>"#, &["onclick"]),
        (r#"<rect width="5" height="5" transform="skew(1)"/>"#, &["transform", "skew"]),
        (r#"<rect width="5" height="5" transform="rotate(1 2)"/>"#, &["transform", "rotate"]),
        (r#"<rect width="5" height="5" transform="translate(1,)"/>"#, &["transform"]),
        (r#"<text font-weight="heavy">a</text>"#, &["font-weight"]),
        (r#"<text text-anchor="center">a</text>"#, &["text-anchor"]),
        (r#"<text font-size="12pt-ish">a</text>"#, &["font-size"]),
        (r#"<text stroke="black">a</text>"#, &["stroked text"]),
        (r#"<g stroke="black"><text>a</text></g>"#, &["stroked text"]),
        (r#"<text>a<tspan>b</tspan></text>"#, &["tspan"]),
        (r#"<rect width="5" height="5" stroke="red" opacity="0.5"/>"#, &["opacity", "filled and stroked"]),
        (r#"<g opacity="0.5"><rect width="5" height="5"/></g>"#, &["opacity", "group"]),
        (r##"<use href="#a" opacity="0.5"/><rect id="a" width="1" height="1"/>"##, &["use", "opacity"]),
        (r#"<use href="http://example.com/a.svg#b"/>"#, &["use", "#id"]),
        (r#"<use href="a.svg"/>"#, &["use", "href"]),
        (r#"<use href="/etc/passwd"/>"#, &["use", "href"]),
        (r##"<use href="#missing"/>"##, &["use", "#missing"]),
        (r##"<rect width="5" height="5" href="#a"/>"##, &["href", "use"]),
        (r#"<rect id="a" width="5" height="5"/><rect id="a" width="5" height="5"/>"#, &["duplicate id", "\"a\""]),
        (r##"<g id="a"><use href="#a"/></g>"##, &["cycle"]),
        (r#"<path d="M 0 0 L 10"/>"#, &["path", "d:"]),
        (r#"<path d="L 0 0"/>"#, &["M"]),
        (r#"<path d="M 0 0 X 1 1"/>"#, &["path"]),
        (r#"<path d="M 0 0 A 1 1 0 2 0 5 5"/>"#, &["path"]),
        (r#"<rect width="-5" height="5"/>"#, &["rect", "width"]),
        (r#"<circle r="-1"/>"#, &["circle", "r:"]),
        (r#"<polyline points="1 2 3"/>"#, &["polyline", "points"]),
        (r#"<rect x="1e5" width="5" height="5"/>"#, &["rect", "out of range"]),
        (r#"<path d="M0 0L0 1e9"/>"#, &["path", "out of range"]),
        (r#"<rect width="5" height="5" stroke="red" stroke-dasharray="1 -2"/>"#, &["stroke-dasharray"]),
        (r#"<rect width="5" height="5" stroke="red" stroke-dasharray="0 0"/>"#, &["stroke-dasharray"]),
        (r#"<rect width="5" height="5" fill="NaN"/>"#, &["fill"]),
        (r#"<rect width="NaN" height="5"/>"#, &["width"]),
        (r#"<rect width="5" height="5" foo="bar"/>"#, &["unsupported attribute", "foo"]),
    ];
    for (body, want) in cases {
        let m = bad(&wrap(&format!("{body}\n")));
        assert!(m.starts_with("line 2:"), "{body}: {m}");
        for w in *want {
            assert!(m.contains(w), "{body}: `{m}` lacks `{w}`");
        }
    }
    // Line numbers follow the source.
    let m = bad("<svg viewBox=\"0 0 1 1\">\n\n\n<rect width=\"1\" height=\"1\" fill=\"url(#g)\"/></svg>");
    assert!(m.starts_with("line 4:"), "{m}");
}

#[test]
fn xml_level_rejections() {
    let cases: &[(&str, &[&str])] = &[
        (r#"<!DOCTYPE svg><svg viewBox="0 0 1 1"/>"#, &["DOCTYPE"]),
        (
            r#"<!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]><svg viewBox="0 0 1 1"><text>&b;</text></svg>"#,
            &["DOCTYPE"],
        ),
        (r#"<!DOCTYPE svg SYSTEM "http://example.com/x.dtd"><svg viewBox="0 0 1 1"/>"#, &["DOCTYPE"]),
        (r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg viewBox="0 0 1 1"><text>&x;</text></svg>"#, &["DOCTYPE"]),
        (r#"<svg viewBox="0 0 1 1"><text>&nbsp;</text></svg>"#, &["entity", "nbsp"]),
        (r#"<?xml version="1.0" encoding="ISO-8859-1"?><svg viewBox="0 0 1 1"/>"#, &["encoding"]),
        (r#"<svg xmlns="http://example.com/other" viewBox="0 0 1 1"/>"#, &["xmlns"]),
        (r#"<svg viewBox="0 0 1 1"><g></svg>"#, &["closing tag"]),
        (r#"<svg viewBox="0 0 1 1"><g/>"#, &["unclosed"]),
        (r#"<svg viewBox="0 0 1 1" viewBox="0 0 1 1"/>"#, &["duplicate attribute"]),
        (r#"<svg viewBox=0/>"#, &["quoted"]),
        (r#"<svg viewBox="0 0 1 1"/>text"#, &["text outside"]),
        (r#"<svg viewBox="0 0 1 1"/><svg viewBox="0 0 1 1"/>"#, &["second root"]),
        (r#"<html/>"#, &["root element"]),
        (r#""#, &["no root"]),
        (r#"<svg"#, &["unterminated"]),
    ];
    for (s, want) in cases {
        let m = bad(s);
        assert!(m.starts_with("line "), "{s}: {m}");
        for w in *want {
            assert!(m.contains(w), "{s}: `{m}` lacks `{w}`");
        }
    }
    // UTF-16 and invalid UTF-8.
    let mut utf16 = vec![0xFF, 0xFE];
    for c in r#"<svg viewBox="0 0 1 1"/>"#.encode_utf16() {
        utf16.extend(c.to_le_bytes());
    }
    assert!(matches!(Svg::parse(&utf16), Err(Error::BadSvg(m)) if m.contains("UTF-16")));
    assert!(matches!(Svg::parse(b"<svg viewBox=\"0 0 1 1\"><text>\xff</text></svg>"), Err(Error::BadSvg(m)) if m.contains("UTF-8")));
    // A BOM is fine.
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend(br#"<svg viewBox="0 0 1 1"/>"#);
    assert!(Svg::parse(&with_bom).is_ok());
}

#[test]
fn depth_32_is_accepted_and_33_is_not() {
    let nest = |n: usize| format!(r#"<svg viewBox="0 0 1 1">{}{}</svg>"#, "<g>".repeat(n - 1), "</g>".repeat(n - 1));
    assert!(Svg::parse(nest(32).as_bytes()).is_ok());
    let m = bad(&nest(33));
    assert!(m.contains("32"), "{m}");
}

#[test]
fn accepted_subset_parses() {
    let ok = r##"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<!-- a comment -->
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
     xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="100mm" height="50mm" viewBox="0 0 200 100"
     preserveAspectRatio="xMidYMid meet" version="1.1" inkscape:version="1.0">
  <title>t</title><desc>d</desc><metadata><x:y xmlns:x="urn:x"/></metadata>
  <sodipodi:namedview id="base"/>
  <defs>
    <path id="p" d="M0 0 h10 v10 h-10 z"/>
    <g id="tpl" fill="#369" stroke="rgb(10%,20%,30%)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"
       stroke-miterlimit="3" stroke-dasharray="4,2" stroke-dashoffset="1" fill-rule="evenodd" fill-opacity=".5" stroke-opacity="50%">
      <use xlink:href="#p"/>
    </g>
  </defs>
  <g transform="translate(10,10) rotate(15 5 5) scale(2) skewX(5) skewY(5) matrix(1 0 0 1 0 0)">
    <use href="#tpl" x="5" y="5"/>
    <rect x="1" y="1" width="30" height="20" rx="3" ry="2" class="a" data-k="v" style="fill:steelblue;stroke:#000"/>
    <circle cx="50" cy="50" r="10" color="red" fill="currentColor" shape-rendering="crispEdges"/>
    <ellipse cx="80" cy="50" rx="10" ry="5" display="inline"/>
    <line x1="0" y1="0" x2="10" y2="10" stroke="black"/>
    <polyline points="0,0 10,10 20,0" fill="none" stroke="black"/>
    <polygon points="0,0 10,10 20,0"/>
    <path d="M0 0 H 10 V 10 C 1 2 3 4 5 6 S 1 1 2 2 Q 3 3 4 4 T 5 5 A 5 5 0 0 1 10 10 Z m 1 1 l 1 1 z"/>
    <g display="none"><rect width="1" height="1"/></g>
    <text x="10" y="20" font-family="Courier New, monospace" font-size="12" font-weight="700" text-anchor="middle">Hello &amp; goodbye</text>
  </g>
</svg>"##;
    let s = Svg::parse(ok.as_bytes()).unwrap_or_else(|e| panic!("{e}"));
    assert!(near(s.width(), 283.465) && near(s.height(), 141.732), "{} x {}", s.width(), s.height());
    let mut d = Document::new();
    d.add_svg(s, 300.0);
    check("subset", &d.render().unwrap());
}

// ---- determinism and combination ---------------------------------------------------------------------------

#[test]
fn rendering_is_deterministic_and_a_clone_renders_the_same() {
    let s = svg(r#"<svg viewBox="0 0 100 100"><rect width="50" height="50" fill-opacity="0.3"/><text x="5" y="90">Hi</text></svg>"#);
    let build = |s: Svg| {
        let mut d = Document::new();
        d.add_svg(s, 120.0);
        d.render().unwrap()
    };
    let a = build(s.clone());
    assert_eq!(a, build(s.clone()));
    assert_eq!(a, build(svg(r#"<svg viewBox="0 0 100 100"><rect width="50" height="50" fill-opacity="0.3"/><text x="5" y="90">Hi</text></svg>"#)));
    let mut d = Document::new();
    d.add_svg(s.clone(), 120.0);
    let copy = d.clone();
    assert_eq!(d.render().unwrap(), copy.render().unwrap());
}

/// Text, a table and an image around a chart with every kind of element; `font` adds an embedded font.
fn everything(font: bool) -> Vec<u8> {
    let mut d = Document::new();
    let font = font.then(|| d.add_font(FONT.to_vec()).unwrap());
    d.add_bookmark("Report", 1);
    d.add_text("Charts", Font::HelveticaBold, 18.0);
    d.add_anchor("chart");
    d.add_svg(
        svg(
            r##"<svg width="300" height="150" viewBox="0 0 300 150">
              <rect x="0" y="0" width="300" height="150" fill="#f0f0f0" stroke="#999" stroke-dasharray="4 2"/>
              <g fill="steelblue" stroke="none"><rect x="20" y="60" width="30" height="80"/><rect x="70" y="30" width="30" height="110" fill-opacity="0.5"/>
              <rect x="120" y="90" width="30" height="50" rx="4"/></g>
              <path d="M20 140 L280 140" stroke="black" stroke-width="1.5" fill="none"/>
              <path d="M170 40 A40 40 0 1 1 250 40 A40 40 0 1 1 170 40 Z" fill="none" stroke="crimson" stroke-opacity="0.75" stroke-linecap="round"/>
              <text x="150" y="20" font-size="12" text-anchor="middle" font-weight="bold">Sales (a) \ b</text>
              <text x="280" y="145" font-family="monospace" font-size="8" text-anchor="end" fill="gray">end</text>
            </svg>"##,
        ),
        400.0,
    );
    d.link_last(Link::Uri("https://example.com/chart".into())).unwrap();
    match font {
        Some(f) => d.add_text("The chart above, in the added font.", f, 11.0),
        None => d.add_text("The chart above.", Font::Courier, 11.0),
    };
    d.add_table(Table { column_widths: vec![100.0, 100.0], header: Some(vec!["a".into(), "b".into()]), rows: vec![vec!["1".into(), "2".into()]; 5], font_size: 10.0 });
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    d.add_text("back to the chart", Font::Helvetica, 11.0);
    d.link_last(Link::Anchor("chart".into())).unwrap();
    d.render().unwrap()
}

#[test]
fn a_document_with_everything_is_conformant() {
    check("everything", &everything(false));
    // The Arlington models do not cover an embedded Type0 font (see links.rs), so qpdf alone checks it.
    qpdf("everything_font", &everything(true));
}

#[test]
fn gradients_write_shading_patterns_that_conform() {
    let bytes = one(
        r##"<svg viewBox="0 0 100 100">
        <linearGradient id="l"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="#00f"/><stop offset="1" stop-color="lime"/></linearGradient>
        <radialGradient id="r" gradientUnits="userSpaceOnUse" cx="50" cy="50" r="40" fx="45" fy="45"><stop offset="0" stop-color="white"/><stop offset="1" stop-color="black"/></radialGradient>
        <rect width="100" height="50" fill="url(#l)"/>
        <circle cx="50" cy="75" r="20" fill="url(#r)" stroke="url(#l)" stroke-width="4" fill-opacity="0.5"/></svg>"##,
        200.0,
    );
    check("gradients", &bytes);
    let d = load(&bytes);
    let page = page_dict(&d, 1);
    let res = match deref(&d, page.get(b"Resources").unwrap()) {
        Object::Dictionary(r) => r.clone(),
        o => panic!("{o:?}"),
    };
    let pats = match deref(&d, res.get(b"Pattern").expect("a /Pattern resource")) {
        Object::Dictionary(p) => p.clone(),
        o => panic!("{o:?}"),
    };
    // Three paints: the rect's fill, the circle's fill and the circle's stroke.
    assert_eq!(pats.len(), 3);
    let names: Vec<_> = pats.iter().map(|(k, _)| String::from_utf8_lossy(k).into_owned()).collect();
    assert_eq!(names, ["P1", "P2", "P3"]);
    let o = ops(&d, 1);
    assert_eq!(o.iter().filter(|o| o.operator == "scn").count(), 2);
    assert_eq!(o.iter().filter(|o| o.operator == "SCN").count(), 1);
    // The shading is inline: a stitching function for three stops, an exponential one for two.
    let text = String::from_utf8_lossy(&bytes).into_owned();
    assert!(text.contains("/FunctionType 3") && text.contains("/FunctionType 2"));
    assert!(text.contains("/ShadingType 2") && text.contains("/ShadingType 3"));
}

#[test]
fn a_document_without_a_gradient_has_no_pattern_resource() {
    let bytes = one(r#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill="red"/></svg>"#, 100.0);
    assert!(!String::from_utf8_lossy(&bytes).contains("/Pattern"));
}

#[test]
fn the_checker_walks_the_pattern_shading_and_function_models() {
    let bytes = one(
        r##"<svg viewBox="0 0 10 10"><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><rect width="5" height="5" fill="url(#g)"/></svg>"##,
        100.0,
    );
    assert!(common::arlington_errors(&bytes).is_empty());
    // Same-length corruptions inside the pattern, its shading and its function must each be reported.
    for (from, to, key) in [
        ("/Extend [true true]", "/Extend [true 1111]", "Extend"),
        ("/ShadingType 2", "/ShadingType /2", "ShadingType"),
        ("/PatternType 2", "/PatternType /2", "PatternType"),
        ("/FunctionType 2", "/FunctionTypX 2", "FunctionType"),
        ("/N 1 ", "/N /1", "N"),
    ] {
        let at = bytes.windows(from.len()).position(|w| w == from.as_bytes()).unwrap_or_else(|| panic!("{from} not found"));
        let mut mutated = bytes.clone();
        mutated[at..at + to.len()].copy_from_slice(to.as_bytes());
        let errs = common::arlington_errors(&mutated);
        assert!(errs.iter().any(|e| e.contains(key)), "{from}: {errs:?}");
    }
}
