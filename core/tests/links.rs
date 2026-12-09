//! Hyperlinks and bookmarks (`Link`, `Document::link_last`, `add_anchor`, `add_bookmark`): validation, where
//! markers resolve, link geometry, the outline tree, limits and determinism. PDFs are read back with lopdf.

use lopdf::{Dictionary, Object};
use pdfgen_core::{Document, Error, Font, Image, Link, Table};
use std::path::PathBuf;
use std::process::Command;

mod common;

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");

fn qpdf(name: &str, bytes: &[u8]) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("links_{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let r = Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check failed for {name}: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
}

/// Arlington conformance plus `qpdf --check`.
fn check(name: &str, bytes: &[u8]) {
    common::assert_conformant(&format!("links_{name}"), bytes);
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

fn deref<'a>(d: &'a lopdf::Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(id) => d.get_object(*id).unwrap(),
        o => o,
    }
}

/// The link annotations of 1-based page `n`.
fn annots(d: &lopdf::Document, n: u32) -> Vec<Dictionary> {
    let page = d.get_object(d.get_pages()[&n]).unwrap().as_dict().unwrap();
    match page.get(b"Annots") {
        Ok(a) => a.as_array().unwrap().iter().map(|r| deref(d, r).as_dict().unwrap().clone()).collect(),
        Err(_) => Vec::new(),
    }
}

/// `(page number, y)` of an `[page /XYZ 0 y null]` destination.
fn dest(d: &lopdf::Document, o: &Object) -> (u32, f32) {
    let a = o.as_array().unwrap();
    let id = a[0].as_reference().unwrap();
    let page = d.get_pages().into_iter().find(|(_, p)| *p == id).expect("destination names a page").0;
    assert_eq!(a[1].as_name().unwrap(), b"XYZ");
    assert!(matches!(a[4], Object::Null));
    (page, f(&a[3]))
}

fn rect(a: &Dictionary) -> [f32; 4] {
    let r = a.get(b"Rect").unwrap().as_array().unwrap();
    [f(&r[0]), f(&r[1]), f(&r[2]), f(&r[3])]
}

fn quads(a: &Dictionary) -> Vec<[f32; 8]> {
    let q: Vec<f32> = a.get(b"QuadPoints").unwrap().as_array().unwrap().iter().map(f).collect();
    assert_eq!(q.len() % 8, 0);
    q.chunks(8).map(|c| c.try_into().unwrap()).collect()
}

fn uri(a: &Dictionary) -> String {
    let act = a.get(b"A").unwrap().as_dict().unwrap();
    assert_eq!(act.get(b"S").unwrap().as_name().unwrap(), b"URI");
    String::from_utf8(act.get(b"URI").unwrap().as_str().unwrap().to_vec()).unwrap()
}

fn text_of(o: &Object) -> String {
    let b = o.as_str().unwrap();
    if b.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = b[2..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16(&u).unwrap()
    } else {
        String::from_utf8(b.to_vec()).unwrap()
    }
}

fn words(n: usize) -> String {
    "word ".repeat(n)
}

fn uri_link(u: &str) -> Link {
    Link::Uri(u.into())
}

fn anchor_link(n: &str) -> Link {
    Link::Anchor(n.into())
}

#[test]
fn a_document_without_links_or_bookmarks_has_no_navigation_objects() {
    let mut d = Document::new();
    d.add_text("plain", Font::Helvetica, 12.0);
    let b = d.render().unwrap();
    let s = String::from_utf8_lossy(&b);
    for key in ["/Annots", "/Outlines", "/PageMode", "/Subtype /Link"] {
        assert!(!s.contains(key), "{key} in a plain document");
    }
}

#[test]
fn a_wrapped_text_block_is_one_annotation_with_a_quad_per_line() {
    let mut d = Document::new();
    d.add_text(&words(80), Font::Helvetica, 12.0);
    d.link_last(uri_link("https://example.com/a?b=c")).unwrap();
    let bytes = d.render().unwrap();
    check("text", &bytes);
    let doc = load(&bytes);
    let a = annots(&doc, 1);
    assert_eq!(a.len(), 1);
    assert_eq!(uri(&a[0]), "https://example.com/a?b=c");
    let q = quads(&a[0]);
    assert!(q.len() >= 3, "80 words wrap to several lines, got {}", q.len());
    // First line box: top at the top margin (842 - 50), one line pitch (12 * 1.2) tall, from x = 50.
    assert!(near(q[0][0], 50.0) && near(q[0][1], 792.0) && near(q[0][5], 792.0 - 14.4));
    // The next line box starts where the previous one ends.
    assert!(near(q[1][1], q[0][5]));
    let r = rect(&a[0]);
    assert!(near(r[0], 50.0) && near(r[3], 792.0));
    assert!(near(r[1], q.last().unwrap()[5]));
    assert!(r[2] > 100.0 && r[2] <= 545.01);
}

