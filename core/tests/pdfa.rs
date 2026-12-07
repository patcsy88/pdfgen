//! PDF/A-4 (`Document::set_pdfa`) and tables in an added font (`Document::add_table_with_font`): what `render`
//! refuses, what it writes, and veraPDF as the oracle for a corpus of documents. See `docs/design/pdfa.md`.
//!
//! The corpus validates against the veraPDF PDF/A-4 profile with zero failed rules. veraPDF is found on `PATH`
//! (`common/verapdf.rs`); without it the corpus tests skip, and with `PDFGEN_REQUIRE_VERAPDF=1` (CI) they fail.
//! A PDF/A file is not checked against the vendored Arlington models, which have none for the output intent
//! or for CID fonts (decisions 26 and 33 of the decision log); `qpdf --check` and Ghostscript open it instead.

use lopdf::Dictionary;
use pdfgen_core::{Document, Error, Font, FontId, FontRef, HeaderFooter, Image, Link, Metadata, PdfaLevel, Svg, Table, Timestamp};
use std::path::PathBuf;
use std::process::Command;

#[path = "common/gs.rs"]
mod gs;
#[path = "common/verapdf.rs"]
mod verapdf;

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");

/// The characters the fixture font has glyphs for, so text drawn with it is not all `.notdef`.
const TEXT: &str = "ABC DEA BCD ECA";

fn pdfa() -> (Document, FontId) {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.set_pdfa(Some(PdfaLevel::A4));
    (d, f)
}

fn qpdf(name: &str, bytes: &[u8]) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("pdfa_{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let r = Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check failed for {name}: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
}

/// Renders `d` and checks the file with veraPDF (PDF/A-4, no failed rule), `qpdf --check` and Ghostscript.
/// Returns the file.
fn validated(name: &str, d: &Document) -> Vec<u8> {
    let pdf = d.render().unwrap_or_else(|e| panic!("{name}: {e}"));
    let failures = verapdf::validate(&pdf, "4", &format!("pdfa_{name}"));
    assert!(failures.is_empty(), "{name}: veraPDF reports {} failed rule(s):\n  {}", failures.len(), failures.join("\n  "));
    qpdf(name, &pdf);
    gs::render(&pdf, &format!("pdfa_{name}"));
    assert_eq!(pdf, d.render().unwrap(), "{name}: two renders differ");
    pdf
}

fn load(bytes: &[u8]) -> lopdf::Document {
    lopdf::Document::load_mem(bytes).expect("lopdf loads the PDF")
}

fn catalog(d: &lopdf::Document) -> Dictionary {
    let root = d.trailer.get(b"Root").unwrap().as_reference().unwrap();
    d.get_object(root).unwrap().as_dict().unwrap().clone()
}

fn content(d: &lopdf::Document, page: u32) -> String {
    String::from_utf8_lossy(&d.get_page_content(d.get_pages()[&page]).unwrap()).into_owned()
}

fn has(bytes: &[u8], needle: &str) -> bool {
    String::from_utf8_lossy(bytes).contains(needle)
}

/// A real 8x8 baseline JPEG (one DC-only MCU), gray (`1`) or YCbCr (`3`), with a one-code AC table.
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
    // DC table: nine 4-bit codes for the categories 0 to 8. AC table: one 1-bit code, the end of block.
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

/// A PNG of `w` x `h` pixels at `depth` bits and colour type `ctype`. `scanlines` is the data to compress, filter
/// byte included.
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

fn full_metadata() -> Metadata {
    let mut m = Metadata::default();
    m.title = Some("Quarterly \u{e9}report & <results>".into());
    m.author = Some("A. Author".into());
    m.subject = Some("Totals by region".into());
    m.keywords = Some("pdf, archive".into());
    m.creator = Some("pdfgen tests".into());
    m.producer = Some("pdfgen".into());
    m.language = Some("en-GB".into());
    m.created = Some(Timestamp::parse("2026-11-29T14:45:26+08:00").unwrap());
    m.modified = Some(Timestamp::parse("2026-11-30T09:00:00Z").unwrap());
    m
}

// ---------------------------------------------------------------------------------------------------------
// Refusals: one test per row of the table in the design note, each naming the block
// ---------------------------------------------------------------------------------------------------------

