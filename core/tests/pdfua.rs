//! PDF/UA-2 (`Document::set_pdfua`): what `render` refuses, what it writes, the structure tree read back from
//! the file, and veraPDF as the oracle for a corpus. See `docs/design/pdfua.md`.
//!
//! Every document that renders is checked by the Arlington models (which now cover the structure tree), the
//! content-stream checker (every painting operator is tagged or an artifact; MCIDs are unique), `qpdf --check`
//! and veraPDF's PDF/UA-2 profile (and PDF/A-4 where the document is PDF/A as well). veraPDF is found on `PATH`
//! (`common/verapdf.rs`); without it those checks skip, and with `PDFGEN_REQUIRE_VERAPDF=1` (CI) they fail.

mod common;
#[path = "common/verapdf.rs"]
mod verapdf;

use lopdf::{Dictionary, Object, ObjectId};
use pdfgen_core::{Document, Error, Font, FontId, FontRef, HeaderFooter, Image, Limits, Link, Metadata, PdfaLevel, PdfuaLevel, Svg, Table};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");

/// The characters the fixture font has glyphs for, so text drawn with it is not all `.notdef`.
const TEXT: &str = "ABC DEA BCD ECA";

/// A PDF/UA document with a title, a language and an added font.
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

fn table(header: bool, rows: usize) -> Table {
    Table {
        column_widths: vec![120.0, 120.0],
        header: header.then(|| vec!["AB".to_string(), "CD".to_string()]),
        rows: (0..rows).map(|i| vec![format!("A{}", "B".repeat(i % 3)), "C".to_string()]).collect(),
        font_size: 11.0,
    }
}