#[test]
fn a_block_that_crosses_a_page_gets_an_annotation_on_each_page() {
    let mut d = Document::new();
    d.add_text(&words(2000), Font::Helvetica, 12.0);
    d.link_last(uri_link("http://example.com")).unwrap();
    let bytes = d.render().unwrap();
    check("two_pages", &bytes);
    let doc = load(&bytes);
    let pages = doc.get_pages().len() as u32;
    assert!(pages >= 2);
    for n in 1..=pages {
        assert_eq!(annots(&doc, n).len(), 1, "page {n}");
    }
    // A continued block starts again at the top margin on page 2, and page 1 stays inside the margins.
    let on_two = quads(&annots(&doc, 2)[0]);
    assert!(near(on_two[0][1], 792.0), "page 2 starts at the top: {:?}", on_two[0]);
    let on_one = quads(&annots(&doc, 1)[0]);
    assert!(on_one.last().unwrap()[5] >= 49.99, "{:?}", on_one.last());
}

#[test]
fn an_image_link_covers_the_drawn_rectangle() {
    let mut d = Document::new();
    d.add_image(Image::rgb(2, 2, vec![0; 12]).unwrap(), 100.0);
    d.link_last(uri_link("mailto:a@example.com")).unwrap();
    let bytes = d.render().unwrap();
    check("image", &bytes);
    let a = annots(&load(&bytes), 1);
    let r = rect(&a[0]);
    assert!(near(r[0], 50.0) && near(r[1], 692.0) && near(r[2], 150.0) && near(r[3], 792.0), "{r:?}");
    assert_eq!(quads(&a[0]).len(), 1);
}

#[test]
fn a_custom_font_block_is_measured_with_its_own_widths() {
    let mut d = Document::new();
    let font = d.add_font(FONT.to_vec()).unwrap();
    d.add_text("abc abc", font, 12.0);
    d.link_last(uri_link("https://example.com")).unwrap();
    let bytes = d.render().unwrap();
    qpdf("custom_font", &bytes);
    let a = annots(&load(&bytes), 1);
    let q = quads(&a[0]);
    assert_eq!(q.len(), 1);
    assert!(q[0][2] > q[0][0]);
}

#[test]
fn an_anchor_before_content_that_starts_a_page_points_at_that_page() {
    let mut d = Document::new();
    // At 400 pt one line fills a page, so the second block starts page 2.
    d.add_text("a", Font::Helvetica, 400.0);
    d.add_anchor("n");
    d.add_text("b", Font::Helvetica, 400.0);
    d.add_text("see n", Font::Helvetica, 12.0);
    d.link_last(anchor_link("n")).unwrap();
    let bytes = d.render().unwrap();
    check("anchor_new_page", &bytes);
    let doc = load(&bytes);
    let link = annots(&doc, 2).remove(0);
    let (page, y) = dest(&doc, link.get(b"Dest").unwrap());
    assert_eq!(page, 2);
    assert!(near(y, 792.0), "{y}");
}

#[test]
fn an_anchor_before_a_page_break_points_at_the_next_content() {
    let mut d = Document::new();
    d.add_text("x", Font::Helvetica, 12.0);
    d.add_anchor("p");
    d.add_page_break();
    d.add_text("y", Font::Helvetica, 12.0);
    d.add_text("go", Font::Helvetica, 12.0);
    d.link_last(anchor_link("p")).unwrap();
    let bytes = d.render().unwrap();
    check("anchor_page_break", &bytes);
    let doc = load(&bytes);
    let link = annots(&doc, 2).remove(0);
    let (page, y) = dest(&doc, link.get(b"Dest").unwrap());
    assert_eq!(page, 2);
    assert!(near(y, 792.0), "{y}");
}

