//! Headers, footers and page numbers (`Band`, `HeaderFooter`, `Document::set_header_footer`): validation,
//! placeholders, positions read back with lopdf, overlap, added fonts, limits and determinism.

use lopdf::content::Content;
use lopdf::Object;
use pdfgen_core::{Block, Document, Error, Font, FontRef, HeaderFooter, Image, Table};
use std::path::PathBuf;
use std::process::Command;

mod common;

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");
const HEADER_Y: f64 = 812.0;
const FOOTER_Y: f64 = 30.0;

/// A document of `n` pages with built-in fonts only (so Arlington can check it).
fn pages(n: usize) -> Document {
    let mut d = Document::new();
    for i in 0..n {
        if i > 0 {
            d.add_page_break();
        }
        d.add_text(&format!("body {i}"), Font::Helvetica, 12.0);
    }
    d
}

fn hf(f: impl FnOnce(&mut HeaderFooter)) -> HeaderFooter {
    let mut h = HeaderFooter::default();
    f(&mut h);
    h
}

fn footer_center(t: &str) -> HeaderFooter {
    hf(|h| h.footer.center = Some(t.into()))
}

fn render_with(mut d: Document, h: HeaderFooter) -> Vec<u8> {
    d.set_header_footer(h).unwrap();
    d.render().unwrap()
}

fn qpdf(name: &str, bytes: &[u8]) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("headers_footers_{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let r = Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check failed for {name}: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
}

/// Arlington conformance plus `qpdf --check`.
fn check(name: &str, bytes: &[u8]) {
    common::assert_conformant(&format!("headers_footers_{name}"), bytes);
    qpdf(name, bytes);
}

fn load(bytes: &[u8]) -> lopdf::Document {
    lopdf::Document::load_mem(bytes).expect("lopdf loads the PDF")
}

fn num(o: &Object) -> f64 {
    match o {
        Object::Integer(i) => *i as f64,
        Object::Real(r) => f64::from(*r),
        other => panic!("expected a number, got {other:?}"),
    }
}

/// Every `Td` + `Tj` pair of each page: (x, y, shown bytes).
fn shown(bytes: &[u8]) -> Vec<Vec<(f64, f64, Vec<u8>)>> {
    let doc = load(bytes);
    doc.get_pages()
        .values()
        .map(|&id| {
            let content = Content::decode(&doc.get_page_content(id).unwrap()).unwrap();
            let (mut x, mut y) = (0.0, 0.0);
            let mut out = Vec::new();
            for op in &content.operations {
                match op.operator.as_str() {
                    "Td" => {
                        x = num(&op.operands[0]);
                        y = num(&op.operands[1]);
                    }
                    "Tj" => {
                        let Object::String(s, _) = &op.operands[0] else { panic!("Tj operand") };
                        out.push((x, y, s.clone()));
                    }
                    _ => {}
                }
            }
            out
        })
        .collect()
}

/// The text of the header and footer lines of each page (every `Tj` at a band baseline), in drawing order.
fn band_texts(bytes: &[u8]) -> Vec<Vec<(f64, f64, String)>> {
    shown(bytes)
        .into_iter()
        .map(|p| {
            p.into_iter()
                .filter(|(_, y, _)| *y == HEADER_Y || *y == FOOTER_Y)
                .map(|(x, y, s)| (x, y, s.iter().map(|&b| b as char).collect()))
                .collect()
        })
        .collect()
}

fn footers(bytes: &[u8]) -> Vec<String> {
    band_texts(bytes).into_iter().map(|p| p.into_iter().map(|(_, _, s)| s).collect::<Vec<_>>().join("|")).collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.006
}

fn bad(r: Result<(), Error>) -> bool {
    matches!(r, Err(Error::BadHeaderFooter(_)))
}

fn set(h: HeaderFooter) -> Result<(), Error> {
    Document::new().set_header_footer(h)
}

