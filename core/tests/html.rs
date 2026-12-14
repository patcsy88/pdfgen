//! The HTML/CSS adapter (`Document::add_html`, `Document::name_font`): the contract is that it is only a front
//! end, so each element row of the design note (`docs/design/html-css.md`, section 2) and each CSS property is
//! pinned by rendering the page and the document built by the corresponding hand-written calls and comparing the
//! two PDFs byte for byte. The rest checks what the adapter refuses (by name and line), that nothing is read from
//! files or the network, that `add_html` is atomic, composition with links, bookmarks, forms, PDF/UA and PDF/A, and
//! a mutation fuzz of generated pages.
//!
//! veraPDF is found on `PATH` (`common/verapdf.rs`); without it the validation of the PDF/UA and PDF/A pages
//! skips, and with `PDFGEN_REQUIRE_VERAPDF=1` (CI) it fails.

mod common;
#[path = "common/verapdf.rs"]
mod verapdf;

use pdfgen_core::{
    Block, Document, Error, Field, FieldKind, Font, FontId, HtmlOptions, Image, Limits, Link, Metadata, PdfaLevel, PdfuaLevel, Svg, Table,
    MAX_DOCUMENT_SVG_ELEMENTS, MAX_SVG_ELEMENTS,
};
use std::panic::{catch_unwind, AssertUnwindSafe};

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");
/// The text the fixture font has glyphs for.
const TEXT: &str = "ABC DEA BCD ECA";
/// The rule `<hr>` draws; the adapter's `HR_SVG`.
const HR: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"495\" height=\"1\" viewBox=\"0 0 495 1\">\
<line x1=\"0\" y1=\"0.5\" x2=\"495\" y2=\"0.5\" stroke=\"#808080\" stroke-width=\"0.5\"/></svg>";
const NB: &str = "\u{a0}";

// ---------------------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------------------

fn opts(bookmarks: bool) -> HtmlOptions {
    let mut o = HtmlOptions::default();
    o.bookmarks = bookmarks;
    o
}

fn html(page: &str) -> Document {
    let mut d = Document::new();
    d.add_html(page, &HtmlOptions::default()).unwrap_or_else(|e| panic!("{e}\n{page}"));
    d
}

/// The message of the `BadHtml` the page fails with.
fn bad(page: &str) -> String {
    bad_in(&mut Document::new(), page)
}

fn bad_in(d: &mut Document, page: &str) -> String {
    match d.add_html(page, &HtmlOptions::default()) {
        Err(Error::BadHtml(m)) => m,
        other => panic!("expected BadHtml for {page:?}, got {other:?}"),
    }
}

fn assert_bad(page: &str, want: &[&str]) {
    let m = bad(page);
    for w in want {
        assert!(m.contains(w), "message {m:?} for {page:?} lacks {w:?}");
    }
}

fn pdf(d: &Document) -> Vec<u8> {
    d.render().unwrap_or_else(|e| panic!("render: {e}"))
}

/// The page renders to the same bytes as `hand`, and those bytes are not those of an empty document.
fn same(page: &str, hand: &Document) {
    let a = pdf(&html(page));
    assert!(a == pdf(hand), "the page and the hand-built document differ: {page}");
    assert_ne!(a, pdf(&Document::new()), "the page rendered as an empty document: {page}");
}

fn text(d: &mut Document, t: &str, f: Font, size: f32) {
    d.add_text(t, f, size);
}