#[test]
fn an_anchor_at_the_end_points_at_the_current_position_and_forward_links_resolve() {
    let mut d = Document::new();
    d.add_text("g", Font::Helvetica, 400.0);
    d.link_last(anchor_link("end")).unwrap();
    d.add_anchor("end");
    let bytes = d.render().unwrap();
    check("anchor_end", &bytes);
    let doc = load(&bytes);
    let link = annots(&doc, 1).remove(0);
    let (page, y) = dest(&doc, link.get(b"Dest").unwrap());
    // 792 - one 480 pt line - the 160 pt paragraph gap.
    assert_eq!(page, 1);
    assert!(near(y, 152.0), "{y}");
}

#[test]
fn an_anchor_before_a_table_points_at_its_top_and_a_backward_link_resolves() {
    let mut d = Document::new();
    d.add_text("intro", Font::Helvetica, 12.0);
    d.add_anchor("t");
    d.add_table(Table { column_widths: vec![100.0, 100.0], header: Some(vec!["a".into(), "b".into()]), rows: vec![vec!["1".into(), "2".into()]], font_size: 10.0 });
    d.add_text("back to the table", Font::Helvetica, 12.0);
    d.link_last(anchor_link("t")).unwrap();
    let bytes = d.render().unwrap();
    check("anchor_table", &bytes);
    let doc = load(&bytes);
    let link = annots(&doc, 1).remove(0);
    let (page, y) = dest(&doc, link.get(b"Dest").unwrap());
    // 792 - one 14.4 pt line - the 4.8 pt paragraph gap.
    assert_eq!(page, 1);
    assert!(near(y, 772.8), "{y}");
}

#[test]
fn uri_rules() {
    let ok = ["http://a", "https://example.com/a?b=c#d", "HTTP://A", "MailTo:a@b.c", "mailto:a@b.c", "http://a/(b)\\c"];
    for u in ok {
        let mut d = Document::new();
        d.add_text("x", Font::Helvetica, 12.0);
        d.link_last(uri_link(u)).unwrap_or_else(|e| panic!("{u}: {e}"));
    }
    let long_ok = format!("http://{}", "a".repeat(2048 - 7));
    let long_bad = format!("http://{}", "a".repeat(2048 - 6));
    let bad = [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/plain,x",
        "example.com",
        "http:",
        "",
        "http://a b",
        "http://caf\u{e9}",
        "http://a\tb",
        "http://a\nb",
        "JaVaScRiPt:alert(1)",
        " javascript:alert(1)",
        "\0javascript:alert(1)",
        "%6Aavascript:alert(1)",
        "java\tscript:alert(1)",
        "vbscript:msgbox(1)",
        long_bad.as_str(),
    ];
    for u in bad {
        let mut d = Document::new();
        d.add_text("x", Font::Helvetica, 12.0);
        assert!(matches!(d.link_last(uri_link(u)), Err(Error::BadLink(_))), "{u:?}");
    }
    let mut d = Document::new();
    d.add_text("x", Font::Helvetica, 12.0);
    d.link_last(uri_link(&long_ok)).unwrap();
}

#[test]
fn a_uri_with_parentheses_and_a_backslash_reads_back_unchanged() {
    let mut d = Document::new();
    d.add_text("x", Font::Helvetica, 12.0);
    d.link_last(uri_link("http://a/(b)\\c")).unwrap();
    let bytes = d.render().unwrap();
    check("uri_escape", &bytes);
    assert_eq!(uri(&annots(&load(&bytes), 1)[0]), "http://a/(b)\\c");
}

#[test]
fn link_last_rejects_what_it_cannot_link_and_changes_nothing() {
    let mut d = Document::new();
    assert!(matches!(d.link_last(uri_link("http://a")), Err(Error::BadLink(_))), "no block");
    d.add_page_break();
    assert!(matches!(d.link_last(uri_link("http://a")), Err(Error::BadLink(_))), "page break");
    d.add_table(Table { column_widths: vec![50.0], header: None, rows: vec![vec!["a".into()]], font_size: 10.0 });
    assert!(matches!(d.link_last(uri_link("http://a")), Err(Error::BadLink(_))), "table");
    d.add_anchor("a");
    assert!(matches!(d.link_last(anchor_link("a")), Err(Error::BadLink(_))), "anchor");
    d.add_text("x", Font::Helvetica, 12.0);
    assert!(matches!(d.link_last(anchor_link("bad name")), Err(Error::BadLink(_))), "bad anchor name");
    d.link_last(uri_link("http://a")).unwrap();
    assert!(matches!(d.link_last(uri_link("http://b")), Err(Error::BadLink(_))), "second link");
    let before = d.render().unwrap();
    assert!(String::from_utf8_lossy(&before).contains("http://a"));
    assert!(!String::from_utf8_lossy(&before).contains("http://b"));
}

