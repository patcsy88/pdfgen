//! Per-document resource limits (`Limits`, `Document::set_limits`), driven through the public API with small
//! caps so every test runs in milliseconds.

use lopdf::Object;
use pdfgen_core::{Document, Error, Font, Image, Limits, Table};

/// The committed synthetic TrueType font (1152 bytes, no third-party licence).
const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");

const CEILINGS: [usize; 5] = [10_000, 256 << 20, 256, 64, 16 << 20];

fn limits(f: impl FnOnce(&mut Limits)) -> Limits {
    let mut l = Limits::default();
    f(&mut l);
    l
}

fn doc_with(l: Limits) -> Document {
    let mut d = Document::new();
    d.set_limits(l).expect("limits are valid");
    d
}

fn pages_doc(pages: usize, l: Limits) -> Document {
    let mut d = doc_with(l);
    for _ in 1..pages {
        d.add_page_break();
    }
    d
}

fn too_large(r: Result<Vec<u8>, Error>) -> bool {
    matches!(r, Err(Error::TooLarge(_)))
}

fn table(columns: usize) -> Table {
    Table { column_widths: vec![9.0; columns], header: None, rows: vec![vec!["a".into()]], font_size: 10.0 }
}

fn inflate_stream(s: &lopdf::Stream) -> Vec<u8> {
    match s.dict.get(b"Filter") {
        Ok(f) => {
            assert_eq!(f.as_name().expect("Filter is a name"), &b"FlateDecode"[..]);
            miniz_oxide::inflate::decompress_to_vec_zlib(&s.content).expect("valid zlib stream")
        }
        Err(_) => s.content.clone(),
    }
}

fn resolve<'a>(doc: &'a lopdf::Document, o: &'a Object) -> &'a Object {
    match o {
        Object::Reference(id) => doc.get_object(*id).expect("reference resolves"),
        _ => o,
    }
}

/// Inflated page content streams plus inflated image data: the part of the `max_content_bytes` budget that
/// the document's blocks use, apart from the font files themselves. Embedded subsets are charged separately.
fn counted_bytes(pdf: &[u8]) -> usize {
    let doc = lopdf::Document::load_mem(pdf).expect("lopdf loads the PDF");
    let mut total = 0;
    for (_, page_id) in doc.get_pages() {
        let page = doc.get_object(page_id).unwrap().as_dict().unwrap();
        let Ok(contents) = page.get(b"Contents") else { continue };
        let contents = resolve(&doc, contents);
        let parts: Vec<&Object> = match contents {
            Object::Array(a) => a.iter().map(|o| resolve(&doc, o)).collect(),
            o => vec![o],
        };
        for p in parts {
            total += inflate_stream(p.as_stream().expect("content is a stream")).len();
        }
    }
    for obj in doc.objects.values() {
        match obj {
            Object::Stream(s) => {
                if s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(&b"Image"[..]) {
                    total += inflate_stream(s).len();
                }
            }
            _ => {}
        }
    }
    total
}

fn embedded_font_program_len(pdf: &[u8]) -> usize {
    let doc = lopdf::Document::load_mem(pdf).expect("lopdf loads the PDF");
    let mut len = 0;
    for obj in doc.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(f) = d.get(b"FontFile2") {
                len += inflate_stream(resolve(&doc, f).as_stream().unwrap()).len();
            }
        }
    }
    assert!(len > 0, "a subset is embedded");
    len
}

fn text_and_image(l: Limits) -> Document {
    let mut d = doc_with(l);
    d.add_text("Hello limits, a line of text that is long enough to wrap onto a second line.", Font::Helvetica, 12.0);
    let rgb: Vec<u8> = (0..4 * 4 * 3).map(|i| (i * 5) as u8).collect();
    d.add_image(Image::rgb(4, 4, rgb).unwrap(), 100.0);
    d.add_text("After the image.", Font::Courier, 10.0);
    d
}

#[test]
fn defaults_are_the_ceilings() {
    let l = Document::new().limits();
    assert_eq!(l, Limits::CEILING);
    assert_eq!(l, Limits::default());
    assert_eq!(
        [l.max_pages, l.max_content_bytes, l.max_columns, l.max_fonts, l.max_font_file_bytes],
        CEILINGS
    );
}