fn bad_pdfa(d: &Document) -> String {
    match d.render() {
        Err(Error::BadPdfa(m)) => m,
        other => panic!("expected BadPdfa, got {other:?}"),
    }
}

#[test]
fn a_text_block_in_a_built_in_face_is_refused_naming_its_position() {
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0).add_page_break().add_text("plain", Font::Courier, 12.0);
    let m = bad_pdfa(&d);
    assert!(m.starts_with("block 2 (text)"), "{m}");
    assert!(m.contains("add_font"), "the message says what to do: {m}");
}

#[test]
fn a_table_in_a_built_in_face_is_refused_naming_its_position() {
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    d.add_table(Table { column_widths: vec![100.0], header: None, rows: vec![vec!["A".into()]], font_size: 10.0 });
    let m = bad_pdfa(&d);
    assert!(m.starts_with("block 1 (table)"), "{m}");
    assert!(m.contains("add_table_with_font"), "{m}");
}

#[test]
fn a_header_or_footer_band_with_text_in_a_built_in_face_is_refused() {
    for footer in [false, true] {
        let (mut d, f) = pdfa();
        d.add_text(TEXT, f, 12.0);
        let mut hf = HeaderFooter::default();
        let band = if footer { &mut hf.footer } else { &mut hf.header };
        band.left = Some("Report".into());
        d.set_header_footer(hf).unwrap();
        let m = bad_pdfa(&d);
        assert!(m.starts_with(if footer { "the footer band" } else { "the header band" }), "{m}");
    }
}

#[test]
fn a_band_without_text_or_in_an_added_font_is_allowed() {
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    let mut hf = HeaderFooter::default();
    hf.header.font = FontRef::Standard(Font::Courier); // no text in this band: nothing to embed
    hf.footer.center = Some("ABC".into());
    hf.footer.font = FontRef::Custom(f);
    d.set_header_footer(hf).unwrap();
    d.render().unwrap();
}

