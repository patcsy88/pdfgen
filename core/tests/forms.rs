//! Interactive form fields (`Field`, `FieldKind`, `Document::add_field`): the AcroForm and widgets read back with
//! lopdf, validation of every rule, layout, appearance pixels (Ghostscript), round trips (qpdf, pdfcpu), limits,
//! PDF/UA tagging and the PDF/A refusal.

use lopdf::{Dictionary, Object, ObjectId};
use pdfgen_core::{
    AnnotKind, ButtonAction, Document, Encryption, Error, Field, FieldKind, Font, FontId, Image, Limits, Link, Metadata, PdfaLevel, Permissions, PdfuaLevel, MAX_DROPDOWN_OPTIONS,
    MAX_FIELD_NAME_BYTES, MAX_FIELD_VALUE_BYTES, MAX_RADIO_BUTTONS, MAX_TOOLTIP_BYTES,
};
use std::collections::BTreeSet;
use std::process::Command;

mod common;
#[path = "common/gs.rs"]
mod gs;
#[path = "common/verapdf.rs"]
mod verapdf;

use common::{catalog, deref, load, near, nums, page_annots, stream_text};

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");
const TEXT: &str = "ABC DEA BCD ECA";

fn check(name: &str, bytes: &[u8]) {
    common::check_all(&format!("form_{name}"), bytes);
}

fn field(name: &str, kind: FieldKind, width: f32, height: f32) -> Field {
    Field { name: name.into(), kind, width, height, tooltip: None, required: false, read_only: false }
}

fn text(name: &str, value: &str) -> Field {
    field(name, FieldKind::Text { value: value.into(), multiline: false }, 200.0, 20.0)
}

fn checkbox(name: &str, checked: bool) -> Field {
    field(name, FieldKind::Checkbox { checked }, 16.0, 16.0)
}

fn radio(group: &str, export: &str, selected: bool) -> Field {
    field("", FieldKind::Radio { group: group.into(), export: export.into(), selected }, 16.0, 16.0)
}

fn dropdown(name: &str, options: &[&str], selected: Option<usize>) -> Field {
    field(name, FieldKind::Dropdown { options: options.iter().map(|s| s.to_string()).collect(), selected }, 200.0, 20.0)
}

fn doc(fields: Vec<Field>) -> Document {
    let mut d = Document::new();
    for f in fields {
        d.add_field(f);
    }
    d
}

fn acroform(d: &lopdf::Document) -> Dictionary {
    deref(d, catalog(d).get(b"AcroForm").expect("an AcroForm")).as_dict().unwrap().clone()
}

/// `(id, dictionary)` of each top-level field in `/Fields`.
fn top_fields(d: &lopdf::Document) -> Vec<(ObjectId, Dictionary)> {
    acroform(d)
        .get(b"Fields")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let id = r.as_reference().unwrap();
            (id, d.get_object(id).unwrap().as_dict().unwrap().clone())
        })
        .collect()
}

fn s(o: &Object) -> Vec<u8> {
    match o {
        Object::String(b, _) => b.clone(),
        other => panic!("expected a string, got {other:?}"),
    }
}

fn int(a: &Dictionary, k: &str) -> i64 {
    a.get(k.as_bytes()).unwrap_or_else(|_| panic!("no /{k}")).as_i64().unwrap()
}

fn nm(a: &Dictionary, k: &str) -> String {
    common::name(a.get(k.as_bytes()).unwrap_or_else(|_| panic!("no /{k}")))
}

fn rect(d: &lopdf::Document, a: &Dictionary) -> [f32; 4] {
    nums(d, a.get(b"Rect").unwrap()).try_into().unwrap()
}

fn bad(d: &Document) -> String {
    match d.render() {
        Err(Error::BadField(m)) => m,
        other => panic!("expected BadField, got {:?}", other.map(|b| b.len())),
    }
}

/// A form with one of everything.
fn sample() -> Document {
    let mut d = Document::new();
    d.add_text("Name:", Font::Helvetica, 12.0);
    d.add_field(Field { tooltip: Some("Your name".into()), required: true, ..text("name", "Ann") });
    d.add_field(Field { height: 60.0, ..field("notes", FieldKind::Text { value: "one\ntwo".into(), multiline: true }, 300.0, 60.0) });
    d.add_field(Field { read_only: true, ..checkbox("agree", true) });
    d.add_field(radio("size", "small", false));
    d.add_field(radio("size", "large", true));
    d.add_field(dropdown("colour", &["red", "green", "blue"], Some(1)));
    d
}

// ---------------------------------------------------------------------------------------------------------
// Unchanged defaults
// ---------------------------------------------------------------------------------------------------------

#[test]
fn a_document_without_fields_has_no_form() {
    let mut d = Document::new();
    d.add_text("ABC", Font::Helvetica, 12.0).add_image(Image::gray(1, 1, vec![1]).unwrap(), 10.0);
    let b = d.render().unwrap();
    let f = load(&b);
    assert!(catalog(&f).get(b"AcroForm").is_err());
    let t = String::from_utf8_lossy(&b);
    assert!(!t.contains("/Widget") && !t.contains("/Helv ") && !t.contains("/Annots"));
}

#[test]
fn adding_fields_moves_no_other_object() {
    let mut plain = Document::new();
    plain.add_text("Name:", Font::Helvetica, 12.0);
    let mut with = plain.clone();
    with.add_field(text("name", "Ann"));
    let (p, w) = (load(&plain.render().unwrap()), load(&with.render().unwrap()));
    for (id, o) in &p.objects {
        let page_or_catalog = o.as_dict().is_ok_and(|d| matches!(d.get(b"Type").ok().and_then(|t| t.as_name().ok()), Some(b"Page" | b"Catalog")));
        if !page_or_catalog {
            assert_eq!(w.objects.get(id), Some(o), "object {id:?} changed");
        }
    }
    assert_eq!(w.objects.len(), p.objects.len() + 3, "the widget, its appearance stream and the AcroForm");
}

// ---------------------------------------------------------------------------------------------------------
// Structure
// ---------------------------------------------------------------------------------------------------------

#[test]
fn the_acroform_lists_the_fields_and_defaults_to_helvetica() {
    let b = sample().render().unwrap();
    check("sample", &b);
    let d = load(&b);
    let af = acroform(&d);
    assert_eq!(s(af.get(b"DA").unwrap()), b"/Helv 0 Tf 0 g");
    assert!(af.get(b"NeedAppearances").is_err(), "the appearances are written, so viewers need not regenerate them");
    assert!(af.get(b"XFA").is_err() && af.get(b"SigFlags").is_err());
    let helv = af.get(b"DR").unwrap().as_dict().unwrap().get(b"Font").unwrap().as_dict().unwrap().get(b"Helv").unwrap().as_reference().unwrap();
    assert_eq!(helv.0, 3, "the Helvetica every page already has");
    let font = d.get_object(helv).unwrap().as_dict().unwrap();
    assert_eq!(nm(font, "BaseFont"), "Helvetica");
    // Fields in block order: the radio group is one field, listed where its first button is.
    let names: Vec<Vec<u8>> = top_fields(&d).iter().map(|(_, f)| s(f.get(b"T").unwrap())).collect();
    assert_eq!(names, [b"name".to_vec(), b"notes".to_vec(), b"agree".to_vec(), b"size".to_vec(), b"colour".to_vec()]);
    // No action of any kind anywhere.
    let t = String::from_utf8_lossy(&b);
    for k in ["/AA", "/A <<", "/JS", "/JavaScript", "/XFA", "/Submit", "/Reset", "/MK", "/Sig"] {
        assert!(!t.contains(k), "{k}");
    }
}

#[test]
fn a_text_field_is_one_widget_that_is_also_the_field() {
    let b = doc(vec![Field { tooltip: Some("Your name".into()), required: true, ..text("name", "Ann") }]).render().unwrap();
    let d = load(&b);
    let (id, f) = &top_fields(&d)[0];
    assert_eq!((nm(f, "Type"), nm(f, "Subtype"), nm(f, "FT")), ("Annot".into(), "Widget".into(), "Tx".into()));
    assert_eq!(s(f.get(b"T").unwrap()), b"name");
    assert_eq!(s(f.get(b"V").unwrap()), b"Ann");
    assert_eq!(s(f.get(b"TU").unwrap()), b"Your name");
    assert_eq!(int(f, "F"), 4);
    assert_eq!(int(f, "Ff"), 2, "required is bit 2");
    assert_eq!(s(f.get(b"DA").unwrap()), b"/Helv 12 Tf 0 g");
    assert_eq!(f.get(b"P").unwrap().as_reference().unwrap(), d.get_pages()[&1]);
    assert!(f.get(b"Parent").is_err() && f.get(b"Kids").is_err() && f.get(b"MK").is_err());
    assert_eq!(page_annots(&d, 1).iter().map(|(i, _)| *i).collect::<Vec<_>>(), [*id], "listed in the page's /Annots");
    // The box is at the left margin, at the top of the page, 200 x 20.
    let r = rect(&d, f);
    assert!(near(r[0], 50.0) && near(r[1], 772.0) && near(r[2], 250.0) && near(r[3], 792.0), "{r:?}");
    let ap = f.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap();
    let st = deref(&d, ap).as_stream().unwrap();
    assert_eq!(nums(&d, st.dict.get(b"BBox").unwrap()), [0.0, 0.0, 200.0, 20.0]);
    let font = st.dict.get(b"Resources").unwrap().as_dict().unwrap().get(b"Font").unwrap().as_dict().unwrap().get(b"Helv").unwrap().as_reference().unwrap();
    assert_eq!(font.0, 3);
    let content = stream_text(&d, ap);
    assert!(content.contains("/Tx BMC") && content.contains("/Helv 12 Tf") && content.contains("(Ann) Tj"), "{content}");
}

#[test]
fn flags_for_required_read_only_and_multiline() {
    for (required, read_only, multiline, ff) in [
        (false, false, false, 0),
        (false, true, false, 1),
        (true, false, false, 2),
        (true, true, false, 3),
        (false, false, true, 4096),
        (true, true, true, 4099),
    ] {
        let f = Field { required, read_only, ..field("t", FieldKind::Text { value: String::new(), multiline }, 100.0, 40.0) };
        let b = doc(vec![f]).render().unwrap();
        let d = load(&b);
        let w = &top_fields(&d)[0].1;
        assert_eq!(int(w, "Ff"), ff, "required={required} read_only={read_only} multiline={multiline}");
        assert!(w.get(b"V").is_err(), "an empty value is not written");
    }
    // A check box and a drop-down carry the same two bits (the drop-down adds the combo bit 18).
    let b = doc(vec![
        Field { required: true, read_only: true, ..checkbox("c", false) },
        Field { required: true, ..dropdown("d", &["a"], None) },
    ])
    .render()
    .unwrap();
    let d = load(&b);
    let t = top_fields(&d);
    assert_eq!(int(&t[0].1, "Ff"), 3);
    assert_eq!(int(&t[1].1, "Ff"), 2 | (1 << 17));
}