#[test]
fn bad_anchors_fail_render() {
    let names = |a: &[&str]| {
        let mut d = Document::new();
        for n in a {
            d.add_anchor(n);
        }
        d.add_text("x", Font::Helvetica, 12.0);
        d.render()
    };
    assert!(names(&["a", "b"]).is_ok());
    assert!(matches!(names(&["a", "a"]), Err(Error::BadLink(m)) if m.contains("twice")));
    assert!(matches!(names(&[""]), Err(Error::BadLink(_))));
    assert!(matches!(names(&["a b"]), Err(Error::BadLink(_))));
    assert!(names(&[&"a".repeat(64)]).is_ok());
    assert!(matches!(names(&[&"a".repeat(65)]), Err(Error::BadLink(_))));

    let mut d = Document::new();
    d.add_text("x", Font::Helvetica, 12.0);
    d.link_last(anchor_link("missing")).unwrap();
    assert!(matches!(d.render(), Err(Error::BadLink(m)) if m.contains("missing")));
}

/// `A(B,C(D)),E` for the outline tree, checking `/Parent`, `/Prev` and `/Last` along the way.
fn outline(doc: &lopdf::Document) -> (String, i64) {
    let cat = doc.catalog().unwrap();
    assert_eq!(cat.get(b"PageMode").unwrap().as_name().unwrap(), b"UseOutlines");
    let root_ref = cat.get(b"Outlines").unwrap().as_reference().unwrap();
    let root = doc.get_object(root_ref).unwrap().as_dict().unwrap();
    fn walk(doc: &lopdf::Document, parent: lopdf::ObjectId, first: &Object, last: &Object) -> String {
        let mut out = Vec::new();
        let mut cur = first.as_reference().unwrap();
        let mut prev: Option<lopdf::ObjectId> = None;
        loop {
            let d = doc.get_object(cur).unwrap().as_dict().unwrap();
            assert_eq!(d.get(b"Parent").unwrap().as_reference().unwrap(), parent);
            assert_eq!(d.get(b"Prev").ok().map(|p| p.as_reference().unwrap()), prev);
            let mut s = text_of(d.get(b"Title").unwrap());
            if let Ok(f) = d.get(b"First") {
                s.push_str(&format!("({})", walk(doc, cur, f, d.get(b"Last").unwrap())));
                assert!(d.get(b"Count").unwrap().as_i64().unwrap() > 0, "an item with children is open");
            } else {
                assert!(d.get(b"Count").is_err());
            }
            out.push(s);
            match d.get(b"Next") {
                Ok(n) => {
                    prev = Some(cur);
                    cur = n.as_reference().unwrap();
                }
                Err(_) => {
                    assert_eq!(last.as_reference().unwrap(), cur, "/Last is the final sibling");
                    break;
                }
            }
        }
        out.join(",")
    }
    (walk(doc, root_ref, root.get(b"First").unwrap(), root.get(b"Last").unwrap()), root.get(b"Count").unwrap().as_i64().unwrap())
}

#[test]
fn nested_bookmarks_form_the_outline_tree() {
    let mut d = Document::new();
    for (t, l) in [("A", 1), ("B", 2), ("C", 2), ("D", 3), ("E", 1)] {
        d.add_bookmark(t, l);
        d.add_text(t, Font::Helvetica, 12.0);
    }
    let bytes = d.render().unwrap();
    check("outline", &bytes);
    let doc = load(&bytes);
    let (tree, count) = outline(&doc);
    assert_eq!(tree, "A(B,C(D)),E");
    assert_eq!(count, 5);
    // A has three open descendants, C one.
    let find = |title: &str| {
        doc.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.get(b"Title").is_ok_and(|t| text_of(t) == title)).unwrap().clone()
    };
    assert_eq!(find("A").get(b"Count").unwrap().as_i64().unwrap(), 3);
    assert_eq!(find("C").get(b"Count").unwrap().as_i64().unwrap(), 1);
}