fn b64(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A real 8x8 baseline JPEG (one DC-only MCU), gray (`1`) or YCbCr (`3`).
fn tiny_jpeg(components: u8) -> Vec<u8> {
    fn seg(marker: u8, payload: &[u8]) -> Vec<u8> {
        let mut s = vec![0xFF, marker];
        s.extend_from_slice(&(payload.len() as u16 + 2).to_be_bytes());
        s.extend_from_slice(payload);
        s
    }
    let mut j = vec![0xFF, 0xD8];
    j.extend(seg(0xDB, &[&[0u8][..], &[8u8; 64]].concat()));
    let mut sof = vec![8, 0, 8, 0, 8, components];
    for i in 0..components {
        sof.extend_from_slice(&[i + 1, 0x11, 0]);
    }
    j.extend(seg(0xC0, &sof));
    j.extend(seg(0xC4, &[&[0x00, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][..], &[0, 1, 2, 3, 4, 5, 6, 7, 8]].concat()));
    j.extend(seg(0xC4, &[&[0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][..], &[0]].concat()));
    let mut sos = vec![components];
    for i in 0..components {
        sos.extend_from_slice(&[i + 1, 0]);
    }
    sos.extend_from_slice(&[0, 63, 0]);
    j.extend(seg(0xDA, &sos));
    j.extend_from_slice(if components == 1 { &[0x79, 0x0F] } else { &[0x6A, 0x0C, 0x19, 0xB2, 0x7F] });
    j.extend_from_slice(&[0xFF, 0xD9]);
    j
}

fn jpeg_uri(components: u8) -> String {
    format!("data:image/jpeg;base64,{}", b64(&tiny_jpeg(components)))
}

fn img(components: u8) -> Image {
    Image::jpeg(tiny_jpeg(components)).unwrap()
}

/// A PNG of `w` x `h` pixels at `depth` bits and colour type `ctype`; `scanlines` is the data to compress, filter
/// bytes included.
fn tiny_png(w: u32, h: u32, depth: u8, ctype: u8, plte: Option<&[u8]>, trns: Option<&[u8]>, scanlines: &[u8]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, ty: &[u8; 4], data: &[u8]) {
        let mut body = ty.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = [w.to_be_bytes(), h.to_be_bytes()].concat();
    ihdr.extend_from_slice(&[depth, ctype, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    if let Some(p) = plte {
        chunk(&mut out, b"PLTE", p);
    }
    if let Some(t) = trns {
        chunk(&mut out, b"tRNS", t);
    }
    chunk(&mut out, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(scanlines, 6));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A 2 x 2 RGBA PNG with four different alphas, so it has a soft mask.
fn rgba_png() -> Vec<u8> {
    tiny_png(2, 2, 8, 6, None, None, &[0, 255, 0, 0, 255, 0, 0, 255, 128, 0, 0, 0, 255, 64, 9, 9, 9, 0])
}

/// A 2 x 2 opaque RGB PNG: no soft mask.
fn rgb_png() -> Vec<u8> {
    tiny_png(2, 2, 8, 2, None, None, &[0, 1, 2, 3, 4, 5, 6, 0, 7, 8, 9, 10, 11, 12])
}

/// A `w` x `h` gray PNG of zeros: a few KB in a page, `w * h` bytes decoded.
fn gray_png(w: u32, h: u32) -> Vec<u8> {
    tiny_png(w, h, 8, 0, None, None, &vec![0u8; (h * (w + 1)) as usize])
}

fn png_uri(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", b64(png))
}

const SVG: &str = r#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill="red"/></svg>"#;

fn svg() -> Svg {
    Svg::parse(SVG.as_bytes()).unwrap()
}

/// A document with the fixture font added twice and named `Test` and `Test Bold`, and the font ids.
fn with_fonts() -> (Document, FontId, FontId) {
    let mut d = Document::new();
    let regular = d.add_font(FONT.to_vec()).unwrap();
    let bold = d.add_font(FONT.to_vec()).unwrap();
    d.name_font("Test", regular).unwrap();
    d.name_font("Test Bold", bold).unwrap();
    (d, regular, bold)
}

fn field(name: &str, kind: FieldKind, width: f32, height: f32) -> Field {
    Field { name: name.into(), kind, width, height, tooltip: None, required: false, read_only: false }
}

// ---------------------------------------------------------------------------------------------------------
// Equivalence: one test per element row
// ---------------------------------------------------------------------------------------------------------

#[test]
fn headings_are_bold_blocks_with_a_role_and_the_default_sizes() {
    let mut h = Document::new();
    for (i, (t, size)) in [("One", 24.0), ("Two", 20.0), ("Three", 16.0), ("Four", 14.0), ("Five", 12.0), ("Six", 11.0)].into_iter().enumerate() {
        text(&mut h, t, Font::HelveticaBold, size);
        h.heading_last(i as u8 + 1).unwrap();
    }
    same("<h1>One</h1><h2>Two</h2><h3>Three</h3><h4>Four</h4><h5>Five</h5><h6>Six</h6>", &h);
}

#[test]
fn headings_make_bookmarks_with_the_level_fixed_up_when_asked() {
    // h3 straight after h1 is raised to 2; the h2 after it stays 2; a later h1 is 1.
    let page = "<h1>A</h1><h3>B</h3><h2>C</h2><h4>D</h4><h1>E</h1>";
    let mut h = Document::new();
    for (t, size, level, mark) in [("A", 24.0, 1, 1), ("B", 16.0, 3, 2), ("C", 20.0, 2, 2), ("D", 14.0, 4, 3), ("E", 24.0, 1, 1)] {
        h.add_bookmark(t, mark);
        text(&mut h, t, Font::HelveticaBold, size);
        h.heading_last(level).unwrap();
    }
    let mut d = Document::new();
    d.add_html(page, &opts(true)).unwrap();
    assert_eq!(pdf(&d), pdf(&h));
    // Without the option there is no outline.
    let mut plain = Document::new();
    plain.add_html(page, &opts(false)).unwrap();
    assert_ne!(pdf(&plain), pdf(&h));
    assert!(!pdf(&plain).windows(9).any(|w| w == b"/Outlines"));
    // The first heading of a page that starts at h3 is level 1.
    let mut first = Document::new();
    first.add_html("<h3>X</h3>", &opts(true)).unwrap();
    let mut hand = Document::new();
    hand.add_bookmark("X", 1);
    text(&mut hand, "X", Font::HelveticaBold, 16.0);
    hand.heading_last(3).unwrap();
    assert_eq!(pdf(&first), pdf(&hand));
}

#[test]
fn the_bookmark_level_continues_from_the_bookmarks_the_document_already_has() {
    let mut d = Document::new();
    d.add_bookmark("Existing", 1).add_bookmark("Deeper", 2);
    d.add_html("<h4>Added</h4>", &opts(true)).unwrap();
    let mut h = Document::new();
    h.add_bookmark("Existing", 1).add_bookmark("Deeper", 2).add_bookmark("Added", 3);
    text(&mut h, "Added", Font::HelveticaBold, 14.0);
    h.heading_last(4).unwrap();
    assert_eq!(pdf(&d), pdf(&h));
}

#[test]
fn the_bookmark_level_is_found_past_pages_that_add_no_bookmark() {
    // The last bookmark of the document is looked up at the first heading that gets one, not when a page starts: pages
    // without a heading (or added without the option) in between must not hide it, nor change what it finds.
    let mut d = Document::new();
    d.add_bookmark("Existing", 1).add_bookmark("Deeper", 2);
    d.add_html("<p>one</p>", &opts(true)).unwrap();
    d.add_html("<h1>not bookmarked</h1>", &opts(false)).unwrap();
    d.add_html("<p>two</p>", &opts(true)).unwrap();
    d.add_html("<h4>Added</h4><h4>Again</h4>", &opts(true)).unwrap();
    let mut h = Document::new();
    h.add_bookmark("Existing", 1).add_bookmark("Deeper", 2);
    text(&mut h, "one", Font::Helvetica, 12.0);
    text(&mut h, "not bookmarked", Font::HelveticaBold, 24.0);
    h.heading_last(1).unwrap();
    text(&mut h, "two", Font::Helvetica, 12.0);
    // h4 after a level 2 bookmark is raised to 3, and the next h4 after that to 4.
    h.add_bookmark("Added", 3);
    text(&mut h, "Added", Font::HelveticaBold, 14.0);
    h.heading_last(4).unwrap();
    h.add_bookmark("Again", 4);
    text(&mut h, "Again", Font::HelveticaBold, 14.0);
    h.heading_last(4).unwrap();
    assert_eq!(pdf(&d), pdf(&h));
}

#[test]
fn a_bookmark_title_is_the_heading_on_one_line() {
    let mut d = Document::new();
    d.add_html("<h1>Two<br>lines</h1>", &opts(true)).unwrap();
    let mut h = Document::new();
    h.add_bookmark("Two lines", 1);
    text(&mut h, "Two\nlines", Font::HelveticaBold, 24.0);
    h.heading_last(1).unwrap();
    assert_eq!(pdf(&d), pdf(&h));
}

#[test]
fn paragraphs_collapse_white_space_decode_entities_and_break_lines() {
    let mut h = Document::new();
    text(&mut h, "Hello world", Font::Helvetica, 12.0);
    same("<p>Hello \n   world</p>", &h);
    same("<html><body>\n<p>  Hello   world </p>\n</body></html>", &h);
    // Text with no element is a paragraph too.
    same("Hello world", &h);

    let mut h = Document::new();
    text(&mut h, "Fish & chips \u{a9} \u{e9} <ok>", Font::Helvetica, 12.0);
    same("<p>Fish &amp; chips &copy; &#xE9; &lt;ok&gt;</p>", &h);

    let mut h = Document::new();
    text(&mut h, "line one\nline two\nline three", Font::Helvetica, 12.0);
    same("<p>line one<br>line two<br/>  line three</p>", &h);

    // A trailing <br> adds no line; an empty paragraph is no block.
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 12.0);
    text(&mut h, "y", Font::Helvetica, 12.0);
    same("<p>x<br></p><p> </p><p></p><p>y</p>", &h);
}

#[test]
fn div_blockquote_and_li_content_are_paragraphs_and_a_div_of_blocks_is_transparent() {
    let mut h = Document::new();
    text(&mut h, "in a div", Font::Helvetica, 12.0);
    text(&mut h, "quoted", Font::Helvetica, 12.0);
    text(&mut h, "first", Font::Helvetica, 12.0);
    text(&mut h, "second", Font::Helvetica, 12.0);
    text(&mut h, "after", Font::Helvetica, 12.0);
    same("<div>in a div</div><blockquote>quoted</blockquote><div><p>first</p><div><p>second</p></div></div>after", &h);
    // Text around a block child of a div is its own paragraph.
    let mut h = Document::new();
    text(&mut h, "before", Font::Helvetica, 12.0);
    text(&mut h, "inner", Font::Helvetica, 12.0);
    text(&mut h, "after", Font::Helvetica, 12.0);
    same("<div>before<p>inner</p>after</div>", &h);
}

#[test]
fn lists_are_one_block_per_item_with_an_ascii_prefix_and_nested_items_indented() {
    let mut h = Document::new();
    text(&mut h, "- One", Font::Helvetica, 12.0);
    text(&mut h, "- Two", Font::Helvetica, 12.0);
    text(&mut h, &format!("{NB}{NB}{NB}{NB}- Inner a"), Font::Helvetica, 12.0);
    text(&mut h, &format!("{NB}{NB}{NB}{NB}{NB}{NB}{NB}{NB}1. Deep"), Font::Helvetica, 12.0);
    text(&mut h, &format!("{NB}{NB}{NB}{NB}- Inner b"), Font::Helvetica, 12.0);
    text(&mut h, "- Three", Font::Helvetica, 12.0);
    text(&mut h, "1. First", Font::Helvetica, 12.0);
    text(&mut h, "2. Second", Font::Helvetica, 12.0);
    same(
        "<ul><li>One</li><li>Two<ul><li>Inner a<ol><li>Deep</li></ol></li><li>Inner b</li></ul></li><li>Three</li></ul>\
         <ol><li>First</li><li>Second</li></ol>",
        &h,
    );
    // An item holding a paragraph: the prefix goes to its first paragraph only.
    let mut h = Document::new();
    text(&mut h, "- one", Font::Helvetica, 12.0);
    text(&mut h, "more", Font::Helvetica, 12.0);
    same("<ul><li><p>one</p><p>more</p></li></ul>", &h);
}

#[test]
fn a_rule_is_an_svg_line_of_the_text_width_and_decorative() {
    let mut h = Document::new();
    text(&mut h, "above", Font::Helvetica, 12.0);
    h.add_svg(Svg::parse(HR.as_bytes()).unwrap(), 495.0);
    h.artifact_last().unwrap();
    text(&mut h, "below", Font::Helvetica, 12.0);
    same("<p>above</p><hr><p>below</p>", &h);
    same("<p>above</p><hr/><p>below</p>", &h);
}

#[test]
fn pre_keeps_lines_and_spaces_and_is_drawn_in_courier() {
    let mut h = Document::new();
    text(&mut h, &format!("a{NB} b\n{NB}{NB}{NB}{NB}{NB}{NB}{NB}{NB}indented\n\nlast"), Font::Courier, 12.0);
    same("<pre>\na  b\n\tindented\n\nlast\n</pre>", &h);
    // The tab goes to the next multiple of eight columns.
    let mut h = Document::new();
    text(&mut h, &format!("ab{NB}{NB}{NB}{NB}{NB} c"), Font::Courier, 12.0);
    same("<pre>ab\tc</pre>", &h);
}

fn table(widths: &[f32], header: Option<&[&str]>, rows: &[&[&str]], size: f32) -> Table {
    Table {
        column_widths: widths.to_vec(),
        header: header.map(|h| h.iter().map(|s| s.to_string()).collect()),
        rows: rows.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect(),
        font_size: size,
    }
}

#[test]
fn a_table_is_one_table_with_the_header_from_thead_or_a_row_of_th() {
    let mut h = Document::new();
    h.add_table(table(&[247.5, 247.5], Some(&["Name", "Qty"]), &[&["Apple", "3"], &["Pear", "10"]], 12.0));
    same(
        "<table><thead><tr><th>Name</th><th>Qty</th></tr></thead><tbody><tr><td>Apple</td><td>3</td></tr><tr><td>Pear</td><td>10</td></tr></tbody></table>",
        &h,
    );
    // Bare rows, a first row of th as the header.
    same("<table><tr><th>Name</th><th>Qty</th></tr><tr><td>Apple</td><td>3</td></tr><tr><td>Pear</td><td>10</td></tr></table>", &h);
    // No header: the first row of td is a body row.
    let mut h = Document::new();
    h.add_table(table(&[165.0, 165.0, 165.0], None, &[&["a", "b", "c"], &["d", "e"]], 12.0));
    same("<table><tr><td>a</td><td>b</td><td>c</td></tr><tr><td>d</td><td>e</td></tr></table>", &h);
    // Cell text collapses white space and <br> is a line break.
    let mut h = Document::new();
    h.add_table(table(&[495.0], None, &[&["two\nlines"]], 12.0));
    same("<table><tr><td>  two <br>   lines </td></tr></table>", &h);
}

#[test]
fn table_column_widths_come_from_width_attributes_or_css_and_the_rest_share_the_text_width() {
    // 100 px = 75 pt; the other two columns share (495 - 75) / 2.
    let mut h = Document::new();
    h.add_table(table(&[75.0, 210.0, 210.0], Some(&["a", "b", "c"]), &[&["1", "2", "3"]], 12.0));
    same("<table><tr><th width=\"100\">a</th><th>b</th><th>c</th></tr><tr><td>1</td><td>2</td><td>3</td></tr></table>", &h);
    same("<table><tr><th style=\"width: 75pt\">a</th><th>b</th><th>c</th></tr><tr><td>1</td><td>2</td><td>3</td></tr></table>", &h);
    // The table width replaces the text width.
    let mut h = Document::new();
    h.add_table(table(&[100.0, 100.0], None, &[&["a", "b"]], 12.0));
    same("<table style=\"width: 200pt\"><tr><td>a</td><td>b</td></tr></table>", &h);
    same("<table width=\"266.666667\"><tr><td>a</td><td>b</td></tr></table>", &h);
}

#[test]
fn a_table_takes_the_font_size_and_a_named_font_from_css() {
    let mut h = Document::new();
    h.add_table(table(&[495.0], Some(&["H"]), &[&["x"]], 9.0));
    same("<table style=\"font-size: 9pt\"><tr><th>H</th></tr><tr><td>x</td></tr></table>", &h);
    same("<style>table { font-size: 12px }</style><table><tr><th>H</th></tr><tr><td>x</td></tr></table>", &h);
    same("<div style=\"font-size: 9pt\"><table><tr><th>H</th></tr><tr><td>x</td></tr></table></div>", &h);

    let (mut d, regular, _) = with_fonts();
    d.add_html("<table style=\"font-family: Test; font-size: 10pt\"><tr><th>ABC</th></tr><tr><td>DE</td></tr></table>", &HtmlOptions::default()).unwrap();
    let (mut h, regular2, _) = with_fonts();
    let _ = regular;
    h.add_table_with_font(table(&[495.0], Some(&["ABC"]), &[&["DE"]], 10.0), regular2);
    assert_eq!(pdf(&d), pdf(&h));
}

#[test]
fn a_jpeg_data_uri_is_an_image_with_alt_text_or_a_decorative_mark() {
    for components in [1u8, 3] {
        let uri = jpeg_uri(components);
        let mut h = Document::new();
        h.add_image(img(components), 150.0);
        h.alt_last("A tiny picture").unwrap();
        same(&format!("<img src=\"{uri}\" alt=\"A tiny picture\" width=\"200\">"), &h);

        let mut h = Document::new();
        h.add_image(img(components), 150.0);
        h.artifact_last().unwrap();
        same(&format!("<img src=\"{uri}\" alt=\"\" width=\"200\">"), &h);

        // No alt: no role (PDF/UA refuses it when it renders).
        let mut h = Document::new();
        h.add_image(img(components), 150.0);
        same(&format!("<img src=\"{uri}\" width=\"200\">"), &h);
    }
    // The natural width is the pixel width in CSS px (8 px = 6 pt).
    let mut h = Document::new();
    h.add_image(img(3), 6.0);
    same(&format!("<img src=\"{}\">", jpeg_uri(3)), &h);
    // White space in the base64 is skipped, as it is in a browser, and the alt text collapses.
    let uri = jpeg_uri(3).replacen(',', ",\n  ", 1);
    let mut h = Document::new();
    h.add_image(img(3), 6.0);
    h.alt_last("two words").unwrap();
    same(&format!("<img src=\"{uri}\" alt=\" two\n words \">"), &h);
}

#[test]
fn a_png_data_uri_is_an_image_with_a_soft_mask_alt_text_or_a_decorative_mark() {
    for png in [rgba_png(), rgb_png()] {
        let uri = png_uri(&png);
        let mut h = Document::new();
        h.add_image(Image::png(&png).unwrap(), 150.0);
        h.alt_last("A tiny picture").unwrap();
        same(&format!("<img src=\"{uri}\" alt=\"A tiny picture\" width=\"200\">"), &h);

        let mut h = Document::new();
        h.add_image(Image::png(&png).unwrap(), 150.0);
        h.artifact_last().unwrap();
        same(&format!("<img src=\"{uri}\" alt=\"\" width=\"200\">"), &h);

        // The natural width is the pixel width in CSS px (2 px = 1.5 pt); no alt, no role.
        let mut h = Document::new();
        h.add_image(Image::png(&png).unwrap(), 1.5);
        same(&format!("<img src=\"{uri}\">"), &h);
        // Case of the scheme, type and parameter, and no padding, as for a JPEG.
        same(&format!("<img src=\"{}\">", uri.replacen("data:image/png;base64", "DATA:Image/PNG;BASE64", 1)), &h);
        same(&format!("<img src=\"{}\">", uri.trim_end_matches('=')), &h);
    }
    // Only the PNG with alpha has a soft mask in the file.
    let soft = |png: &[u8]| String::from_utf8_lossy(&pdf(&html(&format!("<img src=\"{}\">", png_uri(png))))).contains("/SMask");
    assert!(soft(&rgba_png()));
    assert!(!soft(&rgb_png()));
    // In a paragraph the text around it stays, and a PNG and a JPEG mix.
    let mut h = Document::new();
    text(&mut h, "before", Font::Helvetica, 12.0);
    h.add_image(Image::png(&rgba_png()).unwrap(), 1.5);
    h.add_image(img(3), 6.0);
    text(&mut h, "after", Font::Helvetica, 12.0);
    same(&format!("<p>before <img src=\"{}\"><img src=\"{}\"> after</p>", png_uri(&rgba_png()), jpeg_uri(3)), &h);
}

#[test]
fn an_image_in_a_paragraph_splits_it_and_text_around_it_stays() {
    let mut h = Document::new();
    text(&mut h, "before", Font::Helvetica, 12.0);
    h.add_image(img(3), 6.0);
    text(&mut h, "after", Font::Helvetica, 12.0);
    same(&format!("<p>before <img src=\"{}\"> after</p>", jpeg_uri(3)), &h);
}

#[test]
fn inline_svg_and_an_svg_data_uri_are_svg_blocks() {
    let mut h = Document::new();
    h.add_svg(svg(), 7.5);
    same(&format!("<p>{SVG}</p>"), &h);
    // A 10 x 10 viewBox is 10 px, 7.5 pt, wide by default.
    same(SVG, &h);
    let mut h = Document::new();
    h.add_svg(svg(), 7.5);
    h.alt_last("a square").unwrap();
    same(&format!("<img src=\"data:image/svg+xml;base64,{}\" alt=\"a square\">", b64(SVG.as_bytes())), &h);
    let pct: String = SVG.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    same(&format!("<img src=\"data:image/svg+xml,{pct}\" alt=\"a square\">"), &h);
}

#[test]
fn a_link_wraps_a_whole_block_and_an_id_is_an_anchor_before_it() {
    let mut h = Document::new();
    text(&mut h, "Example", Font::Helvetica, 12.0);
    h.link_last(Link::Uri("https://example.com/a?b=1&c=2".into())).unwrap();
    same("<p><a href=\"https://example.com/a?b=1&amp;c=2\">Example</a></p>", &h);

    let mut h = Document::new();
    text(&mut h, "Mail", Font::Helvetica, 12.0);
    h.link_last(Link::Uri("mailto:a@example.com".into())).unwrap();
    same("<p><a href=\"mailto:a@example.com\">Mail</a></p>", &h);

    // A link inside a heading, and a link around an image.
    let mut h = Document::new();
    text(&mut h, "Title", Font::HelveticaBold, 24.0);
    h.heading_last(1).unwrap();
    h.link_last(Link::Uri("https://example.com".into())).unwrap();
    h.add_image(img(3), 6.0);
    h.alt_last("pic").unwrap();
    h.link_last(Link::Anchor("top".into())).unwrap();
    h.add_anchor("top");
    text(&mut h, "Top", Font::Helvetica, 12.0);
    let uri = jpeg_uri(3);
    same(&format!("<h1><a href=\"https://example.com\">Title</a></h1><a href=\"#top\"><img src=\"{uri}\" alt=\"pic\"></a><p id=\"top\">Top</p>"), &h);
}

#[test]
fn an_id_on_any_element_is_an_anchor_before_its_first_block() {
    let mut h = Document::new();
    h.add_anchor("sec");
    h.add_anchor("first");
    text(&mut h, "one", Font::Helvetica, 12.0);
    text(&mut h, "two", Font::Helvetica, 12.0);
    h.add_anchor("tail");
    same("<div id=\"sec\"><p id=\"first\">one</p><p>two</p></div><span id=\"tail\"></span>", &h);
    // An id on an inline element goes before the paragraph; an empty anchor waits for the next block.
    let mut h = Document::new();
    h.add_anchor("a");
    h.add_anchor("b");
    text(&mut h, "text", Font::HelveticaBold, 12.0);
    same("<span id=\"a\"></span><p><b id=\"b\">text</b></p>", &h);
    // An id on a list, a table and a rule.
    let mut h = Document::new();
    h.add_anchor("l");
    text(&mut h, "- x", Font::Helvetica, 12.0);
    h.add_anchor("t");
    h.add_anchor("c");
    h.add_table(table(&[495.0], None, &[&["x"]], 12.0));
    h.add_anchor("r");
    h.add_svg(Svg::parse(HR.as_bytes()).unwrap(), 495.0);
    h.artifact_last().unwrap();
    same("<ul id=\"l\"><li>x</li></ul><table id=\"t\"><tr id=\"c\"><td>x</td></tr></table><hr id=\"r\">", &h);
}

#[test]
fn form_controls_are_fields_with_the_defaults_of_the_note() {
    let mut h = Document::new();
    let mut f = field("city", FieldKind::Text { value: "Oslo".into(), multiline: false }, 200.0, 20.0);
    f.tooltip = Some("Your city".into());
    f.required = true;
    f.read_only = true;
    h.add_field(f);
    same("<input type=\"text\" name=\"city\" value=\"Oslo\" title=\"Your city\" required readonly>", &h);
    // type defaults to text; the id stands in for the name.
    let mut h = Document::new();
    h.add_field(field("q", FieldKind::Text { value: String::new(), multiline: false }, 200.0, 20.0));
    same("<input id=\"q\">", &h);

    let mut h = Document::new();
    h.add_field(field("notes", FieldKind::Text { value: "line1\nline2".into(), multiline: true }, 200.0, 80.0));
    same("<textarea name=\"notes\">\nline1\nline2</textarea>", &h);

    let mut h = Document::new();
    let mut f = field("agree", FieldKind::Checkbox { checked: true }, 14.0, 14.0);
    f.required = true;
    h.add_field(f);
    h.add_field(field("other", FieldKind::Checkbox { checked: false }, 14.0, 14.0));
    same("<input type=\"checkbox\" name=\"agree\" checked required><input type=\"checkbox\" name=\"other\">", &h);

    let mut h = Document::new();
    h.add_field(field("size", FieldKind::Radio { group: "size".into(), export: "s".into(), selected: false }, 14.0, 14.0));
    h.add_field(field("size", FieldKind::Radio { group: "size".into(), export: "m".into(), selected: true }, 14.0, 14.0));
    same("<input type=\"radio\" name=\"size\" value=\"s\"><input type=\"radio\" name=\"size\" value=\"m\" checked>", &h);

    let mut h = Document::new();
    h.add_field(field("fruit", FieldKind::Dropdown { options: vec!["Apple".into(), "Pear".into(), "Plum".into()], selected: Some(1) }, 200.0, 20.0));
    same("<select name=\"fruit\"><option>Apple</option><option selected>Pear</option><option>Plum</option></select>", &h);
    // As a browser shows it, the first option is selected when none is marked.
    let mut h = Document::new();
    h.add_field(field("fruit", FieldKind::Dropdown { options: vec!["Apple".into(), "Pear".into()], selected: Some(0) }, 200.0, 20.0));
    same("<select name=\"fruit\">\n <option value=\"Apple\">Apple</option>\n <option>Pear</option>\n</select>", &h);
}

#[test]
fn a_label_for_a_control_becomes_its_tooltip_and_stays_visible_text() {
    let mut h = Document::new();
    text(&mut h, "Your name", Font::Helvetica, 12.0);
    h.add_anchor("nm");
    let mut f = field("name", FieldKind::Text { value: String::new(), multiline: false }, 200.0, 20.0);
    f.tooltip = Some("Your name".into());
    h.add_field(f);
    same("<p><label for=\"nm\">  Your\n name </label></p><input id=\"nm\" name=\"name\">", &h);
    // The label may come after its control.
    let mut h = Document::new();
    h.add_anchor("nm");
    let mut f = field("name", FieldKind::Text { value: String::new(), multiline: false }, 200.0, 20.0);
    f.tooltip = Some("Your name".into());
    h.add_field(f);
    text(&mut h, "Your name", Font::Helvetica, 12.0);
    same("<input id=\"nm\" name=\"name\"><label for=\"nm\">Your name</label>", &h);
    // A label that names nothing is an error.
    assert_bad("<p>x</p>\n<label for=\"none\">Nothing</label>", &["line 2:", "<label for=\"none\">"]);
}

#[test]
fn a_title_beats_the_label_and_a_wrapping_label_labels_its_control() {
    let mut h = Document::new();
    text(&mut h, "Label", Font::Helvetica, 12.0);
    h.add_anchor("a");
    let mut f = field("a", FieldKind::Text { value: String::new(), multiline: false }, 200.0, 20.0);
    f.tooltip = Some("Own title".into());
    h.add_field(f);
    text(&mut h, "Wrap", Font::Helvetica, 12.0);
    let mut f = field("b", FieldKind::Checkbox { checked: false }, 14.0, 14.0);
    f.tooltip = Some("Wrap".into());
    h.add_field(f);
    same("<label for=\"a\">Label</label><input id=\"a\" title=\"Own title\"><label>Wrap<input type=\"checkbox\" name=\"b\"></label>", &h);
}

#[test]
fn page_breaks_come_from_page_break_and_break_properties() {
    let mut h = Document::new();
    text(&mut h, "one", Font::Helvetica, 12.0);
    h.add_page_break();
    text(&mut h, "two", Font::Helvetica, 12.0);
    same("<p>one</p><div style=\"page-break-before: always\"><p>two</p></div>", &h);
    same("<p>one</p><div style=\"break-before: page\"><p>two</p></div>", &h);
    same("<div style=\"page-break-after: always\"><p>one</p></div><p>two</p>", &h);
    same("<style>.next { break-after: page }</style><p class=\"next\">one</p><p>two</p>", &h);
    // auto and avoid change nothing.
    let mut plain = Document::new();
    text(&mut plain, "one", Font::Helvetica, 12.0);
    text(&mut plain, "two", Font::Helvetica, 12.0);
    same("<p style=\"page-break-before: auto\">one</p><p style=\"break-after: avoid\">two</p>", &plain);
    // Before and after on one element are two breaks; on a table, a rule, a list, an image and a control.
    let mut h = Document::new();
    h.add_page_break();
    h.add_table(table(&[495.0], None, &[&["x"]], 12.0));
    h.add_page_break();
    same("<table style=\"page-break-before: always; page-break-after: always\"><tr><td>x</td></tr></table>", &h);
    let mut h = Document::new();
    h.add_page_break();
    h.add_field(field("f", FieldKind::Checkbox { checked: false }, 14.0, 14.0));
    h.add_page_break();
    same("<input type=\"checkbox\" name=\"f\" style=\"break-before: page; break-after: page\">", &h);
}

#[test]
fn the_title_and_language_fill_the_metadata_only_when_the_document_has_none() {
    let page = "<!DOCTYPE html><html lang=\"en-GB\"><head><meta charset=\"utf-8\"><title>  My \n report </title></head><body><p>x</p></body></html>";
    let d = html(page);
    assert_eq!(d.metadata().title.as_deref(), Some("My report"));
    assert_eq!(d.metadata().language.as_deref(), Some("en-GB"));
    // The same bytes as hand-set metadata.
    let mut h = Document::new();
    let mut m = Metadata::default();
    m.title = Some("My report".into());
    m.language = Some("en-GB".into());
    h.set_metadata(m).unwrap();
    text(&mut h, "x", Font::Helvetica, 12.0);
    assert_eq!(pdf(&d), pdf(&h));

    let mut own = Metadata::default();
    own.title = Some("Mine".into());
    let mut d = Document::new();
    d.set_metadata(own).unwrap();
    d.add_html(page, &HtmlOptions::default()).unwrap();
    assert_eq!(d.metadata().title.as_deref(), Some("Mine"));
    assert_eq!(d.metadata().language.as_deref(), Some("en-GB"));
    // A second page does not replace what the first set.
    d.add_html("<html lang=\"de\"><head><title>Other</title></head></html>", &HtmlOptions::default()).unwrap();
    assert_eq!(d.metadata().title.as_deref(), Some("Mine"));
    assert_eq!(d.metadata().language.as_deref(), Some("en-GB"));
    // A page with neither leaves the metadata empty; an empty title is no title.
    let d = html("<head><title> </title></head><p>x</p>");
    assert_eq!(d.metadata(), &Metadata::default());
}

// ---------------------------------------------------------------------------------------------------------
// Equivalence: one test per CSS property
// ---------------------------------------------------------------------------------------------------------

#[test]
fn font_size_accepts_px_pt_pc_mm_cm_and_in_and_inherits() {
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 12.0);
    for v in ["12pt", "16px", "1pc", "12PT", "0.1666666666666666in"] {
        let _ = v;
    }
    for v in ["12pt", "16px", "1pc"] {
        same(&format!("<p style=\"font-size: {v}\">x</p>"), &h);
    }
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 72.0);
    for v in ["72pt", "96px", "6pc", "25.4mm", "2.54cm", "1in"] {
        same(&format!("<p style=\"font-size: {v}\">x</p>"), &h);
    }
    // A rule, inheritance by children, and the inline style over the rule.
    let mut h = Document::new();
    text(&mut h, "a", Font::Helvetica, 20.0);
    text(&mut h, "b", Font::Helvetica, 20.0);
    text(&mut h, "c", Font::Helvetica, 8.0);
    same("<style>div { font-size: 20pt }</style><div><p>a</p><div>b</div><p style=\"font-size: 8pt\">c</p></div>", &h);
    // body is a block of its own; a size on the body reaches a paragraph and a table.
    let mut h = Document::new();
    text(&mut h, "a", Font::Helvetica, 15.0);
    same("<html><body style=\"font-size: 15pt\"><p>a</p></body></html>", &h);
}

#[test]
fn font_weight_selects_the_bold_face_for_bold_and_600_to_900() {
    let mut h = Document::new();
    text(&mut h, "x", Font::HelveticaBold, 12.0);
    for v in ["bold", "600", "700", "900", "BOLD"] {
        same(&format!("<p style=\"font-weight: {v}\">x</p>"), &h);
    }
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 12.0);
    for v in ["normal", "100", "400", "500"] {
        same(&format!("<p style=\"font-weight: {v}\">x</p>"), &h);
    }
    // A heading can be made regular, a paragraph bold by a rule; it inherits.
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 24.0);
    h.heading_last(1).unwrap();
    text(&mut h, "y", Font::HelveticaBold, 12.0);
    text(&mut h, "z", Font::HelveticaBold, 12.0);
    same("<style>h1 { font-weight: normal } .b { font-weight: bold }</style><h1>x</h1><div class=\"b\"><p>y</p><div>z</div></div>", &h);
}

