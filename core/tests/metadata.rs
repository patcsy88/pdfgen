//! Document metadata (`Metadata`, `Timestamp`, `Document::set_metadata`): validation, the Info dictionary, the
//! XMP stream and the catalog entries, read back with lopdf.

use pdfgen_core::{Block, Document, Error, Font, Image, Metadata, Table, Timestamp};
use std::path::PathBuf;
use std::process::Command;

mod common;

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");

fn ts(s: &str) -> Timestamp {
    Timestamp::parse(s).unwrap()
}

/// A document with built-in fonts, an image, a table and two pages. No custom font: the vendored Arlington
/// models have no `Type0`, so a PDF with one cannot go through `common::assert_conformant`
/// (see `metadata_follows_the_objects_of_a_custom_font`).
fn base() -> Document {
    let mut d = Document::new();
    d.add_text("Hello", Font::Helvetica, 12.0);
    d.add_image(Image::rgb(1, 1, vec![1, 2, 3]).unwrap(), 50.0);
    d.add_table(Table { column_widths: vec![80.0, 80.0], header: Some(vec!["a".into(), "b".into()]), rows: vec![vec!["c".into(), "d".into()]], font_size: 10.0 });
    d.add_page_break();
    d.add_text("page two", Font::Courier, 10.0);
    d
}

fn full() -> Metadata {
    let mut m = Metadata::default();
    m.title = Some("T".into());
    m.author = Some("A".into());
    m.subject = Some("S".into());
    m.keywords = Some("k".into());
    m.creator = Some("C".into());
    m.producer = Some("P".into());
    m.language = Some("en-GB".into());
    m.created = Some(ts("2026-11-29T14:45:26+08:00"));
    m.modified = Some(ts("2026-11-29T06:45:26Z"));
    m
}

fn text_field(m: &mut Metadata, i: usize) -> &mut Option<String> {
    match i {
        0 => &mut m.title,
        1 => &mut m.author,
        2 => &mut m.subject,
        3 => &mut m.keywords,
        4 => &mut m.creator,
        5 => &mut m.producer,
        _ => unreachable!(),
    }
}

fn try_set(f: impl FnOnce(&mut Metadata)) -> Result<(), Error> {
    let mut m = Metadata::default();
    f(&mut m);
    Document::new().set_metadata(m)
}

fn bad(r: Result<(), Error>) -> bool {
    matches!(r, Err(Error::BadMetadata(_)))
}

fn with_meta(m: Metadata) -> Vec<u8> {
    let mut d = base();
    d.set_metadata(m).unwrap();
    d.render().unwrap()
}

/// Writes the PDF where the other core tests do, requires zero Arlington-model violations (the `Metadata` and
/// `DocInfo` models are vendored for this) and `qpdf --check` exit 0.
fn check(name: &str, bytes: &[u8]) {
    common::assert_conformant(&format!("metadata_{name}"), bytes);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("metadata_{name}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let r = Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check failed for {name}: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
}

fn find(hay: &[u8], needle: &str) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle.as_bytes())
}

/// The one XMP packet in the file, from `<?xpacket begin` to `<?xpacket end="r"?>`.
fn packet(bytes: &[u8]) -> String {
    let start = find(bytes, "<?xpacket begin").expect("packet start");
    let end_tag = "<?xpacket end=\"r\"?>";
    let end = start + find(&bytes[start..], end_tag).expect("packet end") + end_tag.len();
    assert!(find(&bytes[end..], "<?xpacket").is_none(), "one packet only");
    String::from_utf8(bytes[start..end].to_vec()).expect("packet is UTF-8")
}

fn load(bytes: &[u8]) -> lopdf::Document {
    lopdf::Document::load_mem(bytes).expect("lopdf loads the PDF")
}

fn catalog(doc: &lopdf::Document) -> &lopdf::Dictionary {
    let id = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
    doc.get_object(id).unwrap().as_dict().unwrap()
}