fn svg() -> Svg {
    Svg::parse(br#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill="red" fill-opacity="0.5"/></svg>"#).unwrap()
}

fn rgb() -> Image {
    Image::rgb(2, 1, vec![255, 0, 0, 0, 255, 0]).unwrap()
}

fn target_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn qpdf(name: &str, bytes: &[u8]) {
    let path = target_dir().join(format!("pdfua_{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let r = Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check failed for {name}: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
}

/// Renders `d` and runs every check: Arlington and content stream, the structure walk of this file, `qpdf
/// --check`, veraPDF PDF/UA-2 (and PDF/A-4 when the document is PDF/A), and that two renders are equal.
fn validated(name: &str, d: &Document) -> Vec<u8> {
    let pdf = d.render().unwrap_or_else(|e| panic!("{name}: {e}"));
    // A PDF/A file has an output intent, which the vendored models do not cover (decision 26).
    let mut errs = if d.pdfa().is_none() { arlington_without_fonts(&pdf) } else { Vec::new() };
    errs.extend(common::content::content_errors(&pdf));
    assert!(errs.is_empty(), "{name}: {} conformance violation(s):\n  {}", errs.len(), errs.join("\n  "));
    check_structure(name, &pdf);
    qpdf(name, &pdf);
    let mut flavours = vec!["ua2"];
    if d.pdfa().is_some() {
        flavours.push("4");
    }
    for fl in flavours {
        let failures = verapdf::validate(&pdf, fl, &format!("pdfua_{name}_{fl}"));
        assert!(failures.is_empty(), "{name}: veraPDF ({fl}) reports {} failed rule(s):\n  {}", failures.len(), failures.join("\n  "));
    }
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

fn has(bytes: &[u8], needle: &str) -> bool {
    String::from_utf8_lossy(bytes).contains(needle)
}

fn bad_ua(d: &Document) -> String {
    match d.render() {
        Err(Error::BadPdfUa(m)) => m,
        other => panic!("expected BadPdfUa, got {other:?}"),
    }
}

fn bad_role<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
    match r {
        Err(Error::BadPdfUa(m)) => m,
        other => panic!("expected BadPdfUa, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------
// Reading the structure tree back from the file
// ---------------------------------------------------------------------------------------------------------

/// One entry of a structure element's `/K`.
#[derive(Debug, Clone, PartialEq)]
enum Kid {
    Elem(ObjectId),
    /// `(page number from 1, MCID)`
    Mcr(u32, i64),
    /// `(page number, annotation object)`
    Objr(u32, ObjectId),
}

#[derive(Debug)]
struct Elem {
    s: String,
    alt: Option<Vec<u8>>,
    kids: Vec<Kid>,
    scope: Option<String>,
}

struct Tree {
    root: ObjectId,
    /// The `/K` of the `StructTreeRoot`.
    top: Vec<ObjectId>,
    elems: BTreeMap<ObjectId, Elem>,
}

impl Tree {
    /// `Document(H1(#),Table(TR(TH(#),TH(#))))`: types and nesting, `#` for a marked-content reference and `@`
    /// for an annotation reference.
    fn outline(&self) -> String {
        fn go(t: &Tree, id: ObjectId, refs: bool, out: &mut String) {
            let e = &t.elems[&id];
            out.push_str(&e.s);
            if e.kids.is_empty() {
                return;
            }
            out.push('(');
            for (i, k) in e.kids.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                match k {
                    Kid::Elem(c) => go(t, *c, refs, out),
                    Kid::Mcr(..) => out.push('#'),
                    Kid::Objr(..) => out.push('@'),
                }
            }
            out.push(')');
        }
        let mut s = String::new();
        for &t in &self.top {
            go(self, t, true, &mut s);
        }
        s
    }

    /// Elements of type `s`, in document order.
    fn of(&self, s: &str) -> Vec<ObjectId> {
        fn go(t: &Tree, id: ObjectId, s: &str, out: &mut Vec<ObjectId>) {
            let e = &t.elems[&id];
            if e.s == s {
                out.push(id);
            }
            for k in &e.kids {
                if let Kid::Elem(c) = k {
                    go(t, *c, s, out);
                }
            }
        }
        let mut out = Vec::new();
        for &t in &self.top {
            go(self, t, s, &mut out);
        }
        out
    }
}

fn name_of(o: &Object) -> String {
    String::from_utf8_lossy(o.as_name().expect("a name")).into_owned()
}

/// The MCIDs of the `BDC` sequences of a page's content stream, in order.
fn page_mcids(doc: &lopdf::Document, page: ObjectId) -> Vec<i64> {
    let content = doc.get_page_content(page).unwrap();
    let ops = lopdf::content::Content::decode(&content).unwrap().operations;
    ops.iter()
        .filter(|o| o.operator == "BDC")
        .filter_map(|o| match o.operands.get(1) {
            Some(Object::Dictionary(d)) => d.get(b"MCID").ok().map(|m| m.as_i64().unwrap()),
            _ => None,
        })
        .collect()
}

/// Reads the tree of `bytes` and checks it against the file: the tree is acyclic and reaches every element
/// once, every `/P` names the element that lists it, every MCR names a page and an MCID that exists in that
/// page's content stream, every `BDC` MCID has exactly one reference, the parent tree maps each MCID back to its
/// element and each link annotation to the `Link` that holds its `OBJR`, and the page numbers are in the number
/// tree's keys. Panics with the name of the document on a violation.
fn check_structure(name: &str, bytes: &[u8]) -> Tree {
    let doc = load(bytes);
    let cat = catalog(&doc);
    let root_id = cat.get(b"StructTreeRoot").unwrap_or_else(|_| panic!("{name}: no StructTreeRoot")).as_reference().unwrap();
    let root = doc.get_object(root_id).unwrap().as_dict().unwrap();
    assert_eq!(name_of(root.get(b"Type").unwrap()), "StructTreeRoot");
    let pages = doc.get_pages();
    let page_no: BTreeMap<ObjectId, u32> = pages.iter().map(|(n, id)| (*id, *n)).collect();

    let kids_of = |d: &Dictionary| -> Vec<Object> {
        match d.get(b"K") {
            Ok(Object::Array(a)) => a.clone(),
            Ok(o) => vec![o.clone()],
            Err(_) => Vec::new(),
        }
    };
    let top: Vec<ObjectId> = kids_of(root).iter().map(|k| k.as_reference().expect("the root's K holds references")).collect();
    assert_eq!(top.len(), 1, "{name}: one Document element");

    let mut elems = BTreeMap::new();
    let mut stack: Vec<(ObjectId, ObjectId)> = top.iter().map(|&t| (t, root_id)).collect();
    while let Some((id, parent)) = stack.pop() {
        assert!(!elems.contains_key(&id), "{name}: element {id:?} is reachable twice (a cycle or a shared element)");
        let d = doc.get_object(id).unwrap().as_dict().unwrap();
        assert_eq!(name_of(d.get(b"Type").unwrap()), "StructElem");
        assert_eq!(d.get(b"P").unwrap().as_reference().unwrap(), parent, "{name}: /P of {id:?} is not the element listing it");
        let mut kids = Vec::new();
        for k in kids_of(d) {
            match &k {
                Object::Reference(r) => {
                    kids.push(Kid::Elem(*r));
                    stack.push((*r, id));
                }
                Object::Dictionary(kd) => {
                    let pg = kd.get(b"Pg").unwrap().as_reference().unwrap();
                    let n = page_no[&pg];
                    match name_of(kd.get(b"Type").unwrap()).as_str() {
                        "MCR" => kids.push(Kid::Mcr(n, kd.get(b"MCID").unwrap().as_i64().unwrap())),
                        "OBJR" => kids.push(Kid::Objr(n, kd.get(b"Obj").unwrap().as_reference().unwrap())),
                        t => panic!("{name}: unknown child type {t}"),
                    }
                }
                o => panic!("{name}: unexpected /K entry {o:?}"),
            }
        }
        let alt = d.get(b"Alt").ok().map(|a| a.as_str().unwrap().to_vec());
        let scope = d
            .get(b"A")
            .ok()
            .and_then(|a| a.as_dict().ok())
            .map(|a| {
                assert_eq!(name_of(a.get(b"O").unwrap()), "Table");
                name_of(a.get(b"Scope").unwrap())
            });
        elems.insert(id, Elem { s: name_of(d.get(b"S").unwrap()), alt, kids, scope });
    }
    // Everything the tree reaches is a StructElem listed by its parent (the `/P` check above); nothing else
    // in the file is a StructElem.
    let all: BTreeSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, o)| o.as_dict().is_ok_and(|d| d.get(b"Type").is_ok_and(|t| t.as_name().is_ok_and(|n| n == b"StructElem"))))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(all, elems.keys().copied().collect::<BTreeSet<_>>(), "{name}: every element is reachable exactly once");

    // The parent tree.
    let pt_id = root.get(b"ParentTree").unwrap().as_reference().unwrap();
    let pt = doc.get_object(pt_id).unwrap().as_dict().unwrap();
    let nums = pt.get(b"Nums").unwrap().as_array().unwrap();
    let mut by_key: BTreeMap<i64, Object> = BTreeMap::new();
    for pair in nums.chunks(2) {
        assert!(by_key.insert(pair[0].as_i64().unwrap(), pair[1].clone()).is_none(), "{name}: duplicate parent tree key");
    }
    assert_eq!(
        root.get(b"ParentTreeNextKey").unwrap().as_i64().unwrap(),
        by_key.keys().max().map_or(0, |k| k + 1),
        "{name}: ParentTreeNextKey"
    );

    // Content references, per page.
    let mut referenced: BTreeMap<(u32, i64), ObjectId> = BTreeMap::new();
    let mut objrs: Vec<(ObjectId, ObjectId)> = Vec::new(); // (annotation, Link element)
    for (id, e) in &elems {
        for k in &e.kids {
            match k {
                Kid::Mcr(p, m) => assert!(referenced.insert((*p, *m), *id).is_none(), "{name}: MCID {m} of page {p} is referenced twice"),
                Kid::Objr(_, a) => objrs.push((*a, *id)),
                Kid::Elem(_) => {}
            }
        }
    }
    let mut seen = BTreeSet::new();
    for (&n, &pid) in &pages {
        let page = doc.get_object(pid).unwrap().as_dict().unwrap();
        let key = page.get(b"StructParents").unwrap_or_else(|_| panic!("{name}: page {n} has no StructParents")).as_i64().unwrap();
        assert_eq!(name_of(page.get(b"Tabs").unwrap()), "S", "{name}: page {n} /Tabs");
        let arr = match &by_key[&key] {
            Object::Array(a) => a.clone(),
            o => panic!("{name}: parent tree entry of page {n} is {o:?}"),
        };
        let mcids = page_mcids(&doc, pid);
        let distinct: BTreeSet<i64> = mcids.iter().copied().collect();
        assert_eq!(distinct.len(), mcids.len(), "{name}: page {n} repeats an MCID");
        assert_eq!(mcids, (0..mcids.len() as i64).collect::<Vec<_>>(), "{name}: page {n} MCIDs count up from 0");
        assert_eq!(arr.len(), mcids.len(), "{name}: page {n} parent tree entry has one element per MCID");
        for &m in &mcids {
            let owner = referenced.get(&(n, m)).unwrap_or_else(|| panic!("{name}: MCID {m} of page {n} has no reference in the tree"));
            assert_eq!(arr[m as usize].as_reference().unwrap(), *owner, "{name}: parent tree of page {n}, MCID {m}");
            seen.insert((n, m));
        }
    }
    assert_eq!(seen.len(), referenced.len(), "{name}: every MCR names an MCID of its page's content stream");

    // Annotations: each link annotation is in exactly one OBJR, and its StructParent leads to that element.
    let mut annots = 0;
    for (&n, &pid) in &pages {
        let page = doc.get_object(pid).unwrap().as_dict().unwrap();
        let Ok(list) = page.get(b"Annots").and_then(|a| a.as_array()) else { continue };
        for a in list {
            let aid = a.as_reference().unwrap();
            let ad = doc.get_object(aid).unwrap().as_dict().unwrap();
            let sp = ad.get(b"StructParent").unwrap_or_else(|_| panic!("{name}: annotation {aid:?} has no StructParent")).as_i64().unwrap();
            let link = by_key[&sp].as_reference().unwrap();
            assert_eq!(elems[&link].s, "Link", "{name}: annotation parent is a Link");
            assert_eq!(objrs.iter().filter(|(x, _)| *x == aid).count(), 1, "{name}: annotation {aid:?} is in one OBJR");
            assert!(objrs.contains(&(aid, link)), "{name}: the OBJR of {aid:?} is in its parent-tree element");
            assert!(elems[&link].kids.contains(&Kid::Objr(n, aid)), "{name}: OBJR names the annotation's page");
            annots += 1;
        }
    }
    assert_eq!(annots, objrs.len(), "{name}: every OBJR names an annotation of its page");
    Tree { root: root_id, top, elems }
}


// ---------------------------------------------------------------------------------------------------------
// More helpers
// ---------------------------------------------------------------------------------------------------------

fn content_ops(doc: &lopdf::Document, page: u32) -> Vec<lopdf::content::Operation> {
    let c = doc.get_page_content(doc.get_pages()[&page]).unwrap();
    lopdf::content::Content::decode(&c).unwrap().operations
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

/// Object numbers a font resource reaches, transitively (the Type0 font, its descendant, descriptor, font file and
/// `ToUnicode` map).
fn font_objects(doc: &lopdf::Document) -> BTreeSet<ObjectId> {
    fn refs(o: &Object, out: &mut Vec<ObjectId>) {
        match o {
            Object::Reference(r) => out.push(*r),
            Object::Array(a) => a.iter().for_each(|x| refs(x, out)),
            Object::Dictionary(d) => d.iter().for_each(|(_, x)| refs(x, out)),
            Object::Stream(s) => s.dict.iter().for_each(|(_, x)| refs(x, out)),
            _ => {}
        }
    }
    let mut todo = Vec::new();
    for pid in doc.get_pages().values() {
        let page = doc.get_object(*pid).unwrap().as_dict().unwrap();
        if let Some(fonts) = page.get(b"Resources").ok().and_then(|r| r.as_dict().ok()).and_then(|r| r.get(b"Font").ok()) {
            refs(fonts, &mut todo);
        }
    }
    let mut seen = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if seen.insert(id) {
            refs(doc.get_object(id).unwrap(), &mut todo);
        }
    }
    seen
}

/// The Arlington violations of `bytes` other than those inside the font resources: the vendored models have
/// none for Type0 and CID fonts (decisions 26 and 33 of the decision log), and a PDF/UA file must embed its
/// fonts. Everything else, the structure tree included, is checked.
fn arlington_without_fonts(bytes: &[u8]) -> Vec<String> {
    let doc = load(bytes);
    let fonts = font_objects(&doc);
    common::arlington_errors(bytes)
        .into_iter()
        .filter(|e| {
            let unreached = e.strip_prefix("object ").and_then(|r| r.split(' ').next()).and_then(|n| n.parse::<u32>().ok());
            !(e.contains("/Resources/Font/") || unreached.is_some_and(|n| fonts.iter().any(|f| f.0 == n)))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------
// Unchanged defaults, and roles while PDF/UA is off
// ---------------------------------------------------------------------------------------------------------

/// Text, a table, images, an SVG and a link, with the roles of every kind on the blocks that take them when
/// `roles` is set. PDF/UA is not turned on.
fn untagged_document(roles: bool) -> Document {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.add_text(TEXT, f, 20.0);
    if roles {
        d.heading_last(3).unwrap();
    }
    d.add_table_with_font(table(true, 2), f);
    d.add_image(rgb(), 80.0);
    if roles {
        d.alt_last("alt").unwrap();
    }
    d.add_svg(svg(), 40.0);
    if roles {
        d.artifact_last().unwrap();
    }
    d.add_text(TEXT, f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    if roles {
        d.artifact_last().unwrap();
    }
    d.add_text("plain", Font::Helvetica, 12.0);
    d
}

#[test]
fn a_document_without_pdfua_is_untagged_and_roles_are_ignored() {
    let plain = untagged_document(false);
    let b = plain.render().unwrap();
    for key in ["/StructTreeRoot", "/MarkInfo", "/StructParents", "/StructParent", "/Tabs", "pdfuaid", "/ViewerPreferences", "/Namespace", "/MCR", "/OBJR"] {
        assert!(!has(&b, key), "{key} in a document without set_pdfua");
    }
    let doc = load(&b);
    for n in doc.get_pages().keys() {
        for op in content_ops(&doc, *n) {
            assert!(!matches!(op.operator.as_str(), "BDC" | "BMC" | "EMC"), "marked content on page {n}");
        }
    }
    assert_eq!(plain.pdfua(), None);
    // Roles are accepted with PDF/UA off and change nothing.
    assert_eq!(untagged_document(true).render().unwrap(), b);
    // Turning PDF/UA on afterwards applies them (this document has built-in text, so it is refused).
    let mut on = untagged_document(true);
    on.set_pdfua(Some(PdfuaLevel::Ua2));
    assert!(bad_ua(&on).starts_with("block 5 (text)"));
}

// ---------------------------------------------------------------------------------------------------------
// Refusals: one test per row of the table in the design note, each naming the block
// ---------------------------------------------------------------------------------------------------------

#[test]
fn text_in_a_built_in_face_is_refused_naming_its_position() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0).add_page_break().add_text("plain", Font::Courier, 12.0);
    let m = bad_ua(&d);
    assert!(m.starts_with("block 2 (text)"), "{m}");
    assert!(m.contains("add_font"), "the message says what to do: {m}");
}

#[test]
fn a_table_in_a_built_in_face_is_refused_naming_its_position() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_table(table(true, 1));
    let m = bad_ua(&d);
    assert!(m.starts_with("block 1 (table)"), "{m}");
    assert!(m.contains("add_table_with_font"), "{m}");
}

#[test]
fn a_header_or_footer_band_with_text_in_a_built_in_face_is_refused() {
    for footer in [false, true] {
        let (mut d, f) = ua();
        d.add_text(TEXT, f, 12.0);
        let mut hf = HeaderFooter::default();
        let band = if footer { &mut hf.footer } else { &mut hf.header };
        band.left = Some("Report".into());
        d.set_header_footer(hf).unwrap();
        let m = bad_ua(&d);
        assert!(m.starts_with(if footer { "the footer band" } else { "the header band" }), "{m}");
    }
    // A band without text, or in an added font, is fine.
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    let mut hf = HeaderFooter::default();
    hf.header.font = FontRef::Standard(Font::Courier);
    hf.footer.center = Some("ABC".into());
    hf.footer.font = FontRef::Custom(f);
    d.set_header_footer(hf).unwrap();
    d.render().unwrap();
}

#[test]
fn an_svg_with_text_is_refused_and_one_without_is_not() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_svg(svg(), 50.0);
    d.alt_last("a square").unwrap();
    d.render().unwrap();
    d.add_svg(Svg::parse(br#"<svg viewBox="0 0 100 20"><text x="1" y="10" font-size="9">Hi</text></svg>"#).unwrap(), 50.0);
    d.alt_last("text").unwrap();
    let m = bad_ua(&d);
    assert!(m.starts_with("block 2 (svg)"), "{m}");
}

#[test]
fn a_missing_title_or_language_is_refused() {
    for (title, language, word) in [(false, true, "title"), (true, false, "language"), (false, false, "title")] {
        let mut d = Document::new();
        let f = d.add_font(FONT.to_vec()).unwrap();
        let mut m = Metadata::default();
        m.title = title.then(|| "ABC".to_string());
        m.language = language.then(|| "en".to_string());
        m.author = Some("A".into());
        d.set_metadata(m).unwrap();
        d.set_pdfua(Some(PdfuaLevel::Ua2));
        d.add_text(TEXT, f, 12.0);
        assert!(bad_ua(&d).contains(word), "{word}");
    }
    // No metadata at all.
    let mut d = Document::new();
    d.set_pdfua(Some(PdfuaLevel::Ua2));
    assert!(bad_ua(&d).contains("title"));
}

#[test]
fn an_image_or_svg_with_neither_alt_text_nor_a_decorative_mark_is_refused() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_image(rgb(), 50.0);
    assert!(bad_ua(&d).starts_with("block 1 (image)"));
    d.alt_last("two pixels").unwrap();
    d.render().unwrap();
    d.add_svg(svg(), 50.0);
    let m = bad_ua(&d);
    assert!(m.starts_with("block 2 (svg)") && m.contains("alt_last") && m.contains("artifact_last"), "{m}");
    d.artifact_last().unwrap();
    d.render().unwrap();
}

#[test]
fn a_heading_level_that_skips_is_refused() {
    let heads = |levels: &[u8]| {
        let (mut d, f) = ua();
        for l in levels {
            d.add_text(TEXT, f, 12.0);
            d.heading_last(*l).unwrap();
        }
        d
    };
    for ok in [&[1u8][..], &[1, 2, 2, 3, 1], &[1, 2, 3, 4, 5, 6, 1, 2], &[1, 1, 1], &[1, 2, 3, 1, 2]] {
        heads(ok).render().unwrap_or_else(|e| panic!("{ok:?}: {e}"));
    }
    for (bad, block) in [(&[1u8, 3][..], 1), (&[2], 0), (&[1, 2, 1, 3], 3), (&[1, 2, 4], 2), (&[1, 2, 3, 6], 3)] {
        let m = bad_ua(&heads(bad));
        assert!(m.starts_with(&format!("block {block} (text)")) && m.contains("skipped heading levels"), "{bad:?}: {m}");
    }
}

#[test]
fn a_heading_with_no_text_is_refused() {
    let (mut d, f) = ua();
    d.add_text(" \n ", f, 12.0);
    d.heading_last(1).unwrap();
    assert!(bad_ua(&d).starts_with("block 0 (text)"));
}

#[test]
fn a_link_on_a_block_with_no_text_or_alt_text_is_refused() {
    // A decorative image has no name for the annotation's /Contents.
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_image(rgb(), 50.0);
    d.artifact_last().unwrap();
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    let m = bad_ua(&d);
    assert!(m.starts_with("block 1 (image)") && m.contains("link"), "{m}");
    // Text with no characters, and decorative text.
    let (mut d, f) = ua();
    d.add_text("  \n ", f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    assert!(bad_ua(&d).starts_with("block 0 (text)"));
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.artifact_last().unwrap();
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    assert!(bad_ua(&d).starts_with("block 0 (text)"));
    // An image link with alt text, and a text link, are fine.
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.add_image(rgb(), 50.0);
    d.alt_last("two pixels").unwrap();
    d.link_last(Link::Uri("https://example.com/x".into())).unwrap();
    d.render().unwrap();
}

#[test]
fn a_character_the_font_lacks_is_refused_naming_the_block() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 14.0);
    d.add_text("A\u{2603} BC", f, 14.0);
    let m = bad_ua(&d);
    assert!(m.starts_with("block 1 (text)") && m.contains("U+2603") && m.contains("PDF/UA"), "{m}");
    let (mut d, f) = ua();
    d.add_table_with_font(Table { column_widths: vec![100.0], header: Some(vec!["AB".into()]), rows: vec![vec!["A\u{2603}".into()]], font_size: 10.0 }, f);
    let m = bad_ua(&d);
    assert!(m.starts_with("block 0 (table)") && m.contains("U+2603"), "{m}");
    // PDF/A is checked first, so with both on the error is the PDF/A one.
    let (mut d, f) = ua();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_text("A\u{2603}", f, 14.0);
    assert!(matches!(d.render(), Err(Error::BadPdfa(_))));
}

#[test]
fn a_refused_document_costs_no_layout() {
    // A text too large for a page would fail in layout with BadDimension; the PDF/UA refusal comes first.
    let (mut d, f) = ua();
    d.add_text("x", f, 100_000.0);
    d.add_text("x", Font::Helvetica, 12.0);
    assert!(bad_ua(&d).starts_with("block 1 (text)"));
}

#[test]
fn nothing_is_refused_without_pdfua_mode() {
    let mut d = Document::new();
    d.add_text("plain", Font::Courier, 12.0);
    d.add_table(table(true, 1));
    d.add_image(rgb(), 50.0);
    d.add_text("x", Font::Helvetica, 12.0);
    d.heading_last(4).unwrap();
    d.render().unwrap();
}

// ---------------------------------------------------------------------------------------------------------
// The role setters
// ---------------------------------------------------------------------------------------------------------

#[test]
fn the_setters_fail_without_a_block_and_leave_the_document_unchanged() {
    let mut d = Document::new();
    assert!(bad_role(d.heading_last(1)).contains("no block"));
    assert!(bad_role(d.alt_last("x")).contains("no block"));
    assert!(bad_role(d.artifact_last()).contains("no block"));
    assert_eq!(d.render().unwrap(), Document::new().render().unwrap());
}

#[test]
fn the_setters_refuse_a_block_of_the_wrong_kind() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    assert!(bad_role(d.alt_last("alt")).contains("image or svg"), "alt on text");
    d.add_image(rgb(), 30.0);
    assert!(bad_role(d.heading_last(1)).contains("text block"), "heading on an image");
    d.add_svg(svg(), 30.0);
    assert!(bad_role(d.heading_last(1)).contains("text block"), "heading on an svg");
    // Tables, page breaks, anchors and bookmarks take no role at all.
    for add in [
        (|d: &mut Document, f| {
            d.add_table_with_font(table(false, 1), f);
        }) as fn(&mut Document, FontId),
        |d, _| {
            d.add_page_break();
        },
        |d, _| {
            d.add_anchor("a");
        },
        |d, _| {
            d.add_bookmark("b", 1);
        },
    ] {
        add(&mut d, f);
        let before = d.render();
        assert!(bad_role(d.heading_last(1)).contains("text block"));
        assert!(bad_role(d.alt_last("alt")).contains("image or svg"));
        assert!(bad_role(d.artifact_last()).contains("image, svg or text"));
        assert_eq!(d.render().map_err(|e| e.to_string()), before.map_err(|e| e.to_string()), "a failed setter changed the document");
    }
}

#[test]
fn a_block_takes_one_role_and_a_failed_call_changes_nothing() {
    // Text: heading or artifact, once.
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.heading_last(2).unwrap();
    let before = d.clone();
    assert!(bad_role(d.heading_last(2)).contains("already has a role"), "the same role twice");
    assert!(bad_role(d.heading_last(3)).contains("heading 2"), "a different level");
    assert!(bad_role(d.artifact_last()).contains("already has a role"), "a different role");
    assert_eq!(format!("{:?}", d.render()), format!("{:?}", before.render()));
    // Image: alt text or artifact, once.
    let (mut d, _) = ua();
    d.add_image(rgb(), 30.0);
    d.alt_last("one").unwrap();
    assert!(bad_role(d.alt_last("one")).contains("already has a role"));
    assert!(bad_role(d.alt_last("two")).contains("alternative text"));
    assert!(bad_role(d.artifact_last()).contains("already has a role"));
    d.add_image(rgb(), 30.0);
    d.artifact_last().unwrap();
    assert!(bad_role(d.artifact_last()).contains("decorative"));
    assert!(bad_role(d.alt_last("late")).contains("decorative"));
    // The alt text of the first image is the one set first.
    let tree = check_structure("alt", &d.render().unwrap());
    let figs = tree.of("Figure");
    assert_eq!(figs.len(), 1);
    assert_eq!(tree.elems[&figs[0]].alt.as_deref(), Some(&b"one"[..]));
}

#[test]
fn invalid_role_values_are_refused() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    for level in [0u8, 7, 8, 255] {
        assert!(bad_role(d.heading_last(level)).contains("1 to 6"), "level {level}");
    }
    d.add_image(rgb(), 30.0);
    assert!(bad_role(d.alt_last("")).contains("0 bytes"));
    assert!(bad_role(d.alt_last(&"a".repeat(1025))).contains("1025 bytes"));
    assert!(bad_role(d.alt_last("   \n\t")).contains("blank"));
    for c in ['\u{0}', '\u{7}', '\u{1b}', '\u{7f}', '\u{85}', '\u{9f}'] {
        assert!(bad_role(d.alt_last(&format!("a{c}b"))).contains(&format!("U+{:04X}", c as u32)), "U+{:04X}", c as u32);
    }
    // Nothing was set: the image still has no alt text.
    assert!(bad_ua(&d).starts_with("block 1 (image)"));
    // The edges are accepted: 1 byte, 1024 bytes, TAB, LF, CR and non-ASCII text.
    d.alt_last(&"a".repeat(1024)).unwrap();
    for text in ["a", "line one\nline\ttwo\r\nthree", "\u{e9}t\u{e9} \u{4e2d}\u{6587}"] {
        let mut d = d.clone();
        d.add_image(rgb(), 30.0);
        d.alt_last(text).unwrap();
        d.render().unwrap();
    }
    // 1024 bytes of two-byte characters is accepted; 1025 bytes is not, even though it is 513 characters.
    let mut e = d.clone();
    e.add_image(rgb(), 30.0);
    assert!(bad_role(e.alt_last(&format!("{}a", "\u{e9}".repeat(512)))).contains("1025 bytes"));
    e.alt_last(&"\u{e9}".repeat(512)).unwrap();
}

// ---------------------------------------------------------------------------------------------------------
// The structure tree read from the file
// ---------------------------------------------------------------------------------------------------------

#[test]
fn heading_levels_become_h1_to_h6_in_block_order() {
    let (mut d, f) = ua();
    for l in [1u8, 2, 2, 3, 1, 2, 3, 4, 5, 6] {
        d.add_text(TEXT, f, 12.0);
        d.heading_last(l).unwrap();
        d.add_text(TEXT, f, 11.0);
    }
    let b = validated("headings", &d);
    let t = check_structure("headings", &b);
    let want: Vec<String> = [1u8, 2, 2, 3, 1, 2, 3, 4, 5, 6].iter().flat_map(|l| [format!("H{l}(#)"), "P(#)".to_string()]).collect();
    assert_eq!(t.outline(), format!("Document({})", want.join(",")));
    // The tags of the marked content follow the types.
    let doc = load(&b);
    let tags: Vec<String> = content_ops(&doc, 1).iter().filter(|o| o.operator == "BDC").map(|o| name_of(&o.operands[0])).collect();
    assert_eq!(tags.len(), 20);
    assert_eq!(&tags[..4], ["H1", "P", "H2", "P"]);
}

#[test]
fn a_paragraph_is_one_reference_per_line_and_a_block_across_pages_has_references_on_both() {
    let (mut d, f) = ua();
    d.add_text(&TEXT.repeat(500), f, 12.0);
    d.add_text(TEXT, f, 12.0);
    let b = validated("paragraph", &d);
    let doc = load(&b);
    assert!(doc.get_pages().len() >= 2);
    let t = check_structure("paragraph", &b);
    let outline = t.outline();
    assert!(outline.starts_with("Document(P(#,#,#") && outline.ends_with("),P(#))"), "{outline}");
    let p = t.of("P")[0];
    let pages: BTreeSet<u32> = t.elems[&p].kids.iter().map(|k| if let Kid::Mcr(n, _) = k { *n } else { 0 }).collect();
    assert_eq!(pages, (1..=doc.get_pages().len() as u32).collect::<BTreeSet<_>>(), "references on every page the block touches");
    // One marked-content sequence per drawn line.
    let bdc: usize = doc.get_pages().keys().map(|n| content_ops(&doc, *n).iter().filter(|o| o.operator == "BDC").count()).sum();
    assert_eq!(bdc, t.elems.values().flat_map(|e| &e.kids).filter(|k| matches!(k, Kid::Mcr(..))).count());
}

#[test]
fn empty_text_and_empty_lines_leave_no_empty_elements() {
    let (mut d, f) = ua();
    d.add_text("", f, 12.0);
    d.add_text("ABC\n\nDEA", f, 12.0);
    d.add_text("", f, 12.0);
    let b = validated("empty_text", &d);
    // The blank line is not marked content; the empty blocks are not in the tree.
    assert_eq!(check_structure("empty_text", &b).outline(), "Document(P(#,#))");
}

#[test]
fn a_table_is_table_tr_th_td_with_column_scope_on_the_header_cells() {
    let (mut d, f) = ua();
    d.add_table_with_font(table(true, 2), f);
    let b = validated("table", &d);
    let t = check_structure("table", &b);
    assert_eq!(t.outline(), "Document(Table(TR(TH(#),TH(#)),TR(TD(#),TD(#)),TR(TD(#),TD(#))))");
    for th in t.of("TH") {
        assert_eq!(t.elems[&th].scope.as_deref(), Some("Column"));
    }
    for td in t.of("TD") {
        assert_eq!(t.elems[&td].scope, None);
    }
    // The shading and the borders are artifacts, ahead of each cell's text.
    let doc = load(&b);
    let ops = content_ops(&doc, 1);
    assert_eq!(ops.iter().filter(|o| o.operator == "BMC").count(), 6, "shading and border in an artifact per cell");
    let first_tagged = ops.iter().position(|o| o.operator == "BDC").unwrap();
    assert!(ops[..first_tagged].iter().any(|o| o.operator == "re") && ops[..first_tagged].iter().any(|o| o.operator == "f"), "shading before text");
}

#[test]
fn a_table_without_a_header_has_no_th_and_a_table_without_rows_is_dropped() {
    let (mut d, f) = ua();
    d.add_table_with_font(table(false, 2), f);
    d.add_table_with_font(Table { column_widths: vec![100.0], header: None, rows: vec![], font_size: 10.0 }, f);
    d.add_table_with_font(Table { column_widths: vec![100.0, 80.0], header: None, rows: vec![vec!["".into(), "AB".into()], vec![]], font_size: 10.0 }, f);
    let b = validated("table_plain", &d);
    // An empty cell is a TD with no content; a row of fewer cells is padded with empty cells.
    assert_eq!(check_structure("table_plain", &b).outline(), "Document(Table(TR(TD(#),TD(#)),TR(TD(#),TD(#))),Table(TR(TD,TD(#)),TR(TD,TD)))");
}

#[test]
fn a_table_over_several_pages_repeats_its_header_as_an_artifact() {
    let (mut d, f) = ua();
    d.add_table_with_font(table(true, 70), f);
    let b = validated("table_pages", &d);
    let doc = load(&b);
    let pages = doc.get_pages().len();
    assert!(pages >= 3, "{pages} pages");
    let t = check_structure("table_pages", &b);
    assert_eq!(t.of("TR").len(), 71, "one row for the header and one per body row");
    assert_eq!(t.of("TH").len(), 2, "the header cells of the first row only");
    assert_eq!(t.of("Table").len(), 1);
    // On each later page the first marked content is the repeated header: an artifact for every cell and line.
    for n in 2..=pages as u32 {
        let ops = content_ops(&doc, n);
        let first = ops.iter().position(|o| matches!(o.operator.as_str(), "BMC" | "BDC")).unwrap();
        assert_eq!(ops[first].operator, "BMC", "page {n}");
        let header_end = ops.iter().position(|o| o.operator == "BDC").unwrap();
        let artifact_text = ops[..header_end].iter().filter(|o| o.operator == "Tj").count();
        assert_eq!(artifact_text, 2, "page {n}: the two header cells are drawn as artifacts before the first tagged row");
    }
    // The references of the table span all pages.
    let pages_seen: BTreeSet<u32> = t.elems.values().flat_map(|e| &e.kids).filter_map(|k| if let Kid::Mcr(n, _) = k { Some(*n) } else { None }).collect();
    assert_eq!(pages_seen.len(), pages);
}

#[test]
fn a_wrapped_cell_has_one_reference_per_line() {
    let (mut d, f) = ua();
    let t = Table { column_widths: vec![40.0, 200.0], header: Some(vec!["ABCDEABCDEABCDE".into(), "A".into()]), rows: vec![vec!["BC DE AB CD EA BC".into(), "A".into()]], font_size: 10.0 };
    d.add_table_with_font(t, f);
    let b = validated("table_wrap", &d);
    let outline = check_structure("table_wrap", &b).outline();
    let lines_in = |s: &str| s.matches('#').count();
    assert!(lines_in(&outline) > 4, "{outline}");
    assert!(outline.contains("TH(#,#"), "a wrapped header cell has several references: {outline}");
}

#[test]
fn an_image_is_a_figure_with_alt_text_and_a_decorative_one_is_an_artifact() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_image(rgb(), 60.0);
    d.alt_last("Two pixels: red, then green. \u{e9}\u{4e2d}").unwrap();
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    d.artifact_last().unwrap();
    d.add_image(Image::jpeg(tiny_jpeg(3)).unwrap(), 60.0);
    d.alt_last("A JPEG").unwrap();
    let b = validated("images", &d);
    let t = check_structure("images", &b);
    assert_eq!(t.outline(), "Document(P(#),Figure(#),Figure(#))");
    let figs = t.of("Figure");
    // The alt text is a PDF text string: UTF-16BE with a byte order mark for the non-ASCII one.
    let alt = &t.elems[&figs[0]].alt.clone().unwrap();
    assert_eq!(&alt[..2], &[0xFE, 0xFF]);
    let units: Vec<u16> = alt[2..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    assert_eq!(String::from_utf16(&units).unwrap(), "Two pixels: red, then green. \u{e9}\u{4e2d}");
    assert_eq!(t.elems[&figs[1]].alt.as_deref(), Some(&b"A JPEG"[..]));
    // The decorative image is drawn inside an artifact, the others inside Figure sequences.
    let doc = load(&b);
    let ops = content_ops(&doc, 1);
    let mut stack = Vec::new();
    let mut tags = Vec::new();
    for o in &ops {
        match o.operator.as_str() {
            "BMC" | "BDC" => stack.push(name_of(&o.operands[0])),
            "EMC" => {
                stack.pop();
            }
            "Do" => tags.push(stack.last().cloned().unwrap()),
            _ => {}
        }
    }
    assert_eq!(tags, ["Figure", "Artifact", "Figure"]);
}

#[test]
fn an_svg_is_a_figure_or_an_artifact_and_its_clip_stays_inside_the_sequence() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_svg(
        Svg::parse(br##"<svg viewBox="0 0 20 10"><rect width="9" height="9" fill="#336699" fill-opacity="0.5" stroke="black"/><circle cx="15" cy="5" r="4" fill="none" stroke="red"/><path d="M0 0 L20 10" stroke="blue"/></svg>"##).unwrap(),
        120.0,
    );
    d.alt_last("A square, a circle and a diagonal").unwrap();
    d.add_svg(svg(), 50.0);
    d.artifact_last().unwrap();
    let b = validated("svg", &d);
    assert_eq!(check_structure("svg", &b).outline(), "Document(P(#),Figure(#))");
    let doc = load(&b);
    let ops = content_ops(&doc, 1);
    // One sequence per SVG: the whole `q ... Q`, clip included, is inside it.
    let opens: Vec<usize> = ops.iter().enumerate().filter(|(_, o)| matches!(o.operator.as_str(), "BMC" | "BDC")).map(|(i, _)| i).collect();
    let svg_open = opens[1];
    assert_eq!(ops[svg_open + 1].operator, "q");
    assert!(ops[svg_open..].iter().take_while(|o| o.operator != "EMC").any(|o| o.operator == "W"), "the clip is inside the Figure sequence");
}

#[test]
fn decorative_text_is_an_artifact_and_not_in_the_tree() {
    let (mut d, f) = ua();
    d.add_text("ABC", f, 12.0);
    d.artifact_last().unwrap();
    d.add_text(TEXT, f, 12.0);
    let b = validated("artifact_text", &d);
    assert_eq!(check_structure("artifact_text", &b).outline(), "Document(P(#))");
    let ops = content_ops(&load(&b), 1);
    assert_eq!(ops.iter().filter(|o| o.operator == "BMC").count(), 1);
}

#[test]
fn links_are_link_elements_with_the_content_and_an_object_reference() {
    let (mut d, f) = ua();
    d.add_anchor("target");
    d.add_text(TEXT, f, 12.0);
    d.add_text(TEXT, f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.add_image(rgb(), 60.0);
    d.alt_last("two pixels").unwrap();
    d.link_last(Link::Anchor("target".into())).unwrap();
    d.add_svg(svg(), 40.0);
    d.alt_last("a square").unwrap();
    d.link_last(Link::Uri("mailto:a@example.com".into())).unwrap();
    d.add_text(TEXT, f, 12.0);
    d.heading_last(1).unwrap();
    d.link_last(Link::Uri("https://example.com/h".into())).unwrap();
    let b = validated("links", &d);
    let t = check_structure("links", &b);
    assert_eq!(t.outline(), "Document(P(#),P(Link(#,@)),Figure(Link(#,@)),Figure(Link(#,@)),H1(Link(#,@)))");
    let doc = load(&b);
    let annots = doc.get_page_content(doc.get_pages()[&1]).map(|_| ()).ok();
    assert!(annots.is_some());
    let page = doc.get_object(doc.get_pages()[&1]).unwrap().as_dict().unwrap();
    let list = page.get(b"Annots").unwrap().as_array().unwrap();
    assert_eq!(list.len(), 4);
    let contents: Vec<Vec<u8>> = list
        .iter()
        .map(|a| {
            let a = doc.get_object(a.as_reference().unwrap()).unwrap().as_dict().unwrap();
            assert_eq!(a.get(b"F").unwrap().as_i64().unwrap(), 4, "Print flag");
            a.get(b"Contents").unwrap().as_str().unwrap().to_vec()
        })
        .collect();
    assert_eq!(contents, [&b"ABC DEA BCD ECA"[..], b"two pixels", b"a square", b"ABC DEA BCD ECA"]);
}

#[test]
fn a_link_across_pages_has_one_annotation_and_object_reference_per_page() {
    let (mut d, f) = ua();
    d.add_text(&TEXT.repeat(500), f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    let b = validated("link_pages", &d);
    let doc = load(&b);
    let pages = doc.get_pages().len();
    assert!(pages >= 2);
    let t = check_structure("link_pages", &b);
    let link = t.of("Link");
    assert_eq!(link.len(), 1, "one Link element for the block");
    let objrs = t.elems[&link[0]].kids.iter().filter(|k| matches!(k, Kid::Objr(..))).count();
    assert_eq!(objrs, pages);
    // The Link's children are the references to content, then the annotations.
    let kinds: Vec<bool> = t.elems[&link[0]].kids.iter().map(|k| matches!(k, Kid::Mcr(..))).collect();
    assert!(kinds.iter().take_while(|m| **m).count() >= pages && kinds.iter().rev().take(pages).all(|m| !*m));
}

#[test]
fn the_link_contents_are_the_first_256_bytes_of_the_text_cut_on_a_character_boundary() {
    let (mut d, f) = ua();
    // One byte, then two-byte characters: 256 bytes would end in the middle of a character, so the cut is at 255.
    let text = format!("A{}", "\u{c4}".repeat(200));
    d.add_text(&text, f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    // Whitespace runs collapse.
    d.add_text("AB \n\t  CD", f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    let b = validated("link_contents", &d);
    let doc = load(&b);
    let page = doc.get_object(doc.get_pages()[&1]).unwrap().as_dict().unwrap();
    let list = page.get(b"Annots").unwrap().as_array().unwrap();
    let decode = |a: &Object| {
        let a = doc.get_object(a.as_reference().unwrap()).unwrap().as_dict().unwrap();
        let s = a.get(b"Contents").unwrap().as_str().unwrap().to_vec();
        if s.starts_with(&[0xFE, 0xFF]) {
            String::from_utf16(&s[2..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap()
        } else {
            String::from_utf8(s).unwrap()
        }
    };
    let first = decode(&list[0]);
    assert_eq!(first.len(), 255, "{} bytes", first.len());
    assert_eq!(first, format!("A{}", "\u{c4}".repeat(127)));
    assert_eq!(decode(&list[1]), "AB CD");
}

#[test]
fn headers_and_footers_are_pagination_artifacts() {
    let (mut d, f) = ua();
    d.add_text(&TEXT.repeat(400), f, 12.0);
    let mut hf = HeaderFooter::default();
    hf.header.left = Some("ABC".into());
    hf.header.right = Some("DEA".into());
    hf.header.font = FontRef::Custom(f);
    hf.footer.center = Some("BCD".into());
    hf.footer.font = FontRef::Custom(f);
    d.set_header_footer(hf).unwrap();
    let b = validated("bands", &d);
    let doc = load(&b);
    let pages = doc.get_pages().len();
    assert!(pages >= 2);
    for n in 1..=pages as u32 {
        let ops = content_ops(&doc, n);
        let subtypes: Vec<String> = ops
            .iter()
            .filter(|o| o.operator == "BDC" && name_of(&o.operands[0]) == "Artifact")
            .map(|o| {
                let Object::Dictionary(d) = &o.operands[1] else { panic!("property list") };
                assert_eq!(name_of(d.get(b"Type").unwrap()), "Pagination");
                name_of(d.get(b"Subtype").unwrap())
            })
            .collect();
        assert_eq!(subtypes, ["Header", "Header", "Footer"], "page {n}");
    }
    // They are not in the tree: only the paragraph is.
    let t = check_structure("bands", &b);
    assert_eq!(t.of("P").len(), 1);
    assert_eq!(t.elems.values().filter(|e| e.s != "P" && e.s != "Document").count(), 0);
}

#[test]
fn a_page_with_only_artifacts_has_an_empty_parent_tree_entry() {
    let (mut d, f) = ua();
    d.add_text("ABC", f, 12.0);
    d.add_page_break();
    d.add_page_break();
    d.add_text("DEA", f, 12.0);
    let b = validated("empty_page", &d);
    let doc = load(&b);
    assert_eq!(doc.get_pages().len(), 3);
    let t = check_structure("empty_page", &b);
    assert_eq!(t.outline(), "Document(P(#),P(#))");
}

// ---------------------------------------------------------------------------------------------------------
// The corpus: every block type, PDF/A together, bookmarks and anchors
// ---------------------------------------------------------------------------------------------------------

/// Text, headings, a table over several pages, images, SVGs, links, anchors and bookmarks, headers and footers.
fn everything(f: FontId, d: &mut Document) {
    d.add_bookmark("Top", 1);
    d.add_text("ABC", f, 22.0);
    d.heading_last(1).unwrap();
    d.add_anchor("here");
    d.add_text(&TEXT.repeat(20), f, 11.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.add_bookmark("Second", 2);
    d.add_text(TEXT, f, 11.0);
    d.link_last(Link::Anchor("here".into())).unwrap();
    d.add_text("DEA", f, 16.0);
    d.heading_last(2).unwrap();
    d.add_text("ABC", f, 9.0);
    d.artifact_last().unwrap();
    d.add_anchor("table");
    d.add_table_with_font(table(true, 60), f);
    d.add_image(rgb(), 120.0);
    d.alt_last("A red and a green pixel").unwrap();
    d.link_last(Link::Anchor("table".into())).unwrap();
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    d.artifact_last().unwrap();
    d.add_image(Image::jpeg(tiny_jpeg(1)).unwrap(), 60.0);
    d.alt_last("A gray JPEG").unwrap();
    d.add_svg(svg(), 80.0);
    d.alt_last("A translucent red square").unwrap();
    d.link_last(Link::Uri("mailto:a@example.com".into())).unwrap();
    d.add_svg(svg(), 60.0);
    d.artifact_last().unwrap();
    d.add_page_break();
    d.add_bookmark("Third", 2);
    d.add_text("ABC", f, 14.0);
    d.heading_last(2).unwrap();
    d.add_text("DEA", f, 12.0);
    d.add_table_with_font(Table { column_widths: vec![50.0, 50.0], header: None, rows: vec![vec!["".into(), "AB".into()], vec![]], font_size: 10.0 }, f);
    let mut hf = HeaderFooter::default();
    hf.header.left = Some("ABC".into());
    hf.header.font = FontRef::Custom(f);
    hf.footer.center = Some("DEA".into());
    hf.footer.font = FontRef::Custom(f);
    d.set_header_footer(hf).unwrap();
    d.add_bookmark("At the end", 1);
}

/// What a PDF/UA destination holder (an outline item or a link annotation) must carry: no `/Dest`, a GoTo action
/// whose `/D` is a page destination naming a page of the document and whose `/SD` is the structure destination
/// at the same position (ISO 14289-2 8.8). Returns the page number and the role of the structure element.
fn goto(doc: &lopdf::Document, holder: &Dictionary, t: &Tree) -> (u32, String) {
    assert!(holder.get(b"Dest").is_err(), "a PDF/UA destination is an action, not /Dest");
    let act = holder.get(b"A").unwrap().as_dict().unwrap();
    assert_eq!(name_of(act.get(b"S").unwrap()), "GoTo");
    let d = act.get(b"D").unwrap().as_array().unwrap();
    let page_id = d[0].as_reference().expect("the page destination names a page");
    let page = doc.get_pages().into_iter().find(|(_, p)| *p == page_id).expect("D names a page of the document").0;
    let sd = act.get(b"SD").unwrap().as_array().unwrap();
    let elem = sd[0].as_reference().expect("the structure destination names an element");
    assert!(t.elems.contains_key(&elem), "{elem:?} is an element of the tree");
    for a in [d, sd] {
        assert_eq!((name_of(&a[1]), a.len()), ("XYZ".to_string(), 5));
        assert!(matches!(a[4], Object::Null));
    }
    assert_eq!(d[2].as_float().unwrap(), sd[2].as_float().unwrap());
    assert_eq!(d[3].as_float().unwrap(), sd[3].as_float().unwrap(), "same position");
    (page, t.elems[&elem].s.clone())
}

#[test]
fn corpus_every_block_type_together() {
    let (mut d, f) = ua();
    everything(f, &mut d);
    let b = validated("everything", &d);
    let t = check_structure("everything", &b);
    assert_eq!(t.of("Link").len(), 4);
    assert_eq!(t.of("Figure").len(), 3);
    assert_eq!(t.of("H1").len() + t.of("H2").len(), 3);
    assert_eq!(t.of("Table").len(), 2);
    let doc = load(&b);
    assert!(doc.get_pages().len() >= 3);
    // Independent of the content checker: no painting or text operator is outside a marked-content sequence.
    for n in doc.get_pages().keys() {
        let mut depth = 0;
        for o in content_ops(&doc, *n) {
            match o.operator.as_str() {
                "BMC" | "BDC" => depth += 1,
                "EMC" => depth -= 1,
                "Tj" | "TJ" | "Do" | "sh" | "S" | "s" | "f" | "F" | "f*" | "B" | "B*" | "b" | "b*" => assert!(depth == 1, "{} outside marked content on page {n}", o.operator),
                _ => {}
            }
        }
    }
}

#[test]
fn bookmarks_and_anchors_are_structure_destinations() {
    let (mut d, f) = ua();
    everything(f, &mut d);
    let b = d.render().unwrap();
    let doc = load(&b);
    let t = check_structure("dest", &b);
    let outlines = catalog(&doc).get(b"Outlines").unwrap().as_reference().unwrap();
    let mut item = doc.get_object(outlines).unwrap().as_dict().unwrap().get(b"First").unwrap().as_reference().unwrap();
    let mut seen = 0;
    loop {
        let it = doc.get_object(item).unwrap().as_dict().unwrap();
        let (page, _) = goto(&doc, it, &t);
        assert!((1..=doc.get_pages().len() as u32).contains(&page));
        seen += 1;
        // Walk the tree of bookmarks in document order: children first, then the next sibling.
        if let Ok(f) = it.get(b"First") {
            item = f.as_reference().unwrap();
        } else if let Ok(n) = it.get(b"Next") {
            item = n.as_reference().unwrap();
        } else {
            let mut up = it.get(b"Parent").unwrap().as_reference().unwrap();
            loop {
                if up == outlines {
                    break;
                }
                let p = doc.get_object(up).unwrap().as_dict().unwrap();
                if let Ok(n) = p.get(b"Next") {
                    item = n.as_reference().unwrap();
                    break;
                }
                up = p.get(b"Parent").unwrap().as_reference().unwrap();
            }
            if up == outlines {
                break;
            }
        }
    }
    assert_eq!(seen, 4);
    // The anchor links resolve to the heading and the table.
    let page = doc.get_object(doc.get_pages()[&1]).unwrap().as_dict().unwrap();
    let mut anchor_targets = Vec::new();
    for a in page.get(b"Annots").unwrap().as_array().unwrap() {
        let a = doc.get_object(a.as_reference().unwrap()).unwrap().as_dict().unwrap();
        if a.get(b"A").and_then(|x| x.as_dict()).is_ok_and(|x| x.get(b"S").is_ok_and(|s| name_of(s) == "GoTo")) {
            anchor_targets.push(goto(&doc, a, &t).1);
        }
    }
    assert_eq!(anchor_targets, ["P"], "the anchor before the first paragraph after the heading");
}

#[test]
fn a_bookmark_at_empty_text_or_at_the_end_points_at_the_document() {
    let (mut d, f) = ua();
    d.add_bookmark("Empty", 1);
    d.add_text("", f, 12.0);
    d.add_bookmark("Decorative", 1);
    d.add_text("ABC", f, 12.0);
    d.artifact_last().unwrap();
    d.add_text("DEA", f, 12.0);
    d.add_bookmark("End", 1);
    let b = d.render().unwrap();
    let doc = load(&b);
    let t = check_structure("dest_doc", &b);
    let outlines = catalog(&doc).get(b"Outlines").unwrap().as_reference().unwrap();
    let mut item = doc.get_object(outlines).unwrap().as_dict().unwrap().get(b"First").unwrap().as_reference().unwrap();
    let mut targets = Vec::new();
    loop {
        let it = doc.get_object(item).unwrap().as_dict().unwrap();
        targets.push(goto(&doc, it, &t).1);
        match it.get(b"Next") {
            Ok(n) => item = n.as_reference().unwrap(),
            Err(_) => break,
        }
    }
    assert_eq!(targets, ["Document", "Document", "Document"]);
    validated("dest_doc", &d);
}

#[test]
fn corpus_pdfa_and_pdfua_together_in_one_xmp_packet() {
    let (mut d, f) = ua();
    d.set_pdfa(Some(PdfaLevel::A4));
    everything(f, &mut d);
    let b = validated("both", &d);
    let doc = load(&b);
    let cat = catalog(&doc);
    let meta = doc.get_object(cat.get(b"Metadata").unwrap().as_reference().unwrap()).unwrap().as_stream().unwrap();
    let xmp = String::from_utf8(meta.content.clone()).unwrap();
    assert_eq!(xmp.matches("<rdf:Description").count(), 1, "one description: {xmp}");
    for want in ["<pdfaid:part>4</pdfaid:part>", "<pdfaid:rev>2020</pdfaid:rev>", "<pdfuaid:part>2</pdfuaid:part>", "<pdfuaid:rev>2024</pdfuaid:rev>", "xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"", "dc:title"] {
        assert!(xmp.contains(want), "{want} in {xmp}");
    }
    assert!(doc.trailer.get(b"Info").is_err());
    assert!(cat.get(b"OutputIntents").is_ok() && cat.get(b"StructTreeRoot").is_ok());
}

#[test]
fn corpus_pdfua_alone_has_the_pdfua_identification_and_no_pdfa() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    let b = validated("xmp", &d);
    let doc = load(&b);
    let cat = catalog(&doc);
    let meta = doc.get_object(cat.get(b"Metadata").unwrap().as_reference().unwrap()).unwrap().as_stream().unwrap();
    let xmp = String::from_utf8(meta.content.clone()).unwrap();
    assert!(xmp.contains("<pdfuaid:part>2</pdfuaid:part>") && xmp.contains("<pdfuaid:rev>2024</pdfuaid:rev>"), "{xmp}");
    assert!(!xmp.contains("pdfaid"), "{xmp}");
    assert!(xmp.contains("<dc:title>") && xmp.contains("ABC report") && xmp.contains("<dc:language>"), "{xmp}");
    // The catalog.
    let mi = cat.get(b"MarkInfo").unwrap().as_dict().unwrap();
    assert_eq!(mi.get(b"Marked").unwrap(), &Object::Boolean(true));
    let vp = cat.get(b"ViewerPreferences").unwrap().as_dict().unwrap();
    assert_eq!(vp.get(b"DisplayDocTitle").unwrap(), &Object::Boolean(true));
    assert_eq!(cat.get(b"Lang").unwrap().as_str().unwrap(), b"en-GB");
    assert!(cat.get(b"OutputIntents").is_err());
}

#[test]
fn corpus_metadata_with_every_field_and_dates() {
    let (mut d, f) = ua();
    let mut m = Metadata::default();
    m.title = Some("Quarterly \u{e9}report & <results>".into());
    m.author = Some("A. Author".into());
    m.subject = Some("Totals".into());
    m.keywords = Some("pdf, ua".into());
    m.creator = Some("tests".into());
    m.producer = Some("pdfgen".into());
    m.language = Some("de".into());
    m.created = Some(pdfgen_core::Timestamp::parse("2026-11-29T14:45:26+08:00").unwrap());
    m.modified = Some(pdfgen_core::Timestamp::parse("2026-11-30T09:00:00Z").unwrap());
    d.set_metadata(m).unwrap();
    d.add_text(TEXT, f, 12.0);
    let b = validated("metadata", &d);
    assert!(load(&b).trailer.get(b"Info").is_ok(), "without PDF/A the dates stay in /Info");
}

#[test]
fn corpus_images_only_needs_no_font_and_passes_the_whole_arlington_check() {
    // No font: nothing hides behind the font filter, so the structure tree, parent tree, namespace, attributes,
    // annotations, the catalog, pages and XMP are all checked against the vendored models.
    let mut d = Document::new();
    let mut m = Metadata::default();
    m.title = Some("Pictures".into());
    m.language = Some("en".into());
    d.set_metadata(m).unwrap();
    d.set_pdfua(Some(PdfuaLevel::Ua2));
    d.add_image(rgb(), 100.0);
    d.alt_last("Two pixels").unwrap();
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.add_svg(svg(), 50.0);
    d.alt_last("A square").unwrap();
    d.add_image(rgb(), 100.0);
    d.artifact_last().unwrap();
    d.add_page_break();
    d.add_image(rgb(), 100.0);
    d.alt_last("Two pixels again").unwrap();
    let b = d.render().unwrap();
    common::assert_conformant("images_only", &b);
    check_structure("images_only", &b);
    qpdf("images_only", &b);
    let failures = verapdf::validate(&b, "ua2", "pdfua_images_only");
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(check_structure("images_only", &b).outline(), "Document(Figure(Link(#,@)),Figure(#),Figure(#))");
}

#[test]
fn an_empty_document_validates() {
    let (d, _) = ua();
    let b = validated("empty", &d);
    assert_eq!(check_structure("empty", &b).outline(), "Document");
}

#[test]
fn the_same_document_without_pdfua_fails_validation() {
    if !verapdf::available() {
        return;
    }
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.set_pdfua(None);
    let failures = verapdf::validate(&d.render().unwrap(), "ua2", "pdfua_off");
    assert!(!failures.is_empty(), "veraPDF accepted an untagged file as PDF/UA-2");
}

// ---------------------------------------------------------------------------------------------------------
// Numbering, determinism, clone, limits
// ---------------------------------------------------------------------------------------------------------

#[test]
fn the_tree_objects_are_numbered_after_every_other_object() {
    for pdfa in [false, true] {
        let (mut d, f) = ua();
        if pdfa {
            d.set_pdfa(Some(PdfaLevel::A4));
        }
        everything(f, &mut d);
        let b = d.render().unwrap();
        let doc = load(&b);
        let tree = check_structure("numbering", &b);
        let ns = doc.objects.iter().find(|(_, o)| o.as_dict().is_ok_and(|d| d.get(b"Type").is_ok_and(|t| t.as_name().is_ok_and(|n| n == b"Namespace")))).unwrap().0;
        let is_tree = |id: &ObjectId| *id == tree.root || tree.elems.contains_key(id) || id == ns || id.0 == tree.root.0 + 1;
        let other_max = doc.objects.keys().filter(|id| !is_tree(id)).map(|id| id.0).max().unwrap();
        let tree_min = doc.objects.keys().filter(|id| is_tree(id)).map(|id| id.0).min().unwrap();
        assert_eq!(tree_min, tree.root.0);
        assert!(other_max < tree_min, "pdfa={pdfa}: object {other_max} is not before the tree at {tree_min}");
        let ids: Vec<u32> = doc.objects.keys().map(|k| k.0).collect();
        assert_eq!(ids.iter().max(), Some(&(ids.len() as u32)), "object ids are contiguous from 1");
    }
}

#[test]
fn the_level_and_roles_are_kept_by_a_clone_and_two_renders_are_equal() {
    let (mut d, f) = ua();
    everything(f, &mut d);
    let c = d.clone();
    assert_eq!(c.pdfua(), Some(PdfuaLevel::Ua2));
    let b = d.render().unwrap();
    assert_eq!(c.render().unwrap(), b);
    assert_eq!(d.render().unwrap(), b);
    // A change to the clone does not reach the original, and turning the level off gives an untagged file.
    let mut c2 = c.clone();
    c2.add_text(TEXT, f, 12.0);
    c2.set_pdfua(None);
    assert_eq!(c2.pdfua(), None);
    assert_eq!(d.render().unwrap(), b);
    let plain = c2.render().unwrap();
    assert!(!has(&plain, "/StructTreeRoot") && !has(&plain, "pdfuaid"));
    assert_eq!(c.pdfua(), Some(PdfuaLevel::Ua2));
    // The level can be turned on again: same document, same bytes as before the change.
    c2.set_pdfua(Some(PdfuaLevel::Ua2));
    let mut again = d.clone();
    again.add_text(TEXT, f, 12.0);
    assert_eq!(c2.render().unwrap(), again.render().unwrap());
}

#[test]
fn every_tag_is_counted_against_max_content_bytes() {
    // The smallest content cap a document renders under, by bisection.
    let min_cap = |d: &Document| {
        let fits = |cap: usize| {
            let mut d = d.clone();
            let mut l = Limits::default();
            l.max_content_bytes = cap;
            d.set_limits(l).unwrap();
            match d.render() {
                Ok(_) => true,
                Err(Error::TooLarge(_)) => false,
                Err(e) => panic!("{e}"),
            }
        };
        let (mut lo, mut hi) = (4096usize, 64 << 20);
        assert!(!fits(lo) && fits(hi));
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if fits(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    };
    let blocks = 600;
    let (mut tagged, f) = ua();
    for i in 0..blocks {
        tagged.add_text(&format!("{TEXT} {}", "A".repeat(i % 7)), f, 11.0);
    }
    let mut plain = tagged.clone();
    plain.set_pdfua(None);
    let (cap_plain, cap_tagged) = (min_cap(&plain), min_cap(&tagged));
    // Each block is a P and one reference (and the marked-content operators): at least the references' bytes more.
    assert!(cap_tagged > cap_plain + blocks * 64, "tagged needs {cap_tagged}, plain {cap_plain}");
    // A cap below the need fails with TooLarge, naming the cap, and above it renders.
    let mut under = tagged.clone();
    let mut l = Limits::default();
    l.max_content_bytes = cap_tagged - 1;
    under.set_limits(l).unwrap();
    assert!(matches!(under.render(), Err(Error::TooLarge(m)) if m.contains(&(cap_tagged - 1).to_string())));
    // Tables and links are counted too.
    let (mut t, f) = ua();
    t.add_table_with_font(table(true, 300), f);
    t.add_text(TEXT, f, 11.0);
    t.link_last(Link::Uri("https://example.com/".into())).unwrap();
    let mut p = t.clone();
    p.set_pdfua(None);
    assert!(min_cap(&t) > min_cap(&p) + 300 * 2 * 64);
}

#[test]
fn alt_text_is_charged_to_max_content_bytes() {
    const N: usize = 200;
    let images = |alt: &str| {
        let (mut d, _) = ua();
        for _ in 0..N {
            d.add_image(rgb(), 20.0);
            d.alt_last(alt).unwrap();
        }
        d
    };
    let renders_under = |d: &Document, cap: usize| {
        let mut d = d.clone();
        let mut l = Limits::default();
        l.max_content_bytes = cap;
        d.set_limits(l).unwrap();
        match d.render() {
            Ok(_) => true,
            Err(Error::TooLarge(_)) => false,
            Err(e) => panic!("{e}"),
        }
    };
    let (short, long) = (images("x"), images(&"a".repeat(1024)));
    // The smallest cap the short-alt document renders under, by bisection.
    let (mut lo, mut hi) = (2048usize, 64 << 20);
    assert!(!renders_under(&short, lo) && renders_under(&short, hi));
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if renders_under(&short, mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    // The long alt texts add 1023 bytes each; half of that is a cap the short document fits and the long one does not.
    let cap = hi + N * 512;
    assert!(renders_under(&short, cap));
    assert!(!renders_under(&long, cap), "{N} alt texts of 1024 bytes are charged to the content cap");
    let mut d = long.clone();
    let mut l = Limits::default();
    l.max_content_bytes = cap;
    d.set_limits(l).unwrap();
    assert!(matches!(d.render(), Err(Error::TooLarge(_))));
    assert!(renders_under(&long, hi + N * 1024 + 4096), "and it renders once the cap covers them");
}

#[test]
fn ten_thousand_tagged_pages_finish_in_a_time_budget_and_page_10001_is_refused() {
    let (mut d, f) = ua();
    for _ in 0..9999 {
        d.add_text(TEXT, f, 11.0);
        d.add_page_break();
    }
    d.add_text(TEXT, f, 11.0);
    let t = std::time::Instant::now();
    let b = d.render().unwrap();
    let took = t.elapsed();
    assert!(took.as_secs() < 60, "10 000 tagged pages took {took:?}");
    let doc = load(&b);
    assert_eq!(doc.get_pages().len(), 10_000);
    let last = doc.get_object(doc.get_pages()[&10_000]).unwrap().as_dict().unwrap();
    assert_eq!(last.get(b"StructParents").unwrap().as_i64().unwrap(), 9_999);
    let root = doc.get_object(catalog(&doc).get(b"StructTreeRoot").unwrap().as_reference().unwrap()).unwrap().as_dict().unwrap();
    assert_eq!(root.get(b"ParentTreeNextKey").unwrap().as_i64().unwrap(), 10_000);
    assert_eq!(String::from_utf8_lossy(&b).matches("/Type /StructElem").count(), 10_001, "the Document and one P per page");
    d.add_page_break();
    d.add_text(TEXT, f, 11.0);
    assert!(matches!(d.render(), Err(Error::TooLarge(_))));
}

// ---------------------------------------------------------------------------------------------------------
// Seeded violations: the checkers must see what they are for
// ---------------------------------------------------------------------------------------------------------

/// A one-page PDF with the content stream `content` (uncompressed), tagged or not, and no resources.
fn mini(content: &str, tagged: bool) -> Vec<u8> {
    let objs = [
        format!("<< /Type /Catalog /Pages 2 0 R{} >>", if tagged { " /MarkInfo << /Marked true >>" } else { "" }),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    let mut out = b"%PDF-2.0\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    let mut tail = format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for o in offsets {
        tail.push_str(&format!("{o:010} 00000 n \n"));
    }
    tail.push_str(&format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1));
    out.extend_from_slice(tail.as_bytes());
    out
}

#[test]
fn the_content_checker_accepts_tagged_content_and_artifacts() {
    let good = "/Artifact BMC 0 0 5 5 re f EMC /P << /MCID 0 >> BDC 1 1 2 2 re S EMC \
                /Artifact << /Type /Pagination /Subtype /Header >> BDC 0 0 1 1 re f EMC /Figure << /MCID 1 >> BDC q 1 0 0 1 0 0 cm 2 2 3 3 re f Q EMC";
    assert_eq!(common::content::content_errors(&mini(good, true)), Vec::<String>::new());
}

#[test]
fn the_content_checker_flags_what_a_tagged_document_must_not_have() {
    let flagged = |content: &str, want: &str| {
        let errs = common::content::content_errors(&mini(content, true));
        assert!(errs.iter().any(|e| e.contains(want)), "`{content}` should report `{want}`, got {errs:?}");
    };
    flagged("0 0 5 5 re f", "paints outside marked content");
    flagged("/P << /MCID 0 >> BDC 0 0 5 5 re f EMC 0 0 5 5 re S", "paints outside marked content");
    flagged("/P << /MCID 0 >> BDC 0 0 5 5 re f EMC /P << /MCID 0 >> BDC 0 0 5 5 re f EMC", "MCID 0 is used twice");
    flagged("/P << /MCID 0 >> BDC /Artifact BMC 0 0 5 5 re f EMC EMC", "nest");
    flagged("/Artifact BMC /P << /MCID 0 >> BDC 0 0 5 5 re f EMC EMC", "nest");
    flagged("/Span BMC 0 0 5 5 re f EMC", "neither an artifact nor has an /MCID");
    flagged("/P << /Lang (en) >> BDC 0 0 5 5 re f EMC", "neither an artifact nor has an /MCID");
    flagged("/P << /MCID -1 >> BDC 0 0 5 5 re f EMC", "/MCID must be an integer of 0 or more");
    flagged("/P << /MCID 1.5 >> BDC 0 0 5 5 re f EMC", "/MCID must be an integer");
    flagged("/Artifact << /Type /Bogus >> BDC 0 0 5 5 re f EMC", "is not Pagination");
    flagged("/Artifact << /Type /Pagination /Subtype /Nope >> BDC 0 0 5 5 re f EMC", "is not a defined subtype");
    flagged("/Artifact << /Subtype /Header >> BDC 0 0 5 5 re f EMC", "needs /Type /Pagination");
    flagged("/Artifact << /MCID 0 >> BDC 0 0 5 5 re f EMC", "/Artifact property list has the key /MCID");
    flagged("/P << /MCID 0 >> BDC q 0 0 5 5 re f EMC Q", "straddle q/Q");
    flagged("/P << /MCID 0 >> BDC 0 0 5 5 re f", "BMC/BDC without EMC");
    flagged("0 0 5 5 re f EMC", "EMC without BMC/BDC");
}

#[test]
fn the_content_checker_does_not_ask_for_tags_in_an_untagged_document_but_still_checks_mcids() {
    let bare = "0 0 5 5 re f /P << /MCID 0 >> BDC 0 0 5 5 re f EMC /Span BMC 0 0 5 5 re f EMC";
    assert_eq!(common::content::content_errors(&mini(bare, false)), Vec::<String>::new());
    let errs = common::content::content_errors(&mini("/P << /MCID 2 >> BDC EMC /P << /MCID 2 >> BDC EMC", false));
    assert!(errs.iter().any(|e| e.contains("MCID 2 is used twice")), "{errs:?}");
}

#[test]
fn marked_content_may_not_straddle_a_text_object() {
    // BDC inside BT ... ET is fine when the EMC is inside too, not when it is after ET.
    let errs = common::content::content_errors(&mini("BT /P << /MCID 0 >> BDC ET EMC", true));
    assert!(errs.iter().any(|e| e.contains("must not straddle")), "{errs:?}");
}

/// `bytes` with every `from` replaced by `to`, which must be as long (so no offset moves), and found.
fn patched(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let text = String::from_utf8_lossy(bytes).into_owned();
    assert!(text.contains(from), "{from} is not in the file");
    // The file holds binary streams, so patch bytes, not the lossy string.
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i + from.len() <= out.len() {
        if &out[i..i + from.len()] == from.as_bytes() {
            out[i..i + from.len()].copy_from_slice(to.as_bytes());
            i += from.len();
        } else {
            i += 1;
        }
    }
    out
}

fn two_page_document() -> Vec<u8> {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_table_with_font(table(true, 1), f);
    d.add_page_break();
    d.add_text(TEXT, f, 12.0);
    d.add_text(TEXT, f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.render().unwrap()
}

#[test]
fn the_arlington_check_sees_a_broken_structure_tree() {
    let good = two_page_document();
    assert_eq!(arlington_without_fonts(&good), Vec::<String>::new());
    let seeded = |from: &str, to: &str, want: &str| {
        let errs = arlington_without_fonts(&patched(&good, from, to));
        assert!(errs.iter().any(|e| e.contains(want)), "`{from}` -> `{to}` should report `{want}`, got {errs:?}");
    };
    seeded("/Type /MCR", "/Type /MCX", "MCX");
    seeded("/Type /OBJR", "/Type /OBJX", "OBJX");
    seeded("/Type /StructElem", "/Type /StructElex", "StructElex");
    seeded("/Scope /Column", "/Scope /Colxmn", "Colxmn");
    seeded("/Tabs /S", "/Tabs /Q", "Tabs");
    seeded("/Type /StructTreeRoot", "/Type /StructTreeRooX", "StructTreeRooX");
    seeded("/Type /Namespace", "/Type /Namespacx", "Namespacx");
    seeded("/Marked true", "/Marked /tru", "Marked");
    // The number tree: keys that do not ascend, and the key a page names.
    seeded("/Nums [0 [", "/Nums [2 [", "tree keys do not ascend");
    seeded("/DisplayDocTitle true", "/DisplayDocTitls true", "DisplayDocTitls");
}

#[test]
#[should_panic(expected = "has no reference in the tree")]
fn the_structure_walk_sees_an_mcid_that_no_reference_names() {
    // The only MCR of page 1's first paragraph names MCID 5 instead of 0.
    let good = two_page_document();
    check_structure("good", &good);
    check_structure("bad", &patched(&good, "/MCID 0 >>", "/MCID 5 >>"));
}

#[test]
#[should_panic(expected = "is reachable twice")]
fn the_structure_walk_sees_an_element_listed_twice() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_text(TEXT, f, 12.0);
    let b = d.render().unwrap();
    // The Document's K lists the two paragraphs, `/K [N 0 R M 0 R ]`; make the second entry name the first.
    let t = check_structure("one", &b);
    let ps = t.of("P");
    let (a, c) = (format!("{} 0 R", ps[0].0), format!("{} 0 R", ps[1].0));
    assert_eq!(a.len(), c.len(), "ids of the same width for a same-length patch");
    let needle = format!("/K [{a} {c} ]").into_bytes();
    let at = b.windows(needle.len()).position(|w| w == needle).expect("the Document's K");
    let mut bad = b.clone();
    let second = at + "/K [".len() + a.len() + 1;
    bad[second..second + c.len()].copy_from_slice(a.as_bytes());
    check_structure("bad", &bad);
}

// ---------------------------------------------------------------------------------------------------------
// Random documents
// ---------------------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Up to `max` words of the fixture font's characters, with spaces and line breaks.
fn words(r: &mut Rng, max: u64) -> String {
    const W: [&str; 9] = ["A", "BC", "DEA", "ECA", "BCD", "\u{c4}", "AB CD", "A\nB", "  "];
    (0..r.below(max + 1)).map(|_| W[r.below(W.len() as u64) as usize]).collect::<Vec<_>>().join(" ")
}

/// A document that is valid as PDF/UA by construction, with random blocks, roles, links and navigation.
fn random_ua(r: &mut Rng) -> Document {
    let (mut d, f) = ua();
    if r.chance(25) {
        d.set_pdfa(Some(PdfaLevel::A4));
    }
    let (mut heading, mut bookmark, mut anchors) = (0u8, 0u8, Vec::new());
    for _ in 0..r.below(25) {
        match r.below(13) {
            0..=2 => {
                let long = r.chance(15);
                let text = if long { TEXT.repeat(r.below(300) as usize + 100) } else { words(r, 60) };
                let named = !text.trim().is_empty();
                d.add_text(&text, f, [9.0, 11.0, 14.0, 24.0][r.below(4) as usize]);
                if named && r.chance(30) {
                    let level = 1 + r.below(u64::from(heading) + 1).min(5) as u8;
                    d.heading_last(level).unwrap();
                    heading = level;
                } else if r.chance(10) {
                    d.artifact_last().unwrap();
                    continue;
                }
                if named && r.chance(25) {
                    d.link_last(Link::Uri("https://example.com/x".into())).unwrap();
                }
            }
            3 | 4 => {
                let cols = 1 + r.below(3) as usize;
                let t = Table {
                    column_widths: (0..cols).map(|_| [60.0, 90.0, 140.0][r.below(3) as usize]).collect(),
                    header: r.chance(60).then(|| (0..cols).map(|_| words(r, 3)).collect()),
                    rows: (0..r.below(45)).map(|_| (0..r.below(cols as u64 + 1)).map(|_| words(r, 8)).collect()).collect(),
                    font_size: [8.0, 10.0, 12.0][r.below(3) as usize],
                };
                d.add_table_with_font(t, f);
            }
            5 => {
                d.add_image(rgb(), [20.0, 90.0, 600.0][r.below(3) as usize]);
                if r.chance(75) {
                    d.alt_last(&format!("picture {}", words(r, 4)).replace('\u{c4}', "a")).unwrap();
                    if r.chance(25) {
                        d.link_last(Link::Uri("mailto:a@example.com".into())).unwrap();
                    }
                } else {
                    d.artifact_last().unwrap();
                }
            }
            6 => {
                d.add_svg(svg(), [30.0, 100.0][r.below(2) as usize]);
                if r.chance(70) {
                    d.alt_last("shape").unwrap();
                } else {
                    d.artifact_last().unwrap();
                }
            }
            7 => {
                d.add_page_break();
            }
            8 => {
                let name = format!("a{}", anchors.len());
                d.add_anchor(&name);
                anchors.push(name);
            }
            9 => {
                bookmark = 1 + r.below(u64::from(bookmark) + 1).min(7) as u8;
                d.add_bookmark("ABC", bookmark);
            }
            10 if !anchors.is_empty() => {
                d.add_text(&format!("AB {}", words(r, 6)), f, 11.0);
                d.link_last(Link::Anchor(anchors[r.below(anchors.len() as u64) as usize].clone())).unwrap();
            }
            _ => {
                d.add_text("", f, 12.0);
            }
        }
    }
    if r.chance(40) {
        let mut hf = HeaderFooter::default();
        hf.header.left = r.chance(70).then(|| "ABC".to_string());
        hf.footer.center = r.chance(70).then(|| "DEA".to_string());
        hf.header.font = FontRef::Custom(f);
        hf.footer.font = FontRef::Custom(f);
        hf.skip_first_page = r.chance(30);
        d.set_header_footer(hf).unwrap();
    }
    d
}

#[test]
fn random_documents_are_valid_tagged_files() {
    let seed = env_u64("PDFGEN_FUZZ_SEED", 1);
    let iters = env_u64("PDFGEN_FUZZ_ITERS", 300) / 6;
    let mut failures = Vec::new();
    for i in 0..iters {
        let mut r = Rng(seed.wrapping_add(i.wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1);
        let d = random_ua(&mut r);
        let ctx = format!("seed={seed} iter={i}");
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let b = match d.render() {
                Ok(b) => b,
                Err(e) => return Err(format!("{ctx}: {e}")),
            };
            let mut errs = if d.pdfa().is_none() { arlington_without_fonts(&b) } else { Vec::new() };
            errs.extend(common::content::content_errors(&b));
            if !errs.is_empty() {
                return Err(format!("{ctx}: {} violation(s), first: {}", errs.len(), errs[0]));
            }
            check_structure(&ctx, &b);
            if i % 5 == 0 {
                qpdf(&format!("fuzz_{seed}_{i}"), &b);
            }
            if i % 25 == 0 {
                let failed = verapdf::validate(&b, "ua2", &format!("pdfua_fuzz_{seed}_{i}"));
                if !failed.is_empty() {
                    return Err(format!("{ctx}: veraPDF: {}", failed.join(" | ")));
                }
            }
            Ok(())
        }));
        match run {
            Ok(Ok(())) => {}
            Ok(Err(m)) => failures.push(m),
            Err(p) => failures.push(format!("{ctx}: panicked: {}", p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())),
        }
    }
    assert!(failures.is_empty(), "{} of {iters} documents failed:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn an_svg_gradient_figure_is_ua_conformant() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_svg(
        Svg::parse(
            br##"<svg viewBox="0 0 10 10"><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>
            <rect width="10" height="10" fill="url(#g)" stroke="url(#g)" stroke-width="1"/></svg>"##,
        )
        .unwrap(),
        50.0,
    );
    d.alt_last("a gradient square").unwrap();
    let pdf = validated("gradient", &d);
    assert!(pdf.windows(13).any(|w| w == b"/PatternType "));
}