#[test]
fn font_family_maps_the_built_in_names() {
    let mut sans = Document::new();
    text(&mut sans, "x", Font::Helvetica, 12.0);
    let mut sans_bold = Document::new();
    text(&mut sans_bold, "x", Font::HelveticaBold, 12.0);
    let mut mono = Document::new();
    text(&mut mono, "x", Font::Courier, 12.0);
    let mut mono_bold = Document::new();
    text(&mut mono_bold, "x", Font::CourierBold, 12.0);
    for f in ["Helvetica", "Arial", "sans-serif", "ARIAL", "'Arial'", "&quot;Helvetica&quot;, Arial"] {
        same(&format!("<p style=\"font-family: {f}\">x</p>"), &sans);
        same(&format!("<p style=\"font-family: {f}; font-weight: bold\">x</p>"), &sans_bold);
    }
    for f in ["Courier", "monospace", "courier", "Unknown, monospace", "'No Such Font', &quot;Nope&quot;, Courier"] {
        same(&format!("<p style=\"font-family: {f}\">x</p>"), &mono);
        same(&format!("<p style=\"font-family: {f}; font-weight: bold\">x</p>"), &mono_bold);
    }
    // font-family inherits; <pre> is monospace unless a family says otherwise.
    same("<div style=\"font-family: monospace\"><p>x</p></div>", &mono);
    same("<pre>x</pre>", &mono);
    same("<pre style=\"font-family: Arial\">x</pre>", &sans);
}

#[test]
fn width_and_height_size_images_svgs_and_controls() {
    // Image: CSS width, height alone keeps the aspect ratio (8 x 8: the same), both must agree.
    let mut h = Document::new();
    h.add_image(img(3), 60.0);
    let uri = jpeg_uri(3);
    same(&format!("<img src=\"{uri}\" style=\"width: 60pt\">"), &h);
    same(&format!("<img src=\"{uri}\" style=\"height: 80px\">"), &h);
    same(&format!("<img src=\"{uri}\" style=\"width: 80px; height: 60pt\">"), &h);
    // CSS wins over the attribute.
    same(&format!("<img src=\"{uri}\" width=\"10\" style=\"width: 60pt\">"), &h);
    same(&format!("<style>img {{ width: 60pt }}</style><img src=\"{uri}\" width=\"10\">"), &h);
    // An svg: a 10 x 10 viewBox, sized by a rule, a class, an id and its own style attribute.
    let mut h = Document::new();
    h.add_svg(svg(), 100.0);
    for page in [
        format!("<svg style=\"width: 100pt\" viewBox=\"0 0 10 10\"><rect width=\"5\" height=\"5\" fill=\"red\"/></svg>"),
        format!("<style>svg {{ width: 100pt }}</style>{SVG}"),
        format!("<style>.s {{ width: 100pt }}</style><svg class=\"s\" viewBox=\"0 0 10 10\"><rect width=\"5\" height=\"5\" fill=\"red\"/></svg>"),
        format!("<style>#s {{ height: 100pt }}</style><svg id=\"s\" viewBox=\"0 0 10 10\"><rect width=\"5\" height=\"5\" fill=\"red\"/></svg>"),
    ] {
        let mut hand = h.clone();
        if page.contains("id=\"s\"") {
            hand = Document::new();
            hand.add_anchor("s");
            hand.add_svg(svg(), 100.0);
        }
        same(&page, &hand);
    }
    // Form controls.
    let mut h = Document::new();
    h.add_field(field("t", FieldKind::Text { value: String::new(), multiline: false }, 120.0, 30.0));
    h.add_field(field("a", FieldKind::Text { value: String::new(), multiline: true }, 300.0, 100.0));
    h.add_field(field("c", FieldKind::Checkbox { checked: false }, 20.0, 20.0));
    h.add_field(field("d", FieldKind::Dropdown { options: vec!["x".into()], selected: Some(0) }, 90.0, 24.0));
    same(
        "<input name=\"t\" style=\"width: 120pt; height: 30pt\"><textarea name=\"a\" style=\"width: 300pt; height: 100pt\"></textarea>\
         <input type=\"checkbox\" name=\"c\" style=\"width: 20pt\"><select name=\"d\" style=\"width: 90pt; height: 24pt\"><option>x</option></select>",
        &h,
    );
}

#[test]
fn display_none_skips_a_subtree_and_block_and_inline_are_accepted_where_they_hold() {
    let mut h = Document::new();
    text(&mut h, "shown", Font::Helvetica, 12.0);
    same("<p style=\"display: none\">hidden <b>x</b></p><p>shown</p><div style=\"display:none\"><p>gone</p><img src=\"nope\"></div>", &h);
    same("<style>.x { display: none }</style><p>shown</p><table class=\"x\"><tr><td>x</td></tr></table>", &h);
    same("<p style=\"display: block\">shown</p>", &h);
    same("<p><span style=\"display: inline\">shown</span></p>", &h);
    // An inline element made a block is a container of its own.
    let mut h = Document::new();
    text(&mut h, "a", Font::HelveticaBold, 12.0);
    text(&mut h, "b", Font::Helvetica, 12.0);
    same("<b style=\"display: block\">a</b><span style=\"display: block\">b</span>", &h);
    // display: none on one cell leaves the others.
    let mut h = Document::new();
    h.add_table(table(&[495.0], None, &[&["a"]], 12.0));
    same("<table><tr><td>a</td><td style=\"display: none\">b</td></tr></table>", &h);
}