#[test]
fn default_metadata_renders_byte_identical() {
    let plain = base().render().unwrap();
    let mut d = base();
    d.set_metadata(Metadata::default()).unwrap();
    assert_eq!(d.render().unwrap(), plain);
    // Set, then cleared again.
    d.set_metadata(full()).unwrap();
    assert_ne!(d.render().unwrap(), plain);
    d.set_metadata(Metadata::default()).unwrap();
    assert_eq!(d.render().unwrap(), plain);
    assert!(find(&plain, "/Metadata").is_none() && find(&plain, "/Info").is_none() && find(&plain, "/Lang").is_none());
}

#[test]
fn every_field_round_trips_through_lopdf() {
    let plain = base().render().unwrap();
    let bytes = with_meta(full());
    check("full", &bytes);
    let (p, d) = (load(&plain), load(&bytes));

    // Existing objects did not move; only the catalog changed; the new ids follow contiguously.
    for (id, obj) in &p.objects {
        if id.0 != 1 {
            assert_eq!(d.objects.get(id), Some(obj), "object {id:?} changed");
        }
    }
    let last = p.objects.keys().map(|k| k.0).max().unwrap();
    let ids: Vec<u32> = d.objects.keys().map(|k| k.0).collect();
    assert_eq!(ids.iter().copied().max().unwrap(), last + 2);
    assert_eq!(ids.len() as u32, last + 2);

    // Info: dates only.
    let info_id = d.trailer.get(b"Info").unwrap().as_reference().unwrap();
    assert_eq!(info_id.0, last + 1);
    let info = d.get_object(info_id).unwrap().as_dict().unwrap();
    assert_eq!(info.len(), 2);
    assert_eq!(info.get(b"CreationDate").unwrap().as_str().unwrap(), b"D:20261129144526+08'00");
    assert_eq!(info.get(b"ModDate").unwrap().as_str().unwrap(), b"D:20261129064526Z");

    // Catalog.
    let cat = catalog(&d);
    assert_eq!(cat.len(), 4);
    assert_eq!(cat.get(b"Type").unwrap().as_name().unwrap(), b"Catalog");
    assert_eq!(cat.get(b"Lang").unwrap().as_str().unwrap(), b"en-GB");
    let mid = cat.get(b"Metadata").unwrap().as_reference().unwrap();
    assert_eq!(mid.0, last + 2);

    // Metadata stream: unfiltered UTF-8 packet.
    let s = d.get_object(mid).unwrap().as_stream().unwrap();
    assert_eq!(s.dict.get(b"Type").unwrap().as_name().unwrap(), b"Metadata");
    assert_eq!(s.dict.get(b"Subtype").unwrap().as_name().unwrap(), b"XML");
    assert!(s.dict.get(b"Filter").is_err());
    assert_eq!(s.dict.get(b"Length").unwrap().as_i64().unwrap() as usize, s.content.len());
    assert_eq!(s.content, packet(&bytes).as_bytes());
    assert_ne!(d.trailer.get(b"ID").unwrap(), p.trailer.get(b"ID").unwrap());
}

#[test]
fn info_only_with_a_date_and_the_xmp_id_follows_it() {
    let last = load(&base().render().unwrap()).objects.keys().map(|k| k.0).max().unwrap();
    for (name, created, modified) in [("created", true, false), ("modified", false, true)] {
        let mut m = Metadata::default();
        m.created = created.then(|| ts("2026-11-29T14:45:26+08:00"));
        m.modified = modified.then(|| ts("2026-11-29T14:45:26+08:00"));
        let bytes = with_meta(m);
        check(name, &bytes);
        let d = load(&bytes);
        let info = d.get_object(d.trailer.get(b"Info").unwrap().as_reference().unwrap()).unwrap().as_dict().unwrap();
        assert_eq!(info.len(), 1);
        assert_eq!(info.has(b"CreationDate"), created);
        assert_eq!(info.has(b"ModDate"), modified);
        assert_eq!(catalog(&d).get(b"Metadata").unwrap().as_reference().unwrap().0, last + 2);
        assert!(!catalog(&d).has(b"Lang"));
        let x = packet(&bytes);
        assert_eq!(x.contains("xmp:CreateDate"), created);
        assert_eq!(x.contains("xmp:ModifyDate") && x.contains("xmp:MetadataDate"), modified);
    }
}

