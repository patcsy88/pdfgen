//! Encryption (`Document::set_encryption`) against independent readers: qpdf and Ghostscript, and pdfcpu where it is
//! installed. See `docs/design/encryption.md`.
//!
//! The main check is an equivalence: render a document in the clear and encrypted, let qpdf decrypt the second and
//! write both as QDF (every object and stream in the clear, one entry per line), and compare. They must match except
//! for the `/Encrypt` entry and its object and the `/ID`, so a string or stream that was left out, encrypted twice,
//! or encrypted with the wrong key shows up as a difference.
//!
//! `qpdf` must be installed. Ghostscript (`gs`) and pdfcpu are used when found: without them a test prints a notice
//! and returns, and with `PDFGEN_REQUIRE_GS=1` (Ghostscript) or `PDFGEN_REQUIRE_PDFCPU=1` it fails instead. Scratch
//! files go to `CARGO_TARGET_TMPDIR` with the extension `.pdf`, `.qdf` or `.out`, the ones qpdf 12 under AppArmor
//! opens.

use pdfgen_core::{
    AnnotKind, Document, Encryption, EncryptionLevel, Error, Field, FieldKind, Font, FontId, FontRef, HeaderFooter, Image, Link, Metadata, PdfaLevel,
    PdfuaLevel, Permissions, Svg, Table, Timestamp, MAX_PASSWORD_BYTES,
};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FONT: &[u8] = include_bytes!("../../ffi/tests/fixtures/pdfgen-test.ttf");

// ---------------------------------------------------------------------------------------------------------
// Tools and files
// ---------------------------------------------------------------------------------------------------------

fn scratch(name: &str, ext: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("encryption");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("{name}.{ext}"))
}