#[test]
fn the_style_attribute_beats_rules_and_specificity_and_order_decide_the_rest() {
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 10.0);
    text(&mut h, "y", Font::Helvetica, 14.0);
    text(&mut h, "z", Font::Helvetica, 18.0);
    same(
        "<style>p { font-size: 18pt } .a { font-size: 14pt } #i { font-size: 10pt }</style>\
         <p id=\"i\" class=\"a\">x</p><p class=\"a\">y</p><p>z</p>",
        &{
            let mut h2 = Document::new();
            text(&mut h2, "x", Font::Helvetica, 10.0);
            text(&mut h2, "y", Font::Helvetica, 14.0);
            text(&mut h2, "z", Font::Helvetica, 18.0);
            h2.add_anchor("i");
            // The anchor goes before the block it names.
            let mut h3 = Document::new();
            h3.add_anchor("i");
            text(&mut h3, "x", Font::Helvetica, 10.0);
            text(&mut h3, "y", Font::Helvetica, 14.0);
            text(&mut h3, "z", Font::Helvetica, 18.0);
            h3
        },
    );
    let _ = h;
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 9.0);
    same("<style>p { font-size: 20pt }</style><style>p { font-size: 11pt }</style><p style=\"font-size: 9pt\">x</p>", &h);
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 11.0);
    same("<style>p { font-size: 20pt }</style><style>p { font-size: 11pt }</style><p>x</p>", &h);
    // An author rule beats the built-in heading size.
    let mut h = Document::new();
    text(&mut h, "x", Font::HelveticaBold, 30.0);
    h.heading_last(1).unwrap();
    same("<style>h1 { font-size: 30pt }</style><h1>x</h1>", &h);
}

// ---------------------------------------------------------------------------------------------------------
// Rejections by name and line
// ---------------------------------------------------------------------------------------------------------

#[test]
fn errors_name_the_line_and_the_feature() {
    assert_bad("<p>ok</p>\n<p>fine</p>\n<form></form>", &["line 3:", "<form>"]);
    assert_bad("<p>ok</p>\n\n\n<iframe></iframe>", &["line 4:", "<iframe>"]);
    assert_bad("<p>x</p>\n<p color=\"red\">y</p>", &["line 2:", "attribute `color` of <p>"]);
    assert_bad("<p style=\"color: notacolor\">x</p>", &["line 1:", "color `notacolor`"]);
    assert_bad("<p>a</p>\n<p style=\"margin: 4pt\">x</p>", &["line 2:", "margin"]);
    assert_bad("<p style=\"font-size: 50%\">x</p>", &["`%`"]);
    assert_bad("<p style=\"font-size: 1.2em\">x</p>", &["`em`"]);
    assert_bad("<p style=\"float: left\">x</p>", &["`float`"]);
    assert_bad("<style>\np { font-size: 12pt }\ndiv p { color: red }\n</style>", &["line 3:", "combinators"]);
    assert_bad("<style>\n@import url(x.css);\n</style><p>x</p>", &["line 2:", "@import"]);
    assert_bad("<style media=\"print\">p { font-size: 9pt }</style>", &["line 1:", "`media`"]);
    assert_bad("<style type=\"text/less\">p {}</style>", &["text/css"]);
    assert_bad("<p>x</p>\n<link rel=\"stylesheet\" href=\"a.css\">", &["line 2:", "<link>", "external stylesheets"]);
    assert_bad("<script>1</script>", &["line 1:", "script"]);
    assert_bad("<p>x</p><p>unclosed", &["line 1:"]);
    assert_bad("<p>&bogus;</p>", &["&bogus;"]);
    assert_bad("<p style=\"width: 10pt\">x</p>", &["`width` does not apply to <p>"]);
    assert_bad("<p style=\"height: 10pt\">x</p>", &["`height` does not apply to <p>"]);
    assert_bad("<table style=\"height: 10pt\"><tr><td>x</td></tr></table>", &["`height` does not apply to <table>"]);
    assert_bad("<p><span style=\"page-break-before: always\">x</span></p>", &["page break", "<span>"]);
    assert_bad("<p style=\"display: inline\">x</p>", &["display: inline", "<p>"]);
    assert_bad("<p style=\"display: flex\">x</p>", &["display"]);
    assert_bad("<section><p>x</p></section>", &["<section>", "<div>"]);
    assert_bad("<p>a <code>b</code></p>", &["<code>"]);
    assert_bad("<button>go</button>", &["<button>"]);
    assert_bad("<input type=\"password\" name=\"p\">", &["type=\"password\"", "text, checkbox and radio"]);
    assert_bad("<p>x</p>\n<input type=\"radio\" value=\"a\" id=\"r\">", &["line 2:", "radio", "needs a name"]);
    assert_bad("<input type=\"radio\" name=\"g\">", &["needs a value"]);
    assert_bad("<input type=\"checkbox\" name=\"c\" value=\"yes\">", &["`value`", "check box"]);
    assert_bad("<input type=\"text\" name=\"t\" checked>", &["`checked`"]);
    assert_bad("<input type=\"checkbox\" name=\"c\" required=\"no\">", &["required=\"no\""]);
    assert_bad("<input>", &["needs a name"]);
    assert_bad("<input type=\"checkbox\" name=\"c\" style=\"width: 10pt; height: 20pt\">", &["square"]);
    assert_bad("<input name=\"t\" placeholder=\"x\">", &["`placeholder`"]);
    assert_bad("<select name=\"s\"><optgroup><option>a</option></optgroup></select>", &["optgroup"]);
    assert_bad("<select name=\"s\"><option selected>a</option><option selected>b</option></select>", &["two <option selected>"]);
    assert_bad("<select name=\"s\"><option value=\"1\">a</option></select>", &["differs from its text"]);
    assert_bad("<textarea name=\"t\"><b>x</b></textarea>", &["<textarea> holds text only"]);
    assert_bad("<p title=\"tip\">x</p>", &["`title`", "form control"]);
    assert_bad("<p onclick=\"x()\">x</p>", &["`onclick`", "scripts never run"]);
    assert_bad("<p lang=\"en\">x</p>", &["`lang`"]);
    assert_bad("<table><tr><td colspan=\"2\">x</td></tr></table>", &["`colspan`", "spanning"]);
    assert_bad("<table><tr><td>a <b>b</b></td></tr></table>", &["<b>", "table cell"]);
    assert_bad("<table><tfoot></tfoot></table>", &["<tfoot>"]);
    assert_bad("<table><caption>c</caption></table>", &["<caption>"]);
    assert_bad("<table></table>", &["no cells"]);
    assert_bad("<table><thead><tr><td>a</td></tr><tr><td>b</td></tr></thead></table>", &["<thead>", "2 rows"]);
    assert_bad("<table><tr><td style=\"font-size: 8pt\">x</td></tr></table>", &["share one font"]);
    assert_bad("<table style=\"font-weight: bold\"><tr><td>x</td></tr></table>", &["bold"]);
    assert_bad("<table style=\"font-family: monospace\"><tr><td>x</td></tr></table>", &["Courier"]);
    assert_bad("<table><tr><td width=\"10\">a</td></tr><tr><td width=\"20\">b</td></tr></table>", &["two widths"]);
    assert_bad("<table style=\"width: 100pt\"><tr><td width=\"200\">a</td><td>b</td></tr></table>", &["leave no room", "100"]);
    assert_bad("<ul>text<li>x</li></ul>", &["text directly inside <ul>"]);
    assert_bad("<ul><p>x</p></ul>", &["only <li>"]);
    assert_bad("<li>x</li>", &["<li>"]);
    assert_bad("<td>x</td>", &["<td>", "<table>"]);
    assert_bad("<p><div>x</div></p>", &["<div> cannot be inside <p>"]);
    assert_bad("<h1><img src=\"data:image/jpeg;base64,AA==\"></h1>", &["<img> cannot be inside <h1>"]);
    assert_bad("<head><title>a</title><title>b</title></head>", &["second <title>"]);
    assert_bad("<head><meta name=\"x\" content=\"y\"></head>", &["attribute `name`"]);
    assert_bad("<head><meta charset=\"latin1\"></head>", &["charset"]);
    assert_bad("<title>x</title>", &["<title>", "head"]);
    assert_bad("<html lang=\"not a tag\"><body></body></html>", &["<html lang>", "BCP 47"]);
    assert_bad("<html><p>x</p></html>", &["<p> directly inside <html>"]);
    assert_bad("<div><body></body></div>", &["<body>"]);
    assert_bad("<p id=\"a b\">x</p>", &["id", "A-Z"]);
    assert_bad("<p id=\"a\">x</p>\n<p id=\"a\">y</p>", &["line 2:", "id \"a\" is used twice"]);
    assert_bad("<a href=\"ftp://x.org/f\">x</a>", &["<a href", "scheme"]);
    assert_bad("<a href=\"page.html\">x</a>", &["scheme"]);
    assert_bad("<a href=\"javascript:alert(1)\">x</a>", &["scheme"]);
    assert_bad("<a href=\"https://x.org/a b\">x</a>", &["printable ASCII"]);
    // The scheme is checked on the decoded value, so case, entities, percent-encoding and blanks get no other scheme
    // through: an entity-encoded `j` is still `javascript:`, and `%6A` never becomes one.
    for href in ["JaVaScRiPt:alert(1)", "&#106;avascript:alert(1)", "&#x6A;avascript:alert(1)", "%6Aavascript:alert(1)", "  javascript:alert(1)", "data:text/html,x", "vbscript:x"] {
        assert_bad(&format!("<a href=\"{href}\">x</a>"), &["<a href", "scheme"]);
    }
    for href in ["java&#9;script:alert(1)", "java&#10;script:alert(1)"] {
        assert_bad(&format!("<a href=\"{href}\">x</a>"), &["<a href", "printable ASCII"]);
    }
}

#[test]
fn a_page_that_is_not_valid_html_is_refused_by_the_tokenizer_with_its_line() {
    assert_bad("<p>one</p>\n<p>two\n</div>", &["line 3:"]);
    assert_bad("<p class=x>one</p>", &["line 1:"]);
    assert_bad("<!DOCTYPE html><!DOCTYPE html><p>x</p>", &["DOCTYPE"]);
    assert_bad(&"<div>".repeat(65), &["line 1:"]);
    // 64 levels is the limit; the converter recurses that deep through blocks and through inline elements.
    let mut h = Document::new();
    text(&mut h, "x", Font::Helvetica, 12.0);
    same(&format!("{}x{}", "<div>".repeat(64), "</div>".repeat(64)), &h);
    same(&format!("<p>{}x{}</p>", "<span>".repeat(63), "</span>".repeat(63)), &h);
    same(&format!("{}<p>x</p>{}", "<div>".repeat(40), "</div>".repeat(40)), &h);
}

#[test]
fn display_other_than_none_on_a_part_of_a_list_or_table_is_refused() {
    assert_bad("<ul><li style=\"display: inline\">x</li></ul>", &["<li>", "inline"]);
    assert_bad("<table><tr><td style=\"display: block\">x</td></tr></table>", &["<td>", "display: block"]);
    assert_bad("<table><tr style=\"display: inline\"><td>x</td></tr></table>", &["<tr>", "display: inline"]);
    assert_bad("<select name=\"s\"><option style=\"display: block\">a</option></select>", &["<option>", "display: block"]);
    // On a list item, block is what it is already.
    html("<ul><li style=\"display: block\">x</li></ul>");
}

#[test]
fn data_uri_forms_are_read_like_a_browser_reads_them() {
    let mut h = Document::new();
    h.add_image(img(3), 6.0);
    let uri = jpeg_uri(3);
    // Case of the scheme, type and parameter; no padding; padding present.
    same(&format!("<img src=\"{}\">", uri.replacen("data:image/jpeg;base64", "DATA:Image/JPEG;BASE64", 1)), &h);
    same(&format!("<img src=\"{}\">", uri.trim_end_matches('=')), &h);
    same(&format!("<img src=\" {uri} \">"), &h);
    // Wrong padding.
    if uri.ends_with('=') {
        assert_bad(&format!("<img src=\"{uri}=\">"), &["padding"]);
    }
    // A page of 12 MiB of one character is refused as a JPEG, quickly and without a panic.
    let started = std::time::Instant::now();
    let m = bad(&format!("<img src=\"data:image/jpeg;base64,{}\">", "A".repeat(12 << 20)));
    assert!(m.contains("bad jpeg"), "{m}");
    assert!(started.elapsed().as_secs() < 20);
}

// ---------------------------------------------------------------------------------------------------------
// Fonts
// ---------------------------------------------------------------------------------------------------------

#[test]
fn a_named_font_is_used_by_family_and_bold_picks_the_pair() {
    let (mut d, regular, bold) = with_fonts();
    d.add_html(
        "<p style=\"font-family: Test\">ABC</p>\
         <p style=\"font-family: test; font-weight: bold\">DEA</p>\
         <p style=\"font-family: 'TEST   BOLD'\">BCD</p>\
         <h1 style=\"font-family: Test\">ECA</h1>\
         <p style=\"font-family: Missing, Test\">AB</p>",
        &HtmlOptions::default(),
    )
    .unwrap();
    let (mut h, r, b) = with_fonts();
    let _ = (regular, bold);
    h.add_text("ABC", r, 12.0);
    h.add_text("DEA", b, 12.0);
    h.add_text("BCD", b, 12.0);
    h.add_text("ECA", b, 24.0);
    h.heading_last(1).unwrap();
    h.add_text("AB", r, 12.0);
    assert_eq!(pdf(&d), pdf(&h));
    assert!(pdf(&d).len() > 3000, "the fonts are embedded");
}