#[test]
fn without_a_date_there_is_no_info_object() {
    let last = load(&base().render().unwrap()).objects.keys().map(|k| k.0).max().unwrap();
    let mut m = Metadata::default();
    m.language = Some("de".into());
    let bytes = with_meta(m);
    check("language_only", &bytes);
    let d = load(&bytes);
    assert!(d.trailer.get(b"Info").is_err());
    assert_eq!(d.objects.keys().map(|k| k.0).max().unwrap(), last + 1);
    assert_eq!(catalog(&d).get(b"Lang").unwrap().as_str().unwrap(), b"de");
    assert_eq!(catalog(&d).get(b"Metadata").unwrap().as_reference().unwrap().0, last + 1);

    let mut m = Metadata::default();
    m.title = Some("Only a title".into());
    let bytes = with_meta(m);
    check("title_only", &bytes);
    let d = load(&bytes);
    assert!(d.trailer.get(b"Info").is_err() && !catalog(&d).has(b"Lang"));
}

#[test]
fn xmp_packet_is_exact() {
    let mut d = Document::new();
    d.add_text("x", Font::Helvetica, 12.0);
    d.set_metadata(full()).unwrap();
    let got = packet(&d.render().unwrap());
    let want = "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">
<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\">
<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">T</rdf:li></rdf:Alt></dc:title>
<dc:creator><rdf:Seq><rdf:li>A</rdf:li></rdf:Seq></dc:creator>
<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">S</rdf:li></rdf:Alt></dc:description>
<pdf:Keywords>k</pdf:Keywords>
<xmp:CreatorTool>C</xmp:CreatorTool>
<pdf:Producer>P</pdf:Producer>
<dc:language><rdf:Bag><rdf:li>en-GB</rdf:li></rdf:Bag></dc:language>
<xmp:CreateDate>2026-11-29T14:45:26+08:00</xmp:CreateDate>
<xmp:ModifyDate>2026-11-29T06:45:26Z</xmp:ModifyDate>
<xmp:MetadataDate>2026-11-29T06:45:26Z</xmp:MetadataDate>
</rdf:Description>
</rdf:RDF>
</x:xmpmeta>
<?xpacket end=\"r\"?>";
    assert_eq!(got, want);
}

#[test]
fn only_set_properties_are_written() {
    let mut m = Metadata::default();
    m.producer = Some("P".into());
    let x = packet(&with_meta(m));
    assert!(x.contains("<pdf:Producer>P</pdf:Producer>"));
    for absent in ["dc:title", "dc:creator", "dc:description", "pdf:Keywords", "xmp:CreatorTool", "dc:language", "xmp:CreateDate", "xmp:ModifyDate", "xmp:MetadataDate"] {
        assert!(!x.contains(absent), "{absent}");
    }
}

#[test]
fn xml_special_characters_are_escaped_in_every_text_field() {
    let raw = "a&b<c>d\"e'f";
    let esc = "a&amp;b&lt;c&gt;d&quot;e&apos;f";
    let mut m = Metadata::default();
    for i in 0..6 {
        *text_field(&mut m, i) = Some(raw.into());
    }
    let bytes = with_meta(m);
    check("escaping", &bytes);
    let x = packet(&bytes);
    assert_eq!(x.matches(esc).count(), 6);
    assert!(!x.contains(raw));
    // Still well formed: every `&` starts one of the five entities.
    assert_eq!(x.matches('&').count(), 6 * 5);
    // A carriage return survives XML end-of-line normalisation.
    let mut m = Metadata::default();
    m.title = Some("a\r\nb\tc".into());
    assert!(packet(&with_meta(m)).contains("a&#13;\nb\tc"));
}

#[test]
fn non_latin_and_emoji_text_is_utf8_in_the_packet() {
    let title = "Отчёт 报告 \u{1F389}";
    let mut m = Metadata::default();
    m.title = Some(title.into());
    m.author = Some("Zoë \u{1F9D1}\u{200D}\u{1F4BB}".into());
    m.language = Some("ru-RU".into());
    let bytes = with_meta(m);
    check("unicode", &bytes);
    let x = packet(&bytes);
    assert!(x.contains(&format!("<rdf:li xml:lang=\"x-default\">{title}</rdf:li>")));
    assert!(x.contains("Zoë \u{1F9D1}\u{200D}\u{1F4BB}"));
    assert!(x.starts_with("<?xpacket begin=\"\u{FEFF}\""));
    // The language is ASCII, so /Lang is a literal string, never UTF-16BE.
    assert_eq!(catalog(&load(&bytes)).get(b"Lang").unwrap().as_str().unwrap(), b"ru-RU");
    assert!(find(&bytes, "/Lang (ru-RU)").is_some());
}