#[test]
fn page_limit_accepts_n_and_rejects_n_plus_one() {
    for n in [1usize, 3] {
        let l = limits(|l| l.max_pages = n);
        assert!(pages_doc(n, l).render().is_ok(), "{n} pages");
        assert!(too_large(pages_doc(n + 1, l).render()), "{} pages", n + 1);
    }
}

#[test]
fn content_limit_is_exact_for_text_and_images() {
    let pdf = text_and_image(Limits::default()).render().unwrap();
    let t = counted_bytes(&pdf);
    assert!(t > 100, "measured {t}");
    assert!(text_and_image(limits(|l| l.max_content_bytes = t)).render().is_ok(), "cap = {t}");
    assert!(too_large(text_and_image(limits(|l| l.max_content_bytes = t - 1)).render()), "cap = {}", t - 1);
}

#[test]
fn content_limit_counts_the_font_file_and_the_subset() {
    let build = |cap: usize| {
        let mut d = Document::new();
        let id = d.add_font(FONT.to_vec()).unwrap();
        d.add_text("ABC AB", id, 12.0);
        d.set_limits(limits(|l| l.max_content_bytes = cap)).map(|()| d)
    };
    let pdf = build(256 << 20).unwrap().render().unwrap();
    let t = counted_bytes(&pdf) + FONT.len();
    let subset = embedded_font_program_len(&pdf);
    assert!(build(t + subset).unwrap().render().is_ok(), "cap = content + font file + subset");
    assert!(build(t).unwrap().render().is_ok(), "cap = {t}");
    assert!(too_large(build(t - 1).unwrap().render()), "cap = {}", t - 1);
    // The font file alone fits the cap, the content and the subset on top of it do not.
    assert!(too_large(build(FONT.len()).unwrap().render()));
    // A cap below the font file cannot hold the font at all.
    assert!(matches!(build(FONT.len() - 1), Err(Error::BadLimit(_))));
    let mut d = doc_with(limits(|l| l.max_content_bytes = FONT.len() - 1));
    assert!(matches!(d.add_font(FONT.to_vec()), Err(Error::BadFont(_))));
}

#[test]
fn column_limit() {
    for n in [1usize, 2, 5] {
        let l = limits(|l| l.max_columns = n);
        let mut ok = doc_with(l);
        ok.add_table(table(n));
        assert!(ok.render().is_ok(), "{n} columns");
        let mut bad = doc_with(l);
        bad.add_table(table(n + 1));
        assert!(matches!(bad.render(), Err(Error::BadDimension(_))), "{} columns", n + 1);
    }
}

#[test]
fn font_count_limit() {
    let mut d = doc_with(limits(|l| l.max_fonts = 1));
    d.add_font(FONT.to_vec()).expect("first font");
    assert!(matches!(d.add_font(FONT.to_vec()), Err(Error::BadFont(_))));
    let mut none = doc_with(limits(|l| l.max_fonts = 0));
    assert!(matches!(none.add_font(FONT.to_vec()), Err(Error::BadFont(_))));
}

#[test]
fn font_file_limit_is_exact() {
    let mut d = doc_with(limits(|l| l.max_font_file_bytes = FONT.len() - 1));
    assert!(matches!(d.add_font(FONT.to_vec()), Err(Error::BadFont(_))));
    let mut d = doc_with(limits(|l| l.max_font_file_bytes = FONT.len()));
    assert!(d.add_font(FONT.to_vec()).is_ok());
}

#[test]
fn content_limit_bounds_all_font_files_together() {
    let mut d = doc_with(limits(|l| l.max_content_bytes = 2 * FONT.len() - 1));
    d.add_font(FONT.to_vec()).expect("one file fits");
    assert!(matches!(d.add_font(FONT.to_vec()), Err(Error::BadFont(_))));
    let mut d = doc_with(limits(|l| l.max_content_bytes = 2 * FONT.len()));
    d.add_font(FONT.to_vec()).unwrap();
    assert!(d.add_font(FONT.to_vec()).is_ok());
}