#[test]
fn bookmarks_point_at_the_page_and_top_of_their_content_and_titles_round_trip() {
    let mut d = Document::new();
    d.add_bookmark("One", 1);
    d.add_text("a", Font::Helvetica, 400.0);
    d.add_bookmark("Caf\u{e9} \u{1F389} (2)", 1);
    d.add_text("b", Font::Helvetica, 400.0);
    let bytes = d.render().unwrap();
    check("bookmark_dest", &bytes);
    let doc = load(&bytes);
    let items: Vec<_> = doc.objects.values().filter_map(|o| o.as_dict().ok()).filter(|d| d.get(b"Title").is_ok()).collect();
    assert_eq!(items.len(), 2);
    let by = |t: &str| items.iter().find(|d| text_of(d.get(b"Title").unwrap()) == t).unwrap_or_else(|| panic!("title {t}"));
    assert_eq!(dest(&doc, by("One").get(b"Dest").unwrap()), (1, 792.0));
    assert_eq!(dest(&doc, by("Caf\u{e9} \u{1F389} (2)").get(b"Dest").unwrap()), (2, 792.0));
}

#[test]
fn only_a_document_with_bookmarks_gets_outlines() {
    let mut d = Document::new();
    d.add_text("x", Font::Helvetica, 12.0);
    d.link_last(uri_link("http://a")).unwrap();
    let s = String::from_utf8_lossy(&d.render().unwrap()).into_owned();
    assert!(s.contains("/Subtype /Link"));
    assert!(!s.contains("/Outlines") && !s.contains("/PageMode"));
}

#[test]
fn bad_bookmarks_fail_render() {
    let one = |t: &str, l: u8| {
        let mut d = Document::new();
        d.add_bookmark(t, l);
        d.add_text("x", Font::Helvetica, 12.0);
        d.render()
    };
    assert!(one("t", 1).is_ok());
    assert!(matches!(one("t", 2), Err(Error::BadBookmark(_))), "first level must be 1");
    assert!(matches!(one("t", 0), Err(Error::BadBookmark(_))));
    assert!(matches!(one("t", 9), Err(Error::BadBookmark(_))));
    assert!(matches!(one("", 1), Err(Error::BadBookmark(_))));
    assert!(matches!(one("a\u{7}", 1), Err(Error::BadBookmark(_))));
    assert!(one("a\tb\nc", 1).is_ok());
    assert!(one(&"a".repeat(1024), 1).is_ok());
    assert!(matches!(one(&"a".repeat(1025), 1), Err(Error::BadBookmark(_))));

    let mut d = Document::new();
    for l in [1, 2, 3, 4, 5, 6, 7, 8] {
        d.add_bookmark("t", l);
    }
    d.add_text("x", Font::Helvetica, 12.0);
    assert!(d.render().is_ok(), "levels 1 to 8 nest");

    let mut d = Document::new();
    d.add_bookmark("a", 1);
    d.add_bookmark("b", 3);
    d.add_text("x", Font::Helvetica, 12.0);
    assert!(matches!(d.render(), Err(Error::BadBookmark(m)) if m.contains("bookmark 2")), "a jump is not clamped");
}