#[test]
fn text_field_validation() {
    for i in 0..6 {
        let set = |s: &str| {
            let s = s.to_string();
            try_set(move |m| *text_field(m, i) = Some(s))
        };
        assert!(set("ok").is_ok());
        assert!(set(" ").is_ok(), "blank but not empty");
        assert!(set("tab\there\nline\r\n").is_ok());
        assert!(set("\u{a0}\u{fffd}\u{10ffff}").is_ok());
        assert!(bad(set("")), "Some(\"\") is rejected");
        for c in ['\u{0}', '\u{1}', '\u{8}', '\u{b}', '\u{c}', '\u{e}', '\u{1f}', '\u{7f}', '\u{80}', '\u{85}', '\u{9f}', '\u{fffe}', '\u{ffff}'] {
            assert!(bad(set(&format!("a{c}b"))), "U+{:04X} in field {i}", c as u32);
        }
        assert!(set(&"x".repeat(64 << 10)).is_ok());
        assert!(bad(set(&"x".repeat((64 << 10) + 1))));
        // The cap counts UTF-8 bytes, not characters.
        assert!(set(&"\u{e9}".repeat(32 << 10)).is_ok());
        assert!(bad(set(&"\u{e9}".repeat((32 << 10) + 1))));
        assert!(set(&"\u{1F389}".repeat(16 << 10)).is_ok());
        assert!(bad(set(&"\u{1F389}".repeat((16 << 10) + 1))));
    }
}

#[test]
fn language_validation() {
    let lang = |s: &str| {
        let s = s.to_string();
        try_set(move |m| m.language = Some(s))
    };
    let long35 = "en-abcdefgh-abcdefgh-abcdefgh-abcde";
    assert_eq!(long35.len(), 35);
    for ok in ["en", "EN", "en-GB", "zh-Hant-TW", "de-CH-1996", "abcdefgh", "en-a", "en-US-x-private1", "es-419", long35] {
        assert!(lang(ok).is_ok(), "{ok}");
    }
    for no in ["", "e", "abcdefghi", "en-", "-en", "en--GB", "en_GB", "e1", "1en", "en-abcdefghi", "en-\u{e9}", "\u{e9}n", "en GB", "en-GB\n", "en-abcdefgh-abcdefgh-abcdefgh-abcdef"] {
        assert!(bad(lang(no)), "{no:?}");
    }
}

#[test]
fn timestamp_new_edges() {
    let new = |y, mo, d, h, mi, s, o| Timestamp::new(y, mo, d, h, mi, s, o);
    // Leap years.
    assert!(new(2024, 2, 29, 0, 0, 0, 0).is_ok());
    assert!(new(2000, 2, 29, 0, 0, 0, 0).is_ok());
    assert!(new(1900, 2, 29, 0, 0, 0, 0).is_err());
    assert!(new(2100, 2, 29, 0, 0, 0, 0).is_err());
    assert!(new(2023, 2, 29, 0, 0, 0, 0).is_err());
    assert!(new(2023, 2, 28, 23, 59, 59, 0).is_ok());
    // Months and days.
    assert!(new(2026, 13, 1, 0, 0, 0, 0).is_err());
    assert!(new(2026, 0, 1, 0, 0, 0, 0).is_err());
    assert!(new(2026, 4, 31, 0, 0, 0, 0).is_err());
    assert!(new(2026, 4, 30, 0, 0, 0, 0).is_ok());
    assert!(new(2026, 12, 31, 0, 0, 0, 0).is_ok());
    assert!(new(2026, 1, 0, 0, 0, 0, 0).is_err());
    assert!(new(2026, 1, 32, 0, 0, 0, 0).is_err());
    // Years.
    assert!(new(0, 1, 1, 0, 0, 0, 0).is_err());
    assert!(new(1, 1, 1, 0, 0, 0, 0).is_ok());
    assert!(new(9999, 12, 31, 23, 59, 59, 0).is_ok());
    assert!(new(10000, 1, 1, 0, 0, 0, 0).is_err());
    // Time.
    assert!(new(2026, 1, 1, 24, 0, 0, 0).is_err());
    assert!(new(2026, 1, 1, 0, 60, 0, 0).is_err());
    assert!(new(2026, 1, 1, 0, 0, 60, 0).is_err());
    // Offsets.
    for o in [0, 14 * 60, -12 * 60, 23 * 60 + 59, -(23 * 60 + 59), 1439, -1439] {
        assert!(new(2026, 1, 1, 0, 0, 0, o).is_ok(), "{o}");
    }
    for o in [24 * 60, -24 * 60, 1440, -1440, i16::MAX, i16::MIN] {
        assert!(matches!(new(2026, 1, 1, 0, 0, 0, o), Err(Error::BadMetadata(_))), "{o}");
    }
}