#[test]
fn a_bold_request_without_a_bold_face_is_refused_naming_the_registration() {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.name_font("Solo", f).unwrap();
    let before = pdf(&d);
    let m = bad_in(&mut d, "<p>x</p>\n<h1 style=\"font-family: Solo\">ABC</h1>");
    assert!(m.contains("line 2:") && m.contains("Solo Bold") && m.contains("name_font"), "{m}");
    assert_eq!(pdf(&d), before);
    // Regular is fine, and so is asking for the bold file by its name.
    d.add_html("<p style=\"font-family: Solo\">ABC</p><h1 style=\"font-family: Solo; font-weight: normal\">ABC</h1>", &HtmlOptions::default()).unwrap();
    let g = d.add_font(FONT.to_vec()).unwrap();
    d.name_font("Solo Bold", g).unwrap();
    d.add_html("<h1 style=\"font-family: Solo\">ABC</h1><p style=\"font-family: 'Solo Bold'; font-weight: bold\">ABC</p>", &HtmlOptions::default()).unwrap();
}

#[test]
fn an_unknown_family_list_is_an_error_and_a_registered_name_shadows_a_built_in_one() {
    assert_bad("<p>x</p>\n<p style=\"font-family: Palatino, Garamond\">y</p>", &["line 2:", "Palatino, Garamond", "name_font"]);
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.name_font("Arial", f).unwrap();
    d.add_html("<p style=\"font-family: Arial\">ABC</p>", &HtmlOptions::default()).unwrap();
    let mut h = Document::new();
    let hf = h.add_font(FONT.to_vec()).unwrap();
    h.add_text("ABC", hf, 12.0);
    assert_eq!(pdf(&d), pdf(&h));
}

#[test]
fn name_font_validates_the_name_and_the_font_and_refuses_a_duplicate() {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.name_font("Open Sans", f).unwrap();
    let g = d.add_font(FONT.to_vec()).unwrap();
    let before = pdf(&d);
    for name in ["Open Sans", "open  sans", " OPEN SANS ", "oPeN   sAnS"] {
        let Err(Error::BadFont(m)) = d.name_font(name, g) else { panic!("{name:?} was accepted twice") };
        assert!(m.contains("already taken"), "{m}");
    }
    for name in ["", "   ", "a,b", "a\nb", "a\tb", "a\u{7f}", "a\"b", "a'b", "a\\b", &"x".repeat(65)] {
        assert!(matches!(d.name_font(name, g), Err(Error::BadFont(_))), "{name:?}");
    }
    assert!(d.name_font(&"x".repeat(64), g).is_ok());
    assert!(d.name_font("Zero\u{e9}", g).is_ok(), "non-ASCII names are fine");
    // A font of another document is refused.
    let mut other = Document::new();
    let foreign = other.add_font(FONT.to_vec()).unwrap();
    assert!(matches!(d.name_font("Foreign", foreign), Err(Error::BadFont(_))));
    // Names are not part of the output.
    let mut clean = Document::new();
    clean.add_font(FONT.to_vec()).unwrap();
    clean.add_font(FONT.to_vec()).unwrap();
    assert_eq!(before, pdf(&clean));
    // The limit.
    let mut many = Document::new();
    let id = many.add_font(FONT.to_vec()).unwrap();
    for i in 0..256 {
        many.name_font(&format!("n{i}"), id).unwrap();
    }
    assert!(matches!(many.name_font("one more", id), Err(Error::BadFont(m)) if m.contains("256")));
    // A clone keeps the names, and its fonts.
    let mut c = d.clone();
    c.add_html("<p style=\"font-family: open sans\">ABC</p>", &HtmlOptions::default()).unwrap();
}

// ---------------------------------------------------------------------------------------------------------
// Inline formatting
// ---------------------------------------------------------------------------------------------------------

#[test]
fn bold_wrapping_a_whole_paragraph_is_accepted_and_composes() {
    let mut h = Document::new();
    text(&mut h, "Total", Font::HelveticaBold, 12.0);
    same("<p><b>Total</b></p>", &h);
    same("<p>  <strong>Total</strong>\n</p>", &h);
    same("<p><b><span>Total</span></b></p>", &h);
    same("<p><span style=\"font-weight: bold\">Total</span></p>", &h);
    same("<p><b>Tot<span id=\"x\"></span>al</b></p>", &{
        let mut h2 = Document::new();
        h2.add_anchor("x");
        text(&mut h2, "Total", Font::HelveticaBold, 12.0);
        h2
    });
    same("<div><b>Total</b></div>", &h);
    same("<li style=\"display: none\">x</li><ul><li><b>Total</b></li></ul>", &{
        let mut h2 = Document::new();
        text(&mut h2, "- Total", Font::HelveticaBold, 12.0);
        h2
    });
    // A rule on the span sets the paragraph's size, and the <i> around it picks the oblique face.
    let mut h = Document::new();
    text(&mut h, "x", Font::HelveticaOblique, 20.0);
    same("<style>.big { font-size: 20pt }</style><p><i><span class=\"big\">x</span></i></p>", &h);
    let mut h = Document::new();
    text(&mut h, "x", Font::HelveticaOblique, 12.0);
    same("<p><em>x</em></p>", &h);
    // b around the text of a heading or a table-less paragraph with a <br> inside.
    let mut h = Document::new();
    text(&mut h, "a\nb", Font::HelveticaBold, 12.0);
    same("<p><b>a<br>b</b></p>", &h);
    // Two paragraphs split by an image, each wrapped by the same <b>.
    let mut h = Document::new();
    text(&mut h, "a", Font::HelveticaBold, 12.0);
    h.add_image(img(3), 6.0);
    text(&mut h, "b", Font::HelveticaBold, 12.0);
    same(&format!("<b>a<img src=\"{}\">b</b>", jpeg_uri(3)), &h);
    // A link inside bold and bold inside a link.
    let mut h = Document::new();
    text(&mut h, "x", Font::HelveticaBold, 12.0);
    h.link_last(Link::Uri("https://example.com".into())).unwrap();
    same("<p><a href=\"https://example.com\"><b>x</b></a></p>", &h);
    same("<p><b><a href=\"https://example.com\">x</a></b></p>", &h);
}

#[test]
fn inline_formatting_of_part_of_a_paragraph_is_refused_with_advice_to_split_it() {
    for (page, line) in [
        ("<p>a <b>b</b> c</p>", 1),
        ("<p>a\n<strong>b</strong></p>", 2),
        ("<p><b>a</b> b</p>", 1),
        ("<p><b>a</b> <i>b</i></p>", 1),
        ("<p><span>a <span>b</span></span></p>", 1),
        ("<h1>Title <em>x</em></h1>", 1),
        ("<p>one<br><b>two</b></p>", 1),
        ("<div>x\n\n<span>y</span></div>", 3),
    ] {
        let m = bad(page);
        assert!(m.starts_with(&format!("line {line}:")), "{page:?}: {m}");
        assert!(m.contains("split the paragraph"), "{page:?}: {m}");
    }
    let m = bad("<p>See <a href=\"https://example.com\">this</a> page</p>");
    assert!(m.contains("split the paragraph") && m.contains("link"), "{m}");
    let m = bad("<p><a href=\"https://example.com\">this</a> and <a href=\"#x\">that</a></p>");
    assert!(m.contains("split the paragraph"), "{m}");
    // A link around two blocks is not one block.
    let m = bad(&format!("<a href=\"https://example.com\">text <img src=\"{}\"></a>", jpeg_uri(3)));
    assert!(m.contains("one block"), "{m}");
    // A block inside an inline element, a link in a link, and a control in a link.
    assert_bad("<span><p>x</p></span>", &["<p> is a block", "<span>"]);
    assert_bad("<a href=\"https://example.com\"><a href=\"https://example.org\">x</a></a>", &["link inside a link"]);
    assert_bad("<a href=\"https://example.com\"><input name=\"n\"></a>", &["<input> cannot be a link"]);
    assert_bad("<label>a<label>b</label></label>", &["<label> inside a <label>"]);
    assert_bad("<a href=\"https://example.com\" style=\"display: block\">x</a>", &["display: block on <a>"]);
    // An anchor with no href is a plain wrapper.
    let mut h = Document::new();
    h.add_anchor("here");
    text(&mut h, "x", Font::Helvetica, 12.0);
    same("<p><a id=\"here\">x</a></p>", &h);
}

// ---------------------------------------------------------------------------------------------------------
// Images and the guarantee that nothing is read
// ---------------------------------------------------------------------------------------------------------

#[test]
fn bad_images_are_refused_with_their_line() {
    // Bad base64: a byte outside the alphabet, a bad length, data after padding, non-zero trailing bits.
    for data in ["AAAA!AAA", "AAAAA", "AA=A", "AB==", "AAA=A"] {
        let m = bad(&format!("<p>x</p>\n<img src=\"data:image/jpeg;base64,{data}\">"));
        assert!(m.starts_with("line 2:") && m.contains("base64"), "{data}: {m}");
    }
    // Valid base64 that is not a JPEG: the JPEG parser's message and the line.
    let m = bad("<p>x</p>\n<img src=\"data:image/jpeg;base64,AAAA\">");
    assert!(m.starts_with("line 2:") && m.contains("bad jpeg"), "{m}");
    // GIF and others are named; JPEG and PNG must be base64; unknown parameters and missing parts.
    assert_bad("<img src=\"data:image/gif;base64,R0lGODlh\">", &["line 1:", "image/gif", "JPEG", "PNG", "SVG"]);
    assert_bad("<img src=\"data:image/png,%89PNG\">", &["must be base64"]);
    // Valid base64 that is not a PNG: the decoder's message and the line. A header over the pixel limit is refused
    // from the header, and 12 MiB of one character quickly.
    let m = bad("<p>x</p>\n<img src=\"data:image/png;base64,AAAA\">");
    assert!(m.starts_with("line 2:") && m.contains("bad png"), "{m}");
    let huge = tiny_png(60000, 60000, 8, 6, None, None, &[0, 0, 0, 0, 0]);
    let m = bad(&format!("<p>x</p>\n<img src=\"{}\">", png_uri(&huge)));
    assert!(m.starts_with("line 2:") && m.contains("bad png") && m.contains("limit"), "{m}");
    let m = bad(&format!("<img src=\"data:image/png;base64,{}\">", "A".repeat(12 << 20)));
    assert!(m.contains("bad png"), "{m}");
    assert_bad("<img src=\"data:image/jpeg,%FF%D8\">", &["must be base64"]);
    assert_bad("<img src=\"data:image/jpeg;foo=1;base64,AAAA\">", &["parameter"]);
    assert_bad("<img src=\"data:;base64,AAAA\">", &["no media type"]);
    assert_bad("<img src=\"data:image/jpeg;base64\">", &["no comma"]);
    assert_bad("<img alt=\"x\">", &["no src"]);
    assert_bad("<img src=\"x\" srcset=\"y\">", &["`srcset`"]);
    // Only a number of pixels, a positive one, and no percentages.
    let uri = jpeg_uri(3);
    assert_bad(&format!("<img src=\"{uri}\" width=\"50%\">"), &["percentages"]);
    assert_bad(&format!("<img src=\"{uri}\" width=\"abc\">"), &["width"]);
    assert_bad(&format!("<img src=\"{uri}\" width=\"0\">"), &["out of range"]);
    // Width and height that do not keep the aspect ratio of the picture.
    assert_bad(&format!("<img src=\"{uri}\" style=\"width: 100pt; height: 20pt\">"), &["aspect ratio"]);
    // A bad alt text is refused with the line (blank).
    assert_bad(&format!("<p>x</p>\n<img src=\"{uri}\" alt=\"  \">"), &["line 2:", "alt", "blank"]);
    // An svg image with a feature outside the subset.
    let svg = b64(b"<svg viewBox=\"0 0 1 1\"><filter/></svg>");
    assert_bad(&format!("<img src=\"data:image/svg+xml;base64,{svg}\">"), &["line 1:", "svg data", "filter"]);
    assert_bad("<img src=\"data:image/svg+xml,%ZZ\">", &["%"]);
}

#[test]
fn quoted_input_in_an_error_message_cannot_add_a_line() {
    // Each message starts with `line N:`. A character reference turns into a real line feed, a C1 control or a line
    // separator, and none of what the adapters quote may reach the message as it is: a forged `line 9:` must not
    // become a line of its own, whichever code quotes it.
    fn clean(m: &str) {
        assert!(!m.chars().any(|c| c.is_control() || c == '\u{2028}' || c == '\u{2029}'), "{m:?}");
        assert_eq!(m.lines().count(), 1, "{m:?}");
    }
    let m = bad("<img src=\"x&#10;line 9: forged\">");
    assert!(m.starts_with("line 1:") && m.contains("x\\nline 9: forged"), "{m:?}");
    clean(&m);
    // A line separator, which Python's `splitlines` and a multi-line JavaScript regex also break on.
    let m = bad("<img src=\"x&#x2028;line 9: forged\">");
    assert!(m.starts_with("line 1:") && m.contains("x\\u{2028}line 9: forged"), "{m:?}");
    clean(&m);
    // A selector, with the line it is on.
    let m = bad("<style>p { font-size: 12pt }\ndiv\np { color: red }</style>");
    assert!(m.starts_with("line 2:") && m.contains("div\\np"), "{m:?}");
    clean(&m);
    // A C1 control (U+0085, next line) in an at-rule name, which no quoting helper touches.
    let m = bad("<style>@a\u{85}b { }</style>");
    assert!(m.starts_with("line 1:") && m.contains("@a\\u{85}b"), "{m:?}");
    clean(&m);
    // SVG: an encoding name in an XML declaration, a value in an inline <svg>, and a value given to `Svg::parse`.
    let svg = b64(b"<?xml version=\"1.0\" encoding=\"a\nline 9: forged\"?><svg viewBox=\"0 0 1 1\"/>");
    let m = bad(&format!("<img src=\"data:image/svg+xml;base64,{svg}\">"));
    assert!(m.starts_with("line 1:") && m.contains("a\\nline 9: forged"), "{m:?}");
    clean(&m);
    let m = bad("<svg viewBox=\"0 0 1 1\"><rect width=\"1\" height=\"1\" fill=\"x&#10;line 9: forged\"/></svg>");
    assert!(m.starts_with("line 1:") && m.contains("x\\nline 9: forged"), "{m:?}");
    clean(&m);
    let m = match Svg::parse(b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\" width=\"x&#10;line 9: forged\"/>") {
        Err(Error::BadSvg(m)) => m,
        other => panic!("expected BadSvg, got {other:?}"),
    };
    assert!(m.contains("x\\nline 9: forged"), "{m:?}");
    clean(&m);
}