#[test]
fn set_limits_rejects_values_outside_floor_and_ceiling() {
    type Set = fn(&mut Limits, usize);
    let fields: [(&str, Set, usize, usize); 5] = [
        ("max_pages", |l, v| l.max_pages = v, 1, CEILINGS[0]),
        ("max_content_bytes", |l, v| l.max_content_bytes = v, 1, CEILINGS[1]),
        ("max_columns", |l, v| l.max_columns = v, 1, CEILINGS[2]),
        ("max_fonts", |l, v| l.max_fonts = v, 0, CEILINGS[3]),
        ("max_font_file_bytes", |l, v| l.max_font_file_bytes = v, 1, CEILINGS[4]),
    ];
    for (name, set, floor, ceiling) in fields {
        let mut d = Document::new();
        let before = d.limits();
        let mut check_bad = |v: usize| {
            let mut l = Limits::default();
            set(&mut l, v);
            assert!(matches!(d.set_limits(l), Err(Error::BadLimit(_))), "{name} = {v}");
            assert_eq!(d.limits(), before, "{name} = {v} must leave the limits alone");
        };
        if floor > 0 {
            check_bad(floor - 1);
        }
        check_bad(ceiling + 1);
        check_bad(usize::MAX);

        let mut l = Limits::default();
        set(&mut l, floor);
        d.set_limits(l).unwrap_or_else(|e| panic!("{name} = {floor} is accepted: {e}"));
        assert_eq!(d.limits(), l);
        d.set_limits(Limits::CEILING).unwrap_or_else(|e| panic!("the ceiling is accepted: {e}"));
        assert_eq!(d.limits(), Limits::CEILING);
    }
}

#[test]
fn set_limits_checks_the_fonts_already_held() {
    let mut d = Document::new();
    d.add_font(FONT.to_vec()).unwrap();
    d.add_font(FONT.to_vec()).unwrap();
    let before = d.limits();
    let cases = [
        limits(|l| l.max_fonts = 1),
        limits(|l| l.max_font_file_bytes = FONT.len() - 1),
        limits(|l| l.max_content_bytes = 2 * FONT.len() - 1),
    ];
    for l in cases {
        assert!(matches!(d.set_limits(l), Err(Error::BadLimit(_))), "{l:?}");
        assert_eq!(d.limits(), before);
    }
    // The tightest limits that still hold both fonts are accepted.
    let fit = limits(|l| {
        l.max_fonts = 2;
        l.max_font_file_bytes = FONT.len();
        l.max_content_bytes = 2 * FONT.len();
    });
    d.set_limits(fit).unwrap();
    assert_eq!(d.limits(), fit);
}

#[test]
fn a_clone_keeps_its_limits() {
    let d = pages_doc(2, limits(|l| l.max_pages = 1));
    let c = d.clone();
    assert_eq!(c.limits(), d.limits());
    assert_eq!(c.limits().max_pages, 1);
    assert!(too_large(c.render()));

    // Changing the original afterwards does not touch the clone.
    let mut d = pages_doc(2, Limits::default());
    let c = d.clone();
    d.set_limits(limits(|l| l.max_pages = 1)).unwrap();
    assert!(c.render().is_ok());
    assert!(too_large(d.render()));
}

#[test]
fn limits_set_after_blocks_were_added_apply_at_render() {
    let mut d = Document::new();
    d.add_page_break().add_page_break().add_table(table(3));
    d.add_text(&"word ".repeat(10_000), Font::Helvetica, 12.0);
    assert!(d.render().is_ok());
    d.set_limits(limits(|l| l.max_pages = 2)).unwrap();
    assert!(too_large(d.render()));
    d.set_limits(limits(|l| l.max_content_bytes = 4096)).unwrap();
    assert!(too_large(d.render()));
    d.set_limits(limits(|l| l.max_columns = 2)).unwrap();
    assert!(matches!(d.render(), Err(Error::BadDimension(_))));
}

#[test]
fn a_low_page_cap_stops_a_huge_paragraph_early() {
    let text = "lorem ".repeat(5_000_000 / 6);
    let mut d = doc_with(limits(|l| l.max_pages = 2));
    d.add_text(&text, Font::Helvetica, 12.0);
    let start = std::time::Instant::now();
    let r = d.render();
    let secs = start.elapsed().as_secs_f64();
    assert!(too_large(r));
    assert!(secs < 2.0, "took {secs:.2} s");
}