#[test]
fn the_font_size_is_twelve_at_most_and_four_less_than_the_height_below_that() {
    for (h, size) in [(8.0, "4"), (12.0, "8"), (15.5, "11.5"), (16.0, "12"), (30.0, "12")] {
        let b = doc(vec![field("t", FieldKind::Text { value: "ABC".into(), multiline: false }, 100.0, h)]).render().unwrap();
        let d = load(&b);
        let w = &top_fields(&d)[0].1;
        assert_eq!(s(w.get(b"DA").unwrap()), format!("/Helv {size} Tf 0 g").into_bytes(), "height {h}");
        assert!(stream_text(&d, w.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap()).contains(&format!("/Helv {size} Tf")));
    }
}

#[test]
fn values_are_pdf_text_strings() {
    let b = doc(vec![text("ascii", "a (b) \\ c"), text("latin", "caf\u{e9}"), text("wide", "\u{4e2d}\u{6587} \u{1f600}")]).render().unwrap();
    check("values", &b);
    let d = load(&b);
    let t = top_fields(&d);
    assert_eq!(s(t[0].1.get(b"V").unwrap()), b"a (b) \\ c");
    let utf16 = |v: &[u8]| {
        assert_eq!(&v[..2], &[0xFE, 0xFF]);
        String::from_utf16(&v[2..].chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap()
    };
    assert_eq!(utf16(&s(t[1].1.get(b"V").unwrap())), "caf\u{e9}");
    assert_eq!(utf16(&s(t[2].1.get(b"V").unwrap())), "\u{4e2d}\u{6587} \u{1f600}");
    // The appearance draws Helvetica: WinAnsi characters as themselves, the others as `?`.
    let ap = |k: usize| stream_text(&d, t[k].1.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap());
    assert!(ap(1).contains("(caf\\351) Tj"), "{}", ap(1));
    assert!(ap(2).contains("(?? ?) Tj"), "{}", ap(2));
}

#[test]
fn a_check_box_has_on_and_off_appearances() {
    for checked in [true, false] {
        let b = doc(vec![checkbox("c", checked)]).render().unwrap();
        check("checkbox", &b);
        let d = load(&b);
        let w = &top_fields(&d)[0].1;
        let st = if checked { "Yes" } else { "Off" };
        assert_eq!((nm(w, "FT"), nm(w, "V"), nm(w, "AS")), ("Btn".into(), st.into(), st.into()));
        assert_eq!(int(w, "Ff"), 0);
        let n = w.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap().as_dict().unwrap();
        let mut keys: Vec<_> = n.iter().map(|(k, _)| String::from_utf8_lossy(k).into_owned()).collect();
        keys.sort();
        assert_eq!(keys, ["Off", "Yes"]);
        let (yes, off) = (stream_text(&d, n.get(b"Yes").unwrap()), stream_text(&d, n.get(b"Off").unwrap()));
        assert!(yes.len() > off.len() && yes.starts_with(&off), "the check is drawn over the empty box");
        assert!(yes.contains(" l S"), "the check is a path: {yes}");
        assert!(!yes.contains("Tj") && !yes.contains("ZapfDingbats"));
        let r = rect(&d, w);
        assert!(near(r[2] - r[0], 16.0) && near(r[3] - r[1], 16.0));
    }
}

#[test]
fn a_radio_group_is_a_parent_with_a_widget_per_button() {
    let b = doc(vec![radio("size", "small", false), text("between", ""), radio("size", "large", true), radio("size", "medium", false)]).render().unwrap();
    check("radio", &b);
    let d = load(&b);
    let t = top_fields(&d);
    assert_eq!(t.len(), 2, "the group is one field, listed once");
    let (pid, p) = &t[0];
    assert_eq!((nm(p, "FT"), nm(p, "V"), s(p.get(b"T").unwrap())), ("Btn".into(), "large".into(), b"size".to_vec()));
    assert_eq!(int(p, "Ff"), (1 << 15) | (1 << 14), "radio, no toggle to off");
    assert!(p.get(b"Subtype").is_err() && p.get(b"Rect").is_err(), "the parent is not an annotation");
    let kids: Vec<ObjectId> = p.get(b"Kids").unwrap().as_array().unwrap().iter().map(|k| k.as_reference().unwrap()).collect();
    assert_eq!(kids.len(), 3);
    let on = ["small", "large", "medium"];
    for (k, (id, exp)) in kids.iter().zip(on).enumerate() {
        let w = d.get_object(*id).unwrap().as_dict().unwrap();
        assert_eq!(w.get(b"Parent").unwrap().as_reference().unwrap(), *pid);
        assert_eq!(nm(w, "Subtype"), "Widget");
        assert!(w.get(b"T").is_err() && w.get(b"FT").is_err(), "the kids carry no name of their own");
        assert_eq!(nm(w, "AS"), if exp == "large" { "large" } else { "Off" });
        let n = w.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap().as_dict().unwrap();
        let mut keys: Vec<_> = n.iter().map(|(k, _)| String::from_utf8_lossy(k).into_owned()).collect();
        keys.sort();
        let mut want = vec!["Off".to_string(), exp.to_string()];
        want.sort();
        assert_eq!(keys, want, "button {k}");
        assert!(page_annots(&d, 1).iter().any(|(i, _)| i == id));
    }
    assert_eq!(s(t[1].1.get(b"T").unwrap()), b"between");
}

#[test]
fn a_group_with_no_selected_button_is_off() {
    let b = doc(vec![radio("g", "a", false), radio("g", "b", false)]).render().unwrap();
    let d = load(&b);
    let p = &top_fields(&d)[0].1;
    assert_eq!(nm(p, "V"), "Off");
}

#[test]
fn export_values_are_written_as_names() {
    let exports = ["a b", "x#y", "(p)", "q%r", "caf\u{e9}".trim_end_matches('\u{e9}'), "<>[]{}", "ünï".trim_matches(|c: char| !c.is_ascii())];
    let exports: Vec<&str> = exports.into_iter().filter(|e| !e.is_empty()).collect();
    let fields: Vec<Field> = exports.iter().enumerate().map(|(i, e)| radio("g", e, i == 0)).collect();
    let b = doc(fields).render().unwrap();
    check("export_names", &b);
    let d = load(&b);
    let p = &top_fields(&d)[0].1;
    assert_eq!(p.get(b"V").unwrap().as_name().unwrap(), exports[0].as_bytes());
    let kids = p.get(b"Kids").unwrap().as_array().unwrap();
    for (k, e) in kids.iter().zip(&exports) {
        let w = d.get_object(k.as_reference().unwrap()).unwrap().as_dict().unwrap();
        let n = w.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap().as_dict().unwrap();
        assert!(n.has(e.as_bytes()), "{e:?} is a state of its button");
    }
}

#[test]
fn a_drop_down_lists_its_options() {
    let b = doc(vec![dropdown("c", &["red", "gr\u{e9}en (x)", "blue"], Some(1)), dropdown("none", &["a", "b"], None)]).render().unwrap();
    check("dropdown", &b);
    let d = load(&b);
    let t = top_fields(&d);
    let w = &t[0].1;
    assert_eq!((nm(w, "FT"), int(w, "Ff")), ("Ch".into(), 1 << 17));
    let opts: Vec<Vec<u8>> = w.get(b"Opt").unwrap().as_array().unwrap().iter().map(s).collect();
    assert_eq!(opts[0], b"red");
    assert_eq!(&opts[1][..2], &[0xFE, 0xFF]);
    assert_eq!(s(w.get(b"DA").unwrap()), b"/Helv 12 Tf 0 g");
    assert_eq!(s(w.get(b"V").unwrap()), opts[1], "V is the selected option");
    assert!(t[1].1.get(b"V").is_err());
    let content = stream_text(&d, w.get(b"AP").unwrap().as_dict().unwrap().get(b"N").unwrap());
    assert!(content.contains("(gr\\351en \\(x\\)) Tj"), "{content}");
    assert!(content.contains(" f"), "the arrow is a filled path: {content}");
}

// ---------------------------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------------------------

#[test]
fn fields_are_placed_like_images() {
    let mut d = Document::new();
    d.add_text("Label", Font::Helvetica, 12.0);
    d.add_field(text("a", ""));
    d.add_field(field("b", FieldKind::Checkbox { checked: false }, 30.0, 30.0));
    d.add_text("after", Font::Helvetica, 12.0);
    d.add_field(field("c", FieldKind::Text { value: String::new(), multiline: true }, 495.0, 100.0));
    let b = d.render().unwrap();
    check("layout", &b);
    let f = load(&b);
    let t = top_fields(&f);
    let top_a = 792.0 - 14.4 - 4.8;
    let r = rect(&f, &t[0].1);
    assert!(near(r[0], 50.0) && near(r[3], top_a) && near(r[1], top_a - 20.0), "{r:?}");
    let r = rect(&f, &t[1].1);
    assert!(near(r[3], top_a - 20.0 - 8.0) && near(r[1], top_a - 58.0) && near(r[2], 80.0), "8 pt gap below the first: {r:?}");
    // Text after a field starts 8 pt below it, as after an image.
    let r = rect(&f, &t[2].1);
    assert!(near(r[3], top_a - 58.0 - 8.0 - 14.4 - 4.8) && near(r[2], 545.0), "{r:?}");
}

#[test]
fn a_field_that_does_not_fit_moves_to_a_new_page() {
    let mut d = Document::new();
    d.add_field(field("big1", FieldKind::Text { value: String::new(), multiline: true }, 300.0, 700.0));
    // 84 pt are left under the first: a 40 pt field would end at 44, below the 50 pt margin.
    d.add_field(Field { height: 40.0, ..text("small", "") });
    d.add_field(field("big2", FieldKind::Text { value: String::new(), multiline: true }, 300.0, 700.0));
    let b = d.render().unwrap();
    check("pages", &b);
    let f = load(&b);
    assert_eq!(f.get_pages().len(), 3);
    for (n, name) in [(1u32, "big1"), (2, "small"), (3, "big2")] {
        let a = page_annots(&f, n);
        assert_eq!(a.len(), 1, "page {n}");
        assert_eq!(s(a[0].1.get(b"T").unwrap()), name.as_bytes());
        assert_eq!(a[0].1.get(b"P").unwrap().as_reference().unwrap(), f.get_pages()[&n], "/P is the page that lists it");
    }
    let r = rect(&f, &page_annots(&f, 1)[0].1);
    assert!(near(r[1], 92.0));
    let r = rect(&f, &page_annots(&f, 2)[0].1);
    assert!(near(r[3], 792.0), "a field that starts a page is at its top: {r:?}");
}

#[test]
fn a_field_beside_a_link_and_a_markup_shares_the_annots_array() {
    let mut d = Document::new();
    d.add_text("link me", Font::Helvetica, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.annotate_last(AnnotKind::Highlight, "marked").unwrap();
    d.add_field(text("t", "x"));
    let b = d.render().unwrap();
    check("mixed", &b);
    let f = load(&b);
    let subtypes: Vec<String> = page_annots(&f, 1).iter().map(|(_, a)| common::name(a.get(b"Subtype").unwrap())).collect();
    assert_eq!(subtypes, ["Link", "Highlight", "Widget"]);
}

#[test]
fn a_link_anchor_or_role_on_a_field_is_refused() {
    let mut d = doc(vec![text("t", "")]);
    assert!(matches!(d.link_last(Link::Uri("https://example.com/".into())), Err(Error::BadLink(m)) if m.contains("not text")));
    assert!(matches!(d.annotate_last(AnnotKind::Note, "n"), Err(Error::BadAnnotation(_))));
    assert!(matches!(d.heading_last(1), Err(Error::BadPdfUa(_))));
    assert!(matches!(d.alt_last("x"), Err(Error::BadPdfUa(_))));
    assert!(matches!(d.artifact_last(), Err(Error::BadPdfUa(_))));
    d.render().unwrap();
}

#[test]
fn an_anchor_and_a_bookmark_before_a_field_resolve_to_its_top() {
    let mut d = Document::new();
    d.add_text("before", Font::Helvetica, 12.0);
    d.add_anchor("form").add_bookmark("The form", 1);
    d.add_field(text("t", ""));
    d.add_text("link", Font::Helvetica, 12.0);
    d.link_last(Link::Anchor("form".into())).unwrap();
    let b = d.render().unwrap();
    check("anchor", &b);
    let t = String::from_utf8_lossy(&b).into_owned();
    assert!(t.contains("/XYZ 0 772.8 null") || t.contains("/XYZ 0 772.80 null"), "the destination is the top of the field");
}

// ---------------------------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------------------------

#[test]
fn names() {
    let long_ok = "n".repeat(MAX_FIELD_NAME_BYTES);
    let long_bad = "n".repeat(MAX_FIELD_NAME_BYTES + 1);
    for (name, ok) in [
        ("a", true),
        ("with space", true),
        ("tilde~", true),
        ("(paren)\\", true),
        (long_ok.as_str(), true),
        ("", false),
        ("   ", false),
        (long_bad.as_str(), false),
        ("a.b", false),
        (".", false),
        ("caf\u{e9}", false),
        ("\u{4e2d}", false),
        ("tab\tx", false),
        ("nl\nx", false),
        ("nul\0", false),
        ("del\u{7f}", false),
    ] {
        let d = doc(vec![text(name, "")]);
        match d.render() {
            Ok(b) => {
                assert!(ok, "{name:?} should be refused");
                check("names", &b);
            }
            Err(Error::BadField(m)) => {
                assert!(!ok, "{name:?}: {m}");
                assert!(m.contains("block 0"), "the message names the block: {m}");
            }
            Err(e) => panic!("{e}"),
        }
    }
}

#[test]
fn names_are_unique_in_the_document() {
    // Same kind, different kinds, across pages, and case matters.
    let m = bad(&doc(vec![text("x", ""), text("x", "")]));
    assert!(m.contains("block 1") && m.contains("another field"), "{m}");
    bad(&doc(vec![text("x", ""), checkbox("x", true)]));
    bad(&doc(vec![checkbox("x", false), dropdown("x", &["a"], None)]));
    let mut d = Document::new();
    d.add_field(text("x", "")).add_page_break().add_field(text("x", ""));
    bad(&d);
    check("case", &doc(vec![text("x", ""), text("X", "")]).render().unwrap());
}

#[test]
fn a_radio_group_name_is_the_field_name() {
    bad(&doc(vec![text("g", ""), radio("g", "a", false)]));
    bad(&doc(vec![radio("g", "a", false), text("g", "")]));
    bad(&doc(vec![radio("g", "a", false), checkbox("g", false)]));
    // Buttons share the name: not a duplicate.
    check("group", &doc(vec![radio("g", "a", false), radio("g", "b", false)]).render().unwrap());
    // A group name follows the name rules.
    for g in ["", "a.b", "caf\u{e9}", &"g".repeat(MAX_FIELD_NAME_BYTES + 1)] {
        bad(&doc(vec![radio(g, "a", false)]));
    }
    // `Field::name` of a button is ignored if empty or equal to the group, an error otherwise.
    let ok = Field { name: "g".into(), ..radio("g", "a", false) };
    check("group_name", &doc(vec![ok]).render().unwrap());
    let m = bad(&doc(vec![Field { name: "other".into(), ..radio("g", "a", false) }]));
    assert!(m.contains("differs"), "{m}");
}

#[test]
fn radio_rules() {
    let m = bad(&doc(vec![radio("g", "a", true), radio("g", "b", true)]));
    assert!(m.contains("selected"), "{m}");
    let m = bad(&doc(vec![radio("g", "a", false), radio("g", "a", false)]));
    assert!(m.contains("twice"), "{m}");
    // The same export value in two groups is fine.
    check("exports", &doc(vec![radio("g", "a", true), radio("h", "a", true)]).render().unwrap());
    for e in ["", "Off", "a/b", "/", &"e".repeat(65), "caf\u{e9}", "tab\t", "nl\n"] {
        bad(&doc(vec![radio("g", e, false)]));
    }
    for e in ["a", "Off ", "off", "OFF", &"e".repeat(64), "a b"] {
        check("export_ok", &doc(vec![radio("g", e, false)]).render().unwrap());
    }
    // 64 buttons are a group; 65 are not.
    let many = |n: usize| doc((0..n).map(|i| Field { width: 8.0, height: 8.0, ..radio("g", &format!("e{i}"), false) }).collect());
    check("sixty_four", &many(MAX_RADIO_BUTTONS).render().unwrap());
    let m = bad(&many(MAX_RADIO_BUTTONS + 1));
    assert!(m.contains("more than 64"), "{m}");
    // The group's flags belong to the group: buttons must agree.
    let a = Field { required: true, ..radio("g", "a", false) };
    let b = radio("g", "b", false);
    assert!(bad(&doc(vec![a.clone(), b.clone()])).contains("agree"));
    let c = Field { read_only: true, ..radio("g", "c", false) };
    assert!(bad(&doc(vec![b.clone(), c])).contains("agree"));
    let both = Field { required: true, ..b };
    let r = doc(vec![a, both]).render().unwrap();
    assert_eq!(int(&top_fields(&load(&r))[0].1, "Ff") & 3, 2);
}

#[test]
fn text_values() {
    let ok = "v".repeat(MAX_FIELD_VALUE_BYTES);
    let over = "v".repeat(MAX_FIELD_VALUE_BYTES + 1);
    let single = |v: &str| doc(vec![text("t", v)]);
    let multi = |v: &str| doc(vec![field("t", FieldKind::Text { value: v.into(), multiline: true }, 300.0, 100.0)]);
    // 64 KiB and 64 KiB + 1.
    check("v64k", &single(&ok).render().unwrap());
    assert!(bad(&single(&over)).contains("more than 65536"));
    bad(&multi(&over));
    // A multi-byte value is limited in bytes.
    let wide = "\u{4e2d}".repeat(MAX_FIELD_VALUE_BYTES / 3 + 1);
    assert!(wide.len() > MAX_FIELD_VALUE_BYTES);
    bad(&single(&wide));
    // Control characters.
    for c in ['\0', '\u{1}', '\u{7}', '\u{b}', '\u{c}', '\u{1b}', '\u{7f}', '\u{85}', '\u{9f}', '\u{fffe}', '\u{ffff}'] {
        let v = format!("a{c}b");
        bad(&single(&v));
        bad(&multi(&v));
    }
    // TAB is fine everywhere; LF and CR only in a multi-line field.
    check("tab", &single("a\tb").render().unwrap());
    check("tab_multi", &multi("a\tb").render().unwrap());
    for br in ["a\nb", "a\rb", "a\r\nb", "\n"] {
        assert!(bad(&single(br)).contains("line break"), "{br:?}");
        check("lines", &multi(br).render().unwrap());
    }
}

#[test]
fn drop_down_rules() {
    let many = |n: usize| (0..n).map(|i| format!("o{i}")).collect::<Vec<_>>();
    let dd = |options: Vec<String>, selected| doc(vec![field("d", FieldKind::Dropdown { options, selected }, 100.0, 20.0)]);
    check("256", &dd(many(MAX_DROPDOWN_OPTIONS), Some(MAX_DROPDOWN_OPTIONS - 1)).render().unwrap());
    assert!(bad(&dd(many(MAX_DROPDOWN_OPTIONS + 1), None)).contains("257"));
    assert!(bad(&dd(vec![], None)).contains("0 options"));
    let long_ok = "o".repeat(256);
    check("long_option", &dd(vec![long_ok.clone()], Some(0)).render().unwrap());
    bad(&dd(vec!["o".repeat(257)], None));
    bad(&dd(vec![String::new()], None));
    bad(&dd(vec!["a".into(), String::new()], None));
    for c in ['\0', '\t', '\n', '\r', '\u{7f}', '\u{85}'] {
        bad(&dd(vec![format!("a{c}")], None));
    }
    // `selected` in range, repeated options refused.
    assert!(bad(&dd(many(3), Some(3))).contains("out of range"));
    bad(&dd(many(1), Some(usize::MAX)));
    assert!(bad(&dd(vec!["a".into(), "b".into(), "a".into()], None)).contains("repeats"));
    // Multi-byte options are limited in bytes.
    bad(&dd(vec!["\u{4e2d}".repeat(86)], None));
    check("multibyte_option", &dd(vec!["\u{4e2d}".repeat(85)], Some(0)).render().unwrap());
}

#[test]
fn tooltips() {
    let t = |s: Option<&str>| doc(vec![Field { tooltip: s.map(String::from), ..text("t", "") }]);
    check("tip", &t(Some(&"t".repeat(MAX_TOOLTIP_BYTES))).render().unwrap());
    check("no_tip", &t(None).render().unwrap());
    check("tip_utf", &t(Some("caf\u{e9} \u{4e2d}")).render().unwrap());
    for bad_tip in ["", &"t".repeat(MAX_TOOLTIP_BYTES + 1), "a\0b", "a\u{7f}", "\u{fffe}"] {
        assert!(bad(&t(Some(bad_tip))).contains("tooltip"));
    }
    check("tip_tab", &t(Some("a\tb\nc")).render().unwrap());
    // Every kind takes a tooltip, and a bad one is refused on each.
    for f in [checkbox("c", false), radio("g", "a", false), dropdown("d", &["a"], None)] {
        bad(&doc(vec![Field { tooltip: Some(String::new()), ..f }]));
    }
}

#[test]
fn sizes() {
    let tx = |w: f32, h: f32| doc(vec![field("t", FieldKind::Text { value: String::new(), multiline: false }, w, h)]);
    for (w, h, ok) in [
        (8.0, 8.0, true),
        (495.0, 700.0, true),
        (100.0, 20.0, true),
        (7.99, 20.0, false),
        (100.0, 7.99, false),
        (495.01, 20.0, false),
        (100.0, 700.01, false),
        (0.0, 20.0, false),
        (-10.0, 20.0, false),
        (f32::NAN, 20.0, false),
        (100.0, f32::NAN, false),
        (f32::INFINITY, 20.0, false),
        (100.0, f32::NEG_INFINITY, false),
        (f32::MAX, 20.0, false),
        (1e-30, 20.0, false),
    ] {
        match tx(w, h).render() {
            Ok(b) => {
                assert!(ok, "{w}x{h}");
                check("size", &b);
            }
            Err(Error::BadField(_)) => assert!(!ok, "{w}x{h}"),
            Err(e) => panic!("{e}"),
        }
    }
    // The text area is 495 pt wide: a wider field is an error, not scaled.
    assert!(bad(&tx(500.0, 20.0)).contains("495"));
    // A check box or radio button is a square of 8 to 100.
    for (side, ok) in [(8.0, true), (100.0, true), (7.9, false), (100.1, false), (f32::NAN, false)] {
        for f in [checkbox("c", false), radio("g", "a", false)] {
            let f = Field { width: side, height: side, ..f };
            assert_eq!(doc(vec![f]).render().is_ok(), ok, "square {side}");
        }
    }
    for f in [checkbox("c", false), radio("g", "a", false)] {
        let m = bad(&doc(vec![Field { width: 16.0, height: 20.0, ..f.clone() }]));
        assert!(m.contains("square"), "{m}");
        bad(&doc(vec![Field { width: 120.0, height: 120.0, ..f }]));
    }
}

#[test]
fn the_error_names_the_block_and_the_field() {
    let mut d = Document::new();
    d.add_text("x", Font::Helvetica, 12.0).add_field(text("ok", "")).add_field(text("a very bad name.", ""));
    let m = bad(&d);
    assert!(m.contains("block 2") && m.contains("a very bad name."), "{m}");
    // A hostile name is quoted and cut, not copied whole.
    let hostile = format!("{}\u{0}\n\"{}", "h".repeat(40), "t".repeat(1000));
    let m = bad(&doc(vec![text(&hostile, "")]));
    assert!(m.len() < 300 && !m.contains('\0') && !m.contains('\n'), "{m:?}");
}

#[test]
fn a_refused_field_is_found_before_any_layout() {
    // A field error is reported even when an earlier block would fail with another error later in layout.
    let mut d = Document::new();
    d.add_field(text("x.y", ""));
    assert!(matches!(d.render(), Err(Error::BadField(_))));
    let mut l = Limits::default();
    l.max_pages = 1;
    d.set_limits(l).unwrap();
    d.add_page_break().add_page_break();
    assert!(matches!(d.render(), Err(Error::BadField(_))), "validated first");
}

// ---------------------------------------------------------------------------------------------------------
// Hostile input
// ---------------------------------------------------------------------------------------------------------

#[test]
fn awkward_but_valid_names_and_values_survive_the_file() {
    let names = ["(", ")", "\\", "((a)", "a)(b", "/Name", "#00", "%comment", "<<>>", "[x]", "{y}", "a\\)", "  lead", "trail  "];
    let fields: Vec<Field> = names.iter().map(|n| Field { tooltip: Some(format!("tip for {n}")), ..text(n, &format!("v{n}")) }).collect();
    let b = doc(fields).render().unwrap();
    check("awkward", &b);
    let d = load(&b);
    let t = top_fields(&d);
    for (n, (_, f)) in names.iter().zip(&t) {
        assert_eq!(s(f.get(b"T").unwrap()), n.as_bytes());
        assert_eq!(s(f.get(b"V").unwrap()), format!("v{n}").as_bytes());
    }
}

#[test]
fn a_thousand_distinct_names_round_trip() {
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut names = BTreeSet::new();
    while names.len() < 1000 {
        let len = 1 + next() % 40;
        let n: String = (0..len).map(|_| (0x20 + (next() % 95) as u8) as char).filter(|c| *c != '.').collect();
        if !n.trim().is_empty() {
            names.insert(n);
        }
    }
    let mut d = Document::new();
    for (i, n) in names.iter().enumerate() {
        d.add_field(Field { width: 50.0, height: 10.0, ..text(n, &format!("{i}")) });
    }
    let b = d.render().unwrap();
    check("thousand", &b);
    let f = load(&b);
    let got: BTreeSet<Vec<u8>> = top_fields(&f).iter().map(|(_, w)| s(w.get(b"T").unwrap())).collect();
    assert_eq!(got, names.iter().map(|n| n.as_bytes().to_vec()).collect::<BTreeSet<_>>());
}

#[test]
fn the_values_in_a_form_cannot_inject_syntax() {
    // A value or name that looks like PDF syntax stays a string.
    let evil = ") >> /AA << /S /JavaScript /JS (app.alert(1)) >> (";
    let b = doc(vec![Field { tooltip: Some(evil.into()), ..text("t", evil) }, dropdown("d", &[evil], Some(0)), radio("g", ") >> << (", true)]).render().unwrap();
    check("evil", &b);
    let f = load(&b);
    let t = top_fields(&f);
    assert_eq!(s(t[0].1.get(b"V").unwrap()), evil.as_bytes());
    assert!(t[0].1.get(b"AA").is_err() && t[1].1.get(b"AA").is_err());
    assert!(!f.objects.values().any(|o| o.as_dict().is_ok_and(|d| d.has(b"JS"))));
    assert!(f.get_pages().len() == 1);
}

#[test]
fn a_field_name_that_looks_like_pdf_syntax_stays_a_string() {
    // A name takes any printable ASCII but a dot, so these are valid. They are written as text strings.
    let names = [") >> /AA << /S /JavaScript /JS (alert) >> (", ") >> (", "/Type /Catalog", "<</S/JavaScript/JS(1)>>"];
    let b = doc(vec![text(names[0], "v"), checkbox(names[1], true), dropdown(names[2], &["x"], None), radio(names[3], "on", true)]).render().unwrap();
    check("evil_names", &b);
    let f = load(&b);
    let got: BTreeSet<Vec<u8>> = top_fields(&f).iter().map(|(_, w)| s(w.get(b"T").unwrap())).collect();
    assert_eq!(got, names.iter().map(|n| n.as_bytes().to_vec()).collect::<BTreeSet<_>>());
    assert!(!f.objects.values().any(|o| o.as_dict().is_ok_and(|d| d.has(b"JS") || d.has(b"AA"))));
    assert!(f.get_pages().len() == 1);
}

// ---------------------------------------------------------------------------------------------------------
// Clone, determinism
// ---------------------------------------------------------------------------------------------------------

#[test]
fn clones_keep_their_fields_and_do_not_share_them() {
    let a = sample();
    let mut b = a.clone();
    assert_eq!(a.render().unwrap(), b.render().unwrap());
    b.add_field(text("extra", ""));
    assert_eq!(top_fields(&load(&a.render().unwrap())).len(), 5);
    assert_eq!(top_fields(&load(&b.render().unwrap())).len(), 6);
}

#[test]
fn rendering_twice_gives_the_same_bytes() {
    let d = sample();
    assert_eq!(d.render().unwrap(), d.render().unwrap());
}

// ---------------------------------------------------------------------------------------------------------
// Pixels
// ---------------------------------------------------------------------------------------------------------

fn dark(p: [u8; 3]) -> bool {
    p.iter().all(|c| *c < 100)
}

/// Dark pixels in the pixel box `x0..x1` x `y0..y1`.
fn dark_count(r: &gs::Raster, x0: usize, y0: usize, x1: usize, y1: usize) -> usize {
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| dark(r.px(x, y))).count()
}

#[test]
fn a_text_field_has_a_border_a_white_background_and_its_text() {
    let b = doc(vec![text("t", "ABC abc"), text("empty", "")]).render().unwrap();
    let Some(r) = gs::render(&b, "form_px_text") else { return };
    // The first box is x 50..250, y 772..792, the pixel box 50..250 x 50..70.
    assert!(dark(r.px(50, 60)) && dark(r.px(249, 60)) && dark(r.px(150, 50)) && dark(r.px(150, 69)), "a 1 pt black border");
    assert_eq!(r.px(53, 53), [255, 255, 255], "a white inside");
    assert_eq!(r.px(220, 60), [255, 255, 255]);
    assert_eq!(r.px(251, 60), [255, 255, 255], "nothing outside");
    let (x0, y0, x1, y1) = r.ink_bounds(53, 53, 247, 67).expect("the text has ink inside the box");
    assert!(x0 >= 53 && x0 <= 58 && x1 < 100, "the text starts at the left and ends well before the box does: {:?}", (x0, y0, x1, y1));
    assert!(y0 >= 53 && y1 <= 67 && y1 - y0 >= 6, "and sits inside it: {:?}", (x0, y0, x1, y1));
    // The empty box (8 pt below, y 744..764, pixel rows 78..98) has a border and nothing inside.
    assert!(dark(r.px(50, 88)) && r.ink_bounds(53, 81, 247, 95).is_none());
}

#[test]
fn a_multi_line_value_is_wrapped_and_clipped_to_the_box() {
    let long = "word ".repeat(200);
    let f = field("m", FieldKind::Text { value: format!("first\nsecond\n{long}"), multiline: true }, 150.0, 40.0);
    let b = doc(vec![f, text("below", "")]).render().unwrap();
    let Some(r) = gs::render(&b, "form_px_multiline") else { return };
    // Box: x 50..200, y 752..792 (pixel rows 50..90). Text stays inside it; the box below (rows 98..118) has none.
    assert!(r.ink_bounds(52, 52, 198, 88).is_some());
    assert_eq!(r.ink_bounds(201, 40, 300, 90), None, "nothing past the right edge");
    assert_eq!(r.ink_bounds(52, 91, 198, 97), None, "nothing leaks out of the bottom");
    // Two lines at least: ink in two separate bands.
    let rows: Vec<usize> = (52..88).filter(|&y| (52..198).any(|x| dark(r.px(x, y)))).collect();
    assert!(rows.windows(2).any(|w| w[1] - w[0] > 1), "gaps between lines: {rows:?}");
}

#[test]
fn a_checked_box_differs_from_an_unchecked_one() {
    let b = doc(vec![checkbox("on", true), checkbox("off", false)]).render().unwrap();
    let Some(r) = gs::render(&b, "form_px_checkbox") else { return };
    // On: x 50..66, pixel rows 50..66. Off: 8 pt below, rows 74..90.
    assert!(dark(r.px(50, 58)) && dark(r.px(50, 82)), "both have the border");
    let (on, off) = (dark_count(&r, 52, 52, 64, 64), dark_count(&r, 52, 76, 64, 88));
    assert_eq!(off, 0);
    assert!(on >= 10, "the check mark has ink: {on}");
    let centre = |y0: usize| dark_count(&r, 56, y0 + 4, 62, y0 + 12);
    assert!(centre(50) > 0 && centre(74) == 0, "they differ around the centre");
}

#[test]
fn the_selected_radio_button_has_a_dot() {
    let b = doc(vec![radio("g", "a", false), radio("g", "b", true)]).render().unwrap();
    let Some(r) = gs::render(&b, "form_px_radio") else { return };
    // Circles of 16 pt at rows 50..66 and 74..90, centres (58, 58) and (58, 82).
    assert!(dark(r.px(51, 58)) && dark(r.px(51, 82)), "a circle");
    assert_eq!(r.px(50, 50), [255, 255, 255], "round, not square: the corner is empty");
    assert!(!dark(r.px(58, 58)), "the unselected button has no dot");
    assert!(dark(r.px(58, 82)), "the selected one has");
}

#[test]
fn a_drop_down_shows_its_option_and_an_arrow() {
    let b = doc(vec![dropdown("d", &["ABC", "def"], Some(0)), dropdown("none", &["a"], None)]).render().unwrap();
    let Some(r) = gs::render(&b, "form_px_dropdown") else { return };
    // Box x 50..250, rows 50..70; the arrow box is the right 18 pt inside the border: grey with a black triangle.
    assert!(dark(r.px(50, 60)) && dark(r.px(249, 60)));
    let grey = r.px(233, 52);
    assert!(grey[0] > 200 && grey[0] < 235 && grey[0] == grey[1] && grey[1] == grey[2], "{grey:?}");
    assert!(dark(r.px(240, 60)), "the arrow");
    assert!(!dark(r.px(240, 53)), "above the arrow");
    let (x0, _, x1, _) = r.ink_bounds(52, 52, 228, 68).expect("the selected option is drawn");
    assert!(x0 <= 56 && x1 < 90, "{x0} {x1}");
    // Nothing selected: the same box and arrow, no text.
    assert!(dark(r.px(240, 88)) && r.ink_bounds(53, 80, 228, 96).is_none());
}

// ---------------------------------------------------------------------------------------------------------
// Round trips
// ---------------------------------------------------------------------------------------------------------

#[test]
fn qpdf_reads_the_fields_back() {
    let b = sample().render().unwrap();
    check("qpdf_json", &b);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    let path = dir.join("form_roundtrip.pdf");
    std::fs::write(&path, &b).unwrap();
    let out = Command::new("qpdf").args(["--json", "--json-key=acroform", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = String::from_utf8_lossy(&out.stdout).into_owned();
    let compact: String = j.chars().filter(|c| !c.is_whitespace()).collect();
    for want in [
        r#""fullname":"name""#,
        r#""value":"u:Ann""#,
        r#""fullname":"notes""#,
        r#""fullname":"agree""#,
        r#""ischeckbox":true"#,
        r#""fullname":"size""#,
        r#""isradiobutton":true"#,
        r#""value":"/large""#,
        r#""fullname":"colour""#,
        r#""ischoice":true"#,
        r#""value":"u:green""#,
        r#""choices":["red","green","blue"]"#,
    ] {
        assert!(compact.contains(want), "qpdf does not report {want}:\n{j}");
    }
    assert_eq!(compact.matches(r#""fieldtype""#).count(), 6, "five fields, one with two widgets (qpdf lists a widget each)");
}

#[test]
fn pdfcpu_lists_the_same_fields_where_it_is_installed() {
    let b = sample().render().unwrap();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs/form_pdfcpu.pdf");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &b).unwrap();
    let out = match Command::new("pdfcpu").args(["form", "list"]).arg(&path).output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("pdfcpu not installed: skipping");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let t = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{t}{}", String::from_utf8_lossy(&out.stderr));
    for want in ["Textfield", "name", "Ann", "CheckBox", "agree", "RadioBGr.", "size", "large", "small,large", "ComboBox", "colour", "green", "red,green,blue"] {
        assert!(t.contains(want), "pdfcpu does not list {want}:\n{t}");
    }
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

fn min_cap(d: &Document) -> usize {
    let ok = |c: usize| with_cap(d, c).render().is_ok();
    let mut hi = 1usize << 16;
    while !ok(hi) {
        hi <<= 1;
        assert!(hi < 1 << 29, "never renders");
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
fn fields_are_charged_to_the_content_cap() {
    let build = |n: usize| {
        let mut d = Document::new();
        d.add_text("title", Font::Helvetica, 12.0);
        for i in 0..n {
            d.add_field(Field { tooltip: Some("a tooltip".into()), ..text(&format!("text{i}"), &"value ".repeat(20)) });
            d.add_field(checkbox(&format!("check{i}"), i % 2 == 0));
            d.add_field(radio(&format!("group{}", i % 3), &format!("e{i}"), false));
            d.add_field(dropdown(&format!("dd{i}"), &["one", "two", "three"], Some(1)));
            d.add_field(field(&format!("m{i}"), FieldKind::Text { value: "line\n".repeat(30), multiline: true }, 200.0, 60.0));
        }
        d
    };
    let (zero, forty) = (build(0), build(40));
    let (c0, c40) = (min_cap(&zero), min_cap(&forty));
    let grown = forty.render().unwrap().len() - zero.render().unwrap().len();
    assert!(c40 - c0 >= grown, "charged {} for {grown} written bytes", c40 - c0);
    // `TooLarge` while the fields are written, and not when the cap is exactly enough.
    assert!(matches!(with_cap(&forty, c40 - 1).render(), Err(Error::TooLarge(_))));
    with_cap(&forty, c40).render().unwrap();
    // Charged before it is written: a cap far below the cost fails at the first fields, with no allocation of
    // the whole form first.
    assert!(matches!(with_cap(&forty, c0 + 300).render(), Err(Error::TooLarge(_))));
}

#[test]
fn long_tooltips_are_charged_for_every_place_they_are_written() {
    let tip = format!("{}\u{4e2d}", "x".repeat(120));
    let build = |n: usize, radio_groups: bool| {
        let mut d = Document::new();
        d.add_text("title", Font::Helvetica, 12.0);
        for i in 0..n {
            let f = if radio_groups { radio(&format!("g{i}"), "e", false) } else { checkbox(&format!("c{i}"), false) };
            d.add_field(Field { tooltip: Some(tip.clone()), ..f });
        }
        d
    };
    for radio_groups in [false, true] {
        let (zero, many) = (build(0, radio_groups), build(100, radio_groups));
        let (c0, cn) = (min_cap(&zero), min_cap(&many));
        let grown = many.render().unwrap().len() - zero.render().unwrap().len();
        assert!(cn - c0 >= grown, "radio={radio_groups}: charged {} for {grown} written bytes", cn - c0);
    }
}

#[test]
fn big_values_are_charged_by_their_length() {
    let big = |n: usize| doc((0..n).map(|i| Field { width: 100.0, height: 10.0, ..text(&format!("t{i}"), &"\u{4e2d}".repeat(20_000)) }).collect());
    let (one, ten) = (big(1), big(10));
    let grown = ten.render().unwrap().len() - one.render().unwrap().len();
    // Each value is 60 000 bytes of UTF-8 and 80 000 hex digits of UTF-16BE in the file.
    assert!(grown > 9 * 80_000);
    assert!(min_cap(&ten) - min_cap(&one) >= grown);
}

#[test]
fn a_thousand_fields_in_ten_thousand_pages_stay_bounded() {
    let mut d = Document::new();
    for i in 0..10_000 {
        if i > 0 {
            d.add_page_break();
        }
        if i % 10 == 0 {
            d.add_field(Field { width: 100.0, height: 20.0, ..text(&format!("f{i}"), "x") });
        }
    }
    let t = std::time::Instant::now();
    let b = d.render().unwrap();
    assert!(t.elapsed().as_secs() < 120, "took {:?}", t.elapsed());
    let f = load(&b);
    assert_eq!(f.get_pages().len(), 10_000);
    assert_eq!(top_fields(&f).len(), 1000);
    assert_eq!(page_annots(&f, 9_991).len(), 1);
    assert!(page_annots(&f, 9_992).is_empty());
    assert!(b.len() < 60 << 20, "{} bytes", b.len());
}

#[test]
fn a_small_cap_fails_a_large_form() {
    let d = doc((0..300).map(|i| Field { height: 10.0, ..text(&format!("t{i}"), &"x".repeat(200)) }).collect());
    let mut l = Limits::default();
    l.max_content_bytes = 20_000;
    let mut x = d.clone();
    x.set_limits(l).unwrap();
    assert!(matches!(x.render(), Err(Error::TooLarge(_))));
    d.render().unwrap();
}

// ---------------------------------------------------------------------------------------------------------
// PDF/UA and PDF/A
// ---------------------------------------------------------------------------------------------------------

fn ua() -> (Document, FontId) {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    let mut m = Metadata::default();
    m.title = Some("ABC form".into());
    m.language = Some("en-GB".into());
    d.set_metadata(m).unwrap();
    d.set_pdfua(Some(PdfuaLevel::Ua2));
    (d, f)
}

fn tip(f: Field) -> Field {
    Field { tooltip: Some("A description".into()), ..f }
}

fn validated(name: &str, d: &Document) -> Vec<u8> {
    let b = d.render().unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut errs = common::arlington_without_fonts(&b);
    errs.extend(common::content::content_errors(&b));
    assert!(errs.is_empty(), "{name}: {errs:#?}");
    common::qpdf_check(&format!("form_{name}"), &b);
    let failed = verapdf::validate(&b, "ua2", &format!("form_{name}_ua2"));
    assert!(failed.is_empty(), "{name}: veraPDF ua2: {failed:#?}");
    assert_eq!(b, d.render().unwrap(), "{name}: renders differ");
    b
}

#[test]
fn a_tagged_form_has_a_form_element_and_an_object_reference_per_widget() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 14.0);
    d.heading_last(1).unwrap();
    d.add_field(tip(checkbox("agree", true)));
    d.add_text("ABC", f, 12.0);
    d.add_field(tip(radio("size", "small", false)));
    d.add_field(tip(radio("size", "large", true)));
    d.add_field(Field { required: true, read_only: true, ..tip(checkbox("other", false)) });
    let b = validated("ua", &d);
    let doc = load(&b);
    let kids = common::document_children(&doc);
    let kinds: Vec<&str> = kids.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(kinds, ["H1", "Form", "P", "Form", "Form", "Form"], "Form elements in reading order");
    let refs = common::objr_refs(&doc);
    assert_eq!(refs.len(), 4);
    assert!(refs.iter().all(|r| r.1 == "Form"));
    let page = doc.get_pages()[&1];
    let pt = common::parent_tree_elements(&doc);
    for (id, w) in page_annots(&doc, 1) {
        let r = refs.iter().find(|r| r.2 == id).expect("every widget has an OBJR");
        assert_eq!(r.3, page);
        assert_eq!(nm(&w, "Subtype"), "Widget");
        let key = int(&w, "StructParent");
        assert_eq!(pt[&key], r.0, "the parent tree maps the widget to its Form element");
        assert!(w.get(b"TU").is_ok() && w.get(b"Contents").is_ok(), "a description for the widget");
        assert_eq!(int(&w, "F"), 4);
    }
    // One element per widget: the reading order is the order of the form.
    let order: Vec<ObjectId> = kids.iter().filter(|(_, s)| s == "Form").map(|(id, _)| *id).collect();
    let widget_order: Vec<ObjectId> = page_annots(&doc, 1).iter().map(|(id, _)| *id).collect();
    let by_widget: Vec<ObjectId> = widget_order.iter().map(|w| refs.iter().find(|r| r.2 == *w).unwrap().0).collect();
    assert_eq!(order, by_widget);
}

#[test]
fn tagged_forms_across_pages_validate() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    for i in 0..40 {
        d.add_field(Field { width: 100.0, height: 100.0, ..tip(checkbox(&format!("c{i}"), i % 2 == 0)) });
        d.add_field(tip(radio("g", &format!("e{i}"), i == 7)));
    }
    d.add_field(Field { width: 100.0, height: 100.0, ..tip(radio("h", "x", false)) });
    let b = validated("ua_pages", &d);
    let doc = load(&b);
    assert!(doc.get_pages().len() >= 3);
    assert_eq!(common::objr_refs(&doc).len(), 81);
}

#[test]
fn a_tagged_form_with_annotations_links_and_images() {
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.annotate_last(AnnotKind::Highlight, "marked").unwrap();
    d.add_field(tip(checkbox("c", true)));
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 50.0);
    d.alt_last("a gradient").unwrap();
    d.annotate_last(AnnotKind::Note, "n").unwrap();
    d.add_field(tip(radio("g", "a", false)));
    let b = validated("ua_mixed", &d);
    let doc = load(&b);
    let mut kinds: Vec<String> = common::objr_refs(&doc).into_iter().map(|r| r.1).collect();
    kinds.sort();
    assert_eq!(kinds, ["Annot", "Annot", "Form", "Form", "Link"]);
    // Keys are unique across pages, links, annotations and widgets.
    let keys: BTreeSet<i64> = page_annots(&doc, 1).iter().map(|(_, a)| int(a, "StructParent")).collect();
    assert_eq!(keys.len(), 5);
}

#[test]
fn a_tagged_field_without_a_tooltip_is_refused() {
    for f in [checkbox("c", false), radio("g", "a", false)] {
        let (mut d, _) = ua();
        d.add_field(f);
        let m = match d.render() {
            Err(Error::BadPdfUa(m)) => m,
            other => panic!("{:?}", other.map(|b| b.len())),
        };
        assert!(m.contains("block 0") && m.contains("tooltip"), "{m}");
    }
    // With a tooltip it renders; with PDF/UA off the tooltip is optional.
    let (mut d, _) = ua();
    d.add_field(tip(checkbox("c", false)));
    d.render().unwrap();
    d.set_pdfua(None);
    d.add_field(checkbox("d", false));
    d.render().unwrap();
}

#[test]
fn a_tagged_text_field_or_drop_down_is_refused() {
    // Their text is drawn and typed in the built-in Helvetica, which PDF/UA requires to be embedded.
    for f in [tip(text("t", "")), tip(text("t", "ABC")), tip(dropdown("d", &["a"], None)), tip(field("m", FieldKind::Text { value: String::new(), multiline: true }, 100.0, 50.0))] {
        let (mut d, _) = ua();
        d.add_field(tip(checkbox("ok", false)));
        d.add_field(f);
        let m = match d.render() {
            Err(Error::BadPdfUa(m)) => m,
            other => panic!("{:?}", other.map(|b| b.len())),
        };
        assert!(m.contains("block 1") && m.contains("Helvetica"), "{m}");
        d.set_pdfua(None);
        d.render().unwrap();
    }
}

#[test]
fn a_field_error_comes_before_a_ua_error() {
    let (mut d, _) = ua();
    d.add_field(text("bad.name", ""));
    assert!(matches!(d.render(), Err(Error::BadField(_))));
}

#[test]
fn a_form_in_pdfa_mode_is_refused() {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_text(TEXT, f, 12.0);
    d.render().unwrap();
    for fld in [text("t", ""), checkbox("c", false), radio("g", "a", false), dropdown("d", &["a"], None)] {
        let mut x = d.clone();
        x.add_field(fld);
        let m = match x.render() {
            Err(Error::BadPdfa(m)) => m,
            other => panic!("{:?}", other.map(|b| b.len())),
        };
        assert!(m.contains("block 1") && m.contains("field") && m.contains("Helvetica") && m.contains("embedded"), "{m}");
        // Off again: it renders.
        x.set_pdfa(None);
        x.render().unwrap();
    }
    // Both modes: PDF/A names the field first.
    let (mut u, _) = ua();
    u.set_pdfa(Some(PdfaLevel::A4));
    u.add_field(tip(checkbox("c", false)));
    assert!(matches!(u.render(), Err(Error::BadPdfa(_))));
}

// ---------------------------------------------------------------------------------------------------------
// The checker itself
// ---------------------------------------------------------------------------------------------------------

/// Replaces `from` with `to` (the same length, so the xref stays valid) in the first place it occurs.
fn patch(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let at = bytes.windows(from.len()).position(|w| w == from.as_bytes()).unwrap_or_else(|| panic!("{from} not in the file"));
    let mut out = bytes.to_vec();
    out[at..at + from.len()].copy_from_slice(to.as_bytes());
    out
}

#[test]
fn the_checker_sees_violations_in_merged_widgets_and_appearances() {
    let good = sample().render().unwrap();
    assert_eq!(common::arlington_errors(&good), Vec::<String>::new());
    for (from, to, expect) in [
        ("/FT /Tx", "/FT /Ty", "FT"),
        ("/Subtype /Widget", "/Subtype /Widgex", "Subtype"),
        ("/DA (/Helv 12 Tf 0 g)", "/Da (/Helv 12 Tf 0 g)", "Da"),
        ("/Type /Annot /Subtype /Widget", "/Type /Annox /Subtype /Widget", "Type"),
        ("/Ff 49152", "/Ff 65536", "Ff"),
    ] {
        let bad = patch(&good, from, to);
        let errs = common::arlington_errors(&bad);
        assert!(errs.iter().any(|e| e.contains(expect)), "patching `{from}` should be reported ({expect}); got {errs:?}");
    }
    // A form XObject without its `Resources` is reported,.
    let errs = common::arlington_errors(&patch(&good, "/Resources << /Font", "/Resourcex << /Font"));
    assert!(errs.iter().any(|e| e.contains("Resourcex")), "{errs:?}");
}

#[test]
fn nothing_in_the_sample_is_unreached_by_the_checker() {
    // The merged-model rule must not hide an object from the walk: every object is reached.
    let errs = common::arlington_errors(&sample().render().unwrap());
    assert!(errs.iter().all(|e| !e.contains("not reachable")), "{errs:?}");
}

// ---------------------------------------------------------------------------------------------------------
// List box, push button, signature field
// ---------------------------------------------------------------------------------------------------------

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn listbox(name: &str, options: &[&str], selected: &[usize], multi_select: bool) -> Field {
    field(name, FieldKind::ListBox { options: strs(options), selected: selected.to_vec(), multi_select }, 150.0, 60.0)
}

fn button(name: &str, caption: &str, action: ButtonAction) -> Field {
    field(name, FieldKind::PushButton { caption: caption.into(), action }, 120.0, 24.0)
}

fn signature(name: &str) -> Field {
    field(name, FieldKind::Signature, 200.0, 50.0)
}

/// One of every new kind, in this order: single list box, multi-select list box, four buttons, signature.
fn new_kind_fields() -> Vec<Field> {
    vec![
        Field { tooltip: Some("Pick a size".into()), ..listbox("sizes", &["S", "M", "L", "XL"], &[1], false) },
        Field { required: true, ..listbox("extras", &["Gift wrap", "Card", "Rush", "Insure"], &[2, 0], true) },
        button("send", "Send (now)", ButtonAction::Submit { url: "https://example.com/form?a=1&b=2".into() }),
        button("clear", "Clear", ButtonAction::Reset),
        button("help", "Help", ButtonAction::Uri { uri: "https://example.com/help".into() }),
        Field { read_only: true, ..button("noop", "Nothing", ButtonAction::None) },
        Field { required: true, tooltip: Some("Sign here".into()), ..signature("sig") },
    ]
}

fn new_kinds() -> Document {
    let mut d = Document::new();
    d.add_text("Order form", Font::Helvetica, 12.0);
    for f in new_kind_fields() {
        d.add_field(f);
    }
    d
}

/// Content-stream conformance and `qpdf --check`. The Arlington models of a push button, a signature field, an
/// action and `/MK` are not vendored (see `tests/arlington/SOURCE.txt`), so these files are not walked against them.
fn check_new(name: &str, bytes: &[u8]) {
    let errs = common::content::content_errors(bytes);
    assert!(errs.is_empty(), "{name}: {errs:#?}");
    common::qpdf_check(&format!("form_{name}"), bytes);
}

fn dict<'a>(d: &'a lopdf::Document, a: &'a Dictionary, k: &str) -> &'a Dictionary {
    deref(d, a.get(k.as_bytes()).unwrap_or_else(|_| panic!("no /{k}"))).as_dict().unwrap()
}

#[test]
fn the_new_kinds_are_valid_and_have_the_right_types_and_flags() {
    let b = new_kinds().render().unwrap();
    check_new("new_kinds", &b);
    let d = load(&b);
    let tops = top_fields(&d);
    assert_eq!(tops.len(), 7);
    let t = |n: usize| &tops[n].1;
    // Single list box: a choice field, not a combo (bit 18), not multi-select (bit 22), top index 0, /V a string.
    assert_eq!((nm(t(0), "FT"), int(t(0), "Ff")), ("Ch".into(), 0));
    assert_eq!(s(t(0).get(b"T").unwrap()), b"sizes");
    assert_eq!(t(0).get(b"Opt").unwrap().as_array().unwrap().iter().map(s).collect::<Vec<_>>(), [b"S".to_vec(), b"M".to_vec(), b"L".to_vec(), b"XL".to_vec()]);
    assert_eq!(int(t(0), "TI"), 0);
    assert_eq!(s(t(0).get(b"V").unwrap()), b"M");
    assert_eq!(t(0).get(b"I").unwrap().as_array().unwrap().iter().map(|o| o.as_i64().unwrap()).collect::<Vec<_>>(), [1]);
    assert_eq!(s(t(0).get(b"TU").unwrap()), b"Pick a size");
    // Multi-select: bit 22 and required (bit 2), /I ascending, /V the matching strings.
    assert_eq!((nm(t(1), "FT"), int(t(1), "Ff")), ("Ch".into(), (1 << 21) | 2));
    assert_eq!(t(1).get(b"I").unwrap().as_array().unwrap().iter().map(|o| o.as_i64().unwrap()).collect::<Vec<_>>(), [0, 2]);
    assert_eq!(t(1).get(b"V").unwrap().as_array().unwrap().iter().map(s).collect::<Vec<_>>(), [b"Gift wrap".to_vec(), b"Rush".to_vec()]);
    // Push buttons: /Btn with the pushbutton bit (17), caption in /MK.
    for (n, caption) in [(2, "Send (now)"), (3, "Clear"), (4, "Help"), (5, "Nothing")] {
        assert_eq!(nm(t(n), "FT"), "Btn");
        assert_eq!(int(t(n), "Ff") & (1 << 16), 1 << 16, "pushbutton flag of field {n}");
        assert_eq!(int(t(n), "Ff") & !(1 << 16), if n == 5 { 1 } else { 0 });
        assert_eq!(s(dict(&d, t(n), "MK").get(b"CA").unwrap()), caption.as_bytes());
        assert!(t(n).get(b"V").is_err());
    }
    // Actions.
    let send = dict(&d, t(2), "A");
    assert_eq!(nm(send, "S"), "SubmitForm");
    let target = dict(&d, send, "F");
    assert_eq!(nm(target, "FS"), "URL");
    assert_eq!(s(target.get(b"F").unwrap()), b"https://example.com/form?a=1&b=2");
    assert_eq!(int(send, "Flags"), 4, "ExportFormat: HTML form encoding");
    assert_eq!(nm(dict(&d, t(3), "A"), "S"), "ResetForm");
    let uri = dict(&d, t(4), "A");
    assert_eq!((nm(uri, "S"), s(uri.get(b"URI").unwrap())), ("URI".into(), b"https://example.com/help".to_vec()));
    assert!(t(5).get(b"A").is_err());
    // Signature: /Sig, unsigned, with an appearance, and the form has no /SigFlags.
    assert_eq!((nm(t(6), "FT"), int(t(6), "Ff")), ("Sig".into(), 2));
    assert!(t(6).get(b"V").is_err() && t(6).get(b"Lock").is_err() && t(6).get(b"SV").is_err());
    assert!(acroform(&d).get(b"SigFlags").is_err());
    assert_eq!(s(t(6).get(b"TU").unwrap()), b"Sign here");
    // Placed like an image: left margin, going down, 8 pt apart (the 12 pt text line sits above).
    let r = rect(&d, t(6));
    assert!(near(r[0], 50.0) && near(r[2] - r[0], 200.0) && near(r[3] - r[1], 50.0), "{r:?}");
    let r5 = rect(&d, t(5));
    assert!(near(r5[1] - 8.0, r[3]), "{r5:?} {r:?}");
    // Every widget has an appearance stream with a BBox of its size.
    for (id, w) in page_annots(&d, 1) {
        let ap = deref(&d, dict(&d, &w, "AP").get(b"N").unwrap()).as_stream().unwrap_or_else(|_| panic!("{id:?} has no appearance"));
        let rr = rect(&d, &w);
        assert_eq!(nums(&d, ap.dict.get(b"BBox").unwrap()), [0.0, 0.0, rr[2] - rr[0], rr[3] - rr[1]]);
    }
}

#[test]
fn a_selection_round_trips_through_qpdf() {
    let b = new_kinds().render().unwrap();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs/form_new_kinds_json.pdf");
    std::fs::write(&path, &b).unwrap();
    let out = Command::new("qpdf").args(["--json", "--json-key=acroform", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let j = String::from_utf8_lossy(&out.stdout).into_owned();
    let compact: String = j.chars().filter(|c| !c.is_whitespace()).collect();
    for want in [
        r#""fullname":"sizes""#,
        r#""fullname":"extras""#,
        r#""fullname":"send""#,
        r#""fullname":"sig""#,
        // qpdf 12 reports no `ispushbutton`; the pushbutton bit (17) shows in the field flags.
        r#""fieldflags":65536"#,
        r#""choices":["S","M","L","XL"]"#,
        r#""value":"u:M""#,
    ] {
        assert!(compact.contains(want), "qpdf does not report {want}:\n{j}");
    }
    assert_eq!(compact.matches(r#""fieldtype":"/Ch""#).count(), 2);
    assert_eq!(compact.matches(r#""fieldtype":"/Btn""#).count(), 4);
    assert_eq!(compact.matches(r#""fieldtype":"/Sig""#).count(), 1);
}

#[test]
fn no_script_is_ever_written() {
    let mut everything = new_kinds();
    everything.add_field(button("js", "javascript:alert(1)", ButtonAction::Uri { uri: "https://example.com/".into() }));
    let b = everything.render().unwrap();
    let t = String::from_utf8_lossy(&b);
    for k in ["/JavaScript", "/JS", "/AA", "/Launch", "/ImportData", "/Rendition", "/GoToR"] {
        assert!(!t.contains(k), "{k}");
    }
    let d = load(&b);
    let mut subtypes = BTreeSet::new();
    for (_, o) in &d.objects {
        if let Ok(a) = o.as_dict().and_then(|x| x.get(b"A")).and_then(|a| a.as_dict()) {
            subtypes.insert(nm(a, "S"));
        }
    }
    assert_eq!(subtypes, BTreeSet::from(["SubmitForm".to_string(), "ResetForm".to_string(), "URI".to_string()]));
}

#[test]
fn hostile_and_invalid_input_is_refused_with_a_bad_field_error() {
    let many: Vec<String> = (0..257).map(|i| format!("o{i}")).collect();
    let long_url = format!("https://example.com/{}", "a".repeat(2048));
    let cases: Vec<(Field, &str)> = vec![
        (button("b", "Go", ButtonAction::Uri { uri: "javascript:alert(1)".into() }), "scheme"),
        (button("b", "Go", ButtonAction::Uri { uri: "JavaScript:alert(1)".into() }), "scheme"),
        (button("b", "Go", ButtonAction::Uri { uri: "file:///etc/passwd".into() }), "scheme"),
        (button("b", "Go", ButtonAction::Uri { uri: "data:text/html;base64,AAAA".into() }), "scheme"),
        (button("b", "Go", ButtonAction::Uri { uri: "https://example.com/a b".into() }), "0x20"),
        (button("b", "Go", ButtonAction::Uri { uri: "https://example.com/\u{e9}".into() }), "byte"),
        (button("b", "Go", ButtonAction::Uri { uri: String::new() }), "bytes"),
        (button("b", "Go", ButtonAction::Uri { uri: "https:".into() }), "nothing after"),
        (button("b", "Go", ButtonAction::Submit { url: "javascript:alert(1)".into() }), "scheme"),
        (button("b", "Go", ButtonAction::Submit { url: "file:///etc/passwd".into() }), "scheme"),
        (button("b", "Go", ButtonAction::Submit { url: "mailto:a@example.com".into() }), "http or https"),
        (button("b", "Go", ButtonAction::Submit { url: "ftp://example.com/".into() }), "scheme"),
        (button("b", "Go", ButtonAction::Submit { url: long_url }), "bytes"),
        (button("b", "Go\nnow", ButtonAction::None), "U+000A"),
        (button("b", "Go\tnow", ButtonAction::None), "U+0009"),
        (button("b", "Go\u{0}", ButtonAction::None), "U+0000"),
        (button("b", "Go\u{7f}", ButtonAction::None), "U+007F"),
        (button("b", "", ButtonAction::None), "caption"),
        (button("b", "   ", ButtonAction::None), "blank"),
        (button("b", &"x".repeat(129), ButtonAction::None), "caption"),
        (field("l", FieldKind::ListBox { options: many, selected: vec![], multi_select: false }, 100.0, 50.0), "257 options"),
        (field("l", FieldKind::ListBox { options: vec![], selected: vec![], multi_select: false }, 100.0, 50.0), "0 options"),
        (field("l", FieldKind::ListBox { options: vec!["a".into(), "a".into()], selected: vec![], multi_select: false }, 100.0, 50.0), "repeats"),
        (field("l", FieldKind::ListBox { options: vec!["a\nb".into()], selected: vec![], multi_select: false }, 100.0, 50.0), "U+000A"),
        (listbox("l", &["a", "b", "c"], &[1, 1], true), "twice"),
        (listbox("l", &["a", "b", "c"], &[0, 1, 2, 0], true), "repeated"),
        (listbox("l", &["a", "b", "c"], &[3], true), "out of range"),
        (listbox("l", &["a", "b", "c"], &[usize::MAX], false), "out of range"),
        (listbox("l", &["a", "b", "c"], &[0, 1], false), "not multi-select"),
        (Field { width: 7.0, ..signature("s") }, "width"),
        (Field { height: 701.0, ..signature("s") }, "height"),
        (Field { tooltip: Some(String::new()), ..signature("s") }, "tooltip"),
        (signature("a.b"), "name"),
        (signature(""), "name"),
    ];
    for (f, want) in cases {
        let what = format!("{:?}", f.kind);
        let m = bad(&doc(vec![f]));
        assert!(m.contains("block 0") && m.contains(want), "{what}: {m}");
    }
    // A name shared by a signature field and a text field, in either order, or by a button and a radio group.
    for (a, b) in [(signature("x"), text("x", "")), (text("x", ""), signature("x")), (button("x", "Go", ButtonAction::None), listbox("x", &["a"], &[], false))] {
        let m = bad(&doc(vec![a, b]));
        assert!(m.contains("block 1") && m.contains("used by another field"), "{m}");
    }
    let m = bad(&doc(vec![radio("x", "a", false), signature("x")]));
    assert!(m.contains("radio group"), "{m}");
    // A mailto address is a valid Uri action, as it is a valid link target.
    doc(vec![button("b", "Mail", ButtonAction::Uri { uri: "mailto:a@example.com".into() })]).render().unwrap();
    // The limits themselves are valid.
    let max: Vec<String> = (0..256).map(|i| format!("{i:0>256}")).collect();
    let all: Vec<usize> = (0..256).collect();
    doc(vec![field("l", FieldKind::ListBox { options: max, selected: all, multi_select: true }, 400.0, 600.0)]).render().unwrap();
    doc(vec![button("b", &"x".repeat(128), ButtonAction::Submit { url: format!("https://e.com/{}", "a".repeat(2048 - 14)) })]).render().unwrap();
}

#[test]
fn a_caption_outside_winansi_is_drawn_as_a_question_mark() {
    let b = doc(vec![button("b", "OK \u{4e2d}\u{20ac}", ButtonAction::None)]).render().unwrap();
    let d = load(&b);
    let (_, f) = &top_fields(&d)[0];
    let ap = deref(&d, dict(&d, f, "AP").get(b"N").unwrap());
    let content = stream_text(&d, ap);
    assert!(content.contains("(OK ??) Tj"), "{content}");
}

#[test]
fn a_push_button_shows_its_caption_and_a_list_box_highlights_its_selection() {
    let b = doc(vec![
        field("ok", FieldKind::PushButton { caption: "OK".into(), action: ButtonAction::None }, 120.0, 24.0),
        listbox("l", &["ABC", "DEF", "GHI", "JKL", "MNO"], &[1], false),
        listbox("none", &["ABC", "DEF"], &[], false),
    ])
    .render()
    .unwrap();
    let Some(r) = gs::render(&b, "form_px_new_kinds") else { return };
    // Button: x 50..170, pixel rows 50..74. Grey face, centred dark caption of about 17 pt.
    let face = r.px(60, 62);
    assert!(face[0] > 170 && face[0] < 210 && face[0] == face[1] && face[1] == face[2], "{face:?}");
    assert_eq!(dark_count(&r, 54, 54, 94, 70), 0, "nothing left of the caption");
    assert_eq!(dark_count(&r, 126, 54, 166, 70), 0, "nothing right of it");
    let cols: Vec<usize> = (94..126).filter(|&x| dark_count(&r, x, 54, x + 1, 70) > 0).collect();
    assert!(dark_count(&r, 94, 54, 126, 70) >= 15, "the caption has ink");
    let (lo, hi) = (*cols.first().unwrap(), *cols.last().unwrap());
    assert!(((lo + hi) as f32 / 2.0 - 110.0).abs() < 4.0, "centred: {lo}..{hi}");
    // List box: x 50..200, rows 82..142 (8 pt below the button). Row k of the 4 that fit is 14 pt: row 1 is 97..111.
    let hl = r.px(190, 104);
    assert!(hl[2] > 230 && hl[0] < 170 && hl[1] > 170, "the selected row is blue: {hl:?}");
    assert_eq!(r.px(190, 90), [255, 255, 255], "the first row is not");
    assert_eq!(r.px(190, 118), [255, 255, 255], "nor the third");
    assert!(dark_count(&r, 53, 98, 80, 110) >= 10, "the selected option's text is drawn on it");
    assert!(dark_count(&r, 53, 84, 80, 96) >= 10, "and the others'");
    // The empty selection: no band anywhere in the second list box (rows 150..210).
    assert!((153..207).all(|y| r.px(190, y) == [255, 255, 255]), "nothing is highlighted");
}

#[test]
fn a_signature_field_is_an_empty_dashed_box() {
    let b = doc(vec![signature("sig")]).render().unwrap();
    let d = load(&b);
    let (_, f) = &top_fields(&d)[0];
    let ap = deref(&d, dict(&d, f, "AP").get(b"N").unwrap());
    let st = ap.as_stream().unwrap();
    assert!(st.dict.get(b"Resources").unwrap().as_dict().unwrap().is_empty(), "it draws no text, so it names no font");
    let Some(r) = gs::render(&b, "form_px_signature") else { return };
    // Box x 50..250, rows 50..100: ink on the border, white inside, and the border is dashed (gaps).
    let top: Vec<bool> = (52..248).map(|x| r.ink(x, 50)).collect();
    assert!(top.iter().any(|&b| b) && top.iter().any(|&b| !b), "a dashed top edge");
    assert!((52..98).all(|y| (52..248).all(|x| r.px(x, y) == [255, 255, 255])), "empty inside");
}

#[test]
fn a_document_with_every_kind_of_field_is_valid() {
    let mut d = sample();
    for f in new_kind_fields() {
        d.add_field(f);
    }
    check_new("every_kind", &d.render().unwrap());
}

#[test]
fn the_new_kinds_in_encrypted_files_are_encrypted_and_decrypt_to_the_same_form() {
    let mut d = new_kinds();
    d.set_encryption(Some(Encryption::new("secret", "owner", Permissions::ALL))).unwrap();
    let b = d.render().unwrap();
    let t = String::from_utf8_lossy(&b);
    for clear in ["https://example.com/help", "Send (now)", "Gift wrap", "Sign here", "ResetForm"] {
        assert!(!t.contains(clear) || clear == "ResetForm", "{clear} is in the clear");
    }
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    let (enc, dec) = (dir.join("form_new_kinds_enc.pdf"), dir.join("form_new_kinds_dec.pdf"));
    std::fs::write(&enc, &b).unwrap();
    let r = Command::new("qpdf").args(["--check", "--password=secret", enc.to_str().unwrap()]).output().unwrap();
    assert!(r.status.success(), "{}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
    let r = Command::new("qpdf").args(["--decrypt", "--password=secret", enc.to_str().unwrap(), dec.to_str().unwrap()]).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let plain = load(&std::fs::read(&dec).unwrap());
    let tops = top_fields(&plain);
    assert_eq!(tops.len(), 7);
    assert_eq!(s(tops[0].1.get(b"V").unwrap()), b"M");
    assert_eq!(s(dict(&plain, &tops[2].1, "MK").get(b"CA").unwrap()), b"Send (now)");
    assert_eq!(s(dict(&plain, dict(&plain, &tops[2].1, "A"), "F").get(b"F").unwrap()), b"https://example.com/form?a=1&b=2");
    assert_eq!(nm(&tops[6].1, "FT"), "Sig");
    // The appearance streams are encrypted too: the caption is not in the raw bytes, and decrypted it is.
    let ap = deref(&plain, dict(&plain, &tops[2].1, "AP").get(b"N").unwrap());
    assert!(stream_text(&plain, ap).contains("(Send \\(now\\)) Tj"));
}

#[test]
fn the_new_kinds_in_pdf_ua_and_pdf_a_modes() {
    // PDF/UA: a list box and a push button draw their text in the unembedded Helvetica: refused, like a text field.
    for f in [tip(listbox("l", &["a"], &[], false)), tip(button("b", "Go", ButtonAction::Reset))] {
        let (mut d, _) = ua();
        d.add_field(tip(checkbox("ok", false)));
        d.add_field(f);
        let m = match d.render() {
            Err(Error::BadPdfUa(m)) => m,
            other => panic!("{:?}", other.map(|b| b.len())),
        };
        assert!(m.contains("block 1") && m.contains("Helvetica"), "{m}");
        d.set_pdfua(None);
        d.render().unwrap();
    }
    // An unsigned signature field draws no text, so it is allowed with a tooltip, and passes veraPDF and Arlington.
    let (mut d, f) = ua();
    d.add_text(TEXT, f, 12.0);
    d.add_field(tip(signature("sig")));
    let b = d.render().unwrap();
    check_new("ua_signature", &b);
    let failed = verapdf::validate(&b, "ua2", "form_ua_signature_ua2");
    assert!(failed.is_empty(), "veraPDF ua2: {failed:#?}");
    let doc = load(&b);
    assert_eq!(common::objr_refs(&doc).iter().filter(|r| r.1 == "Form").count(), 1);
    // Without a tooltip it is refused, like every field.
    let (mut d, _) = ua();
    d.add_field(signature("sig"));
    match d.render() {
        Err(Error::BadPdfUa(m)) => assert!(m.contains("block 0") && m.contains("tooltip"), "{m}"),
        other => panic!("{:?}", other.map(|b| b.len())),
    }
    // PDF/A: every field is refused, the new kinds too.
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.set_pdfa(Some(PdfaLevel::A4));
    d.add_text(TEXT, f, 12.0);
    for fld in [listbox("l", &["a"], &[0], false), button("b", "Go", ButtonAction::None), signature("s")] {
        let mut x = d.clone();
        x.add_field(fld);
        match x.render() {
            Err(Error::BadPdfa(m)) => assert!(m.contains("block 1") && m.contains("field"), "{m}"),
            other => panic!("{:?}", other.map(|b| b.len())),
        }
    }
}

#[test]
fn the_new_kinds_count_toward_the_content_cap() {
    let options: Vec<String> = (0..256).map(|i| format!("{i:0>256}")).collect();
    let big = |n: usize| {
        let mut d = Document::new();
        for i in 0..n {
            d.add_field(field(&format!("l{i}"), FieldKind::ListBox { options: options.clone(), selected: vec![1], multi_select: false }, 400.0, 600.0));
        }
        d
    };
    big(2).render().unwrap();
    let mut capped = big(2);
    let mut l = Limits::default();
    l.max_content_bytes = 100_000;
    capped.set_limits(l).unwrap();
    assert!(matches!(capped.render(), Err(Error::TooLarge(_))), "the options of a list box count toward the cap");
}