fn run(program: &str, args: &[&str]) -> Output {
    Command::new(program).args(args).output().unwrap_or_else(|e| match e.kind() {
        ErrorKind::NotFound => panic!("`{program}` is not installed; these tests need it"),
        _ => panic!("cannot run {program}: {e}"),
    })
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// Writes `bytes` to a scratch `.pdf`.
fn pdf_file(name: &str, bytes: &[u8]) -> PathBuf {
    let path = scratch(name, "pdf");
    std::fs::write(&path, bytes).unwrap();
    path
}

fn p(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// Whether an optional tool runs; prints a notice if not, and panics if `require_var` is `1`.
fn optional(program: &str, version_arg: &str, require_var: &str) -> bool {
    match Command::new(program).arg(version_arg).output() {
        Ok(o) if o.status.success() => true,
        Ok(o) => panic!("`{program} {version_arg}` failed ({}): {}", o.status, text(&o)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            assert!(std::env::var(require_var).map_or(true, |v| v != "1"), "{require_var}=1 but `{program}` is not on PATH");
            eprintln!("{program} not on PATH: skipping its check (set {require_var}=1 to fail instead)");
            false
        }
        Err(e) => panic!("cannot run {program}: {e}"),
    }
}

// ---------------------------------------------------------------------------------------------------------
// Randomness and documents
// ---------------------------------------------------------------------------------------------------------

/// A repeatable stream of bytes (xorshift64*), different for each `seed`. Not random: tests only.
fn entropy(seed: u64) -> impl FnMut(&mut [u8]) {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move |out| {
        for b in out {
            s ^= s >> 12;
            s ^= s << 25;
            s ^= s >> 27;
            *b = (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 56) as u8;
        }
    }
}

fn pinned(d: &Document, seed: u64) -> Vec<u8> {
    d.render_with_entropy(&mut entropy(seed)).unwrap()
}

fn enc(user: impl AsRef<str>, owner: impl AsRef<str>, p: Permissions) -> Encryption {
    Encryption::new(user.as_ref(), owner.as_ref(), p)
}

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

/// A 4 x 2 RGBA PNG: half transparent, so `Image::png` writes a soft mask.
fn rgba_png() -> Vec<u8> {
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
    let (w, h) = (4u32, 2u32);
    let mut scan = Vec::new();
    for y in 0..h {
        scan.push(0);
        for x in 0..w {
            scan.extend_from_slice(&[(x * 60) as u8, (y * 120) as u8, 200, if (x + y) % 2 == 0 { 255 } else { 90 }]);
        }
    }
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = [w.to_be_bytes(), h.to_be_bytes()].concat();
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &stored_zlib(&scan));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A zlib stream holding `data` uncompressed (stored blocks), so the test needs no compressor.
fn stored_zlib(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = data.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        out.push(u8::from(chunks.peek().is_none()));
        out.extend_from_slice(&(c.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        out.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

fn table(header: bool, rows: usize) -> Table {
    Table {
        column_widths: vec![120.0, 120.0],
        header: header.then(|| vec!["Region (a)".to_string(), "Total \\ b".to_string()]),
        rows: (0..rows).map(|i| vec![format!("North {i}"), format!("{}", i * 37)]).collect(),
        font_size: 11.0,
    }
}

fn svg_gradients() -> Svg {
    Svg::parse(
        br##"<svg viewBox="0 0 100 100">
        <linearGradient id="l"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="#00f"/><stop offset="1" stop-color="lime"/></linearGradient>
        <radialGradient id="r" gradientUnits="userSpaceOnUse" cx="50" cy="50" r="40" fx="45" fy="45"><stop offset="0" stop-color="white"/><stop offset="1" stop-color="black"/></radialGradient>
        <clipPath id="c" clip-rule="evenodd"><circle cx="50" cy="50" r="30"/></clipPath>
        <rect width="100" height="50" fill="url(#l)"/>
        <circle cx="50" cy="75" r="20" fill="url(#r)" stroke="url(#l)" stroke-width="4" fill-opacity="0.5"/>
        <rect width="100" height="100" fill="gold" fill-opacity="0.4" clip-path="url(#c)"/></svg>"##,
    )
    .unwrap()
}

fn svg_plain() -> Svg {
    Svg::parse(br#"<svg viewBox="0 0 10 10"><rect width="5" height="5" fill="red" fill-opacity="0.5"/></svg>"#).unwrap()
}

/// Every character class a PDF string meets: parentheses, a backslash, quotes, `#`, `%`, `<` and `>`, accented
/// letters, CJK and a character outside the BMP.
const AWKWARD: &str = "q(uo)te \\ \"x\" 'y' #1 100% <b> & caf\u{e9} \u{4e2d}\u{6587} \u{1F389}";

fn all_metadata() -> Metadata {
    let mut m = Metadata::default();
    m.title = Some(format!("Title {AWKWARD}"));
    m.author = Some("A. Author (and \\co)".into());
    m.subject = Some("Sub\u{e9}ject\nsecond line".into());
    m.keywords = Some("one, two (three)".into());
    m.creator = Some("creator".into());
    m.producer = Some("producer".into());
    m.language = Some("en-GB".into());
    m.created = Some(Timestamp::parse("2026-12-11T09:30:00+02:00").unwrap());
    m.modified = Some(Timestamp::parse("2026-12-12T10:45:30Z").unwrap());
    m
}

/// Text in every built-in face, a table over several pages, wrapped text with awkward characters, raw images, a page
/// break and metadata with both dates (so the `/Info` dictionary exists).
fn text_and_tables() -> Document {
    let mut d = Document::new();
    d.add_text("Quarterly report (draft) \\ final", Font::HelveticaBold, 20.0)
        .add_text(&"Totals by region, wrapped over several lines. ".repeat(40), Font::Helvetica, 11.0)
        .add_table(table(true, 60))
        .add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0)
        .add_image(Image::rgb(2, 1, vec![255, 0, 0, 0, 255, 0]).unwrap(), 60.0)
        .add_page_break()
        .add_text(AWKWARD, Font::Courier, 10.0)
        .add_text("Last line", Font::CourierBold, 9.0);
    d.set_metadata(all_metadata()).unwrap();
    d
}

/// A gray and a colour JPEG, and a PNG with a soft mask.
fn images() -> Document {
    let mut d = Document::new();
    d.add_text("Images", Font::Helvetica, 14.0)
        .add_image(Image::jpeg(tiny_jpeg(1)).unwrap(), 80.0)
        .add_image(Image::jpeg(tiny_jpeg(3)).unwrap(), 80.0)
        .add_image(Image::png(&rgba_png()).unwrap(), 120.0)
        .add_image(Image::rgb(2, 2, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 9, 9, 9]).unwrap(), 50.0);
    d
}

fn svgs() -> Document {
    let mut d = Document::new();
    d.add_text("Vector graphics", Font::Helvetica, 14.0);
    d.add_svg(svg_gradients(), 200.0);
    d.add_svg(svg_plain(), 60.0);
    d
}

fn custom_font() -> Document {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.add_text("ABC DEA BCD ECA", f, 14.0);
    d.add_table_with_font(
        Table { column_widths: vec![80.0, 80.0], header: Some(vec!["AB".into(), "CD".into()]), rows: vec![vec!["ABC".into(), "DEA".into()]], font_size: 10.0 },
        f,
    );
    d
}

/// Links to a URI and to anchors, bookmarks at three levels with awkward titles.
fn navigation() -> Document {
    let mut d = Document::new();
    d.add_bookmark(&format!("Top {AWKWARD}"), 1);
    d.add_anchor("here");
    d.add_text("Go to the table or the web.", Font::Helvetica, 12.0);
    d.link_last(Link::Uri("https://example.com/a(b)?q=1&r=%20".into())).unwrap();
    d.add_bookmark("Second \u{e9}", 2);
    d.add_text("Back to the top.", Font::Helvetica, 12.0);
    d.link_last(Link::Anchor("here".into())).unwrap();
    d.add_page_break();
    d.add_anchor("table");
    d.add_bookmark("Third", 3);
    d.add_table(table(true, 5));
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    d.link_last(Link::Anchor("table".into())).unwrap();
    d
}

/// Every annotation kind, with contents that need escaping.
fn annotations() -> Document {
    let mut d = Document::new();
    d.add_text(&"Highlight this sentence. ".repeat(12), Font::Helvetica, 11.0);
    d.annotate_last(AnnotKind::Highlight, "A (highlight) note").unwrap();
    d.annotate_last(AnnotKind::Note, &format!("Sticky {AWKWARD}")).unwrap();
    d.add_text("Underline this one.", Font::Helvetica, 11.0);
    d.annotate_last(AnnotKind::Underline, "underlined \\ here").unwrap();
    d.add_text("Strike this one out.", Font::Courier, 11.0);
    d.annotate_last(AnnotKind::StrikeOut, "struck\nout").unwrap();
    d.add_image(Image::gray(2, 2, vec![0, 85, 170, 255]).unwrap(), 60.0);
    d.annotate_last(AnnotKind::Note, "about the image").unwrap();
    d
}

fn field(name: &str, kind: FieldKind, w: f32, h: f32, tip: Option<&str>) -> Field {
    Field { name: name.into(), kind, width: w, height: h, tooltip: tip.map(str::to_string), required: false, read_only: false }
}

/// A field of every kind: text (single and multi-line, with a value), check boxes, a radio group and a drop-down.
fn forms() -> Document {
    let mut d = Document::new();
    d.add_text("Form", Font::HelveticaBold, 14.0);
    d.add_field(field("name", FieldKind::Text { value: "Jane (Q.) \\ Doe".into(), multiline: false }, 200.0, 20.0, Some("Your (full) name")));
    d.add_field(field("empty", FieldKind::Text { value: String::new(), multiline: false }, 100.0, 20.0, None));
    d.add_field(field("notes", FieldKind::Text { value: "line one\nline two".into(), multiline: true }, 200.0, 60.0, Some("Notes")));
    let mut agree = field("agree", FieldKind::Checkbox { checked: true }, 14.0, 14.0, Some("I agree"));
    agree.required = true;
    d.add_field(agree);
    d.add_field(field("later", FieldKind::Checkbox { checked: false }, 14.0, 14.0, None));
    for (i, export) in ["small", "large"].into_iter().enumerate() {
        d.add_field(field("size", FieldKind::Radio { group: "size".into(), export: export.into(), selected: i == 1 }, 14.0, 14.0, Some("Size (pick one)")));
    }
    let mut pick = field(
        "pick",
        FieldKind::Dropdown { options: vec!["One".into(), "Two (2)".into(), "Th\u{e9}\\ree".into()], selected: Some(1) },
        120.0,
        20.0,
        Some("Pick one"),
    );
    pick.read_only = true;
    d.add_field(pick);
    d
}

fn headers_footers() -> Document {
    let mut d = Document::new();
    d.add_text(&"Body text that fills the page. ".repeat(200), Font::Helvetica, 11.0);
    let mut hf = HeaderFooter::default();
    hf.header.left = Some("Report (internal)".into());
    hf.header.right = Some("2026".into());
    hf.footer.center = Some("Page {page} of {pages}".into());
    d.set_header_footer(hf).unwrap();
    d
}

fn table_ua() -> Table {
    Table { column_widths: vec![120.0, 120.0], header: Some(vec!["AB".into(), "CD".into()]), rows: vec![vec!["ABC".into(), "DEA".into()]; 4], font_size: 11.0 }
}

/// A PDF/UA document: headings, a table, images with alternative text, links, a check box with a tooltip, headers and
/// footers, bookmarks and an annotation.
fn pdfua_document() -> Document {
    let mut d = Document::new();
    let f: FontId = d.add_font(FONT.to_vec()).unwrap();
    let mut m = Metadata::default();
    m.title = Some("ABC (report)".into());
    m.language = Some("en-GB".into());
    d.set_metadata(m).unwrap();
    d.set_pdfua(Some(PdfuaLevel::Ua2));
    d.add_bookmark("Top", 1);
    d.add_text("ABC", f, 22.0);
    d.heading_last(1).unwrap();
    d.add_anchor("here");
    d.add_text(&"ABC DEA BCD ECA ".repeat(20), f, 11.0);
    d.link_last(Link::Uri("https://example.com/".into())).unwrap();
    d.annotate_last(AnnotKind::Highlight, "A highlight").unwrap();
    d.add_text("DEA", f, 16.0);
    d.heading_last(2).unwrap();
    d.link_last(Link::Anchor("here".into())).unwrap();
    d.add_table_with_font(table_ua(), f);
    d.add_image(Image::rgb(2, 1, vec![255, 0, 0, 0, 255, 0]).unwrap(), 120.0);
    d.alt_last("A red and a green pixel").unwrap();
    d.add_image(Image::jpeg(tiny_jpeg(1)).unwrap(), 60.0);
    d.alt_last("A gray JPEG").unwrap();
    d.add_svg(svg_plain(), 80.0);
    d.alt_last("A translucent red square").unwrap();
    d.add_field(field("agree", FieldKind::Checkbox { checked: true }, 14.0, 14.0, Some("I agree")));
    let mut hf = HeaderFooter::default();
    hf.header.left = Some("ABC".into());
    hf.header.font = FontRef::Custom(f);
    hf.footer.center = Some("DEA".into());
    hf.footer.font = FontRef::Custom(f);
    d.set_header_footer(hf).unwrap();
    d
}

/// One incompressible 1 MB image: a stream of many blocks, and a `/Length` of seven digits.
fn large_image() -> Document {
    let mut d = Document::new();
    let mut next = entropy(7);
    let mut pixels = vec![0u8; 1000 * 1000];
    next(&mut pixels);
    d.add_text("A large image", Font::Helvetica, 12.0).add_image(Image::gray(1000, 1000, pixels).unwrap(), 200.0);
    d
}

/// The corpus of the equivalence test: a name and a document without encryption.
fn corpus() -> Vec<(&'static str, Document)> {
    let mut everything = text_and_tables();
    everything.add_page_break();
    everything.add_image(Image::png(&rgba_png()).unwrap(), 100.0);
    everything.add_image(Image::jpeg(tiny_jpeg(3)).unwrap(), 60.0);
    everything.add_svg(svg_gradients(), 150.0);
    everything.add_bookmark("Awkward (\\)", 1);
    everything.add_text("link", Font::Helvetica, 12.0);
    everything.link_last(Link::Uri("https://example.com/x".into())).unwrap();
    everything.annotate_last(AnnotKind::Note, "n").unwrap();
    everything.add_field(field("f", FieldKind::Text { value: "v".into(), multiline: false }, 80.0, 20.0, Some("t")));

    let mut metadata_only = Document::new();
    metadata_only.set_metadata(all_metadata()).unwrap();

    vec![
        ("text_and_tables", text_and_tables()),
        ("images", images()),
        ("svgs", svgs()),
        ("custom_font", custom_font()),
        ("navigation", navigation()),
        ("annotations", annotations()),
        ("forms", forms()),
        ("headers_footers", headers_footers()),
        ("pdfua", pdfua_document()),
        ("everything", everything),
        ("metadata_only", metadata_only),
        ("large_image", large_image()),
        ("empty", Document::new()),
    ]
}


// ---------------------------------------------------------------------------------------------------------
// Reading files back
// ---------------------------------------------------------------------------------------------------------

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

/// The text of object `id`, between `id 0 obj` and `endobj` (an ordinary object, not a stream).
fn object(bytes: &[u8], id: usize) -> String {
    let head = format!("\n{id} 0 obj\n");
    let start = find(bytes, head.as_bytes()).unwrap_or_else(|| panic!("no object {id}")) + head.len();
    let end = start + find(&bytes[start..], b"\nendobj").unwrap();
    String::from_utf8_lossy(&bytes[start..end]).into_owned()
}

/// The trailer dictionary as text.
fn trailer(bytes: &[u8]) -> String {
    let at = rfind(bytes, b"trailer\n").expect("a trailer");
    String::from_utf8_lossy(&bytes[at..]).into_owned()
}

/// The number after `key` in `s` (`/Encrypt 23 0 R` gives 23).
fn number_after(s: &str, key: &str) -> usize {
    let at = s.find(key).unwrap_or_else(|| panic!("no {key} in {s}")) + key.len();
    s[at..].trim_start().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()
}

/// The digits of the hex string after `/key ` in a dictionary.
fn hex_entry<'a>(dict: &'a str, key: &str) -> &'a str {
    let open = format!("/{key} <");
    let at = dict.find(&open).unwrap_or_else(|| panic!("no {key} in {dict}")) + open.len();
    &dict[at..at + dict[at..].find('>').unwrap()]
}

/// The `/Encrypt` dictionary of `bytes`, as written.
fn encrypt_dict(bytes: &[u8]) -> String {
    object(bytes, number_after(&trailer(bytes), "/Encrypt"))
}

/// Every stream of `bytes` as (dictionary text, data), found by the `/Length` in the dictionary.
fn streams(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(off) = find(&bytes[from..], b"\nstream\n") {
        let marker = from + off;
        let obj = rfind(&bytes[..marker], b" 0 obj\n").expect("a stream is in an object") + 7;
        let dict = String::from_utf8_lossy(&bytes[obj..marker]).into_owned();
        let len = number_after(&dict, "/Length ");
        let start = marker + 8;
        assert!(bytes[start + len..].starts_with(b"\nendstream"), "the /Length {len} of {dict} is not the length of its data");
        out.push((dict, bytes[start..start + len].to_vec()));
        from = start + len;
    }
    out
}

fn first_difference(a: &[u8], b: &[u8]) -> String {
    let n = a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
    let line = |s: &[u8]| {
        let from = s[..n.min(s.len())].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
        let to = s[n.min(s.len())..].iter().position(|&c| c == b'\n').map_or(s.len(), |i| n + i);
        String::from_utf8_lossy(&s[from..to.min(from + 300)]).into_owned()
    };
    format!("byte {n} (lengths {} and {}): {:?} against {:?}", a.len(), b.len(), line(a), line(b))
}

// ---------------------------------------------------------------------------------------------------------
// qpdf
// ---------------------------------------------------------------------------------------------------------

/// Exit status 0: qpdf found no error and no warning (a warning is status 3).
fn ok(o: &Output) {
    assert_eq!(o.status.code(), Some(0), "{}", text(o));
}

fn qpdf_check(path: &Path, password: Option<&str>) -> Output {
    let pw = format!("--password={}", password.unwrap_or(""));
    let mut args = vec!["--check"];
    if password.is_some() {
        args.push(&pw);
    }
    args.push(p(path));
    run("qpdf", &args)
}

/// `qpdf --show-encryption`: the exit status and the lines as `key -> value` (split at `": "` or `" = "`).
fn show_encryption(path: &Path, password: Option<&str>) -> (Output, std::collections::BTreeMap<String, String>) {
    let pw = format!("--password={}", password.unwrap_or(""));
    let mut args = vec!["--show-encryption"];
    if password.is_some() {
        args.push(&pw);
    }
    args.push(p(path));
    let o = run("qpdf", &args);
    let mut map = std::collections::BTreeMap::new();
    for line in String::from_utf8_lossy(&o.stdout).lines() {
        if let Some((k, v)) = line.split_once(": ").or_else(|| line.split_once(" = ")) {
            map.insert(k.to_string(), v.to_string());
        }
    }
    (o, map)
}

/// The QDF of `path` (decrypted with `password` if given) without the trailer lines that differ by design: the `/ID`
/// and the `/Encrypt` entry. A QDF holds every stream in the clear and every object once, so two files with the same
/// content give the same bytes.
fn qdf(path: &Path, name: &str, password: Option<&str>) -> Vec<u8> {
    let out = scratch(name, "qdf");
    let pw = format!("--password={}", password.unwrap_or(""));
    let mut args = vec!["--qdf", "--object-streams=disable"];
    if password.is_some() {
        args.extend(["--decrypt", pw.as_str()]);
    }
    args.extend([p(path), p(&out)]);
    ok(&run("qpdf", &args));
    let bytes = std::fs::read(&out).unwrap();
    let mut kept = Vec::with_capacity(bytes.len());
    for line in bytes.split(|&b| b == b'\n') {
        let indent = line.iter().take_while(|&&b| b == b' ').count();
        if !(line[indent..].starts_with(b"/ID ") || line[indent..].starts_with(b"/Encrypt ")) {
            kept.extend_from_slice(line);
            kept.push(b'\n');
        }
    }
    kept
}

/// Renders `doc` in the clear and encrypted with `e` (randomness from `entropy`), and requires that qpdf accepts the
/// encrypted file with the user password and decrypts it, with the owner and with the user password, to the same QDF
/// as the plain file. Returns the encrypted bytes.
fn assert_decrypts_to_plain(name: &str, doc: &Document, e: &Encryption, entropy: &mut dyn FnMut(&mut [u8])) -> Vec<u8> {
    let mut d = doc.clone();
    d.set_encryption(Some(e.clone())).unwrap();
    let encrypted = d.render_with_entropy(entropy).unwrap();
    assert!(encrypted.starts_with(b"%PDF-2.0\n"));
    let enc_path = pdf_file(&format!("{name}_enc"), &encrypted);
    let plain_path = pdf_file(&format!("{name}_plain"), &doc.render().unwrap());

    let user = (!e.user_password.is_empty()).then_some(e.user_password.as_str());
    let checked = qpdf_check(&enc_path, user);
    ok(&checked);
    assert!(text(&checked).contains("No syntax or stream encoding errors found"), "{}", text(&checked));

    let want = qdf(&plain_path, &format!("{name}_plain"), None);
    let owner = if e.owner_password.is_empty() { &e.user_password } else { &e.owner_password };
    for (who, pw) in [("owner", owner.as_str()), ("user", e.user_password.as_str())] {
        let got = qdf(&enc_path, &format!("{name}_{who}"), Some(pw));
        assert!(got == want, "{name}: decrypted with the {who} password it differs from the plain file at {}", first_difference(&got, &want));
    }
    encrypted
}

// ---------------------------------------------------------------------------------------------------------
// Equivalence with the plain file
// ---------------------------------------------------------------------------------------------------------

/// Three ways to protect a file: a user and an owner password with restrictions, a permissions-only file (an empty user
/// password, so no password is needed to open it) and a user password alone with every right.
fn configs() -> [Encryption; 3] {
    [
        enc("user pw (1)", "owner \\ pw", Permissions::PRINT | Permissions::ACCESSIBILITY),
        enc("", "owner only", Permissions::PRINT | Permissions::COPY),
        enc("one #pw", "", Permissions::ALL),
    ]
}

/// Every string and stream of every kind of document decrypts to what the plain file holds: the test that catches a
/// string the writer forgot to encrypt, one it encrypted twice, a `/Length` left at the plain length, and a stream
/// encrypted with another key.
#[test]
fn every_document_decrypts_to_what_qpdf_reads_from_the_plain_file() {
    for (i, (name, doc)) in corpus().iter().enumerate() {
        let e = &configs()[i % 3];
        assert_decrypts_to_plain(&format!("equiv_{name}"), doc, e, &mut entropy(100 + i as u64));
    }
}

fn small() -> Document {
    let mut d = Document::new();
    d.add_text("Hello (world)", Font::Helvetica, 14.0);
    d
}

/// The flags, each with the bit of `/P` it is (counting from 1), from ISO 32000-2 Table 22.
const FLAGS: [(Permissions, u32); 8] = [
    (Permissions::PRINT, 3),
    (Permissions::MODIFY, 4),
    (Permissions::COPY, 5),
    (Permissions::ANNOTATE, 6),
    (Permissions::FILL_FORMS, 9),
    (Permissions::ACCESSIBILITY, 10),
    (Permissions::ASSEMBLE, 11),
    (Permissions::PRINT_HQ, 12),
];

/// The bits of `/P` that are permissions: each flag of `flags` at its bit, and bit 10 whatever the flags say: PDF 2.0
/// deprecates it and requires it set, so `Permissions::ACCESSIBILITY` changes nothing.
fn flag_bits(flags: Permissions) -> u32 {
    FLAGS.iter().filter(|(f, bit)| *bit == 10 || flags.contains(*f)).fold(0, |p, (_, bit)| p | 1 << (bit - 1))
}

/// Whether `flag` is granted by a file made with `flags`: the accessibility flag always is.
fn granted(flags: Permissions, flag: Permissions) -> bool {
    flag == Permissions::ACCESSIBILITY || flags.contains(flag)
}

/// Whether `flags` withhold anything: the accessibility flag does not count (it is always granted).
fn restricted(flags: Permissions) -> bool {
    flags.bits() | 32 != 255
}

/// `/P` for `flags`, from the table above: bits 1 and 2 clear, bits 7, 8 and 13 to 32 set (Table 22 reserves them),
/// bit 10 set (see `flag_bits`).
fn p_of(flags: Permissions) -> i32 {
    (0xFFFF_F0C0 | flag_bits(flags)) as i32
}

fn fails(o: &Output) {
    assert!(o.status.code() != Some(0), "expected a failure, but it succeeded: {}", text(o));
}

// ---------------------------------------------------------------------------------------------------------
// qpdf reads the revision, the cipher and the permissions
// ---------------------------------------------------------------------------------------------------------

/// The 128 combinations of the flags other than the accessibility flag (each is also a value with it set): qpdf
/// reports revision 6, AES-256 for the strings, the streams and the file, the `/P` the table computes, and each of
/// its permission lines allowed exactly when the flags say so, except "extract for accessibility", which is always
/// allowed: PDF 2.0 deprecates bit 10 and requires it set, so `Permissions::ACCESSIBILITY` changes nothing and only
/// 128 of the 256 values give different files. A flag at the wrong bit, a missing reserved bit or a flag that leaks
/// into another shows up in some combination. (Each render runs Algorithm 2.B four times, which a debug build does
/// slowly: the accessibility flag is compared on a sample of pairs here, and on all 256 in the unit tests of `/P`.)
#[test]
fn qpdf_reports_revision_6_aes_256_and_exactly_the_permissions_set() {
    let plain = small();
    let render = |bits: u8| {
        let mut d = plain.clone();
        d.set_encryption(Some(enc("u", "o", Permissions::from_bits(bits)))).unwrap();
        // The same randomness for two values that differ only in the accessibility flag.
        pinned(&d, u64::from(bits & !32))
    };
    for pair in [32u8, 33, 96, 191, 255] {
        assert!(render(pair) == render(pair & !32), "{pair}: the accessibility flag changed the file");
    }
    for bits in (0..=255u8).filter(|b| b & 32 == 0) {
        let bytes = render(bits);
        let flags = Permissions::from_bits(bits);
        assert!(encrypt_dict(&bytes).contains(&format!(" /P {} ", p_of(flags))), "{bits}: {}", encrypt_dict(&bytes));
        let path = pdf_file("perm", &bytes);
        let (o, map) = show_encryption(&path, Some("u"));
        ok(&o);
        let ctx = format!("permissions {bits}: {}", text(&o));
        assert_eq!(map["R"], "6", "{ctx}");
        assert_eq!(map["P"], p_of(flags).to_string(), "{ctx}");
        for k in ["stream encryption method", "string encryption method", "file encryption method"] {
            assert_eq!(map[k], "AESv3", "{k}: {ctx}");
        }
        let has = |f: Permissions| flags.contains(f);
        let allowed = |k: &str| match map[k].as_str() {
            "allowed" => true,
            "not allowed" => false,
            other => panic!("{k} is {other:?}: {ctx}"),
        };
        assert_eq!(allowed("print low resolution"), has(Permissions::PRINT), "{ctx}");
        // qpdf calls a print high resolution one that has both bits.
        assert_eq!(allowed("print high resolution"), has(Permissions::PRINT) && has(Permissions::PRINT_HQ), "{ctx}");
        assert_eq!(allowed("extract for any purpose"), has(Permissions::COPY), "{ctx}");
        assert!(allowed("extract for accessibility"), "bit 10 is always set: {ctx}");
        assert_eq!(allowed("modify annotations"), has(Permissions::ANNOTATE), "{ctx}");
        assert_eq!(allowed("modify forms"), has(Permissions::FILL_FORMS), "{ctx}");
        assert_eq!(allowed("modify document assembly"), has(Permissions::ASSEMBLE), "{ctx}");
        assert_eq!(allowed("modify other"), has(Permissions::MODIFY), "{ctx}");
        let all_modify = Permissions::MODIFY | Permissions::ANNOTATE | Permissions::FILL_FORMS | Permissions::ASSEMBLE;
        assert_eq!(allowed("modify anything"), has(all_modify), "{ctx}");
    }
}

// ---------------------------------------------------------------------------------------------------------
// Passwords
// ---------------------------------------------------------------------------------------------------------

#[test]
fn a_wrong_password_does_not_open_the_file_and_the_user_and_owner_passwords_do() {
    let mut d = text_and_tables();
    d.set_encryption(Some(enc("user pw", "owner pw", Permissions::PRINT))).unwrap();
    let path = pdf_file("pw_both", &pinned(&d, 1));
    for pw in [None, Some(""), Some("wrong"), Some("user"), Some("user pw "), Some("User pw"), Some("user pwx"), Some("owner"), Some("owner pw "), Some("\u{e9}")] {
        let o = qpdf_check(&path, pw);
        fails(&o);
        assert!(text(&o).contains("invalid password"), "{pw:?}: {}", text(&o));
    }
    for pw in ["user pw", "owner pw"] {
        let o = qpdf_check(&path, Some(pw));
        ok(&o);
        assert!(text(&o).contains("No syntax or stream encoding errors found"), "{pw}: {}", text(&o));
    }
}

/// An empty user password is a password anyone can give: the file opens with none, and a wrong one still fails.
#[test]
fn the_empty_user_password_opens_the_file_for_everyone() {
    let mut d = text_and_tables();
    d.set_encryption(Some(enc("", "owner pw", Permissions::PRINT))).unwrap();
    let path = pdf_file("pw_empty_user", &pinned(&d, 2));
    ok(&qpdf_check(&path, None));
    ok(&qpdf_check(&path, Some("")));
    ok(&qpdf_check(&path, Some("owner pw")));
    fails(&qpdf_check(&path, Some("wrong")));
    fails(&qpdf_check(&path, Some("owner")));
    let (o, map) = show_encryption(&path, None);
    ok(&o);
    assert!(text(&o).contains("Supplied password is user password"), "{}", text(&o));
    assert_eq!(map["User password"], "", "{}", text(&o));
    // The restrictions bind that anonymous reader: only printing is left.
    assert_eq!(map["print low resolution"], "allowed");
    assert_eq!(map["extract for any purpose"], "not allowed");
}

/// qpdf names the password it was given: the user password and the owner password are different keys, and neither is
/// taken for the other. pdfcpu has two flags (`--upw`, `--opw`) and the same rule.
#[test]
fn only_the_owner_password_is_the_owner() {
    let mut d = text_and_tables();
    d.set_encryption(Some(enc("user pw", "owner pw", Permissions::PRINT))).unwrap();
    let path = pdf_file("pw_owner", &pinned(&d, 4));
    let who = |pw: &str| {
        let (o, _) = show_encryption(&path, Some(pw));
        ok(&o);
        text(&o)
    };
    let (user, owner) = (who("user pw"), who("owner pw"));
    assert!(user.contains("Supplied password is user password") && !user.contains("is owner password"), "{user}");
    assert!(owner.contains("Supplied password is owner password") && !owner.contains("is user password"), "{owner}");
    assert!(user.contains("User password = user pw"), "{user}");

    if optional("pdfcpu", "version", "PDFGEN_REQUIRE_PDFCPU") {
        let pdfcpu = |flag: &str, pw: &str| run("pdfcpu", &["validate", "--mode", "strict", flag, pw, p(&path)]);
        ok(&pdfcpu("--upw", "user pw"));
        ok(&pdfcpu("--opw", "owner pw"));
        fails(&pdfcpu("--upw", "owner pw"));
        fails(&pdfcpu("--opw", "user pw"));
        fails(&pdfcpu("--upw", "wrong"));
    }
}

/// Passwords that are not plain ASCII, as long as the format allows, or full of characters a reader might treat
/// specially. They are used as their UTF-8 bytes (no SASLprep), and the three readers here take them the same way.
/// A reader that normalises (SASLprep) would see the same bytes for these NFC strings.
#[test]
fn unusual_passwords_open_in_qpdf_pdfcpu_and_ghostscript() {
    let long_user = "a".repeat(MAX_PASSWORD_BYTES);
    let long_owner = "\u{4e2d}".repeat(MAX_PASSWORD_BYTES / 3) + "a"; // 42 * 3 + 1 = 127 bytes
    assert_eq!(long_owner.len(), MAX_PASSWORD_BYTES);
    let cases: [(&str, &str); 5] = [
        ("caf\u{e9}", "\u{4e2d}\u{6587}pw"),
        (long_user.as_str(), long_owner.as_str()),
        ("x", "y"),
        ("sp ace", "#%&<>$!"),
        ("(paren)", "back\\slash"),
    ];
    let (have_gs, have_pdfcpu) = (optional("gs", "--version", "PDFGEN_REQUIRE_GS"), optional("pdfcpu", "version", "PDFGEN_REQUIRE_PDFCPU"));
    let doc = text_and_tables();
    let plain_png = have_gs.then(|| gs_page1(&pdf_file("unusual_plain", &doc.render().unwrap()), None, "unusual_plain").1.expect("gs renders the plain file"));
    for (i, (user, owner)) in cases.into_iter().enumerate() {
        let mut d = doc.clone();
        d.set_encryption(Some(enc(user, owner, Permissions::PRINT))).unwrap();
        let path = pdf_file(&format!("unusual_{i}"), &pinned(&d, 10 + i as u64));
        for pw in [user, owner] {
            let o = qpdf_check(&path, Some(pw));
            ok(&o);
            if have_gs {
                let (o, png) = gs_page1(&path, Some(pw), &format!("unusual_{i}"));
                assert!(png.as_deref() == plain_png.as_deref(), "case {i}: gs with {pw:?} did not draw the plain page: {}", text(&o));
            }
        }
        if have_pdfcpu {
            ok(&run("pdfcpu", &["validate", "--mode", "strict", "--upw", user, p(&path)]));
            ok(&run("pdfcpu", &["validate", "--mode", "strict", "--opw", owner, p(&path)]));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Ghostscript
// ---------------------------------------------------------------------------------------------------------

/// Page 1 of `pdf` as a 20 dpi PNG, drawn by Ghostscript with `password` (if any), and Ghostscript's output.
///
/// Ghostscript 10.00 exits 0 when it cannot open a file ("Couldn't initialise file ... Output may be incorrect") and
/// can crash (exit 139) on a wrong password, also for a file qpdf encrypted, so the exit status says nothing: the
/// answer is whether it wrote the PNG.
fn gs_page1(pdf: &Path, password: Option<&str>, name: &str) -> (Output, Option<Vec<u8>>) {
    let out = scratch(&format!("{name}_gs"), "out");
    let _ = std::fs::remove_file(&out);
    let output = format!("-sOutputFile={}", p(&out));
    let pw = password.map(|pw| format!("-sPDFPassword={pw}"));
    let mut args = vec!["-q", "-dNOPAUSE", "-dBATCH", "-sDEVICE=png16m", "-r20", "-dFirstPage=1", "-dLastPage=1", output.as_str()];
    if let Some(pw) = &pw {
        args.push(pw);
    }
    args.push(p(pdf));
    let o = run("gs", &args);
    (o, std::fs::read(&out).ok().filter(|b| !b.is_empty()))
}

/// Ghostscript opens every kind of encrypted document with the user and the owner password and draws page 1 byte for
/// byte as it draws the plain file. That needs every string and stream of the page, its fonts and its resources to
/// decrypt, in a reader that shares no code with qpdf.
#[test]
fn ghostscript_opens_the_encrypted_file_and_draws_the_same_page() {
    if !optional("gs", "--version", "PDFGEN_REQUIRE_GS") {
        return;
    }
    for (i, (name, doc)) in corpus().iter().enumerate() {
        let e = &configs()[i % 3];
        let plain = pdf_file(&format!("gs_{name}_plain"), &doc.render().unwrap());
        let (o, want) = gs_page1(&plain, None, &format!("gs_{name}_plain"));
        let want = want.unwrap_or_else(|| panic!("{name}: gs does not draw the plain file: {}", text(&o)));
        assert!(want.starts_with(b"\x89PNG"), "{name}");

        let mut d = doc.clone();
        d.set_encryption(Some(e.clone())).unwrap();
        let enc_path = pdf_file(&format!("gs_{name}_enc"), &pinned(&d, 200 + i as u64));
        let owner = if e.owner_password.is_empty() { &e.user_password } else { &e.owner_password };
        for (who, pw) in [("user", e.user_password.as_str()), ("owner", owner.as_str())] {
            let (o, got) = gs_page1(&enc_path, Some(pw), &format!("gs_{name}_enc"));
            assert!(got.is_some_and(|g| g == want), "{name}: gs with the {who} password does not draw the plain page: {}", text(&o));
        }
        // The user password may be empty: then no password opens it.
        if e.user_password.is_empty() {
            let (o, got) = gs_page1(&enc_path, None, &format!("gs_{name}_enc"));
            assert!(got.is_some_and(|g| g == want), "{name}: gs without a password does not draw the plain page: {}", text(&o));
        }
    }
}

#[test]
fn ghostscript_refuses_a_wrong_or_missing_password_and_draws_with_no_permissions() {
    if !optional("gs", "--version", "PDFGEN_REQUIRE_GS") {
        return;
    }
    let doc = text_and_tables();
    let (o, want) = gs_page1(&pdf_file("gs_pw_plain", &doc.render().unwrap()), None, "gs_pw_plain");
    let want = want.unwrap_or_else(|| panic!("gs does not draw the plain file: {}", text(&o)));

    let mut d = doc.clone();
    d.set_encryption(Some(enc("user pw", "owner pw", Permissions::NONE))).unwrap();
    let path = pdf_file("gs_pw_enc", &pinned(&d, 20));
    for pw in [None, Some("wrong"), Some("user"), Some("user pw "), Some("")] {
        let (o, got) = gs_page1(&path, pw, "gs_pw_enc");
        assert!(got.is_none(), "gs drew a page with the password {pw:?}: {}", text(&o));
    }
    // No permission at all: Ghostscript still draws the page (it enforces none when it rasterises).
    for pw in ["user pw", "owner pw"] {
        let (o, got) = gs_page1(&path, Some(pw), "gs_pw_enc");
        assert!(got.is_some_and(|g| g == want), "gs with {pw:?}: {}", text(&o));
    }
}

// ---------------------------------------------------------------------------------------------------------
// pdfcpu
// ---------------------------------------------------------------------------------------------------------

/// pdfcpu accepts what it accepts of the plain file (strict mode), reading the encrypted one with either password,
/// and reports the permission bits that were set.
#[test]
fn pdfcpu_reads_the_encrypted_file_and_reports_the_permission_bits() {
    if !optional("pdfcpu", "version", "PDFGEN_REQUIRE_PDFCPU") {
        return;
    }
    for (i, (name, doc)) in corpus().iter().enumerate() {
        let e = &configs()[i % 3];
        let plain = run("pdfcpu", &["validate", "--mode", "strict", p(&pdf_file(&format!("cpu_{name}_plain"), &doc.render().unwrap()))]);
        let mut d = doc.clone();
        d.set_encryption(Some(e.clone())).unwrap();
        let path = pdf_file(&format!("cpu_{name}_enc"), &pinned(&d, 400 + i as u64));
        let owner = if e.owner_password.is_empty() { &e.user_password } else { &e.owner_password };
        for (flag, pw) in [("--upw", e.user_password.as_str()), ("--opw", owner.as_str())] {
            let got = run("pdfcpu", &["validate", "--mode", "strict", flag, pw, p(&path)]);
            assert_eq!(got.status.code(), plain.status.code(), "{name} with {flag}: {} (plain: {})", text(&got), text(&plain));
        }
    }
    for flags in [0u8, 1, 4, 33, 129, 90, 255] {
        let flags = Permissions::from_bits(flags);
        let mut d = small();
        d.set_encryption(Some(enc("u", "o", flags))).unwrap();
        let path = pdf_file("cpu_perm", &pinned(&d, 7));
        let o = run("pdfcpu", &["permissions", "list", "--upw", "u", p(&path)]);
        ok(&o);
        let shown = text(&o);
        let bits = flag_bits(flags);
        assert!(shown.contains(&format!("permission bits: {bits:012b} (x{bits:03X})")), "{flags:?}: {shown}");
        for (flag, bit) in FLAGS {
            let line = format!("Bit {bit:>2}: {}", granted(flags, flag));
            assert!(shown.contains(&line), "{flags:?}: no {line:?} in {shown}");
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Randomness
// ---------------------------------------------------------------------------------------------------------

/// Every render draws a new file key, new salts and a new IV for each string and stream, so two renders differ in
/// every encrypted byte; yet both decrypt to what the plain file holds. Pinning the randomness makes a render
/// repeatable, so the randomness is the only difference.
#[test]
fn two_renders_of_one_document_differ_and_decrypt_to_the_same_content() {
    let doc = text_and_tables();
    let mut d = doc.clone();
    d.set_encryption(Some(enc("user", "owner", Permissions::PRINT | Permissions::ACCESSIBILITY))).unwrap();
    let (a, b) = (d.render().unwrap(), d.render().unwrap());
    assert_ne!(a, b);
    assert_eq!(a.len(), b.len(), "the size depends on the content, not on the randomness");

    let (da, db) = (encrypt_dict(&a), encrypt_dict(&b));
    for key in ["U", "O", "UE", "OE", "Perms"] {
        assert_ne!(hex_entry(&da, key), hex_entry(&db, key), "/{key} is the same in both renders");
    }
    let (sa, sb) = (streams(&a), streams(&b));
    assert_eq!(sa.len(), sb.len());
    assert!(sa.len() >= 5);
    for ((_, x), (_, y)) in sa.iter().zip(&sb) {
        assert_ne!(x[..16], y[..16], "a stream has the same IV in both renders");
        assert_ne!(x, y);
    }
    let ivs: std::collections::HashSet<&[u8]> = sa.iter().map(|(_, x)| &x[..16]).collect();
    assert_eq!(ivs.len(), sa.len(), "two streams of one file share an IV");

    // The file key is new on every render: qpdf shows it (the same for either password), and it differs.
    let key_of = |name: &str, bytes: &[u8], password: &str| {
        let o = run("qpdf", &["--show-encryption", "--show-encryption-key", &format!("--password={password}"), p(&pdf_file(name, bytes))]);
        ok(&o);
        String::from_utf8_lossy(&o.stdout).lines().find_map(|l| l.strip_prefix("Encryption key = ")).expect("qpdf prints the key").to_string()
    };
    let (key_a, key_b) = (key_of("rand_key_a", &a, "user"), key_of("rand_key_b", &b, "owner"));
    assert_eq!((key_a.len(), key_b.len()), (64, 64), "{key_a} {key_b}");
    assert_ne!(key_a, key_b, "the file key is the same in two renders");
    assert_eq!(key_a, key_of("rand_key_a_owner", &a, "owner"), "the user and the owner password unwrap one key");
    // The key is the first 32 bytes the random source gave, not something derived from the passwords.
    let mut first = [0u8; 32];
    entropy(5)(&mut first);
    let hex: String = first.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(key_of("rand_key_pinned", &pinned(&d, 5), "user"), hex);

    let want = qdf(&pdf_file("rand_plain", &doc.render().unwrap()), "rand_plain", None);
    for (name, bytes) in [("rand_a", &a), ("rand_b", &b)] {
        let got = qdf(&pdf_file(name, bytes), name, Some("owner"));
        assert!(got == want, "{name} differs from the plain file at {}", first_difference(&got, &want));
    }

    // Pinned randomness: the same bytes for the same source, other bytes for another.
    assert_eq!(pinned(&d, 5), pinned(&d, 5));
    assert_ne!(pinned(&d, 5), pinned(&d, 6));
    // And a document that is not encrypted never asks for any.
    let mut asked = false;
    let plain = doc.render_with_entropy(&mut |_| asked = true).unwrap();
    assert!(!asked);
    assert_eq!(plain, doc.render().unwrap());
}

/// The hex digits of every hex string in `text`.
fn hex_strings(text: &str) -> Vec<&str> {
    let (mut out, mut rest) = (Vec::new(), text);
    while let Some(i) = rest.find('<') {
        if rest[i..].starts_with("<<") {
            rest = &rest[i + 2..];
            continue;
        }
        let end = i + rest[i..].find('>').expect("a hex string ends");
        out.push(&rest[i + 1..end]);
        rest = &rest[end + 1..];
    }
    out
}

/// No IV is used twice in a file: every string and every stream starts with 16 bytes of its own. (Two values under
/// one key and one IV show whether they are equal or share a prefix.) Checked on the corpus with a pinned source, and
/// once more with the operating system's.
#[test]
fn no_iv_is_used_twice_in_one_file() {
    let (mut strings, mut stream_count) = (0, 0);
    let mut check = |name: &str, bytes: &[u8]| {
        let objs = objects(bytes);
        // The last object is the Encrypt dictionary: its strings are keys, not IV and ciphertext.
        let (_, rest) = objs.split_last().unwrap();
        let mut ivs: Vec<String> = rest.iter().flat_map(|(_, text)| hex_strings(text)).map(|s| s[..32].to_string()).collect();
        strings += ivs.len();
        let data = streams(bytes);
        stream_count += data.len();
        ivs.extend(data.iter().map(|(_, d)| d[..16].iter().map(|b| format!("{b:02X}")).collect::<String>()));
        let distinct: std::collections::HashSet<&String> = ivs.iter().collect();
        assert_eq!(distinct.len(), ivs.len(), "{name}: an IV is used twice among {} strings and streams", ivs.len());
    };
    for (i, (name, doc)) in corpus().iter().enumerate() {
        let mut d = doc.clone();
        d.set_encryption(Some(configs()[i % 3].clone())).unwrap();
        check(name, &pinned(&d, 500 + i as u64));
    }
    let mut real = corpus().into_iter().find(|(n, _)| *n == "everything").unwrap().1;
    real.set_encryption(Some(enc("user", "owner", Permissions::PRINT))).unwrap();
    check("everything, real randomness", &real.render().unwrap());
    assert!(strings > 50 && stream_count > 50, "{strings} strings and {stream_count} streams: too few to mean anything");
}

// ---------------------------------------------------------------------------------------------------------
// The file's structure
// ---------------------------------------------------------------------------------------------------------

/// `(id, text)` of every object of `bytes` in order: the text of an ordinary object, or the dictionary of a stream.
fn objects(bytes: &[u8]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut at = find(bytes, b"\n1 0 obj\n").expect("object 1") + 1;
    while !bytes[at..].starts_with(b"xref\n") {
        let head = at + find(&bytes[at..], b" 0 obj\n").expect("an object header");
        let id: usize = std::str::from_utf8(&bytes[at..head]).unwrap().parse().unwrap();
        let body = head + 7;
        let (obj_end, stream) = (find(&bytes[body..], b"\nendobj\n"), find(&bytes[body..], b"\nstream\n"));
        match (obj_end, stream) {
            (end, Some(s)) if end.map_or(true, |e| s < e) => {
                let dict = String::from_utf8_lossy(&bytes[body..body + s]).into_owned();
                let start = body + s + 8;
                let end = start + number_after(&dict, "/Length ");
                assert!(bytes[end..].starts_with(b"\nendstream\nendobj\n"), "object {id}: /Length is not the length of the data");
                out.push((id, dict));
                at = end + b"\nendstream\nendobj\n".len();
            }
            (Some(end), _) => {
                out.push((id, String::from_utf8_lossy(&bytes[body..body + end]).into_owned()));
                at = body + end + b"\nendobj\n".len();
            }
            _ => panic!("object {id} does not end"),
        }
    }
    out
}

/// The length in hex digits of every hex string in `text`, and whether it holds a literal string.
fn strings_in(text: &str) -> (Vec<usize>, bool) {
    let (b, mut i) = (text.as_bytes(), 0);
    let (mut lengths, mut literal) = (Vec::new(), false);
    while i < b.len() {
        match b[i] {
            b'(' => {
                literal = true;
                i += 1;
            }
            b'<' if b.get(i + 1) == Some(&b'<') => i += 2,
            b'<' => {
                let end = i + b[i..].iter().position(|&c| c == b'>').expect("a hex string ends");
                assert!(b[i + 1..end].iter().all(u8::is_ascii_hexdigit), "{}", &text[i..=end]);
                lengths.push(end - i - 1);
                i = end + 1;
            }
            _ => i += 1,
        }
    }
    (lengths, literal)
}

/// In an encrypted file no string is left as a literal string, every string is a whole number of blocks after its IV,
/// and every stream is too. (The `/Encrypt` dictionary, whose strings are the keys, is the one exception.)
#[test]
fn every_string_is_encrypted_and_every_stream_is_whole_blocks() {
    let mut strings = 0;
    for (i, (name, doc)) in corpus().iter().enumerate() {
        let mut d = doc.clone();
        d.set_encryption(Some(configs()[i % 3].clone())).unwrap();
        let bytes = pinned(&d, 300 + i as u64);
        let objs = objects(&bytes);
        let (last, rest) = objs.split_last().unwrap();
        assert_eq!(last.0, number_after(&trailer(&bytes), "/Encrypt"), "{name}: the Encrypt dictionary is the last object");
        for (id, text) in rest {
            let (lengths, literal) = strings_in(text);
            assert!(!literal, "{name}: object {id} holds a literal string: {text}");
            for digits in lengths {
                let n = digits / 2;
                assert!(digits % 2 == 0 && n >= 32 && n % 16 == 0, "{name}: object {id} has a string of {digits} hex digits: {text}");
                strings += 1;
            }
        }
        for (dict, data) in streams(&bytes) {
            assert!(data.len() >= 32 && data.len() % 16 == 0, "{name}: a stream of {} bytes: {dict}", data.len());
        }
    }
    assert!(strings > 50, "the corpus holds {strings} strings: too few to mean anything");
}

/// The dictionary is the standard handler's: revision 6, AES-256 for strings and streams, and the entries are the
/// sizes the format fixes (a user or owner string of 48 bytes, a key of 32, `/Perms` of 16).
#[test]
fn the_encrypt_dictionary_is_the_standard_handler_with_entries_of_fixed_size() {
    let flags = Permissions::PRINT | Permissions::COPY;
    let mut d = text_and_tables();
    d.set_encryption(Some(enc("user", "owner", flags))).unwrap();
    let dict = encrypt_dict(&pinned(&d, 8));
    for (key, n) in [("U", 48), ("O", 48), ("UE", 32), ("OE", 32), ("Perms", 16)] {
        let digits = hex_entry(&dict, key);
        assert_eq!(digits.len(), 2 * n, "/{key}");
        assert!(digits.bytes().all(|c| c.is_ascii_hexdigit()), "/{key}");
    }
    for part in [
        "/Filter /Standard",
        "/V 5 ",
        "/R 6 ",
        "/Length 256 ",
        "/EncryptMetadata true",
        "/CF << /StdCF << /AuthEvent /DocOpen /CFM /AESV3 /Length 32 >> >>",
        "/StmF /StdCF",
        "/StrF /StdCF",
    ] {
        assert!(dict.contains(part), "no {part:?} in {dict}");
    }
    assert!(dict.contains(&format!("/P {} ", p_of(flags))), "{dict}");
    assert_eq!(Encryption::new("u", "o", flags).level(), EncryptionLevel::Aes256);
}

/// The `/Encrypt` dictionary is the last object, written as it is; the trailer's `/ID` is two 16-byte strings, not
/// the 48 bytes an encrypted 16-byte string would be; and the file has a classic xref table, with no object or xref
/// stream (which the standard would have to encrypt or leave in the clear in other ways).
#[test]
fn the_encrypt_dictionary_and_the_id_are_written_in_the_clear() {
    let mut d = text_and_tables();
    d.set_encryption(Some(enc("user", "owner", Permissions::ALL))).unwrap();
    let bytes = pinned(&d, 9);
    let tr = trailer(&bytes);
    let (encrypt, size) = (number_after(&tr, "/Encrypt"), number_after(&tr, "/Size"));
    assert_eq!(encrypt, size - 1, "{tr}");
    let objs = objects(&bytes);
    assert_eq!(objs.len(), size - 1);
    let (id, dict) = objs.last().unwrap();
    assert_eq!(*id, encrypt);
    assert!(dict.starts_with("<< /Filter /Standard /V 5 /R 6 "), "{dict}");
    // /O, /OE, /U, /UE and /Perms: 48, 32, 48, 32 and 16 bytes of hex digits, nothing encrypted.
    assert!(strings_in(dict) == (vec![96, 64, 96, 64, 32], false), "{dict}");

    let ids = &tr[tr.find("/ID [").unwrap() + 4..];
    let ids = &ids[..=ids.find(']').unwrap()];
    assert_eq!(strings_in(ids), (vec![32, 32], false), "{ids}");
    let (first, second) = (&ids[2..34], &ids[37..69]);
    assert_eq!(first, second, "{ids}");

    assert!(find(&bytes, b"\nxref\n0 ").is_some());
    assert!(find(&bytes, b"/ObjStm").is_none() && find(&bytes, b"/XRef").is_none());
    // The xref offsets are those of the written objects: qpdf finds every one of them (a repair is a warning).
    ok(&qpdf_check(&pdf_file("clear_dict", &bytes), Some("owner")));
}

// ---------------------------------------------------------------------------------------------------------
// What is refused, and what is left alone
// ---------------------------------------------------------------------------------------------------------

fn bad_encryption(r: Result<(), Error>) -> String {
    match r {
        Err(Error::BadEncryption(m)) => m,
        other => panic!("expected Error::BadEncryption, got {other:?}"),
    }
}

/// The settings a document holds, if any.
fn settings(d: &Document) -> Option<(String, String, Permissions)> {
    d.encryption().map(|e| (e.user_password.clone(), e.owner_password.clone(), e.permissions))
}

/// `e` is refused with `Error::BadEncryption`; the message holds every fragment of `says` and none of the passwords of
/// 6 bytes or more (a shorter one is in any message); and the document keeps the settings it had.
fn refused(d: &mut Document, e: Encryption, says: &[&str]) {
    let before = settings(d);
    let m = bad_encryption(d.set_encryption(Some(e.clone())));
    for s in says {
        assert!(m.contains(s), "{s:?} is not in {m:?} for {e:?}");
    }
    for pw in [&e.user_password, &e.owner_password] {
        assert!(pw.len() < 6 || !m.contains(pw.as_str()), "the message echoes a password: {m}");
    }
    assert_eq!(settings(d), before, "a refused call changed the settings: {e:?}");
}

/// Every refusal, with distinctive passwords so that an echo shows.
fn all_refusals(d: &mut Document) {
    // An empty user password with nothing withheld: anyone opens the file with every right. The accessibility flag
    // is always granted, so all the others are nothing withheld too.
    for flags in [Permissions::ALL, Permissions::from_bits(223)] {
        for owner in ["", "owner-secret"] {
            refused(d, enc("", owner, flags), &["user password is empty", "not restricted", "protect nothing"]);
        }
    }
    // Restrictions with the user as the owner: an empty owner password, an equal one, or both empty.
    for bits in 0..=254u8 {
        let flags = Permissions::from_bits(bits);
        if !restricted(flags) {
            continue;
        }
        refused(d, enc("user-secret", "", flags), &["restricted", "owner password is empty, so it is the user password", "bind nobody"]);
        refused(d, enc("user-secret", "user-secret", flags), &["restricted", "the same as the user password", "bind nobody"]);
        refused(d, enc("", "", flags), &["restricted", "owner password is empty", "bind nobody"]);
    }
    // A control character in either password: C0, DEL and C1, NUL included.
    for c in ['\0', '\u{1}', '\n', '\t', '\u{1f}', '\u{7f}', '\u{80}', '\u{85}', '\u{9f}'] {
        refused(d, enc(format!("sw0rdfish{c}"), "owner-secret", Permissions::PRINT), &["user password has a control character", "SASLprep"]);
        refused(d, enc("user-secret", format!("{c}sw0rdfish"), Permissions::PRINT), &["owner password has a control character"]);
        refused(d, enc(format!("{c}"), "", Permissions::ALL), &["control character"]);
    }
    // Over 127 bytes (bytes, not characters).
    refused(d, enc("x".repeat(MAX_PASSWORD_BYTES + 1), "", Permissions::ALL), &["user password is 128 bytes", "longest allowed is 127"]);
    refused(d, enc("user-secret", "y".repeat(MAX_PASSWORD_BYTES + 1), Permissions::PRINT), &["owner password is 128 bytes"]);
    refused(d, enc("", "\u{e9}".repeat(64), Permissions::PRINT), &["owner password is 128 bytes"]);
}

#[test]
fn a_file_that_protects_nothing_is_refused_and_the_old_settings_stay() {
    let mut d = small();
    assert!(d.encryption().is_none());
    let plain = d.render().unwrap();
    all_refusals(&mut d);
    assert!(d.encryption().is_none());
    assert_eq!(d.render().unwrap(), plain);
    let shown = d.set_encryption(Some(enc("", "", Permissions::ALL))).unwrap_err().to_string();
    assert!(shown.starts_with("bad encryption: "), "{shown}");

    // What is accepted: a user password with any permissions and a different owner; a user password alone, or with
    // an equal owner, when nothing is withheld; and, when something is, a permissions-only file (no user password).
    for bits in 0..=255u8 {
        let flags = Permissions::from_bits(bits);
        d.set_encryption(Some(enc("user-secret", "owner-secret", flags))).unwrap();
        if restricted(flags) {
            d.set_encryption(Some(enc("", "owner-secret", flags))).unwrap();
        } else {
            d.set_encryption(Some(enc("user-secret", "", flags))).unwrap();
            d.set_encryption(Some(enc("user-secret", "user-secret", flags))).unwrap();
        }
    }
    // Passwords of 127 bytes, and characters that are not control characters, are fine (no SASLprep is applied).
    d.set_encryption(Some(enc("a".repeat(MAX_PASSWORD_BYTES), "\u{e9}".repeat(63), Permissions::ALL))).unwrap();
    for c in [' ', '\u{a0}', '\u{200b}', '\u{e9}', '\u{4e2d}', '\u{1F389}'] {
        d.set_encryption(Some(enc(format!("a{c}b"), format!("{c}o"), Permissions::PRINT))).unwrap();
    }

    // With settings in place every refusal leaves them, and so the file they make.
    d.set_encryption(Some(enc("keep user", "keep owner", Permissions::PRINT))).unwrap();
    let before = pinned(&d, 3);
    all_refusals(&mut d);
    assert_eq!(settings(&d), Some(("keep user".into(), "keep owner".into(), Permissions::PRINT)));
    assert_eq!(pinned(&d, 3), before, "a refusal changed the file");

    // A clone keeps them; `None` clears them, and the file is then what a document that never set them writes.
    assert!(d.clone().encryption().is_some());
    d.set_encryption(None).unwrap();
    assert!(d.encryption().is_none());
    assert_eq!(d.render().unwrap(), plain);
    assert!(find(&d.render().unwrap(), b"/Encrypt").is_none());
}

#[test]
fn the_passwords_are_not_in_the_debug_output() {
    let shown = format!("{:?}", enc("hunter2", "swordfish", Permissions::PRINT));
    assert!(!shown.contains("hunter2") && !shown.contains("swordfish"), "{shown}");
}

/// PDF/A forbids encryption: `render` fails naming it, whatever the permissions, and works again once the
/// encryption is off.
#[test]
fn pdfa_and_encryption_exclude_each_other() {
    let mut d = Document::new();
    let f = d.add_font(FONT.to_vec()).unwrap();
    d.add_text("ABC", f, 12.0);
    d.set_pdfa(Some(PdfaLevel::A4));
    d.render().expect("a PDF/A document without encryption renders");
    for bits in [0u8, 32, 255] {
        d.set_encryption(Some(enc("user", "owner", Permissions::from_bits(bits)))).expect("accepted here: the conflict is found by render");
        match d.render() {
            Err(Error::BadPdfa(m)) => assert!(m.contains("encrypt") && m.contains("PDF/A"), "{m}"),
            other => panic!("expected Error::BadPdfa, got {other:?}"),
        }
        assert!(matches!(d.render_with_entropy(&mut entropy(1)), Err(Error::BadPdfa(_))));
    }
    d.set_encryption(None).unwrap();
    d.render().unwrap();
    // The other order: encryption first, then PDF/A.
    let mut e = small();
    e.set_encryption(Some(enc("user", "owner", Permissions::ALL))).unwrap();
    e.render().unwrap();
    e.set_pdfa(Some(PdfaLevel::A4));
    assert!(matches!(e.render(), Err(Error::BadPdfa(_))));
}

/// PDF/UA and encryption go together with any permissions: bit 10 is always granted, so assistive technology can always
/// read the file (ISO 14289-2). Values that withhold everything, nearly everything, nothing, and the accessibility
/// flag alone and with another all render; two that differ only in the accessibility flag give the same bytes; and the
/// file opens and decrypts to the unencrypted PDF/UA file.
#[test]
fn a_pdfua_document_renders_encrypted_with_any_permissions() {
    let ua = pdfua_document();
    let plain = ua.render().expect("the document is PDF/UA without encryption");
    let want = qdf(&pdf_file("ua_plain", &plain), "ua_plain", None);
    let render = |bits: u8| {
        let mut d = ua.clone();
        d.set_encryption(Some(enc("user", "owner", Permissions::from_bits(bits)))).unwrap();
        d.render_with_entropy(&mut entropy(u64::from(bits & !32))).unwrap_or_else(|e| panic!("{bits}: {e}"))
    };
    for bits in [0u8, 1, 32, 33, 223, 254, 255] {
        let bytes = render(bits);
        if bits & 32 != 0 {
            assert!(bytes == render(bits & !32), "{bits}: the accessibility flag changed the file");
        }
        let path = pdf_file("ua_enc", &bytes);
        ok(&qpdf_check(&path, Some("user")));
        for pw in ["user", "owner"] {
            let got = qdf(&path, "ua_enc", Some(pw));
            assert!(got == want, "{bits} with the {pw} password differs from the plain file at {}", first_difference(&got, &want));
        }
    }
}