#[test]
fn an_svg_with_text_is_refused_and_one_without_is_not() {
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    d.add_svg(Svg::parse(br#"<svg viewBox="0 0 10 10"><rect width="5" height="5"/></svg>"#).unwrap(), 50.0);
    d.render().unwrap();
    d.add_svg(Svg::parse(br#"<svg viewBox="0 0 100 20"><text x="1" y="10" font-size="9">Hi</text></svg>"#).unwrap(), 50.0);
    let m = bad_pdfa(&d);
    assert!(m.starts_with("block 2 (svg)"), "{m}");
}

#[test]
fn nothing_is_refused_without_pdfa_mode() {
    let mut d = Document::new();
    d.add_text("plain", Font::Courier, 12.0);
    d.add_table(Table { column_widths: vec![100.0], header: None, rows: vec![vec!["A".into()]], font_size: 10.0 });
    d.add_svg(Svg::parse(br#"<svg viewBox="0 0 100 20"><text y="10">Hi</text></svg>"#).unwrap(), 50.0);
    d.render().unwrap();
    assert_eq!(d.pdfa(), None);
}

#[test]
fn a_refused_document_costs_no_layout() {
    // A text too large for a page would fail in layout with BadDimension; the PDF/A refusal comes first.
    let (mut d, f) = pdfa();
    d.add_text("x", f, 100_000.0);
    d.add_text("x", Font::Helvetica, 12.0);
    assert!(bad_pdfa(&d).starts_with("block 1 (text)"));
}

// ---------------------------------------------------------------------------------------------------------
// What render writes
// ---------------------------------------------------------------------------------------------------------

#[test]
fn a_default_document_has_no_output_intent_xmp_or_link_flags() {
    let mut d = Document::new();
    d.add_text("plain", Font::Helvetica, 12.0);
    d.add_text("link", Font::Helvetica, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    let b = d.render().unwrap();
    for key in ["/OutputIntents", "/OutputIntent", "/Metadata", "pdfaid", "/DestOutputProfile", "/F 4", "GTS_PDFA1"] {
        assert!(!has(&b, key), "{key} in a default document");
    }
    assert!(has(&b, "/BaseFont /Helvetica"), "built-in fonts are still written");
}

#[test]
fn pdfa_mode_writes_xmp_and_an_output_intent_and_no_info_dictionary_or_built_in_fonts() {
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    let b = validated("minimal", &d);
    let doc = load(&b);
    assert!(doc.trailer.get(b"Info").is_err(), "no /Info");
    let cat = catalog(&doc);
    let meta = doc.get_object(cat.get(b"Metadata").unwrap().as_reference().unwrap()).unwrap().as_stream().unwrap();
    let xmp = String::from_utf8(meta.content.clone()).unwrap();
    assert!(xmp.contains("<pdfaid:part>4</pdfaid:part>") && xmp.contains("<pdfaid:rev>2020</pdfaid:rev>"), "{xmp}");
    assert!(xmp.contains("xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\""), "{xmp}");
    let intents = cat.get(b"OutputIntents").unwrap().as_array().unwrap();
    assert_eq!(intents.len(), 1);
    let intent = doc.get_object(intents[0].as_reference().unwrap()).unwrap().as_dict().unwrap();
    assert_eq!(intent.get(b"S").unwrap().as_name().unwrap(), b"GTS_PDFA1");
    assert_eq!(intent.get(b"OutputConditionIdentifier").unwrap().as_str().unwrap(), b"sRGB");
    let profile = doc.get_object(intent.get(b"DestOutputProfile").unwrap().as_reference().unwrap()).unwrap().as_stream().unwrap();
    assert_eq!(profile.dict.get(b"N").unwrap().as_i64().unwrap(), 3);
    assert_eq!(&profile.content[36..40], b"acsp");
    assert_eq!(profile.content.len() as u32, u32::from_be_bytes(profile.content[..4].try_into().unwrap()));
    // The four built-in faces are neither written nor listed in a page's resources.
    assert!(!has(&b, "/BaseFont /Helvetica") && !has(&b, "/BaseFont /Courier"), "a built-in font was written");
    assert!(!has(&b, "/F1 "), "a built-in font resource was listed");
    // The intent and its profile are the last two objects, and ids are contiguous from 1.
    let ids: Vec<u32> = doc.objects.keys().map(|k| k.0).collect();
    assert_eq!(ids.iter().max(), Some(&(ids.len() as u32)), "object ids are contiguous from 1");
    assert_eq!(intents[0].as_reference().unwrap().0 as usize, ids.len() - 1);
    assert_eq!(intent.get(b"DestOutputProfile").unwrap().as_reference().unwrap().0 as usize, ids.len());
}

#[test]
fn an_image_only_document_is_pdfa_without_any_font() {
    let mut d = Document::new();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    let b = validated("image_only", &d);
    let doc = load(&b);
    assert_eq!(doc.get_pages().len(), 1);
}

#[test]
fn an_empty_document_in_pdfa_mode_validates() {
    let mut d = Document::new();
    d.set_pdfa(Some(PdfaLevel::A4));
    validated("empty", &d);
}

#[test]
fn the_level_is_kept_by_a_clone_and_can_be_turned_off() {
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    assert_eq!(d.pdfa(), Some(PdfaLevel::A4));
    let c = d.clone();
    assert_eq!(c.pdfa(), Some(PdfaLevel::A4));
    assert_eq!(c.render().unwrap(), d.render().unwrap());
    d.set_pdfa(None);
    assert_eq!(d.pdfa(), None);
    assert_eq!(c.pdfa(), Some(PdfaLevel::A4), "the clone is independent");
    let plain = d.render().unwrap();
    assert!(!has(&plain, "/OutputIntents") && !has(&plain, "pdfaid"));
    assert_ne!(plain, c.render().unwrap());
}

#[test]
fn link_annotations_carry_the_print_flag_only_in_pdfa_mode() {
    let (mut d, f) = pdfa();
    d.add_text(&TEXT.repeat(30), f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    let b = validated("link_flag", &d);
    let doc = load(&b);
    let page = doc.get_object(doc.get_pages()[&1]).unwrap().as_dict().unwrap();
    let annots = page.get(b"Annots").unwrap().as_array().unwrap();
    assert!(!annots.is_empty());
    for a in annots {
        let a = doc.get_object(a.as_reference().unwrap()).unwrap().as_dict().unwrap();
        assert_eq!(a.get(b"F").unwrap().as_i64().unwrap(), 4);
    }
}

// ---------------------------------------------------------------------------------------------------------
// The veraPDF corpus
// ---------------------------------------------------------------------------------------------------------

#[test]
fn corpus_text_in_an_added_font_over_many_pages() {
    let (mut d, f) = pdfa();
    d.add_text(&TEXT.repeat(4), f, 20.0);
    for i in 0..40 {
        d.add_text(&format!("{TEXT} {} \u{c4}", "A".repeat(i)), f, 11.0);
        if i % 13 == 12 {
            d.add_page_break();
        }
    }
    d.add_text(&"ABC ".repeat(4000), f, 9.0);
    let b = validated("many_pages", &d);
    assert!(load(&b).get_pages().len() > 3);
}

#[test]
fn a_character_the_font_lacks_is_refused_naming_the_block_and_the_character() {
    // PDF/A-4 forbids the .notdef glyph, which is what a character with no glyph is written as.
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 14.0);
    d.add_text("A\u{416}\u{4E2D}\u{1F600}\u{C4} zzz BC", f, 14.0);
    let m = bad_pdfa(&d);
    assert!(m.starts_with("block 1 (text)") && m.contains("U+007A"), "{m}");

    let (mut d, f) = pdfa();
    d.add_table_with_font(Table { column_widths: vec![100.0], header: Some(vec!["AB".into()]), rows: vec![vec!["A\u{2603}".into()]], font_size: 10.0 }, f);
    let m = bad_pdfa(&d);
    assert!(m.starts_with("block 0 (table)") && m.contains("U+2603"), "{m}");

    // The fixture font has no digits, so a page number cannot be drawn in it.
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 14.0);
    let mut hf = HeaderFooter::default();
    hf.footer.center = Some("ABC {page}".into());
    hf.footer.font = FontRef::Custom(f);
    d.set_header_footer(hf).unwrap();
    let m = bad_pdfa(&d);
    assert!(m.starts_with("the footer band") && m.contains("U+0031"), "{m}");

    // The same text in an ordinary document is written as glyph 0 and renders.
    d.set_pdfa(None);
    d.render().unwrap();
}

#[test]
fn corpus_characters_outside_the_bmp_and_composites() {
    let (mut d, f) = pdfa();
    d.add_text("A\u{416}\u{4E2D}\u{1F600}\u{C4} BC", f, 14.0);
    validated("unmapped", &d);
}

#[test]
fn corpus_two_added_fonts_one_unused() {
    let (mut d, f) = pdfa();
    let g = d.add_font(FONT.to_vec()).unwrap();
    let _unused = d.add_font(FONT.to_vec()).unwrap();
    d.add_text(TEXT, f, 12.0).add_text(TEXT, g, 14.0);
    validated("two_fonts", &d);
}

#[test]
fn corpus_table_in_an_added_font() {
    let (mut d, f) = pdfa();
    d.add_text("ABC", f, 14.0);
    d.add_table_with_font(
        Table {
            column_widths: vec![120.0, 80.0, 120.0],
            header: Some(vec!["ABC".into(), "DE".into(), "CAB".into()]),
            rows: (0..70).map(|i| vec![format!("A{}", "B".repeat(i % 5)), "CD".into(), "ABC DEA BCD ECA ".repeat(1 + i % 4)]).collect(),
            font_size: 10.0,
        },
        f,
    );
    d.add_text("DE", f, 12.0);
    let b = validated("table", &d);
    assert!(load(&b).get_pages().len() > 1, "the table spans pages and its header repeats");
}

#[test]
fn corpus_images_rgb_gray_and_jpeg() {
    let mut d = Document::new();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_image(Image::rgb(2, 2, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9]).unwrap(), 60.0);
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    d.add_image(Image::jpeg(tiny_jpeg(3)).unwrap(), 60.0);
    d.add_image(Image::jpeg(tiny_jpeg(1)).unwrap(), 60.0);
    validated("images", &d);
}

#[test]
fn corpus_png_images_with_soft_masks() {
    // The soft mask is a second image XObject per PNG with transparency; PDF/A-4 allows transparency, and veraPDF
    // must agree for both kinds of mask source: an alpha channel and a palette `tRNS` chunk.
    let mut d = Document::new();
    d.set_pdfa(Some(PdfaLevel::A4));
    let rgba = [0, 255, 0, 0, 255, 0, 0, 255, 128, 0, 0, 0, 255, 64, 9, 9, 9, 0];
    d.add_image(Image::png(&tiny_png(2, 2, 8, 6, None, None, &rgba)).unwrap(), 60.0);
    let rows = [0, 0b0101_0000, 0, 0b1010_0000];
    d.add_image(Image::png(&tiny_png(4, 2, 1, 3, Some(&[255, 0, 0, 0, 0, 255]), Some(&[128]), &rows)).unwrap(), 60.0);
    d.add_image(Image::png(&tiny_png(2, 2, 8, 2, None, None, &[0, 1, 2, 3, 4, 5, 6, 0, 7, 8, 9, 10, 11, 12])).unwrap(), 60.0);
    let b = validated("png_soft_masks", &d);
    assert!(has(&b, "/SMask"), "a PNG with alpha writes a soft mask");
}

#[test]
fn corpus_headers_footers_and_page_numbers() {
    let (mut d, f) = pdfa();
    for _ in 0..4 {
        d.add_text(TEXT, f, 12.0).add_page_break();
    }
    let mut hf = HeaderFooter::default();
    hf.header.left = Some("ABC".into());
    hf.header.right = Some("DE".into());
    hf.header.font = FontRef::Custom(f);
    hf.footer.center = Some("ABC DE".into());
    hf.footer.font = FontRef::Custom(f);
    hf.skip_first_page = true;
    d.set_header_footer(hf).unwrap();
    validated("header_footer", &d);
}

#[test]
fn corpus_links_and_bookmarks() {
    let (mut d, f) = pdfa();
    d.add_bookmark("Start \u{e9}", 1).add_anchor("top");
    d.add_text(&TEXT.repeat(20), f, 12.0);
    d.link_last(Link::Uri("https://example.com/a?b=c".into())).unwrap();
    d.add_bookmark("Second", 2);
    d.add_text(TEXT, f, 12.0);
    d.link_last(Link::Anchor("top".into())).unwrap();
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    d.link_last(Link::Uri("mailto:a@example.com".into())).unwrap();
    d.add_page_break().add_bookmark("Third", 1);
    d.add_text("DE", f, 12.0);
    validated("links_bookmarks", &d);
}

#[test]
fn corpus_metadata_with_every_field() {
    let (mut d, f) = pdfa();
    d.set_metadata(full_metadata()).unwrap();
    d.add_text(TEXT, f, 12.0);
    let b = validated("metadata_all", &d);
    assert!(load(&b).trailer.get(b"Info").is_err(), "the dates are in the XMP only");
    assert!(has(&b, "<xmp:CreateDate>2026-11-29T14:45:26+08:00</xmp:CreateDate>"));
    assert!(!has(&b, "/CreationDate") && !has(&b, "/ModDate"));
    assert_eq!(catalog(&load(&b)).get(b"Lang").unwrap().as_str().unwrap(), b"en-GB");
}

#[test]
fn corpus_metadata_with_only_a_date_or_only_a_title() {
    for (name, m) in [
        ("metadata_created", {
            let mut m = Metadata::default();
            m.created = Some(Timestamp::parse("2026-11-29T14:45:26+08:00").unwrap());
            m
        }),
        ("metadata_modified", {
            let mut m = Metadata::default();
            m.modified = Some(Timestamp::parse("2026-11-29T14:45:26Z").unwrap());
            m
        }),
        ("metadata_title", {
            let mut m = Metadata::default();
            m.title = Some("T".into());
            m
        }),
    ] {
        let (mut d, f) = pdfa();
        d.set_metadata(m).unwrap();
        d.add_text(TEXT, f, 12.0);
        validated(name, &d);
    }
}

#[test]
fn corpus_no_metadata() {
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    assert_eq!(d.metadata(), &Metadata::default());
    validated("no_metadata", &d);
}

#[test]
fn corpus_svg_shapes_and_opacity() {
    let (mut d, f) = pdfa();
    let svg = Svg::parse(
        br##"<svg viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg">
            <rect x="5" y="5" width="60" height="60" fill="#ff0000" stroke="blue" stroke-width="3" fill-opacity="0.5" stroke-opacity="0.25"/>
            <circle cx="60" cy="60" r="30" fill="green" fill-opacity="0.4"/>
            <path d="M10 90 L90 90 L50 70 Z" fill="none" stroke="black" stroke-dasharray="4 2"/>
          </svg>"##,
    )
    .unwrap();
    d.add_text("ABC", f, 12.0);
    d.add_svg(svg.clone(), 200.0);
    d.add_svg(svg, 100.0);
    let b = validated("svg_opacity", &d);
    assert!(has(&b, "/ca 0.5") || has(&b, "/ExtGState"), "opacity states were written");
    let b = load(&b);
    assert!(b.get_pages().len() >= 1);
}

#[test]
fn corpus_everything_together() {
    let (mut d, f) = pdfa();
    d.set_metadata(full_metadata()).unwrap();
    let mut hf = HeaderFooter::default();
    hf.header.left = Some("ABC".into());
    hf.header.font = FontRef::Custom(f);
    hf.footer.right = Some("DE".into());
    hf.footer.font = FontRef::Custom(f);
    d.set_header_footer(hf).unwrap();
    d.add_bookmark("A", 1).add_anchor("a");
    d.add_text(TEXT, f, 16.0);
    d.add_table_with_font(Table { column_widths: vec![100.0, 100.0], header: Some(vec!["AB".into(), "CD".into()]), rows: vec![vec!["A".into(), "B".into()]; 5], font_size: 10.0 }, f);
    d.add_image(Image::jpeg(tiny_jpeg(3)).unwrap(), 50.0);
    d.link_last(Link::Anchor("a".into())).unwrap();
    d.add_svg(Svg::parse(br#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill-opacity="0.5"/></svg>"#).unwrap(), 50.0);
    validated("everything", &d);
}

/// The validator really rejects what PDF/A forbids in an annotation: the same file with the Hidden flag set
/// instead of Print fails the PDF/A-4 annotation rule, so the corpus passing is not vacuous.
#[test]
fn verapdf_rejects_a_hidden_link_annotation() {
    if !verapdf::available() {
        return;
    }
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    let good = validated("hidden_good", &d);
    let needle = b"/Border [0 0 0] /F 4";
    let at = good.windows(needle.len()).position(|w| w == needle).expect("the annotation has the Print flag");
    let mut bad = good.clone();
    bad[at + needle.len() - 1] = b'2'; // 2 is the Hidden bit; the file keeps its length and offsets
    let failures = verapdf::validate(&bad, "4", "pdfa_hidden_bad");
    assert!(failures.iter().any(|f| f.starts_with("6.3.2-")), "a Hidden annotation must fail 6.3.2: {failures:#?}");
}

/// The same documents without `set_pdfa` are not PDF/A: veraPDF says so, so "validates" means something.
#[test]
fn the_same_document_without_pdfa_mode_fails_validation() {
    if !verapdf::available() {
        return;
    }
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    d.set_pdfa(None);
    let failures = verapdf::validate(&d.render().unwrap(), "4", "pdfa_not_pdfa");
    assert!(!failures.is_empty());
}

// ---------------------------------------------------------------------------------------------------------
// Tables in an added font
// ---------------------------------------------------------------------------------------------------------

/// `(width, height)` of every `x y w h re S` cell border on the page, in drawing order.
fn borders(c: &str) -> Vec<(f32, f32)> {
    c.lines()
        .filter(|l| l.starts_with("0.5 w ") && l.ends_with(" re S"))
        .map(|l| {
            let n: Vec<f32> = l.split_whitespace().skip(2).take(4).map(|v| v.parse().unwrap()).collect();
            (n[2], n[3])
        })
        .collect()
}

/// A cell of three 15-glyph words is three lines: each word is 15 x 600 units = 90 pt at 10 pt, and two words
/// plus the 3 pt space (a 300-unit glyph) do not fit the 92 pt of a 100 pt column inside its padding.
#[test]
fn a_cell_that_wraps_to_three_lines_is_as_tall_as_the_fonts_advances_say() {
    let (mut d, f) = pdfa();
    let word = "A".repeat(15);
    d.add_table_with_font(
        Table { column_widths: vec![100.0, 100.0], header: None, rows: vec![vec![format!("{word} {word} {word}"), "A".into()]], font_size: 10.0 },
        f,
    );
    let b = d.render().unwrap();
    let c = content(&load(&b), 1);
    // 3 lines of 10 * 1.2 plus 2 * 4 of padding, in both cells of the row.
    assert_eq!(borders(&c), vec![(100.0, 44.0), (100.0, 44.0)], "{c}");
    assert_eq!(c.matches(" Td <").count(), 4, "three lines in the first cell and one in the second");
    // With a font whose 'A' is narrower (the built-in Helvetica, 667 units) the same cell would also wrap, but a
    // wider glyph set must not: a column of four-glyph words fits one line in both.
    let (mut d, f) = pdfa();
    d.add_table_with_font(Table { column_widths: vec![100.0], header: None, rows: vec![vec!["AAAA AAAA".into()]], font_size: 10.0 }, f);
    // 4 x 6 pt + 3 pt + 4 x 6 pt = 51 pt fits 92 pt: one line, 20 pt tall.
    assert_eq!(borders(&content(&load(&d.render().unwrap()), 1)), vec![(100.0, 20.0)]);
}

#[test]
fn the_header_of_a_font_table_is_shaded_and_repeats_on_every_page() {
    let (mut d, f) = pdfa();
    d.add_table_with_font(
        Table { column_widths: vec![100.0], header: Some(vec!["ABC".into()]), rows: vec![vec!["DE".into()]; 120], font_size: 10.0 },
        f,
    );
    let doc = load(&d.render().unwrap());
    let pages = doc.get_pages().len();
    assert!(pages >= 3);
    for p in 1..=pages as u32 {
        let c = content(&doc, p);
        assert_eq!(c.matches("0.9 g ").count(), 1, "page {p} has one shaded header cell");
        // The header, in the added font, is drawn before the first body row and is the first text.
        assert!(c.find("0.9 g ").unwrap() < c.find("BT ").unwrap(), "page {p}");
        assert!(c.contains("BT /F5 10 Tf"), "page {p}");
    }
}

#[test]
fn a_font_table_uses_the_font_and_a_built_in_table_still_uses_helvetica() {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    let t = Table { column_widths: vec![100.0], header: Some(vec!["A".into()]), rows: vec![vec!["B".into()]], font_size: 10.0 };
    d.add_table(t.clone());
    let plain = d.render().unwrap();
    assert!(!has(&plain, "/Subtype /Type0"), "an unused added font is not written");
    d.add_table_with_font(t, f);
    let c = content(&load(&d.render().unwrap()), 1);
    assert!(c.contains("/F2 10 Tf") && c.contains("/F1 10 Tf"), "the built-in table: bold header, regular body");
    assert!(c.contains("/F5 10 Tf"), "the font table");
}

#[test]
fn a_font_id_of_another_document_fails_a_font_table() {
    let mut other = Document::new();
    let foreign = other.add_font(FONT.to_vec()).unwrap();
    let mut d = Document::new();
    d.add_font(FONT.to_vec()).unwrap();
    d.add_table_with_font(Table { column_widths: vec![100.0], header: None, rows: vec![], font_size: 10.0 }, foreign);
    assert!(matches!(d.render(), Err(Error::BadFont(_))));
}

#[test]
fn a_font_table_is_checked_like_a_table() {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.add_table_with_font(Table { column_widths: vec![], header: None, rows: vec![], font_size: 10.0 }, f);
    assert!(matches!(d.render(), Err(Error::BadTable(_))));
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.add_table_with_font(Table { column_widths: vec![5.0], header: None, rows: vec![], font_size: 10.0 }, f);
    assert!(matches!(d.render(), Err(Error::BadDimension(_))));
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.add_table_with_font(Table { column_widths: vec![100.0], header: None, rows: vec![vec!["A".into(); 2]], font_size: 10.0 }, f);
    assert!(matches!(d.render(), Err(Error::BadTable(_))));
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.add_table_with_font(Table { column_widths: vec![100.0], header: None, rows: vec![vec![format!("{}\n", "A\n".repeat(200))]], font_size: 10.0 }, f);
    assert!(matches!(d.render(), Err(Error::RowTooTall)));
}

#[test]
fn a_font_table_cannot_be_a_link_but_takes_an_anchor() {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.add_anchor("t");
    d.add_table_with_font(Table { column_widths: vec![100.0], header: None, rows: vec![vec!["A".into()]], font_size: 10.0 }, f);
    assert!(matches!(d.link_last(Link::Anchor("t".into())), Err(Error::BadLink(_))));
    d.add_text("x", Font::Helvetica, 10.0);
    d.link_last(Link::Anchor("t".into())).unwrap();
    d.render().unwrap();
}

/// A real font (DejaVu Sans), found at `PDFGEN_TEST_FONT` or in the usual Linux place. A test using it skips
/// without one, and fails with `PDFGEN_REQUIRE_VERAPDF=1` (CI installs `fonts-dejavu-core`).
fn real_font() -> Option<Vec<u8>> {
    let path = std::env::var_os("PDFGEN_TEST_FONT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"));
    match std::fs::read(&path) {
        Ok(b) => Some(b),
        Err(e) => {
            assert!(std::env::var("PDFGEN_REQUIRE_VERAPDF").map_or(true, |v| v != "1"), "no test font at {}: {e}", path.display());
            eprintln!("no test font at {}: skipping", path.display());
            None
        }
    }
}

/// What the synthetic fixture cannot show: digits, accents and punctuation of a real font, page numbers, a
/// table with a long wrapped cell, and a link, all validated by veraPDF.
#[test]
fn corpus_a_real_font_with_page_numbers_tables_and_links() {
    let Some(font) = real_font() else { return };
    let mut d = Document::new();
    let f = d.add_font(font).unwrap();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.set_metadata(full_metadata()).unwrap();
    let mut hf = HeaderFooter::default();
    hf.header.left = Some("Quarterly report \u{2013} \u{e9}\u{fc}\u{df}".into());
    hf.header.font = FontRef::Custom(f);
    hf.footer.center = Some("Page {page} of {pages}".into());
    hf.footer.font = FontRef::Custom(f);
    d.set_header_footer(hf).unwrap();
    d.add_bookmark("Totals", 1);
    d.add_text("Totals by region (2026): 1,234.50 \u{20ac}", f, 18.0);
    d.link_last(Link::Uri("https://example.com/totals".into())).unwrap();
    d.add_table_with_font(
        Table {
            column_widths: vec![120.0, 80.0, 200.0],
            header: Some(vec!["Region".into(), "Total".into(), "Note".into()]),
            rows: (0..90).map(|i| vec![format!("North {i}"), format!("{}", i * 37), "a longer cell that wraps over lines ".repeat(1 + i % 3)]).collect(),
            font_size: 10.0,
        },
        f,
    );
    d.add_text(&"The quick brown fox jumps over the lazy dog. ".repeat(60), f, 11.0);
    let b = validated("real_font", &d);
    assert!(load(&b).get_pages().len() > 2);
}

/// A gradient is a shading pattern in DeviceRGB, which PDF/A-4 allows with the sRGB output intent.
#[test]
fn an_svg_gradient_is_pdfa_conformant() {
    let (mut d, f) = pdfa();
    d.add_text(TEXT, f, 12.0);
    d.add_svg(
        Svg::parse(
            br##"<svg viewBox="0 0 10 10"><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient>
            <radialGradient id="r"><stop stop-color="white"/><stop offset="1"/></radialGradient>
            <rect width="10" height="5" fill="url(#g)"/><circle cx="5" cy="7.5" r="2.5" fill="url(#r)" stroke="url(#g)" fill-opacity="0.5"/></svg>"##,
        )
        .unwrap(),
        80.0,
    );
    let pdf = validated("gradient", &d);
    assert!(pdf.windows(13).any(|w| w == b"/PatternType "));
}