#[test]
fn a_page_of_pngs_is_held_to_the_content_limit_and_leaves_the_document_alone() {
    // 1000 x 700 gray is 700,000 bytes decoded, from a few KB of PNG.
    let png = gray_png(1000, 700);
    assert!(png.len() < 20_000, "the test needs a PNG far smaller than what it decodes to");
    let page = format!("<img src=\"{}\">", png_uri(&png));
    let mut limits = Limits::default();
    limits.max_content_bytes = 1_000_000;

    // One fits and a second does not; the refused page changes nothing.
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    d.add_html(&page, &HtmlOptions::default()).unwrap();
    let before = pdf(&d);
    let m = bad_in(&mut d, &page);
    assert!(m.starts_with("line 1:") && m.contains("bad png") && m.contains("would take 700000 bytes") && m.contains("over the 300000 byte limit"), "{m}");
    assert!(pdf(&d) == before, "the refused page changed the document");
    // add_png draws on the same room: what the page took is gone from it, and a refusal changes nothing.
    assert!(matches!(d.add_png(&png, 100.0), Err(Error::BadPng(m)) if m.contains("would take 700000 bytes")));
    assert!(pdf(&d) == before, "the refused PNG changed the document");

    // Within one page it is the image that does not fit that is named, with its line.
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    let m = bad_in(&mut d, &format!("<p>x</p>\n{page}\n{page}"));
    assert!(m.starts_with("line 3:") && m.contains("would take"), "{m}");

    // An image added by hand counts too.
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    d.add_image(Image::gray(1000, 700, vec![0; 700_000]).unwrap(), 100.0);
    let m = bad_in(&mut d, &page);
    assert!(m.contains("would take"), "{m}");

    // A PNG is refused from its header, before it is inflated: this one declares 9458 x 9458 pixels (268,361,292
    // bytes decoded) and carries two bytes of data, so inflating it would fail with another message.
    let hostile = format!("<img src=\"{}\">", png_uri(&tiny_png(9458, 9458, 1, 3, Some(&[0, 0, 0, 255, 255, 255]), None, &[0, 0])));
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    let m = bad_in(&mut d, &hostile);
    assert!(m.contains("would take 268361292 bytes"), "{m}");
    let m = bad(&hostile);
    assert!(m.contains("image data is"), "under the default limit it gets as far as its data: {m}");

    // A JPEG is never refused here, but its bytes count against a PNG after it. The limit is exact for the JPEG and
    // the PNG together (a PNG of exactly what is left is accepted) and then one byte short.
    let jpeg = format!("<img src=\"{}\">", jpeg_uri(3));
    limits.max_content_bytes = 700_000 + tiny_jpeg(3).len();
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    d.add_html(&format!("{jpeg}{page}"), &HtmlOptions::default()).unwrap();
    limits.max_content_bytes -= 1;
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    let m = bad_in(&mut d, &format!("{jpeg}{page}"));
    assert!(m.contains("would take 700000 bytes"), "{m}");
    d.add_html(&page, &HtmlOptions::default()).unwrap();

    // With nothing left a JPEG is still accepted, and at the default limit the same PNG is fine.
    limits.max_content_bytes = 1_000_000;
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    d.add_image(Image::gray(1000, 1000, vec![0; 1_000_000]).unwrap(), 100.0);
    d.add_html(&jpeg, &HtmlOptions::default()).unwrap();
    html(&page);
}

#[test]
fn only_data_uris_are_loaded_and_http_and_file_sources_are_refused_unopened() {
    for src in ["http://example.com/a.jpg", "https://example.com/a.jpg", "file:///etc/passwd", "a.jpg", "//example.com/a.jpg", "ftp://x/y", "javascript:1", "/etc/passwd"] {
        let m = bad(&format!("<p>x</p>\n<img src=\"{src}\" alt=\"x\">"));
        assert!(m.starts_with("line 2:") && m.contains("not a data: URI") && m.contains("never opens files or the network"), "{src}: {m}");
    }
    // A stylesheet link and an @import are refused the same way (see errors_name_the_line_and_the_feature).
    assert_bad("<style>@import url(http://example.com/a.css);</style>", &["@import"]);
    assert_bad("<style>p { font-family: url(a.ttf) }</style>", &["font-family"]);
    assert_bad("<style>p { width: url(a) }</style>", &["width"]);
}

/// A path that nothing may open: a named pipe. Opening it for reading blocks until a writer opens it, so a
/// thread that opens it for writing observes any reader.
#[cfg(unix)]
#[test]
fn a_file_src_is_never_opened() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let dir = std::env::temp_dir().join(format!("pdfgen-html-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fifo = dir.join("trap.jpg");
    let _ = std::fs::remove_file(&fifo);
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    if !matches!(made, Ok(s) if s.success()) {
        eprintln!("mkfifo is not available: skipping");
        return;
    }
    let opened = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&opened);
    let path = fifo.clone();
    let writer = std::thread::spawn(move || {
        // Blocks until someone opens the read end.
        if std::fs::OpenOptions::new().write(true).open(&path).is_ok() {
            seen.store(true, Ordering::SeqCst);
        }
    });
    let uri = format!("file://{}", fifo.display());
    let plain = fifo.display().to_string();
    for src in [uri.as_str(), plain.as_str()] {
        let mut d = Document::new();
        let r = d.add_html(&format!("<img src=\"{src}\" alt=\"x\">"), &HtmlOptions::default());
        assert!(matches!(r, Err(Error::BadHtml(_))), "{src}: {r:?}");
    }
    let r = Document::new().add_html(&format!("<style>@import url(\"file://{}\");</style>", fifo.display()), &HtmlOptions::default());
    assert!(matches!(r, Err(Error::BadHtml(_))));
    let r = Document::new().add_html(&format!("<link rel=\"stylesheet\" href=\"{}\">", fifo.display()), &HtmlOptions::default());
    assert!(matches!(r, Err(Error::BadHtml(_))));
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!opened.load(Ordering::SeqCst), "the library opened the file named by a src");
    // Release the writer thread.
    let _ = std::fs::File::open(&fifo);
    writer.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_http_src_makes_no_connection() {
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let r = Document::new().add_html(&format!("<img src=\"http://127.0.0.1:{port}/a.jpg\" alt=\"x\">"), &HtmlOptions::default());
    assert!(matches!(r, Err(Error::BadHtml(_))));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock), "something connected");
}

// ---------------------------------------------------------------------------------------------------------
// Inline SVG
// ---------------------------------------------------------------------------------------------------------

#[test]
fn an_svg_error_carries_the_line_of_the_page() {
    let m = bad("<p>x</p>\n<svg viewBox=\"0 0 10 10\">\n  <rect width=\"5\" height=\"5\"/>\n  <filter/>\n</svg>");
    assert!(m.starts_with("line 4:") && m.contains("filter"), "{m}");
    let m = bad("\n\n<div>\n<svg width=\"10\" height=\"10\"><circle r=\"-1\"/></svg></div>");
    assert!(m.starts_with("line 4:"), "{m}");
    // An svg that breaks the XML rules.
    let m = bad("<p>x</p>\n<svg>\n<rect>\n</svg>");
    assert!(m.starts_with("line "), "{m}");
    // The style attribute of the svg is CSS here: a property outside the subset is named at its HTML line.
    let m = bad("<p>x</p>\n<svg viewBox=\"0 0 1 1\" style=\"fill: red\"></svg>");
    assert!(m.starts_with("line 2:") && m.contains("fill"), "{m}");
    // A multi-line style attribute does not move the lines of the svg after it.
    let m = bad("<svg viewBox=\"0 0 10 10\" style=\"width: 20pt;\nheight: 20pt\">\n<filter/></svg>");
    assert!(m.starts_with("line 3:"), "{m}");
    // Sizing: width and height alone, and an aspect-ratio mismatch.
    assert!(Document::new().add_html("<svg viewBox=\"0 0 10 20\" style=\"height: 40pt\"><rect width=\"5\" height=\"5\"/></svg>", &HtmlOptions::default()).is_ok());
    assert_bad("<svg viewBox=\"0 0 10 20\" style=\"width: 40pt; height: 40pt\"><rect width=\"5\" height=\"5\"/></svg>", &["aspect ratio"]);
}