fn find(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn default_header_footer_renders_byte_identical() {
    let mut base = pages(3);
    base.add_image(Image::rgb(1, 1, vec![1, 2, 3]).unwrap(), 50.0);
    base.add_table(Table { column_widths: vec![80.0], header: None, rows: vec![vec!["c".into()]], font_size: 10.0 });
    let plain = base.render().unwrap();
    let mut d = base.clone();
    assert_eq!(d.header_footer(), &HeaderFooter::default());
    d.set_header_footer(HeaderFooter::default()).unwrap();
    assert_eq!(d.render().unwrap(), plain);
    // Style and numbering without any text draw nothing.
    d.set_header_footer(hf(|h| {
        h.header.size = 20.0;
        h.footer.font = FontRef::Standard(Font::Courier);
        h.first_page_number = 7;
        h.skip_first_page = true;
    }))
    .unwrap();
    assert_eq!(d.render().unwrap(), plain);
    // Set, then cleared again.
    d.set_header_footer(footer_center("{page}")).unwrap();
    assert_ne!(d.render().unwrap(), plain);
    d.set_header_footer(HeaderFooter::default()).unwrap();
    assert_eq!(d.render().unwrap(), plain);
}

#[test]
fn placeholders() {
    let cases: &[(&str, u32, [&str; 3])] = &[
        ("{page}", 1, ["1", "2", "3"]),
        ("{pages}", 1, ["3", "3", "3"]),
        ("Page {page} of {pages}", 1, ["Page 1 of 3", "Page 2 of 3", "Page 3 of 3"]),
        ("Page {page} of {pages}", 5, ["Page 5 of 7", "Page 6 of 7", "Page 7 of 7"]),
        ("{pages}", 0, ["2", "2", "2"]),
        ("{pages}", 1_000_000, ["1000002", "1000002", "1000002"]),
        ("{page}", 0, ["0", "1", "2"]),
        ("{{page}}", 1, ["{page}", "{page}", "{page}"]),
        ("{{}}", 1, ["{}", "{}", "{}"]),
        ("}}{{{page}}}", 1, ["}{1}", "}{2}", "}{3}"]),
        ("a\tb", 1, ["a b", "a b", "a b"]),
        ("caf\u{e9} \u{20ac}", 1, ["caf\u{e9} ?", "caf\u{e9} ?", "caf\u{e9} ?"]),
        ("(a\\b)", 1, ["(a\\b)", "(a\\b)", "(a\\b)"]),
    ];
    for (template, first, want) in cases {
        let bytes = render_with(pages(3), hf(|h| {
            h.footer.center = Some((*template).into());
            h.first_page_number = *first;
        }));
        assert_eq!(footers(&bytes), want.to_vec(), "template {template:?} first {first}");
    }
    check("placeholders", &render_with(pages(3), footer_center("Page {page} of {pages} (caf\u{e9})")));
}

#[test]
fn stray_braces_and_bad_placeholders_fail_at_set() {
    for t in ["{", "}", "{pag}", "{page", "page}", "{{{", "}}}", "{ page}", "{}", "{Page}", "{pages }", "a}b", "{page}}", "{{page}", "{page{}", "{{}", "{page}{", "{1}"] {
        assert!(bad(set(footer_center(t))), "{t:?} must be rejected");
        assert!(bad(set(hf(|h| h.header.left = Some(t.into())))), "{t:?} must be rejected in a header");
    }
    for t in ["{page}", "{pages}", "{{", "}}", "{{}}", "{page}{pages}", "x"] {
        assert!(set(footer_center(t)).is_ok(), "{t:?} must be accepted");
    }
}

#[test]
fn content_positions_per_page() {
    let size = 10.0f32;
    let bytes = render_with(pages(3), hf(|h| {
        h.header.left = Some("Left".into());
        h.header.center = Some("Centre {page}".into());
        h.header.right = Some("Right {pages}".into());
        h.footer.left = Some("fl".into());
        h.footer.center = Some("fc".into());
        h.footer.right = Some("{page}/{pages}".into());
        h.header.size = size;
        h.footer.size = size;
        h.header.font = FontRef::Standard(Font::HelveticaBold);
        h.footer.font = FontRef::Standard(Font::Courier);
    }));
    check("positions", &bytes);
    let w = |f: Font, s: &str| f64::from(f.text_width(s, size));
    let bands = band_texts(&bytes);
    assert_eq!(bands.len(), 3);
    for (i, page) in bands.iter().enumerate() {
        let n = i + 1;
        let hb = Font::HelveticaBold;
        let c = Font::Courier;
        let want = [
            (50.0, HEADER_Y, "Left".to_string()),
            (297.5 - w(hb, &format!("Centre {n}")) / 2.0, HEADER_Y, format!("Centre {n}")),
            (545.0 - w(hb, "Right 3"), HEADER_Y, "Right 3".to_string()),
            (50.0, FOOTER_Y, "fl".to_string()),
            (297.5 - w(c, "fc") / 2.0, FOOTER_Y, "fc".to_string()),
            (545.0 - w(c, &format!("{n}/3")), FOOTER_Y, format!("{n}/3")),
        ];
        assert_eq!(page.len(), 6, "page {n}: {page:?}");
        for (got, want) in page.iter().zip(&want) {
            assert!(close(got.0, want.0) && got.1 == want.1 && got.2 == want.2, "page {n}: got {got:?} want {want:?}");
        }
    }
    // Drawn after the body: the body text comes first in the content stream.
    let all = shown(&bytes);
    assert_eq!(all[0][0].2, b"body 0");
    // The body did not move: same body lines as without header and footer.
    let plain = shown(&pages(3).render().unwrap());
    for (a, b) in all.iter().zip(&plain) {
        assert_eq!(&a[..b.len()], &b[..]);
    }
}

#[test]
fn bands_use_their_own_font_and_size_in_the_content_stream() {
    let bytes = render_with(pages(1), hf(|h| {
        h.header.left = Some("h".into());
        h.header.size = 20.0;
        h.footer.left = Some("f".into());
        h.footer.font = FontRef::Standard(Font::CourierBold);
    }));
    let doc = load(&bytes);
    let id = *doc.get_pages().values().next().unwrap();
    let ops = Content::decode(&doc.get_page_content(id).unwrap()).unwrap().operations;
    let tf: Vec<(Vec<u8>, f64)> = ops
        .iter()
        .filter(|o| o.operator == "Tf")
        .map(|o| (o.operands[0].as_name().unwrap().to_vec(), num(&o.operands[1])))
        .collect();
    assert_eq!(tf[1..], [(b"F1".to_vec(), 20.0), (b"F4".to_vec(), 9.0)]);
}

#[test]
fn skip_first_page_keeps_counting() {
    let bytes = render_with(pages(3), hf(|h| {
        h.footer.center = Some("{page}/{pages}".into());
        h.header.left = Some("H".into());
        h.skip_first_page = true;
    }));
    check("skip_first", &bytes);
    let bands = band_texts(&bytes);
    assert!(bands[0].is_empty());
    assert_eq!(bands[1].iter().map(|b| b.2.as_str()).collect::<Vec<_>>(), ["H", "2/3"]);
    assert_eq!(bands[2].iter().map(|b| b.2.as_str()).collect::<Vec<_>>(), ["H", "3/3"]);
    // One page only and skipped: identical to no header and footer.
    assert_eq!(
        render_with(pages(1), hf(|h| {
            h.footer.center = Some("x".into());
            h.skip_first_page = true;
        })),
        pages(1).render().unwrap()
    );
    // With a start number: page 1 has no band, page 2 shows start + 1.
    let b = render_with(pages(2), hf(|h| {
        h.footer.center = Some("{page}/{pages}".into());
        h.first_page_number = 10;
        h.skip_first_page = true;
    }));
    assert_eq!(footers(&b), ["", "11/11"]);
}

#[test]
fn a_skipped_only_page_does_not_embed_the_band_font() {
    let mut d = pages(1);
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.set_header_footer(hf(|h| {
        h.footer.center = Some("A".into());
        h.footer.font = f.into();
        h.skip_first_page = true;
    }))
    .unwrap();
    assert!(!find(&d.render().unwrap(), "/Type0"));
}

/// Courier 10 pt is 6 pt per character. "Page N" starts at 545 - 6 * (5 + digits); 76 characters on the left end
/// at 506, between the start of "Page 10" (503) and of "Page 9" (509).
fn tight() -> HeaderFooter {
    hf(|h| {
        h.footer.font = FontRef::Standard(Font::Courier);
        h.footer.size = 10.0;
        h.footer.left = Some("x".repeat(76));
        h.footer.right = Some("Page {page}".into());
    })
}

fn bad_dim(r: Result<Vec<u8>, Error>) -> String {
    match r {
        Err(Error::BadDimension(m)) => m,
        other => panic!("expected BadDimension, got {:?}", other.map(|b| b.len())),
    }
}

#[test]
fn overlap_fails_on_exactly_the_page_where_the_number_gets_wider() {
    let mut d = pages(9);
    d.set_header_footer(tight()).unwrap();
    check("tight_9_pages", &d.render().unwrap());

    let mut d = pages(12);
    d.set_header_footer(tight()).unwrap();
    let m = bad_dim(d.render());
    assert!(m.contains("footer") && m.ends_with("page 10"), "{m}");

    // The same slots, numbering from 9: the number reaches 10 on the second page.
    let mut d = pages(3);
    let mut t = tight();
    t.first_page_number = 9;
    d.set_header_footer(t).unwrap();
    let m = bad_dim(d.render());
    assert!(m.ends_with("page 2"), "{m}");

    // Skipping the first page does not skip the check of the others.
    let mut d = pages(3);
    let mut t = tight();
    t.first_page_number = 9;
    t.skip_first_page = true;
    d.set_header_footer(t).unwrap();
    assert!(bad_dim(d.render()).ends_with("page 2"));

    // Skipped page 1: a number that would overlap only there is never drawn.
    let mut d = pages(2);
    let mut t = tight();
    t.first_page_number = 10;
    t.skip_first_page = true;
    d.set_header_footer(t.clone()).unwrap();
    assert!(bad_dim(d.render()).ends_with("page 2"));
    t.first_page_number = 1;
    d.set_header_footer(t).unwrap();
    assert!(d.render().is_ok());
}

#[test]
fn overlap_of_header_slots_and_centre() {
    let mut d = pages(2);
    d.set_header_footer(hf(|h| {
        h.header.left = Some("W".repeat(30));
        h.header.center = Some("c".repeat(40));
    }))
    .unwrap();
    let m = bad_dim(d.render());
    assert!(m.contains("header") && m.ends_with("page 1"), "{m}");
    // Centre against right.
    let mut d = pages(2);
    d.set_header_footer(hf(|h| {
        h.footer.center = Some("c".repeat(80));
        h.footer.right = Some("r".repeat(80));
    }))
    .unwrap();
    assert!(bad_dim(d.render()).contains("footer"));
    // Left against right with no centre.
    let mut d = pages(2);
    d.set_header_footer(hf(|h| {
        h.footer.left = Some("W".repeat(30));
        h.footer.right = Some("W".repeat(30));
    }))
    .unwrap();
    assert!(bad_dim(d.render()).contains("footer"));
    // Slots in different bands never collide.
    let mut d = pages(1);
    d.set_header_footer(hf(|h| {
        h.header.left = Some("W".repeat(40));
        h.footer.left = Some("W".repeat(40));
    }))
    .unwrap();
    assert!(d.render().is_ok());
}

#[test]
fn one_slot_wider_than_the_text_width_fails() {
    let mut d = pages(1);
    d.set_header_footer(hf(|h| h.header.center = Some("W".repeat(100)))).unwrap();
    assert!(bad_dim(d.render()).contains("text width"));
    // Just under 495 pt fits: Courier 10 pt is 6 pt a character, 82 * 6 = 492.
    let mut d = pages(1);
    d.set_header_footer(hf(|h| {
        h.header.font = FontRef::Standard(Font::Courier);
        h.header.size = 10.0;
        h.header.center = Some("c".repeat(82));
    }))
    .unwrap();
    let bytes = d.render().unwrap();
    assert!(close(band_texts(&bytes)[0][0].0, 297.5 - 246.0));
    d.set_header_footer(hf(|h| {
        h.header.font = FontRef::Standard(Font::Courier);
        h.header.size = 10.0;
        h.header.center = Some("c".repeat(83));
    }))
    .unwrap();
    assert!(bad_dim(d.render()).contains("text width"));
}

/// The glyph ids of the `ToUnicode` map of the one embedded font.
fn to_unicode_text(bytes: &[u8]) -> String {
    let doc = load(bytes);
    let mut found = Vec::new();
    for obj in doc.objects.values() {
        if let Object::Stream(s) = obj {
            let data = if s.dict.get(b"Filter").is_ok() { miniz_oxide::inflate::decompress_to_vec_zlib(&s.content).unwrap() } else { s.content.clone() };
            if data.starts_with(b"/CIDInit") {
                found.push(String::from_utf8(data).unwrap());
            }
        }
    }
    assert_eq!(found.len(), 1, "one ToUnicode map");
    found.remove(0)
}

#[test]
fn added_font_in_a_header_is_embedded_with_its_glyphs() {
    let mut d = pages(3);
    let f = d.add_font(FONT.to_vec()).unwrap();
    assert!(!find(&d.render().unwrap(), "Type0"), "an unused font is not written");
    // The fixture font has no digits: the page number is glyph 0, the letters have their own glyphs.
    d.set_header_footer(hf(|h| {
        h.header.center = Some("AiW {page}".into());
        h.header.font = f.into();
        h.header.size = 12.0;
    }))
    .unwrap();
    let bytes = d.render().unwrap();
    qpdf("added_font", &bytes);
    assert!(find(&bytes, "/Type0"));
    assert!(find(&bytes, "FontFile2"));
    let map = to_unicode_text(&bytes);
    for c in ["<0041>", "<0069>", "<0057>", "<0020>"] {
        assert!(map.contains(c), "ToUnicode lacks {c}: {map}");
    }
    for (i, page) in shown(&bytes).iter().enumerate() {
        let h = page.iter().find(|(_, y, _)| *y == HEADER_Y).expect("header on every page");
        assert_eq!(h.2.len(), 10, "page {i}: five glyph ids of two bytes");
        assert!(h.2[..8].chunks(2).all(|g| g != [0, 0]), "page {i}: the letters have glyphs");
        assert_eq!(h.2[8..], [0, 0], "page {i}: no digit glyph in the fixture font");
    }
    // The footer in the same font works too, centred from the glyph advances.
    d.set_header_footer(hf(|h| {
        h.footer.right = Some("{page}".into());
        h.footer.font = f.into();
    }))
    .unwrap();
    let again = d.render().unwrap();
    qpdf("added_font_footer", &again);
    let right = &band_texts_raw(&again)[0];
    assert!(right.0 < 545.0 && right.0 > 400.0, "right slot ends at 545: {right:?}");
}

fn band_texts_raw(bytes: &[u8]) -> Vec<(f64, f64, Vec<u8>)> {
    shown(bytes).into_iter().map(|p| p.into_iter().find(|(_, y, _)| *y == FOOTER_Y).unwrap()).collect()
}

#[test]
fn a_band_font_from_another_document_is_rejected() {
    let mut other = Document::new();
    let foreign = other.add_font(FONT.to_vec()).unwrap();
    let mut d = Document::new();
    assert!(bad(d.set_header_footer(hf(|h| h.footer.font = foreign.into()))));
    // Even with no text in the band.
    assert!(bad(d.set_header_footer(hf(|h| h.header.font = foreign.into()))));
    assert_eq!(d.header_footer(), &HeaderFooter::default());
    // A clone holds the same font.
    let mut c = other.clone();
    assert!(c.set_header_footer(hf(|h| h.footer.font = foreign.into())).is_ok());
    // A clone that added another font at a new position does not make an id of the first document valid.
    let mut d2 = Document::new();
    d2.add_font(FONT.to_vec()).unwrap();
    assert!(bad(d2.set_header_footer(hf(|h| h.footer.font = foreign.into()))));
}

#[test]
fn validation_edges() {
    // Sizes.
    for (size, ok) in [(0.9f32, false), (1.0, true), (9.0, true), (20.0, true), (20.1, false), (0.0, false), (-5.0, false), (f32::NAN, false), (f32::INFINITY, false), (f32::NEG_INFINITY, false)] {
        assert_eq!(set(hf(|h| h.header.size = size)).is_ok(), ok, "header size {size}");
        assert_eq!(set(hf(|h| h.footer.size = size)).is_ok(), ok, "footer size {size}");
        if !ok {
            assert!(bad(set(hf(|h| h.header.size = size))));
        }
    }
    // Slot bytes.
    assert!(set(footer_center(&"a".repeat(1024))).is_ok());
    assert!(bad(set(footer_center(&"a".repeat(1025)))));
    // The limit counts bytes, not characters: 513 two-byte characters are 1026 bytes.
    assert!(bad(set(footer_center(&"\u{e9}".repeat(513)))));
    assert!(set(footer_center(&"\u{e9}".repeat(512))).is_ok());
    // An empty slot is None.
    assert!(bad(set(footer_center(""))));
    // Controls: C0, DEL, C1; TAB is fine.
    for c in ['\n', '\r', '\u{0}', '\u{1}', '\u{1f}', '\u{7f}', '\u{80}', '\u{85}', '\u{9f}', '\u{b}', '\u{c}'] {
        assert!(bad(set(hf(|h| h.header.right = Some(format!("a{c}b"))))), "U+{:04X}", c as u32);
    }
    assert!(set(footer_center("a\tb")).is_ok());
    assert!(set(footer_center("\u{a0}\u{a1}\u{ff}\u{20ac}")).is_ok());
    // First page number.
    for (n, ok) in [(0u32, true), (1, true), (1_000_000, true), (1_000_001, false), (u32::MAX, false)] {
        assert_eq!(set(hf(|h| h.first_page_number = n)).is_ok(), ok, "first_page_number {n}");
    }
    let e = set(hf(|h| h.first_page_number = 1_000_001)).unwrap_err();
    assert!(e.to_string().starts_with("bad header/footer: "), "{e}");
}

#[test]
fn a_failed_set_keeps_the_old_value_and_a_clone_keeps_it() {
    let mut d = pages(2);
    let good = hf(|h| {
        h.header.left = Some("keep".into());
        h.first_page_number = 3;
    });
    d.set_header_footer(good.clone()).unwrap();
    // Atomic: a valid band does not survive an invalid sibling.
    let mixed = hf(|h| {
        h.header.left = Some("new".into());
        h.footer.size = 99.0;
    });
    assert!(bad(d.set_header_footer(mixed)));
    assert_eq!(d.header_footer(), &good);
    assert!(bad(d.set_header_footer(footer_center("{oops}"))));
    assert_eq!(d.header_footer(), &good);
    let before = d.render().unwrap();
    let c = d.clone();
    assert_eq!(c.header_footer(), &good);
    assert_eq!(c.render().unwrap(), before);
    // The clone is independent.
    let mut c = c;
    c.set_header_footer(HeaderFooter::default()).unwrap();
    assert_eq!(d.header_footer(), &good);
}

/// Inflated size of every page's content stream: what `max_content_bytes` counts here (no images, no fonts).
fn content_total(bytes: &[u8]) -> usize {
    let doc = load(bytes);
    doc.get_pages()
        .values()
        .map(|&id| {
            let page = doc.get_object(id).unwrap().as_dict().unwrap();
            let c = doc.get_object(page.get(b"Contents").unwrap().as_reference().unwrap()).unwrap().as_stream().unwrap();
            miniz_oxide::inflate::decompress_to_vec_zlib(&c.content).unwrap().len()
        })
        .sum()
}

#[test]
fn the_content_cap_holds_while_decorating() {
    let mut base = pages(4);
    let mut d = pages(4);
    let h = hf(|h| {
        h.header.left = Some("Header text".into());
        h.header.right = Some("{page}".into());
        h.footer.center = Some("Page {page} of {pages}".into());
    });
    d.set_header_footer(h).unwrap();
    let plain_total = content_total(&base.render().unwrap());
    let full_total = content_total(&d.render().unwrap());
    assert!(full_total > plain_total);
    let limits = |cap: usize| {
        let mut l = d.limits();
        l.max_content_bytes = cap;
        l
    };
    // The body alone fits exactly at its own size; with the bands the cap is exactly the whole content.
    base.set_limits(limits(plain_total)).unwrap();
    assert!(base.render().is_ok());
    for cap in [plain_total, plain_total + 1, full_total - 1] {
        let mut t = d.clone();
        t.set_limits(limits(cap)).unwrap();
        assert!(matches!(t.render(), Err(Error::TooLarge(_))), "cap {cap}");
    }
    let mut t = d.clone();
    t.set_limits(limits(full_total)).unwrap();
    assert!(t.render().is_ok(), "cap {full_total}");
}

#[test]
fn many_pages_count_every_page_against_the_cap() {
    // Bands on pages other than the last must be counted too: a cap just under the total fails.
    let mut d = Document::new();
    for _ in 0..30 {
        d.add(Block::PageBreak);
    }
    d.set_header_footer(footer_center("{page}")).unwrap();
    let total = content_total(&d.render().unwrap());
    let mut ok = d.clone();
    let mut l = ok.limits();
    l.max_content_bytes = total;
    ok.set_limits(l).unwrap();
    assert!(ok.render().is_ok());
    l.max_content_bytes = total - 1;
    ok.set_limits(l).unwrap();
    assert!(matches!(ok.render(), Err(Error::TooLarge(_))));
}

#[test]
fn rendering_is_deterministic() {
    let mut d = pages(5);
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.set_header_footer(hf(|h| {
        h.header.left = Some("Title".into());
        h.header.center = Some("{page}".into());
        h.header.font = f.into();
        h.footer.right = Some("{page} of {pages}".into());
    }))
    .unwrap();
    assert_eq!(d.render().unwrap(), d.render().unwrap());
    assert_eq!(d.render().unwrap(), d.clone().render().unwrap());
}