/// Smallest `max_content_bytes` at which `d` renders.
fn min_cap(d: &Document) -> usize {
    let ok = |cap: usize| {
        let mut d = d.clone();
        let mut l = d.limits();
        l.max_content_bytes = cap;
        d.set_limits(l).unwrap();
        d.render().is_ok()
    };
    let (mut lo, mut hi) = (1usize, 8 << 20);
    assert!(ok(hi));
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
fn annotations_and_bookmarks_count_against_the_content_cap() {
    let mut plain = Document::new();
    plain.add_text(&words(400), Font::Helvetica, 12.0);
    let base = min_cap(&plain);

    let mut linked = plain.clone();
    linked.link_last(uri_link("https://example.com/")).unwrap();
    assert!(min_cap(&linked) > base, "a link costs bytes under the cap");

    let mut marked = plain.clone();
    marked.add_bookmark("a bookmark", 1);
    marked.add_text("x", Font::Helvetica, 12.0);
    let mut unmarked = plain.clone();
    unmarked.add_text("x", Font::Helvetica, 12.0);
    assert!(min_cap(&marked) > min_cap(&unmarked), "a bookmark costs bytes under the cap");

    let mut capped = linked.clone();
    let mut l = capped.limits();
    l.max_content_bytes = base;
    capped.set_limits(l).unwrap();
    assert!(matches!(capped.render(), Err(Error::TooLarge(_))));
}

#[test]
fn the_cap_charges_the_bytes_that_are_written_not_the_input_length() {
    let titled = |t: &str| {
        let mut d = Document::new();
        d.add_bookmark(t, 1);
        d.add_text("x", Font::Helvetica, 12.0);
        min_cap(&d)
    };
    // A title with a newline is written as UTF-16BE hex, four bytes per character, against one for ASCII.
    let plain = titled(&"a".repeat(1000));
    let hex = titled(&format!("{}\n", "a".repeat(999)));
    assert!(hex >= plain + 2900, "hex title {hex} vs ASCII title {plain}");

    let linked = |u: &str| {
        let mut d = Document::new();
        d.add_text("x", Font::Helvetica, 12.0);
        d.link_last(uri_link(u)).unwrap();
        min_cap(&d)
    };
    // Each parenthesis is written with a backslash, so a URI of them is twice as long in the file.
    let plain = linked(&format!("http:{}", "a".repeat(500)));
    let escaped = linked(&format!("http:{}", "(".repeat(500)));
    assert!(escaped >= plain + 450, "escaped uri {escaped} vs plain uri {plain}");
}

#[test]
fn the_checker_rejects_a_null_where_a_destination_needs_a_name() {
    let mut d = Document::new();
    d.add_bookmark("t", 1);
    d.add_text("x", Font::Helvetica, 12.0);
    d.link_last(uri_link("http://a")).unwrap();
    let good = d.render().unwrap();
    assert!(common::arlington_errors(&good).is_empty());

    let swap = |from: &[u8], to: &[u8]| {
        assert_eq!(from.len(), to.len());
        let at = good.windows(from.len()).position(|w| w == from).expect("pattern in the PDF");
        let mut b = good.clone();
        b[at..at + from.len()].copy_from_slice(to);
        common::arlington_errors(&b)
    };
    // The destination type `/XYZ` replaced by a null of the same length: the xref stays valid.
    let errs = swap(b"/XYZ", b"null");
    assert!(errs.iter().any(|e| e.contains("Dest/1")), "{errs:?}");
}

#[test]
fn rendering_is_deterministic_and_a_clone_keeps_its_links() {
    let mut d = Document::new();
    d.add_bookmark("t", 1);
    d.add_text("x", Font::Helvetica, 12.0);
    d.link_last(uri_link("http://a")).unwrap();
    let c = d.clone();
    let a = d.render().unwrap();
    assert_eq!(a, d.render().unwrap());
    assert_eq!(a, c.render().unwrap());
    assert!(String::from_utf8_lossy(&a).contains("http://a"));
}

/// The file with `/F` set to `flags` on every link annotation, rewritten by lopdf.
fn with_flags(bytes: &[u8], flags: i64) -> Vec<u8> {
    let mut d = load(bytes);
    let mut n = 0;
    for o in d.objects.values_mut() {
        if let Object::Dictionary(a) = o {
            if a.get(b"Subtype").and_then(|s| s.as_name()).is_ok_and(|s| s == b"Link") {
                a.set("F", Object::Integer(flags));
                n += 1;
            }
        }
    }
    assert!(n > 0, "the document has a link annotation");
    let mut out = Vec::new();
    d.save_to(&mut out).unwrap();
    out
}

/// The model's `F` rule chains clauses conditioned on a version (`fn:IsPDFVersion(1.1, ...) && ...`). Under PDF 2.0
/// only the `fn:SinceVersion(1.7, bits 11 to 32 clear)` clause applies, and the others are not violated: the
/// Print flag PDF/A needs passes, and a reserved bit is still reported.
#[test]
fn the_arlington_checker_accepts_the_print_flag_and_reports_a_reserved_bit() {
    let mut d = Document::new();
    d.add_text("link", Font::Helvetica, 12.0);
    d.link_last(uri_link("https://example.com/")).unwrap();
    let b = d.render().unwrap();
    assert_eq!(common::arlington_errors(&b), Vec::<String>::new(), "no /F at all is fine");
    // The rewrite by lopdf alone does not change the verdict, so a failure below is the flag's.
    let print = with_flags(&b, 4);
    assert_eq!(common::arlington_errors(&print), Vec::<String>::new(), "/F 4 (Print) conforms");
    let hidden_print = with_flags(&b, 2 | 4);
    assert_eq!(common::arlington_errors(&hidden_print), Vec::<String>::new(), "bits 1 to 10 are defined, so the model does not object (PDF/A does, and veraPDF checks it)");
    let reserved = with_flags(&b, 4 | 1 << 10);
    let errs = common::arlington_errors(&reserved);
    assert!(errs.iter().any(|e| e.contains("/F") && e.contains("AnnotLink")), "a reserved bit must be reported: {errs:?}");
}