#[test]
fn an_svg_sized_by_height_gets_the_width_that_keeps_its_ratio() {
    let mut h = Document::new();
    h.add_svg(Svg::parse(br#"<svg viewBox="0 0 10 20"><rect width="5" height="5"/></svg>"#).unwrap(), 20.0);
    same("<svg viewBox=\"0 0 10 20\" style=\"height: 40pt\"><rect width=\"5\" height=\"5\"/></svg>", &h);
    // An svg wider than the page is passed on at its width and scaled down by the layout, as add_svg does.
    let mut h = Document::new();
    h.add_svg(svg(), 495.0);
    same(&format!("<style>svg {{ width: 495pt }}</style>{SVG}"), &h);
    let mut h = Document::new();
    h.add_svg(Svg::parse(br#"<svg width="1000" height="1000"><rect width="5" height="5"/></svg>"#).unwrap(), 495.0);
    same("<svg width=\"1000\" height=\"1000\"><rect width=\"5\" height=\"5\"/></svg>", &h);
}

// ---------------------------------------------------------------------------------------------------------
// Atomicity and defaults
// ---------------------------------------------------------------------------------------------------------

/// A document with blocks, a link, a role, an annotation, a field, metadata and a named font.
fn populated() -> Document {
    let mut d = Document::new();
    let mut m = Metadata::default();
    m.author = Some("Someone".into());
    d.set_metadata(m).unwrap();
    d.add_text("Existing", Font::Helvetica, 12.0);
    d.link_last(Link::Uri("https://example.com".into())).unwrap();
    d.add_text("Heading", Font::HelveticaBold, 20.0);
    d.heading_last(1).unwrap();
    d.annotate_last(pdfgen_core::AnnotKind::Highlight, "note").unwrap();
    d.add_anchor("start");
    d.add_field(field("f", FieldKind::Checkbox { checked: false }, 14.0, 14.0));
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.name_font("Kept", f).unwrap();
    d
}

#[test]
fn an_error_anywhere_in_the_page_leaves_the_document_unchanged_side_lists_included() {
    let mut d = populated();
    let before = pdf(&d);
    let meta = d.metadata().clone();
    let named = d.clone();
    for page in [
        // The error is in the last element, after blocks, links, roles, a title and a language were converted.
        "<html lang=\"fr\"><head><title>New</title></head><body><h1>Title</h1><p><a href=\"https://example.org\">link</a></p><img src=\"http://x/y.jpg\"></body></html>",
        "<h1>Title</h1><table><tr><td>x</td></tr></table><p style=\"float: left\">x</p>",
        "<h1 id=\"a\">Title</h1><p id=\"a\">dup</p>",
        &format!("<img src=\"{}\" alt=\"a\"><p>ok</p><input type=\"password\">", jpeg_uri(3)),
        "<ul><li>a</li></ul><p>x <b>y</b> z</p>",
        "<p>ok</p><p>&bogus;</p>",
    ] {
        assert!(matches!(d.add_html(page, &HtmlOptions::default()), Err(Error::BadHtml(_))), "{page}");
        assert_eq!(pdf(&d), before, "{page}");
        assert_eq!(d.metadata(), &meta);
    }
    // The clone made before still renders the same: nothing leaked into shared state.
    assert_eq!(pdf(&named), before);
    // And the document is still usable.
    d.add_html("<p>after</p>", &HtmlOptions::default()).unwrap();
    assert_ne!(pdf(&d), before);
}

#[test]
fn a_successful_add_html_appends_with_its_links_and_roles_after_the_existing_ones() {
    let mut d = populated();
    d.add_html("<h2>Added</h2><p><a href=\"https://example.org\">link</a></p><img src=\"data:image/svg+xml,%3Csvg%20viewBox%3D%220%200%2010%2010%22%3E%3C%2Fsvg%3E\" alt=\"a\">", &HtmlOptions::default()).unwrap();
    let mut h = populated();
    h.add_text("Added", Font::HelveticaBold, 20.0);
    h.heading_last(2).unwrap();
    h.add_text("link", Font::Helvetica, 12.0);
    h.link_last(Link::Uri("https://example.org".into())).unwrap();
    h.add_svg(Svg::parse(b"<svg viewBox=\"0 0 10 10\"></svg>").unwrap(), 7.5);
    h.alt_last("a").unwrap();
    assert_eq!(pdf(&d), pdf(&h));
    // Two pages in a row are the same as one page with both.
    let mut two = Document::new();
    two.add_html("<h1>A</h1><p>b</p>", &HtmlOptions::default()).unwrap();
    two.add_html("<h1>C</h1><p><a href=\"#x\">d</a></p><p id=\"x\">e</p>", &HtmlOptions::default()).unwrap();
    let one = html("<h1>A</h1><p>b</p><h1>C</h1><p><a href=\"#x\">d</a></p><p id=\"x\">e</p>");
    assert_eq!(pdf(&two), pdf(&one));
}

#[test]
fn a_document_that_never_calls_add_html_or_name_font_is_unchanged() {
    // The same blocks added by hand render as before the adapter existed: builtin_golden.rs pins the bytes of a
    // document of built-in faces; here, a named font and a failed page change nothing.
    let mut a = Document::new();
    a.add_text("x", Font::Helvetica, 12.0);
    let b = pdf(&a);
    let f = a.add_font(FONT.to_vec()).unwrap();
    a.name_font("Name", f).unwrap();
    let _ = a.add_html("<form>", &HtmlOptions::default());
    let mut c = Document::new();
    c.add_text("x", Font::Helvetica, 12.0);
    c.add_font(FONT.to_vec()).unwrap();
    assert_eq!(pdf(&a), pdf(&c));
    assert_eq!(b, pdf(&{
        let mut z = Document::new();
        z.add_text("x", Font::Helvetica, 12.0);
        z
    }));
    // An empty page adds nothing.
    let mut e = Document::new();
    e.add_html("", &HtmlOptions::default()).unwrap();
    e.add_html("<!DOCTYPE html><html><head></head><body>\n</body></html>", &HtmlOptions::default()).unwrap();
    assert_eq!(pdf(&e), pdf(&Document::new()));
    assert!(matches!(Block::PageBreak, Block::PageBreak));
}

#[test]
fn a_document_is_send_and_a_page_with_a_font_can_be_rendered_twice() {
    fn send<T: Send>(_: &T) {}
    let (mut d, _, _) = with_fonts();
    d.add_html("<p style=\"font-family: Test\">ABC</p>", &HtmlOptions::default()).unwrap();
    send(&d);
    assert_eq!(pdf(&d), pdf(&d));
}

// ---------------------------------------------------------------------------------------------------------
// Composition
// ---------------------------------------------------------------------------------------------------------

fn bytes_contain(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn ids_and_links_resolve_and_headings_become_bookmarks() {
    let mut d = Document::new();
    d.add_html(
        "<h1 id=\"top\">Contents</h1><ul><li><a href=\"#sec\">Go to section</a></li></ul>\
         <h2 id=\"sec\">Section</h2><p><a href=\"https://example.com/x\">Outside</a></p><p><a href=\"#top\">Back</a></p>",
        &opts(true),
    )
    .unwrap();
    let bytes = pdf(&d);
    common::check_all("html_links", &bytes);
    assert!(bytes_contain(&bytes, "/Outlines"));
    assert!(bytes_contain(&bytes, "/Title (Contents)") && bytes_contain(&bytes, "/Title (Section)"));
    assert!(bytes_contain(&bytes, "/URI (https://example.com/x)"));
    let doc = common::load(&bytes);
    let annots = common::page_annots(&doc, 1);
    assert_eq!(annots.len(), 3, "three links");
    // A link to an anchor nobody adds is refused when the document renders.
    let mut d = Document::new();
    d.add_html("<p><a href=\"#nowhere\">x</a></p>", &HtmlOptions::default()).unwrap();
    assert!(matches!(d.render(), Err(Error::BadLink(_))));
    // So is a duplicate anchor across two pages.
    let mut d = Document::new();
    d.add_html("<p id=\"a\">x</p>", &HtmlOptions::default()).unwrap();
    d.add_html("<p id=\"a\">y</p>", &HtmlOptions::default()).unwrap();
    assert!(matches!(d.render(), Err(Error::BadLink(_))));
}

#[test]
fn a_report_page_with_every_element_renders_to_a_valid_pdf() {
    let page = format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>Quarterly</title>\
         <style>h1 {{ font-size: 22pt }} .note {{ font-family: monospace; font-size: 9pt }}</style></head>\n\
         <body>\n<h1 id=\"top\">Quarterly report</h1>\n<p>Totals by region, with a &copy; sign and a<br>line break.</p>\n\
         <ul><li>North<ul><li>Oslo</li></ul></li><li>South</li></ul><ol><li>One</li><li>Two</li></ol><hr>\n\
         <table style=\"width: 400pt\"><thead><tr><th width=\"200\">Region</th><th>Total</th></tr></thead>\
         <tbody><tr><td>North</td><td>12</td></tr><tr><td>South</td><td>7</td></tr></tbody></table>\n\
         <pre class=\"note\">code\n  indented</pre>\n<img src=\"{}\" alt=\"A picture\" width=\"100\">\n\
         <svg viewBox=\"0 0 10 10\" style=\"width: 50pt\"><rect width=\"5\" height=\"5\" fill=\"blue\"/></svg>\n\
         <div style=\"page-break-before: always\"><p><a href=\"#top\">Back to the top</a></p></div></body></html>",
        jpeg_uri(3)
    );
    let mut d = Document::new();
    d.add_html(&page, &opts(true)).unwrap();
    let bytes = pdf(&d);
    common::check_all("html_report", &bytes);
    assert!(common::load(&bytes).get_pages().len() >= 2);
    assert_eq!(bytes, pdf(&d), "deterministic");
}

#[test]
fn a_form_page_renders_a_valid_pdf_with_every_field() {
    let page = "<h1>Application</h1>\n\
        <p><label for=\"name\">Full name</label></p><input id=\"name\" name=\"name\" required>\n\
        <p>Notes</p><textarea name=\"notes\" title=\"Notes for the committee\">Hello</textarea>\n\
        <p><label>Subscribe<input type=\"checkbox\" name=\"news\" checked></label></p>\n\
        <p>Size</p><input type=\"radio\" name=\"size\" value=\"s\" title=\"Small\"><input type=\"radio\" name=\"size\" value=\"m\" title=\"Medium\" checked>\n\
        <p>Fruit</p><select name=\"fruit\" title=\"Fruit\"><option>Apple</option><option selected>Pear</option></select>";
    let mut d = Document::new();
    d.add_html(page, &HtmlOptions::default()).unwrap();
    let bytes = pdf(&d);
    common::check_all("html_form", &bytes);
    for needle in ["/AcroForm", "/T (name)", "/T (notes)", "/T (news)", "/T (size)", "/T (fruit)", "/TU (Full name)", "/TU (Notes for the committee)"] {
        assert!(bytes_contain(&bytes, needle), "{needle}");
    }
    // Two fields of one name are refused when the document renders, as for hand-added fields.
    let mut d = Document::new();
    d.add_html("<input name=\"x\"><input name=\"x\">", &HtmlOptions::default()).unwrap();
    assert!(matches!(d.render(), Err(Error::BadField(_))));
}

/// A document whose fonts are named `Test` and `Test Bold`.
fn ua_page_document() -> Document {
    let (mut d, _, _) = with_fonts();
    d.set_pdfua(Some(PdfuaLevel::Ua2));
    d
}

const UA_STYLE: &str = "<style>body { font-family: Test }</style>";

#[test]
fn pdfua_accepts_a_page_with_headings_alt_text_and_a_table_and_refuses_an_img_without_alt() {
    let page = format!(
        "<html lang=\"en\"><head><title>ABC report</title>{UA_STYLE}</head><body>\
         <h1>ABC</h1><p>{TEXT}</p><h2>DEA</h2>\
         <img src=\"{}\" alt=\"A tiny picture\" width=\"100\">\
         <img src=\"{}\" alt=\"\">\
         <table><thead><tr><th>ABC</th><th>DEA</th></tr></thead><tbody><tr><td>A</td><td>B</td></tr></tbody></table>\
         <hr><p><a href=\"https://example.com\">ABC</a></p></body></html>",
        jpeg_uri(3),
        jpeg_uri(1)
    );
    let mut d = ua_page_document();
    d.add_html(&page, &HtmlOptions::default()).unwrap();
    let pdf = pdf(&d);
    let errs = common::content::content_errors(&pdf);
    assert!(errs.is_empty(), "{errs:?}");
    common::qpdf_check("html_ua", &pdf);
    let failures = verapdf::validate(&pdf, "ua2", "html_ua");
    assert!(failures.is_empty(), "veraPDF reports {} failed rule(s):\n  {}", failures.len(), failures.join("\n  "));

    let mut d = ua_page_document();
    d.add_html(&format!("<html lang=\"en\"><head><title>t</title>{UA_STYLE}</head><body><h1>ABC</h1><img src=\"{}\"></body></html>", jpeg_uri(3)), &HtmlOptions::default()).unwrap();
    let Err(Error::BadPdfUa(m)) = d.render() else { panic!("an img without alt must be refused") };
    assert!(m.contains("alternative text"), "{m}");
    // A heading that skips a level is the page's error and PDF/UA says so.
    let mut d = ua_page_document();
    d.add_html(&format!("<html lang=\"en\"><head><title>t</title>{UA_STYLE}</head><body><h1>ABC</h1><h3>DEA</h3></body></html>"), &HtmlOptions::default()).unwrap();
    assert!(matches!(d.render(), Err(Error::BadPdfUa(_))));
    // Without a title or language from anywhere the document is refused too.
    let mut d = ua_page_document();
    d.add_html(&format!("{UA_STYLE}<h1>ABC</h1>"), &HtmlOptions::default()).unwrap();
    assert!(matches!(d.render(), Err(Error::BadPdfUa(_))));
}

#[test]
fn pdfua_checks_a_form_page_of_check_boxes() {
    let mut d = ua_page_document();
    d.add_html(
        &format!(
            "<html lang=\"en\"><head><title>ABC</title>{UA_STYLE}</head><body><h1>ABC</h1><p>DEA</p>\
             <input type=\"checkbox\" name=\"a\" title=\"First box\"><input type=\"radio\" name=\"g\" value=\"x\" title=\"Radio\"></body></html>"
        ),
        &HtmlOptions::default(),
    )
    .unwrap();
    let bytes = pdf(&d);
    let failures = verapdf::validate(&bytes, "ua2", "html_ua_form");
    assert!(failures.is_empty(), "{failures:?}");
    // A text field in PDF/UA mode is refused by the core, not by the adapter.
    let mut d = ua_page_document();
    d.add_html("<html lang=\"en\"><head><title>t</title></head><input name=\"t\" title=\"T\"></html>", &HtmlOptions::default()).unwrap_err();
    d.add_html("<input name=\"t\" title=\"T\">", &HtmlOptions::default()).unwrap();
    assert!(matches!(d.render(), Err(Error::BadPdfUa(_))));
}

#[test]
fn a_pdfa_page_in_the_added_font_validates_with_verapdf() {
    let (mut d, _, _) = with_fonts();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_html(
        &format!(
            "<html lang=\"en-GB\"><head><title>ABC</title><style>body {{ font-family: Test }} table {{ font-family: Test }}</style></head><body>\
             <h1>ABC</h1><p>{TEXT}</p><hr>\
             <table><tr><th>ABC</th><th>DEA</th></tr><tr><td>A</td><td>B</td></tr></table>\
             <img src=\"{}\" alt=\"pic\" width=\"60\"><p><a href=\"#end\">ABC</a></p>\
             <pre style=\"font-family: Test\">AB\nCD</pre><p id=\"end\">ECA</p></body></html>",
            jpeg_uri(3)
        ),
        &opts(true),
    )
    .unwrap();
    let bytes = pdf(&d);
    let failures = verapdf::validate(&bytes, "4", "html_pdfa");
    assert!(failures.is_empty(), "veraPDF reports {} failed rule(s):\n  {}", failures.len(), failures.join("\n  "));
    common::qpdf_check("html_pdfa", &bytes);
    // The built-in faces are refused in PDF/A mode, as for hand-added text.
    let mut d = Document::new();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_html("<p>plain</p>", &HtmlOptions::default()).unwrap();
    assert!(matches!(d.render(), Err(Error::BadPdfa(_))));
}

// ---------------------------------------------------------------------------------------------------------
// Fuzz: generated pages, mutated
// ---------------------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Pieces of pages: mostly valid, some not.
fn snippets() -> Vec<String> {
    let jpeg = jpeg_uri(3);
    let mut v: Vec<String> = [
        "<h1>Title</h1>",
        "<h2 id=\"two\">Second</h2>",
        "<h4>Skipping</h4>",
        "<p>Plain text &amp; entities &#169; &nbsp;</p>",
        "<p style=\"font-size: 14pt; font-weight: bold\">Styled</p>",
        "<p>line<br>break<br/>again</p>",
        "<p><b>bold</b></p>",
        "<p>mixed <b>inline</b> text</p>",
        "<p><a href=\"https://example.com/x?a=1&amp;b=2\">link</a></p>",
        "<p><a href=\"#two\">to two</a></p>",
        "<p><a href=\"#missing\">to nowhere</a></p>",
        "<ul><li>a</li><li>b<ul><li>c</li></ul></li></ul>",
        "<ol><li>1</li><li>2</li></ol>",
        "<hr>",
        "<pre>  pre\n\ttext  </pre>",
        "<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>",
        "<table style=\"width: 300pt\"><thead><tr><th width=\"50\">A</th><th>B</th></tr></thead><tbody><tr><td>x</td><td>y</td></tr></tbody></table>",
        "<table><tr><td colspan=\"2\">span</td></tr></table>",
        "<div style=\"page-break-before: always\"><p>next page</p></div>",
        "<div style=\"display: none\"><p>hidden</p></div>",
        "<input name=\"t\" value=\"v\" required>",
        "<input type=\"checkbox\" name=\"c\" checked>",
        "<input type=\"radio\" name=\"r\" value=\"1\"><input type=\"radio\" name=\"r\" value=\"2\" checked>",
        "<textarea name=\"area\">text</textarea>",
        "<select name=\"s\"><option>a</option><option selected>b</option></select>",
        "<label for=\"t\">Label</label>",
        "<svg viewBox=\"0 0 10 10\" style=\"width: 40pt\"><rect width=\"5\" height=\"5\" fill=\"red\"/></svg>",
        "<svg viewBox=\"0 0 10 10\"><filter/></svg>",
        "<style>p { font-family: monospace } .x { font-size: 8pt }</style>",
        "<style>div p { color: red }</style>",
        "<p class=\"x\">classed</p>",
        "<p style=\"color: red\">colour</p>",
        "<script>x()</script>",
        "<p>&bogus;</p>",
        "<div><span>nested</span></div>",
        "<img src=\"http://example.com/x.jpg\">",
        "<img src=\"data:image/png;base64,AAAA\">",
        "<!-- comment --><p>after comment</p>",
        "text outside any element",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    v.push(format!("<img src=\"{jpeg}\" alt=\"pic\" width=\"40\">"));
    v.push(format!("<a href=\"https://example.com\"><img src=\"{jpeg}\" alt=\"linked\"></a>"));
    v.push(format!("<img src=\"{jpeg}\">"));
    let png = png_uri(&rgb_png());
    v.push(format!("<img src=\"{png}\" alt=\"pic\" width=\"40\">"));
    v.push(format!("<p>text <img src=\"{png}\"></p>"));
    v
}

fn page(r: &mut Rng, snippets: &[String]) -> String {
    let mut s = String::new();
    if r.chance(30) {
        s.push_str("<!DOCTYPE html><html lang=\"en\"><head><title>Fuzz</title></head><body>");
    }
    for _ in 0..1 + r.below(6) {
        s.push_str(&snippets[r.below(snippets.len())]);
        if r.chance(30) {
            s.push('\n');
        }
    }
    if s.contains("<body>") && r.chance(90) {
        s.push_str("</body></html>");
    }
    s
}

fn mutate(r: &mut Rng, s: &str, snippets: &[String]) -> String {
    let mut b = s.as_bytes().to_vec();
    for _ in 0..1 + r.below(4) {
        if b.is_empty() {
            break;
        }
        match r.below(6) {
            0 => {
                let i = r.below(b.len());
                b[i] = b"<>/=\"' &;#%\n\0x1"[r.below(15)];
            }
            1 => {
                let i = r.below(b.len());
                b.remove(i);
            }
            2 => {
                let i = r.below(b.len());
                let j = (i + r.below(30)).min(b.len());
                b.drain(i..j);
            }
            3 => {
                let i = r.below(b.len());
                let j = (i + r.below(40)).min(b.len());
                let chunk = b[i..j].to_vec();
                let at = r.below(b.len());
                b.splice(at..at, chunk);
            }
            4 => {
                let i = r.below(b.len());
                let sn = snippets[r.below(snippets.len())].as_bytes().to_vec();
                b.splice(i..i, sn);
            }
            _ => b.truncate(r.below(b.len())),
        }
    }
    String::from_utf8_lossy(&b).into_owned()
}

/// Errors `render` may return for a page the adapter accepted (the blocks are checked at render).
fn documented(e: &Error) -> bool {
    matches!(
        e,
        Error::BadLink(_) | Error::BadField(_) | Error::BadBookmark(_) | Error::BadDimension(_) | Error::TooLarge(_) | Error::BadTable(_) | Error::RowTooTall | Error::BadSvg(_) | Error::BadAnnotation(_)
    )
}

#[test]
fn mutated_generated_pages_never_panic_or_hang_and_successes_render_valid_pdfs() {
    let seed = env_u64("PDFGEN_FUZZ_SEED", 1);
    let iters = env_u64("PDFGEN_FUZZ_ITERS", 120);
    let sn = snippets();
    let (mut accepted, mut rejected, mut rendered) = (0u64, 0u64, 0u64);
    let mut failures: Vec<String> = Vec::new();
    for i in 0..iters {
        let mut r = Rng(seed.wrapping_add(i.wrapping_mul(0xD134_2543_DE82_EF95)));
        let base = page(&mut r, &sn);
        let input = if r.chance(70) { mutate(&mut r, &base, &sn) } else { base };
        let ctx = format!("seed={seed} iter={i}: {input:?}");
        let started = std::time::Instant::now();
        let mut d = Document::new();
        let o = opts(r.chance(50));
        let res = catch_unwind(AssertUnwindSafe(|| d.add_html(&input, &o)));
        if started.elapsed().as_secs() > 5 {
            failures.push(format!("{ctx}: add_html took {:?}", started.elapsed()));
        }
        match res {
            Err(_) => failures.push(format!("{ctx}: add_html panicked")),
            Ok(Err(Error::BadHtml(m))) => {
                rejected += 1;
                if !m.starts_with("line ") {
                    failures.push(format!("{ctx}: the message has no line: {m}"));
                }
                if pdf(&d) != pdf(&Document::new()) {
                    failures.push(format!("{ctx}: a refused page changed the document"));
                }
            }
            Ok(Err(e)) => failures.push(format!("{ctx}: add_html returned {e:?}, not BadHtml")),
            Ok(Ok(())) => {
                accepted += 1;
                match catch_unwind(AssertUnwindSafe(|| d.render())) {
                    Err(_) => failures.push(format!("{ctx}: render panicked")),
                    Ok(Err(e)) if documented(&e) => {}
                    Ok(Err(e)) => failures.push(format!("{ctx}: render returned {e:?}")),
                    Ok(Ok(bytes)) => {
                        rendered += 1;
                        let mut errs = common::arlington_errors(&bytes);
                        errs.extend(common::content::content_errors(&bytes));
                        if !errs.is_empty() {
                            failures.push(format!("{ctx}: invalid PDF: {}", errs.join("; ")));
                        }
                        if i % 25 == 0 {
                            common::qpdf_check(&format!("html_fuzz_{i}"), &bytes);
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{} failure(s):\n{}", failures.len(), failures.join("\n"));
    assert!(accepted > iters / 10 && rejected > iters / 10 && rendered > iters / 20, "the generator is lopsided: {accepted} accepted, {rejected} rejected, {rendered} rendered");
}

#[test]
fn a_page_cut_at_every_byte_never_panics() {
    let page = format!(
        "<!DOCTYPE html><html lang=\"en\"><head><title>T</title><style>p {{ font-size: 10pt }}</style></head><body>\
         <h1 id=\"a\">H</h1><p style=\"font-weight: bold\">x &amp; y<br>z</p><ul><li>a</li></ul>\
         <table><tr><th>A</th></tr><tr><td>b</td></tr></table><hr><input name=\"n\"><select name=\"s\"><option>a</option></select>\
         <svg viewBox=\"0 0 1 1\"><rect width=\"1\" height=\"1\"/></svg><img src=\"{}\" alt=\"x\"></body></html>",
        jpeg_uri(1)
    );
    assert!(Document::new().add_html(&page, &HtmlOptions::default()).is_ok());
    for end in 0..page.len() {
        if !page.is_char_boundary(end) {
            continue;
        }
        let mut d = Document::new();
        let r = catch_unwind(AssertUnwindSafe(|| d.add_html(&page[..end], &HtmlOptions::default())));
        assert!(r.is_ok(), "panic when cut at byte {end}");
    }
}

// ---------------------------------------------------------------------------------------------------------
// Resource limits
// ---------------------------------------------------------------------------------------------------------

#[test]
fn a_huge_label_is_cut_to_one_byte_over_the_tooltip_limit() {
    let controls: String = (0..50).map(|i| format!("<input name=\"n{i}\">")).collect();
    let page = format!("<label>{}{controls}</label>", "x".repeat(200_000));
    let mut d = Document::new();
    d.add_html(&page, &HtmlOptions::default()).unwrap();
    let Err(Error::BadField(m)) = d.render() else { panic!("an over-long tooltip must be refused") };
    assert!(m.contains("tooltip is 257 bytes"), "{m}");
    // A multi-byte label is cut on a character boundary, never inside one.
    let page = format!("<label>{}<input name=\"n\"></label>", "\u{e9}".repeat(100_000));
    let mut d = Document::new();
    d.add_html(&page, &HtmlOptions::default()).unwrap();
    let Err(Error::BadField(m)) = d.render() else { panic!("an over-long tooltip must be refused") };
    assert!(m.contains("tooltip is 258 bytes"), "{m}");
}

#[test]
fn a_repeated_class_name_matches_its_rules_once() {
    // The 20 selectors of the built-in sheets count against the 1000 too.
    let rules: String = (0..970).map(|_| ".a{font-size:10pt}").collect();
    let dup = vec!["a"; 64].join(" ");
    let page = format!("<style>{rules}</style>{}", format!("<p class=\"{dup}\">x</p>").repeat(1500));
    let t0 = std::time::Instant::now();
    let mut d = Document::new();
    d.add_html(&page, &HtmlOptions::default()).unwrap();
    assert!(t0.elapsed() < std::time::Duration::from_secs(5), "took {:?}", t0.elapsed());
}

#[test]
fn a_font_family_list_is_capped_at_32_names_in_a_sheet_and_in_a_style_attribute() {
    let names = |n: usize| (0..n).map(|i| format!("f{i}")).chain(["monospace".to_string()]).collect::<Vec<_>>().join(", ");
    // 31 unknown names and one known one make 32.
    html(&format!("<p style=\"font-family: {}\">x</p>", names(31)));
    html(&format!("<style>p {{ font-family: {} }}</style><p>x</p>", names(31)));
    assert_bad(&format!("<p style=\"font-family: {}\">x</p>", names(32)), &["font-family lists more than 32 names"]);
    assert_bad(&format!("<style>p {{ font-family: {} }}</style><p>x</p>", names(32)), &["font-family lists more than 32 names"]);
}

#[test]
fn the_selector_limit_stops_the_parse_and_a_block_holds_at_most_256_declarations() {
    // The excess selector is reported before the unsupported rule after it is ever looked at.
    let many: String = (0..1001).map(|i| format!(".c{i}{{}}")).collect();
    assert_bad(&format!("<style>{many}@media print {{}}</style><p>x</p>"), &["more than 1000 selectors"]);
    let decls = |n: usize| "font-size: 10pt;".repeat(n);
    html(&format!("<p style=\"{}\">x</p>", decls(256)));
    assert_bad(&format!("<p style=\"{}\">x</p>", decls(257)), &["more than 256 declarations"]);
    assert_bad(&format!("<style>p {{ {} }}</style><p>x</p>", decls(257)), &["more than 256 declarations"]);
}

#[test]
fn an_expanded_pre_is_bounded() {
    // 600 000 tabs expand to 4 800 000 no-break spaces of two bytes each.
    let page = format!("<pre>{}x</pre>", "\t".repeat(600_000));
    assert_bad(&page, &["<pre>", "4194304 bytes"]);
    html(&format!("<pre>{}x</pre>", "\t".repeat(1000)));
}

#[test]
fn a_last_bookmark_level_of_255_does_not_overflow_the_fix_up() {
    let mut d = Document::new();
    d.add_bookmark("x", 255);
    let r = catch_unwind(AssertUnwindSafe(|| d.add_html("<h1>A</h1><h2>B</h2>", &opts(true))));
    let r = r.expect("add_html panicked");
    assert!(r.is_ok(), "{r:?}");
    assert!(matches!(d.render(), Err(Error::BadBookmark(_))), "level 255 is out of range at render");
}

#[test]
fn a_carriage_return_reference_is_refused_and_a_form_feed_reads_the_same_either_way() {
    for e in ["&#13;", "&#xD;", "&#XD;"] {
        assert_bad(&format!("<p>a{e}b</p>"), &["carriage return", e]);
    }
    assert_eq!(pdf(&html("<p>a\u{c}b</p>")), pdf(&html("<p>a&#12;b</p>")));
}

/// An SVG page of `n` elements that draws nothing: the root and `n - 1` hidden shapes.
fn hidden_svg(n: usize) -> String {
    format!("<svg viewBox=\"0 0 1 1\">{}</svg>", "<rect width=\"1\" height=\"1\" display=\"none\"/>".repeat(n - 1))
}

#[test]
fn the_svgs_of_a_page_count_against_the_document_wide_cap_with_those_already_in_the_document() {
    let full = Svg::parse(hidden_svg(MAX_SVG_ELEMENTS).as_bytes()).unwrap();
    let mut d = Document::new();
    for _ in 0..MAX_DOCUMENT_SVG_ELEMENTS / MAX_SVG_ELEMENTS - 1 {
        d.try_add_svg(full.clone(), 100.0).unwrap();
    }
    // Room for one more SVG of the largest size, not two: the page is refused at its second SVG, on line 2, and
    // nothing of it stays, not even the first.
    let before = pdf(&d);
    let m = bad_in(&mut d, &format!("{}\n{}", hidden_svg(MAX_SVG_ELEMENTS), hidden_svg(MAX_SVG_ELEMENTS)));
    for w in ["line 2:", "in <svg>", "together hold", &MAX_DOCUMENT_SVG_ELEMENTS.to_string()] {
        assert!(m.contains(w), "{m:?} lacks {w:?}");
    }
    assert_eq!(pdf(&d), before, "a refused page changed the document");
    // The first alone fits. What a page added counts too: the document is then full, for an inline SVG and for a
    // `data:` URI alike.
    d.add_html(&hidden_svg(MAX_SVG_ELEMENTS), &HtmlOptions::default()).unwrap();
    let m = bad_in(&mut d, &hidden_svg(1));
    assert!(m.contains("in <svg>") && m.contains("together hold"), "{m:?}");
    let uri = format!("data:image/svg+xml;base64,{}", b64(hidden_svg(1).as_bytes()));
    let m = bad_in(&mut d, &format!("<img src=\"{uri}\" alt=\"x\">"));
    assert!(m.contains("line 1:") && m.contains("<img> svg data") && m.contains("together hold"), "{m:?}");
    // The same two SVGs are fine in a document that is not full.
    let mut fresh = Document::new();
    fresh.add_html(&hidden_svg(1), &HtmlOptions::default()).unwrap();
    fresh.add_html(&format!("<img src=\"{uri}\" alt=\"x\">"), &HtmlOptions::default()).unwrap();
}

/// A document whose SVGs hold all but `room` of the document-wide element cap.
fn document_with_room_for(room: usize) -> Document {
    let held = MAX_DOCUMENT_SVG_ELEMENTS - room;
    let full = Svg::parse(hidden_svg(MAX_SVG_ELEMENTS).as_bytes()).unwrap();
    let mut d = Document::new();
    for _ in 0..held / MAX_SVG_ELEMENTS {
        d.try_add_svg(full.clone(), 100.0).unwrap();
    }
    if held % MAX_SVG_ELEMENTS > 0 {
        d.try_add_svg(Svg::parse(hidden_svg(held % MAX_SVG_ELEMENTS).as_bytes()).unwrap(), 100.0).unwrap();
    }
    d
}

#[test]
fn a_rule_counts_against_the_document_wide_cap_as_any_svg_block_does() {
    // A rule is an SVG of two elements. Room for one: it fits, and the next one does not.
    let mut d = document_with_room_for(2);
    d.add_html("<hr>", &HtmlOptions::default()).unwrap();
    let before = pdf(&d);
    let m = bad_in(&mut d, "<hr>");
    assert!(m.contains("line 1:") && m.contains("<hr>") && m.contains("together hold"), "{m:?}");
    assert_eq!(pdf(&d), before, "a refused rule changed the document");

    // What the rules of a page took is not left for the SVGs after them on it, or on the pages after it.
    let mut d = document_with_room_for(2);
    let m = bad_in(&mut d, "<hr><svg viewBox=\"0 0 1 1\"></svg>");
    assert!(m.contains("in <svg>") && m.contains("together hold"), "{m:?}");
    d.add_html("<hr>", &HtmlOptions::default()).unwrap();
    let m = bad_in(&mut d, &hidden_svg(1));
    assert!(m.contains("in <svg>") && m.contains("together hold"), "{m:?}");
}

#[test]
fn what_a_page_holds_is_added_to_the_documents_total_once() {
    let mut d = Document::new();
    d.add_html(&hidden_svg(MAX_SVG_ELEMENTS), &HtmlOptions::default()).unwrap();
    // The page held one SVG of the largest size: nine more make exactly the cap, and a tenth element is over it.
    let full = Svg::parse(hidden_svg(MAX_SVG_ELEMENTS).as_bytes()).unwrap();
    for i in 0..MAX_DOCUMENT_SVG_ELEMENTS / MAX_SVG_ELEMENTS - 1 {
        d.try_add_svg(full.clone(), 100.0).unwrap_or_else(|e| panic!("svg {i}: {e}"));
    }
    let one = Svg::parse(hidden_svg(1).as_bytes()).unwrap();
    assert!(matches!(d.try_add_svg(one, 100.0), Err(Error::BadSvg(_))));
}