#[test]
fn timestamp_parse_forms() {
    assert_eq!(ts("2026-11-29T14:45:26Z"), Timestamp::new(2026, 11, 29, 14, 45, 26, 0).unwrap());
    assert_eq!(ts("2026-11-29T14:45:26+00:00"), ts("2026-11-29T14:45:26Z"));
    assert_eq!(ts("2026-11-29T14:45:26-00:00"), ts("2026-11-29T14:45:26Z"));
    let mut m = Metadata::default();
    m.created = Some(ts("2026-11-29T14:45:26-00:00"));
    let d = load(&with_meta(m));
    let info_id = d.trailer.get(b"Info").unwrap().as_reference().unwrap();
    let info = d.get_object(info_id).unwrap().as_dict().unwrap();
    assert_eq!(info.get(b"CreationDate").unwrap().as_str().unwrap(), b"D:20261129144526Z");
    assert_eq!(ts("2026-11-29T14:45:26+08:00"), Timestamp::new(2026, 11, 29, 14, 45, 26, 480).unwrap());
    assert_eq!(ts("2026-11-29T14:45:26-12:00"), Timestamp::new(2026, 11, 29, 14, 45, 26, -720).unwrap());
    assert_eq!(ts("2026-11-29T14:45:26+23:59"), Timestamp::new(2026, 11, 29, 14, 45, 26, 1439).unwrap());
    assert_eq!(ts("2026-11-29T14:45:26-03:30"), Timestamp::new(2026, 11, 29, 14, 45, 26, -210).unwrap());
    assert_eq!(ts("0001-01-01T00:00:00Z"), Timestamp::new(1, 1, 1, 0, 0, 0, 0).unwrap());
    assert_eq!(ts("2024-02-29T00:00:00Z"), Timestamp::new(2024, 2, 29, 0, 0, 0, 0).unwrap());
    for no in [
        "",
        "2026-11-29",
        "2026-11-29T14:45:26",
        "2026-11-29T14:45Z",
        "2026-11-29T14:45:26.5Z",
        "2026-11-29T14:45:26.5+08:00",
        "2026-11-29T14:45:26z",
        "2026-11-29t14:45:26Z",
        "2026-11-29 14:45:26Z",
        "20261129T144526Z",
        "2026-11-29T14:45:26+0800",
        "2026-11-29T14:45:26+08",
        "2026-11-29T14:45:26+8:00",
        "2026-11-29T14:45:26+08:60",
        "2026-11-29T14:45:26+24:00",
        "2026-11-29T14:45:26-24:00",
        "2026-11-29T14:45:26+08:00 ",
        " 2026-11-29T14:45:26Z",
        "2026-11-29T14:45:26ZZ",
        "2026-11-29T14:45:26\u{ff0b}08:00",
        "2026-02-29T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "0000-01-01T00:00:00Z",
        "2026-11-29T24:00:00Z",
        "2026-11-29T23:59:60Z",
        "2026-11-29T23:60:00Z",
        "+026-11-29T14:45:26Z",
        "2026-11-29T14:4x:26Z",
        "\u{663}\u{660}\u{662}\u{666}-11-29T14:45:26Z",
    ] {
        assert!(matches!(Timestamp::parse(no), Err(Error::BadMetadata(_))), "{no:?}");
    }
}

#[test]
fn dates_are_written_in_both_forms() {
    let mut m = Metadata::default();
    m.created = Some(ts("2026-11-29T14:45:26-03:30"));
    m.modified = Some(Timestamp::new(1, 2, 3, 4, 5, 6, 0).unwrap());
    let bytes = with_meta(m);
    let d = load(&bytes);
    let info = d.get_object(d.trailer.get(b"Info").unwrap().as_reference().unwrap()).unwrap().as_dict().unwrap();
    assert_eq!(info.get(b"CreationDate").unwrap().as_str().unwrap(), b"D:20261129144526-03'30");
    assert_eq!(info.get(b"ModDate").unwrap().as_str().unwrap(), b"D:00010203040506Z");
    let x = packet(&bytes);
    assert!(x.contains("<xmp:CreateDate>2026-11-29T14:45:26-03:30</xmp:CreateDate>"));
    assert!(x.contains("<xmp:ModifyDate>0001-02-03T04:05:06Z</xmp:ModifyDate>"));
}

#[test]
fn a_failed_set_metadata_keeps_the_old_value() {
    let mut d = base();
    d.set_metadata(full()).unwrap();
    let before = d.render().unwrap();
    let mut worse = full();
    worse.title = Some("new title".into());
    worse.language = Some("not a tag".into());
    assert!(bad(d.set_metadata(worse)));
    assert_eq!(d.metadata(), &full());
    assert_eq!(d.render().unwrap(), before);
    let mut empty = full();
    empty.keywords = Some(String::new());
    assert!(bad(d.set_metadata(empty)));
    assert_eq!(d.metadata(), &full());
    // Setting the default clears.
    d.set_metadata(Metadata::default()).unwrap();
    assert_eq!(d.metadata(), &Metadata::default());
}

#[test]
fn error_message_names_the_problem() {
    let e = try_set(|m| m.title = Some(String::new())).unwrap_err();
    assert!(e.to_string().starts_with("bad metadata: "), "{e}");
    assert!(e.to_string().contains("title"), "{e}");
    assert!(Timestamp::parse("nope").unwrap_err().to_string().starts_with("bad metadata: "));
}

#[test]
fn rendering_is_deterministic_and_clones_keep_metadata() {
    let mut d = base();
    d.set_metadata(full()).unwrap();
    let a = d.render().unwrap();
    assert_eq!(d.render().unwrap(), a);
    let c = d.clone();
    assert_eq!(c.metadata(), d.metadata());
    assert_eq!(c.render().unwrap(), a);
    // The block API is unaffected.
    let mut e = Document::new();
    e.add(Block::PageBreak);
    assert_eq!(e.metadata(), &Metadata::default());
}

/// The same layout with a custom font, whose five objects come before the pages: the metadata objects still
/// follow the last page and no existing object moves. `qpdf --check` only: Arlington has no `Type0` model.
#[test]
fn metadata_follows_the_objects_of_a_custom_font() {
    let mut plain = base();
    let f = plain.add_font(FONT.to_vec()).unwrap();
    plain.add_text("custom", f, 12.0);
    let mut with = plain.clone();
    with.set_metadata(full()).unwrap();
    let (p, w) = (plain.render().unwrap(), with.render().unwrap());
    let (pd, d) = (load(&p), load(&w));
    let last = pd.objects.keys().map(|k| k.0).max().unwrap();
    for (id, obj) in &pd.objects {
        if id.0 != 1 {
            assert_eq!(d.objects.get(id), Some(obj), "object {id:?} changed");
        }
    }
    assert_eq!(d.objects.keys().map(|k| k.0).max().unwrap(), last + 2);
    assert_eq!(d.trailer.get(b"Info").unwrap().as_reference().unwrap().0, last + 1);
    assert_eq!(catalog(&d).get(b"Metadata").unwrap().as_reference().unwrap().0, last + 2);
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("metadata_custom_font.pdf");
    std::fs::write(&path, &w).unwrap();
    let r = Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check failed: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
}
