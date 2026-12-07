//! Seeded random-input tests for `pdfgen_core`.
//!
//! Not coverage-guided: a splitmix64 generator builds random documents (text with awkward characters,
//! tables with zero/oversized/extra cells, raw and JPEG images, page breaks, and floats such as NaN,
//! infinity, zero and negatives), mutated JPEG headers and mutated PNG files. For every input `render` must not panic, must
//! return either `Ok` or one of the documented errors, and every `Ok` file must pass the Arlington and
//! content-stream checkers in `tests/common`. Every `QPDF_EVERY`-th file also goes through `qpdf --check`.
//!
//! A failure prints the seed and iteration. Reproduce with `PDFGEN_FUZZ_SEED=<seed> PDFGEN_FUZZ_ITERS=<n>`.
//! Defaults: seed 1, 300 documents, 3000 JPEG mutations and 1500 PNG files (each accepted one is rendered, every 10th is fully
//! checked). Raise `PDFGEN_FUZZ_ITERS` for a longer run.

mod common;

use pdfgen_core::{AnnotKind, Block, Document, Error, Field, FieldKind, Font, Image, Link, Svg, Table};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::Command;

const QPDF_EVERY: u64 = 20;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`; `n` must be > 0.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len() as u64) as usize]
    }
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

const EDGE_FLOATS: [f32; 12] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    0.0,
    -0.0,
    -1.0,
    -100.0,
    1e-30,
    f32::MIN_POSITIVE,
    1e30,
    f32::MAX,
    f32::EPSILON,
];

/// Mostly ordinary values in `lo..hi`, sometimes an awkward one.
fn float(r: &mut Rng, lo: f32, hi: f32) -> f32 {
    if r.chance(6) {
        *r.pick(&EDGE_FLOATS)
    } else {
        lo + (hi - lo) * (r.below(10_001) as f32 / 10_000.0)
    }
}

const FONTS: [Font; 4] = Font::ALL;

const CHAR_POOL: [char; 22] = [
    'a', 'b', 'Z', '0', ' ', ' ', '(', ')', '\\', '\n', '\r', '\t', '\0', '\u{7f}', '\u{85}', '\u{e9}', '\u{ff}', '\u{a0}', '\u{20ac}',
    '\u{1f600}', '\u{200d}', '\u{fffd}',
];

fn text(r: &mut Rng) -> String {
    let n = match r.below(10) {
        0 => 0,
        1..=6 => r.below(60),
        7 | 8 => r.below(500),
        _ => r.below(3000),
    };
    let word_len = if r.chance(15) { 1 + r.below(400) } else { 0 }; // long unbroken words force hard breaks
    let mut s = String::new();
    let mut run = 0;
    for _ in 0..n {
        if word_len > 0 && run < word_len {
            s.push('w');
            run += 1;
        } else {
            s.push(*r.pick(&CHAR_POOL));
            run = 0;
        }
    }
    s
}

/// Header-only JPEG: SOI, SOF`marker`, SOS, EOI. `parse_jpeg` stops at SOS.
fn jpeg(marker: u8, w: u16, h: u16, comps: u8) -> Vec<u8> {
    let mut b = vec![0xFF, 0xD8, 0xFF, marker];
    b.extend_from_slice(&(8 + 3 * comps as u16).to_be_bytes());
    b.push(8);
    b.extend_from_slice(&h.to_be_bytes());
    b.extend_from_slice(&w.to_be_bytes());
    b.push(comps);
    for i in 0..comps {
        b.extend_from_slice(&[i + 1, 0x11, 0]);
    }
    b.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9]);
    b
}

/// A random image and whether it is a header-only fake JPEG.
fn image(r: &mut Rng) -> Result<(Image, bool), Error> {
    match r.below(3) {
        0 | 1 => {
            let (w, h) = (1 + r.below(24) as u32, 1 + r.below(24) as u32);
            let ch = if r.chance(50) { 3 } else { 1 };
            let mut len = (w * h * ch) as usize;
            if r.chance(10) {
                len = len.wrapping_add(r.below(5) as usize).wrapping_sub(2); // sometimes wrong
            }
            let data: Vec<u8> = (0..len).map(|_| r.below(256) as u8).collect();
            (if ch == 3 { Image::rgb(w, h, data) } else { Image::gray(w, h, data) }).map(|i| (i, false))
        }
        _ => {
            let comps = *r.pick(&[1u8, 1, 3, 3, 3, 0, 2, 4]);
            let marker = *r.pick(&[0xC0u8, 0xC1, 0xC2, 0xC0]);
            // Aspect ratios far from 1 exercise the clamp to the page height.
            let (w, h) = (*r.pick(&[1u16, 7, 300, 4000, 65535, 0]), *r.pick(&[1u16, 9, 600, 4000, 65535, 0]));
            Image::jpeg(jpeg(marker, w, h, comps)).map(|i| (i, true))
        }
    }
}

fn table(r: &mut Rng) -> Table {
    // Malformed shapes are decided once per table: 5% no columns, 8% one row with too many cells. A per-row
    // chance would make nearly every multi-row table fail validation before reaching the layout code.
    let ncols = if r.chance(5) { 0 } else { 1 + r.below(5) as usize };
    let too_wide_row = r.chance(8);
    let column_widths: Vec<f32> = (0..ncols)
        .map(|_| match r.below(8) {
            0 => r.below(12) as f32, // narrower than the cell padding
            1 => 1.0e4,
            _ => float(r, 10.0, 200.0),
        })
        .collect();
    let row = |r: &mut Rng, extra: usize| -> Vec<String> {
        let n = r.below(ncols as u64 + 1) as usize + extra;
        // Mostly short cells; a long one is the usual cause of RowTooTall, which is worth hitting but rarely.
        (0..n).map(|_| if r.chance(4) { text(r) } else { text(r).chars().take(r.below(60) as usize).collect() }).collect()
    };
    let header = if r.chance(60) { Some(row(r, 0)) } else { None };
    let nrows = r.below(40);
    let bad_at = r.below(nrows.max(1));
    let rows: Vec<Vec<String>> = (0..nrows).map(|i| row(r, (too_wide_row && i == bad_at) as usize * (ncols + 1))).collect();
    Table { column_widths, header, rows, font_size: float(r, 4.0, 24.0) }
}

/// A random document, a description of it for failure messages, and whether it holds a header-only fake
/// JPEG (whose pixel data qpdf cannot decode).
fn document(r: &mut Rng) -> (Document, Vec<String>, bool) {
    let mut d = Document::new();
    let mut log = Vec::new();
    let mut fake_jpeg = false;
    for _ in 0..1 + r.below(8) {
        match r.below(5) {
            0 | 1 => {
                let (t, f, s) = (text(r), *r.pick(&FONTS), float(r, 4.0, 40.0));
                log.push(format!("text len={} font={f:?} size={s:?}", t.chars().count()));
                d.add(Block::Text { text: t, font: f, size: s });
            }
            2 => {
                let t = table(r);
                log.push(format!(
                    "table widths={:?} header={} rows={} size={:?}",
                    t.column_widths,
                    t.header.is_some(),
                    t.rows.len(),
                    t.font_size
                ));
                d.add(Block::Table(t));
            }
            3 => match image(r) {
                Ok((img, jpeg)) => {
                    let w = float(r, 1.0, 600.0);
                    log.push(format!("image {}x{} jpeg={jpeg} width={w:?}", img.width(), img.height()));
                    fake_jpeg |= jpeg;
                    d.add(Block::Image { image: img, width: w });
                }
                Err(e) => assert!(
                    matches!(e, Error::BadImageData(_) | Error::BadJpeg(_)),
                    "image constructor returned an undocumented error: {e:?}"
                ),
            },
            _ => {
                log.push("page break".into());
                d.add(Block::PageBreak);
            }
        }
    }
    // Annotations and fields come after the blocks above, so those documents keep their seeds.
    if r.chance(40) {
        let kind = *r.pick(&[AnnotKind::Highlight, AnnotKind::Underline, AnnotKind::StrikeOut, AnnotKind::Note]);
        let c: String = if r.chance(10) { text(r).chars().take(5000).collect() } else { text(r).chars().take(1 + r.below(40) as usize).collect() };
        match d.annotate_last(kind, &c) {
            Ok(()) => log.push(format!("annotation {kind:?} contents={}", c.chars().count())),
            Err(e) => assert!(matches!(e, Error::BadAnnotation(_)), "annotate_last returned an undocumented error: {e:?}"),
        }
    }
    // Mostly valid fields (unique names, sizes in range, clean values), with a few awkward ones, so that most of
    // the documents with fields still render and reach the Arlington check.
    let mut first_in_group = [true; 2];
    for idx in 0..r.below(4) {
        let raw = r.chance(8);
        let name: String = if raw { text(r).chars().take(140).collect() } else { format!("f{idx}") };
        let multiline = r.chance(50);
        let clean = |t: String| -> String { t.chars().filter(|c| !c.is_control() || (multiline && *c == '\n')).collect() };
        let value: String = text(r).chars().take(r.below(300) as usize).collect();
        let value = if raw { value } else { clean(value) };
        let (mut w, mut h) = (20.0 + float(r, 0.0, 475.0).abs().min(475.0), 8.0 + float(r, 0.0, 400.0).abs().min(400.0));
        let kind = match r.below(4) {
            0 => FieldKind::Text { value, multiline },
            1 => {
                h = w.min(100.0);
                w = h;
                FieldKind::Checkbox { checked: r.chance(50) }
            }
            2 => {
                h = w.min(100.0);
                w = h;
                let g = r.below(2) as usize;
                let selected = std::mem::take(&mut first_in_group[g]) && r.chance(60);
                FieldKind::Radio { group: format!("g{g}"), export: format!("e{idx}"), selected }
            }
            _ => FieldKind::Dropdown { options: (0..1 + r.below(4)).map(|i| format!("opt {i}")).collect(), selected: r.chance(50).then(|| r.below(4) as usize) },
        };
        if r.chance(5) {
            w = float(r, 6.0, 520.0);
            h = float(r, 6.0, 720.0);
        }
        let tooltip = r.chance(50).then(|| "tip".to_string());
        let radio = matches!(kind, FieldKind::Radio { .. });
        let name = if radio { String::new() } else { name };
        log.push(format!("field {name:?} {kind:?} {w:?}x{h:?}"));
        let (required, read_only) = if radio { (false, false) } else { (r.chance(30), r.chance(30)) };
        d.add_field(Field { name, kind, width: w, height: h, tooltip, required, read_only });
    }
    (d, log, fake_jpeg)
}

fn qpdf_check(bytes: &[u8], tag: &str) -> Result<(), String> {
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("fuzz-{tag}.pdf"));
    std::fs::write(&path, bytes).unwrap();
    let out = Command::new("qpdf")
        .args(["--check", path.to_str().unwrap()])
        .output()
        .expect("qpdf must be installed to run these tests (apt install qpdf)");
    let _ = std::fs::remove_file(&path);
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }
}

#[test]
fn random_documents_render_to_valid_pdfs_or_documented_errors() {
    let seed = env_u64("PDFGEN_FUZZ_SEED", 1);
    let iters = env_u64("PDFGEN_FUZZ_ITERS", 300);
    let (mut ok, mut rejected) = (0u64, 0u64);
    let mut by_error: std::collections::BTreeMap<&'static str, u64> = std::collections::BTreeMap::new();
    let mut failures: Vec<String> = Vec::new();
    for i in 0..iters {
        let mut r = Rng(seed.wrapping_add(i.wrapping_mul(0xD134_2543_DE82_EF95)));
        let (doc, log, fake_jpeg) = document(&mut r);
        let ctx = format!("seed={seed} iter={i}: [{}]", log.join("; "));
        match catch_unwind(AssertUnwindSafe(|| doc.render())) {
            Err(_) => failures.push(format!("{ctx}: render panicked")),
            Ok(Err(e)) => {
                rejected += 1;
                *by_error.entry(match e {
                    Error::BadTable(_) => "BadTable",
                    Error::RowTooTall => "RowTooTall",
                    Error::BadDimension(_) => "BadDimension",
                    Error::BadImageData(_) => "BadImageData",
                    Error::BadJpeg(_) => "BadJpeg",
                    Error::BadPng(_) => "BadPng",
                    Error::TooLarge(_) => "TooLarge",
                    Error::BadFont(_) => "BadFont",
                    Error::BadAnnotation(_) => "BadAnnotation",
                    Error::BadHtml(_) => "BadHtml",
                    Error::BadField(_) => "BadField",
                    Error::BadLimit(_) => "BadLimit",
                    Error::BadMetadata(_) => "BadMetadata",
                    Error::BadHeaderFooter(_) => "BadHeaderFooter",
                    Error::BadLink(_) => "BadLink",
                    Error::BadBookmark(_) => "BadBookmark",
                    Error::BadSvg(_) => "BadSvg",
                    Error::BadPdfa(_) => "BadPdfa",
                    Error::BadPdfUa(_) => "BadPdfUa",
                }).or_default() += 1;
            }
            Ok(Ok(bytes)) => {
                ok += 1;
                let mut errs = common::arlington_errors(&bytes);
                errs.extend(common::content::content_errors(&bytes));
                if i % QPDF_EVERY == 0 && !fake_jpeg {
                    if let Err(e) = qpdf_check(&bytes, &format!("{seed}-{i}")) {
                        errs.push(format!("qpdf --check failed: {}", e.trim()));
                    }
                }
                if !errs.is_empty() {
                    let shown: Vec<_> = errs.iter().take(3).cloned().collect();
                    failures.push(format!("{ctx}: {} violation(s), first: {}", errs.len(), shown.join(" | ")));
                }
            }
        }
    }
    eprintln!("fuzz documents: seed={seed} iters={iters} rendered={ok} rejected={rejected} {by_error:?} failed={}", failures.len());
    assert!(failures.is_empty(), "{} of {iters} documents failed:\n{}", failures.len(), failures.join("\n"));
    assert!(ok > iters / 4, "generator is too hostile: only {ok} of {iters} documents rendered");
}

#[test]
fn mutated_jpeg_headers_never_panic_and_embed_validly() {
    let seed = env_u64("PDFGEN_FUZZ_SEED", 1);
    let iters = env_u64("PDFGEN_FUZZ_ITERS", 300) * 10;
    let mut accepted = 0u64;
    let mut failures: Vec<String> = Vec::new();
    for i in 0..iters {
        let mut r = Rng(seed ^ 0xA5A5_A5A5_0000_0000u64.wrapping_add(i.wrapping_mul(0x9E37_79B9)));
        let mut b = jpeg(*r.pick(&[0xC0u8, 0xC2]), 1 + r.below(2000) as u16, 1 + r.below(2000) as u16, *r.pick(&[1u8, 3]));
        match r.below(4) {
            0 => {
                for _ in 0..1 + r.below(4) {
                    let at = r.below(b.len() as u64) as usize;
                    b[at] = r.below(256) as u8;
                }
            }
            1 => b.truncate(r.below(b.len() as u64 + 1) as usize),
            2 => {
                let at = r.below(b.len() as u64 + 1) as usize;
                let junk: Vec<u8> = (0..r.below(12)).map(|_| r.below(256) as u8).collect();
                b.splice(at..at, junk);
            }
            _ => b = (0..r.below(40)).map(|_| r.below(256) as u8).collect(),
        }
        let ctx = format!("seed={seed} iter={i} bytes={b:02x?}");
        let built = match catch_unwind(AssertUnwindSafe(|| Image::jpeg(b.clone()))) {
            Err(_) => {
                failures.push(format!("{ctx}: Image::jpeg panicked"));
                continue;
            }
            Ok(Err(Error::BadJpeg(_))) => continue,
            Ok(Err(e)) => {
                failures.push(format!("{ctx}: undocumented error {e:?}"));
                continue;
            }
            Ok(Ok(img)) => img,
        };
        accepted += 1;
        let mut d = Document::new();
        d.add_image(built, 1.0 + r.below(500) as f32);
        match catch_unwind(AssertUnwindSafe(|| d.render())) {
            Err(_) => failures.push(format!("{ctx}: render panicked")),
            Ok(Err(e)) => failures.push(format!("{ctx}: render failed {e:?}")),
            Ok(Ok(bytes)) => {
                // Every accepted header is rendered; the slow full conformance walk covers every 10th, since
                // these files differ from each other only in the image's width, height and component count.
                if accepted % 10 == 1 {
                    let mut errs = common::arlington_errors(&bytes);
                    errs.extend(common::content::content_errors(&bytes));
                    if !errs.is_empty() {
                        failures.push(format!("{ctx}: {} violation(s), first: {}", errs.len(), errs[0]));
                    }
                }
            }
        }
    }
    eprintln!("fuzz jpeg: seed={seed} iters={iters} accepted={accepted} failed={}", failures.len());
    assert!(failures.is_empty(), "{} of {iters} inputs failed:\n{}", failures.len(), failures.join("\n"));
    assert!(accepted > 0, "no mutated header was accepted; the mutations are too destructive to test embedding");
}

// ---- PNG --------------------------------------------------------------------------------------------------

const ADAM7: [(usize, usize, usize, usize); 7] =
    [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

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

type Chunks = Vec<([u8; 4], Vec<u8>)>;

/// A PNG as chunks. Random header fields (mostly a valid colour type and depth), a palette and a `tRNS` chunk of
/// plausible and wrong sizes, and scanlines of exactly the length the header implies, so most files get past the
/// size checks into the filters, the sample unpacking and the palette lookup.
fn png_chunks(r: &mut Rng) -> Chunks {
    let ctype = if r.chance(5) { *r.pick(&[1u8, 5, 7]) } else { *r.pick(&[0u8, 2, 3, 4, 6]) };
    let valid: &[u8] = match ctype {
        0 => &[1, 2, 4, 8, 16],
        2 | 4 | 6 => &[8, 16],
        3 => &[1, 2, 4, 8],
        _ => &[8],
    };
    let depth = if r.chance(90) { *r.pick(valid) } else { *r.pick(&[0u8, 1, 3, 8, 16, 32]) };
    let interlace = *r.pick(&[0u8, 0, 1, 1, 1, 2]);
    let (w, h) = (1 + r.below(20) as usize, 1 + r.below(20) as usize);
    let bits_pp = depth as usize * match ctype { 0 | 3 => 1, 2 => 3, 4 => 2, _ => 4 };
    let passes: &[(usize, usize, usize, usize)] = if interlace == 1 { &ADAM7 } else { &[(0, 0, 1, 1)] };
    let mut raw = Vec::new();
    for &(xs, ys, dx, dy) in passes {
        if xs >= w || ys >= h {
            continue;
        }
        let (pw, ph) = ((w - xs).div_ceil(dx), (h - ys).div_ceil(dy));
        for _ in 0..ph {
            raw.push(if r.chance(97) { r.below(5) as u8 } else { r.below(256) as u8 });
            raw.extend((0..(pw * bits_pp).div_ceil(8)).map(|_| r.below(256) as u8));
        }
    }
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[depth, ctype, 0, 0, interlace]);
    if r.chance(2) {
        ihdr.pop();
    }
    let mut chunks: Chunks = vec![(*b"IHDR", ihdr)];
    if ctype == 3 || r.chance(5) {
        let n = if r.chance(70) { 1usize << depth.min(8) } else { 1 + r.below(300) as usize };
        chunks.push((*b"PLTE", (0..3 * n).map(|_| r.below(256) as u8).collect()));
    }
    if r.chance(40) {
        let len = match ctype {
            0 => 2,
            2 => 6,
            _ => r.below(20) as usize,
        };
        let len = if r.chance(10) { r.below(8) as usize } else { len };
        let data = (0..len).map(|_| if r.chance(50) { r.below(2) as u8 } else { r.below(256) as u8 }).collect();
        chunks.push((*b"tRNS", data));
    }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 1);
    let cut = r.below(z.len() as u64) as usize; // z is never empty
    if r.chance(30) && cut > 0 {
        chunks.push((*b"IDAT", z[..cut].to_vec()));
        chunks.push((*b"IDAT", z[cut..].to_vec()));
    } else {
        chunks.push((*b"IDAT", z));
    }
    if r.chance(10) {
        let at = 1 + r.below(chunks.len() as u64) as usize;
        chunks.insert(at, (*r.pick(&[*b"gAMA", *b"tEXt", *b"acTL", *b"zzzz", *b"XTRA"]), vec![1, 2, 3]));
    }
    chunks.push((*b"IEND", vec![]));
    chunks
}

/// A PNG file: the chunk list from `png_chunks`, usually mutated (bytes changed, a chunk dropped, repeated, swapped or
/// retyped), written with correct CRCs so the damage reaches the decoder instead of the CRC check, and now and then
/// with a wrong CRC, a cut end or trailing junk.
fn png_bytes(r: &mut Rng) -> Vec<u8> {
    let mut c = png_chunks(r);
    match r.below(7) {
        0 | 1 => {}
        2 => {
            for _ in 0..1 + r.below(3) {
                let k = r.below(c.len() as u64) as usize;
                if !c[k].1.is_empty() {
                    let at = r.below(c[k].1.len() as u64) as usize;
                    c[k].1[at] = r.below(256) as u8;
                }
            }
        }
        3 => {
            let k = r.below(c.len() as u64) as usize;
            c.remove(k);
        }
        4 => {
            let k = r.below(c.len() as u64) as usize;
            let again = c[k].clone();
            c.insert(k, again);
        }
        5 => {
            let (a, b) = (r.below(c.len() as u64) as usize, r.below(c.len() as u64) as usize);
            c.swap(a, b);
        }
        _ => {
            let k = r.below(c.len() as u64) as usize;
            for b in &mut c[k].0 {
                *b = r.below(256) as u8;
            }
        }
    }
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    for (ty, data) in &c {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = ty.to_vec();
        body.extend_from_slice(data);
        let mut crc = crc32(&body);
        if r.chance(2) {
            crc ^= 1 << r.below(32);
        }
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    if r.chance(5) {
        out.truncate(r.below(out.len() as u64 + 1) as usize);
    } else if r.chance(3) {
        out.extend((0..r.below(16)).map(|_| r.below(256) as u8));
    }
    out
}

#[test]
fn mutated_pngs_never_panic_and_embed_validly() {
    let seed = env_u64("PDFGEN_FUZZ_SEED", 1);
    let iters = env_u64("PDFGEN_FUZZ_ITERS", 300) * 5;
    let mut accepted = 0u64;
    let mut failures: Vec<String> = Vec::new();
    for i in 0..iters {
        let mut r = Rng(seed ^ 0x5EED_0000_0000_0000u64.wrapping_add(i.wrapping_mul(0x9E37_79B9)));
        let b = png_bytes(&mut r);
        let ctx = format!("seed={seed} iter={i} bytes={:02x?}", &b[..b.len().min(160)]);
        let built = match catch_unwind(AssertUnwindSafe(|| Image::png(&b))) {
            Err(_) => {
                failures.push(format!("{ctx}: Image::png panicked"));
                continue;
            }
            Ok(Err(Error::BadPng(m))) => {
                if m.chars().any(char::is_control) {
                    failures.push(format!("{ctx}: the error message holds a control character: {m:?}"));
                }
                continue;
            }
            Ok(Err(e)) => {
                failures.push(format!("{ctx}: undocumented error {e:?}"));
                continue;
            }
            Ok(Ok(img)) => img,
        };
        accepted += 1;
        let mut d = Document::new();
        d.add_image(built, 1.0 + r.below(500) as f32);
        match catch_unwind(AssertUnwindSafe(|| d.render())) {
            Err(_) => failures.push(format!("{ctx}: render panicked")),
            Ok(Err(e)) => failures.push(format!("{ctx}: render failed {e:?}")),
            Ok(Ok(bytes)) => {
                // The vendored Arlington subset has no model for a soft mask (`XObjectImageSoftMask`), so a file that
                // has one is not walked against it; `qpdf --check` takes its place here and veraPDF covers it in pdfa.rs.
                let soft = bytes.windows(6).any(|w| w == b"/SMask");
                if accepted % 10 == 1 {
                    let mut errs = if soft { Vec::new() } else { common::arlington_errors(&bytes) };
                    errs.extend(common::content::content_errors(&bytes));
                    if soft || accepted % 20 == 1 {
                        if let Err(e) = qpdf_check(&bytes, &format!("png-{seed}-{i}")) {
                            errs.push(format!("qpdf --check failed: {}", e.trim()));
                        }
                    }
                    if !errs.is_empty() {
                        failures.push(format!("{ctx}: {} violation(s), first: {}", errs.len(), errs[0]));
                    }
                }
            }
        }
    }
    eprintln!("fuzz png: seed={seed} iters={iters} accepted={accepted} failed={}", failures.len());
    assert!(failures.is_empty(), "{} of {iters} inputs failed:\n{}", failures.len(), failures.join("\n"));
    assert!(accepted > iters / 20, "only {accepted} of {iters} files were accepted; the generator is too destructive");
}

// ---- SVG --------------------------------------------------------------------------------------------------

/// A number as SVG text: usually ordinary, with `hostile` sometimes a value that must be rejected or clamped.
fn svg_num(r: &mut Rng, lo: f64, hi: f64, hostile: bool) -> String {
    const EDGE: [&str; 14] = ["0", "-0", "1e39", "1e-39", "NaN", "inf", "-1", "1e5", "32767", "32768", ".5e1", "1e308", "+3", "5."];
    if hostile && r.chance(4) {
        return (*r.pick(&EDGE)).to_string();
    }
    let v = lo + (hi - lo) * (r.below(100_001) as f64 / 100_000.0);
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn svg_colour(r: &mut Rng, hostile: bool) -> String {
    const OK: [&str; 10] = ["red", "#0f0", "#12ab34", "rgb(10,20,30)", "rgb(50%,60%,70%)", "steelblue", "none", "currentColor", "black", "White"];
    const BAD: [&str; 5] = ["url(#g)", "transparent", "#12", "rgb(1,2)", "hsl(1,2%,3%)"];
    if hostile && r.chance(5) {
        (*r.pick(&BAD)).to_string()
    } else {
        (*r.pick(&OK)).to_string()
    }
}

thread_local! {
    /// Whether the SVG being generated defines the gradient `gr`, so a paint may name it.
    static GRADIENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A `fill` or `stroke` value: a colour, or the gradient `gr` when the document has one.
fn svg_paint(r: &mut Rng, hostile: bool) -> String {
    if GRADIENT.with(|g| g.get()) && r.chance(25) {
        "url(#gr)".to_string()
    } else {
        svg_colour(r, hostile)
    }
}

/// A `linearGradient` or `radialGradient` with the id `gr`, mostly valid; with `hostile` sometimes a feature that
/// must be rejected.
fn svg_gradient(r: &mut Rng, hostile: bool) -> String {
    let mut attrs = String::from(r#" id="gr""#);
    let user = r.chance(40);
    if user {
        attrs.push_str(r#" gradientUnits="userSpaceOnUse""#);
    }
    if r.chance(25) {
        attrs.push_str(&format!(r#" gradientTransform="{}""#, svg_transform(r, hostile)));
    }
    if hostile && r.chance(15) {
        attrs.push_str(r.pick(&[r#" spreadMethod="reflect""#, r##" href="#x""##, r#" fr="0.1""#, r#" gradientUnits="viewport""#]));
    }
    let (lo, hi) = if user { (0.0, 100.0) } else { (0.0, 1.0) };
    let linear = r.chance(50);
    for n in if linear { &["x1", "y1", "x2", "y2"][..] } else { &["cx", "cy", "r"][..] } {
        if r.chance(60) {
            attrs.push_str(&format!(r#" {n}="{}""#, svg_num(r, lo, hi, hostile)));
        }
    }
    let mut stops = String::new();
    for _ in 0..r.below(6) {
        let colour = *r.pick(&["red", "#0f0", "#12ab34", "rgb(10,20,30)", "steelblue", "black", "White"]);
        let offset = if r.chance(20) { format!("{}%", r.below(101)) } else { svg_num(r, -0.2, 1.2, hostile) };
        let opacity = if hostile && r.chance(10) { r#" stop-opacity="0.5""# } else { "" };
        stops.push_str(&format!(r#"<stop offset="{offset}" stop-color="{colour}"{opacity}/>"#));
    }
    let tag = if linear { "linearGradient" } else { "radialGradient" };
    format!("<{tag}{attrs}>{stops}</{tag}>")
}

fn svg_transform(r: &mut Rng, hostile: bool) -> String {
    let mut parts = Vec::new();
    for _ in 0..r.below(4) {
        let n = |r: &mut Rng, lo, hi| svg_num(r, lo, hi, hostile);
        parts.push(match r.below(6) {
            0 => format!("translate({} {})", n(r, -50.0, 50.0), n(r, -50.0, 50.0)),
            1 => format!("scale({})", n(r, 0.2, 3.0)),
            2 => format!("scale({},{})", n(r, 0.2, 3.0), n(r, 0.2, 3.0)),
            3 => format!("rotate({} {} {})", n(r, -360.0, 360.0), n(r, 0.0, 100.0), n(r, 0.0, 100.0)),
            4 => format!("skewX({})", n(r, -60.0, 60.0)),
            _ => format!("matrix({} {} {} {} {} {})", n(r, 0.5, 2.0), n(r, -1.0, 1.0), n(r, -1.0, 1.0), n(r, 0.5, 2.0), n(r, -20.0, 20.0), n(r, -20.0, 20.0)),
        });
    }
    parts.join(if r.chance(50) { " " } else { ", " })
}

/// Path data: random commands with the right number of arguments (arc flags are 0 or 1).
fn svg_path(r: &mut Rng, hostile: bool) -> String {
    let mut d = format!("M{} {}", svg_num(r, 0.0, 100.0, hostile), svg_num(r, 0.0, 100.0, hostile));
    for _ in 0..r.below(16) {
        let cmd = *r.pick(&['M', 'm', 'L', 'l', 'H', 'h', 'V', 'v', 'C', 'c', 'S', 's', 'Q', 'q', 'T', 't', 'A', 'a', 'Z', 'z']);
        d.push(' ');
        d.push(cmd);
        let args = match cmd.to_ascii_uppercase() {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            _ => 0,
        };
        for k in 0..args {
            if cmd.to_ascii_uppercase() == 'A' && (k == 3 || k == 4) {
                d.push_str(if r.chance(50) { " 0" } else { " 1" });
            } else {
                d.push(' ');
                d.push_str(&svg_num(r, -20.0, 120.0, hostile));
            }
        }
    }
    if hostile && r.chance(4) {
        d.push_str(*r.pick(&[" L", " X 1", " 1 2 3", ",", " A 1 1 0 2 0 5 5"]));
    }
    d
}

/// Presentation attributes: a random subset, mostly valid.
fn svg_style(r: &mut Rng, hostile: bool) -> String {
    let mut a = String::new();
    let mut add = |name: &str, v: String| a.push_str(&format!(r#" {name}="{v}""#));
    if r.chance(60) {
        add("fill", svg_paint(r, hostile));
    }
    if r.chance(40) {
        add("stroke", svg_paint(r, hostile));
    }
    if r.chance(30) {
        add("stroke-width", svg_num(r, 0.0, 12.0, hostile));
    }
    if r.chance(20) {
        add("stroke-linecap", (*r.pick(&["butt", "round", "square"])).into());
    }
    if r.chance(20) {
        add("stroke-linejoin", (*r.pick(&["miter", "round", "bevel"])).into());
    }
    if r.chance(10) {
        add("stroke-miterlimit", svg_num(r, 1.0, 10.0, hostile));
    }
    if r.chance(20) {
        add("stroke-dasharray", (0..1 + r.below(4)).map(|_| svg_num(r, 0.5, 9.0, false)).collect::<Vec<_>>().join(if r.chance(50) { " " } else { "," }));
    }
    if r.chance(10) {
        add("stroke-dashoffset", svg_num(r, -10.0, 10.0, hostile));
    }
    if r.chance(15) {
        add("fill-rule", (*r.pick(&["nonzero", "evenodd"])).into());
    }
    if r.chance(25) {
        add("fill-opacity", svg_num(r, 0.0, 1.0, hostile));
    }
    if r.chance(15) {
        add("stroke-opacity", svg_num(r, 0.0, 1.0, hostile));
    }
    if hostile && r.chance(10) {
        add("opacity", svg_num(r, 0.0, 1.0, hostile));
    }
    if r.chance(10) {
        add("color", svg_colour(r, false));
    }
    if r.chance(5) {
        add("display", (*r.pick(&["none", "inline"])).into());
    }
    if r.chance(15) {
        add("style", format!("fill:{};stroke-width:{}", svg_paint(r, hostile), svg_num(r, 0.0, 5.0, hostile)));
    }
    let t = svg_transform(r, hostile);
    if !t.is_empty() {
        add("transform", t);
    }
    a
}

fn svg_text(r: &mut Rng) -> String {
    const POOL: [&str; 14] = ["a", "B", " ", "  ", "(", ")", "\\", "&amp;", "&lt;", "\n", "\u{e9}", "\u{4e2d}", "\u{20ac}", "wide words"];
    (0..r.below(20)).map(|_| *r.pick(&POOL)).collect()
}

fn svg_shape(r: &mut Rng, hostile: bool) -> String {
    let st = svg_style(r, hostile);
    let n = |r: &mut Rng, lo, hi| svg_num(r, lo, hi, hostile);
    match r.below(8) {
        0 => format!(r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}"{st}/>"#, n(r, 0.0, 80.0), n(r, 0.0, 80.0), n(r, 0.0, 60.0), n(r, 0.0, 60.0), n(r, 0.0, 10.0)),
        1 => format!(r#"<circle cx="{}" cy="{}" r="{}"{st}/>"#, n(r, 0.0, 100.0), n(r, 0.0, 100.0), n(r, 0.0, 40.0)),
        2 => format!(r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}"{st}/>"#, n(r, 0.0, 100.0), n(r, 0.0, 100.0), n(r, 0.0, 40.0), n(r, 0.0, 40.0)),
        3 => format!(r#"<line x1="{}" y1="{}" x2="{}" y2="{}"{st}/>"#, n(r, 0.0, 100.0), n(r, 0.0, 100.0), n(r, 0.0, 100.0), n(r, 0.0, 100.0)),
        4 => {
            let pts: Vec<String> = (0..2 * (1 + r.below(6))).map(|_| n(r, 0.0, 100.0)).collect();
            format!(r#"<{0} points="{1}"{st}/>"#, if r.chance(50) { "polyline" } else { "polygon" }, pts.join(" "))
        }
        5 | 6 => format!(r#"<path d="{}"{st}/>"#, svg_path(r, hostile)),
        _ => {
            let fam = *r.pick(&["Helvetica", "monospace", "Courier New", "Georgia, serif", "'Courier'"]);
            // A stroked text is rejected, so the text carries `stroke="none"` and not the random stroke.
            let st = st.replace("fill=\"url(#gr)\"", "fill=\"red\"").replace("fill:url(#gr)", "fill:red");
            let st = format!("{} stroke=\"none\"", st.replace(" stroke=\"", " data-s=\""));
            format!(
                r#"<text x="{}" y="{}" font-size="{}" font-family="{fam}" font-weight="{}" text-anchor="{}"{st}>{}</text>"#,
                n(r, 0.0, 100.0),
                n(r, 0.0, 100.0),
                n(r, 1.0, 30.0),
                r.pick(&["normal", "bold", "700", "400"]),
                r.pick(&["start", "middle", "end"]),
                svg_text(r)
            )
        }
    }
}

/// A random SVG document from the supported subset; with `hostile` some values are ones that must be rejected.
fn svg_source(r: &mut Rng, hostile: bool) -> String {
    let mut root = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg""#);
    let (vw, vh) = (svg_num(r, 1.0, 400.0, hostile), svg_num(r, 1.0, 400.0, hostile));
    root.push_str(&format!(r#" viewBox="{} {} {vw} {vh}""#, svg_num(r, -50.0, 50.0, hostile), svg_num(r, -50.0, 50.0, hostile)));
    if r.chance(30) {
        root.push_str(&format!(r#" width="{}{}" height="{}""#, svg_num(r, 10.0, 500.0, false), r.pick(&["", "px", "pt", "mm", "in"]), svg_num(r, 10.0, 500.0, false)));
    }
    if r.chance(30) {
        root.push_str(&format!(r#" preserveAspectRatio="{}""#, r.pick(&["none", "xMinYMin", "xMidYMid slice", "xMaxYMax meet", "xMinYMax slice"])));
    }
    root.push('>');
    let gradient = r.chance(40);
    GRADIENT.with(|g| g.set(gradient));
    if gradient {
        root.push_str(&svg_gradient(r, hostile));
    }
    let mut ids = 0;
    if r.chance(30) {
        root.push_str("<defs>");
        for _ in 0..1 + r.below(3) {
            ids += 1;
            let s = svg_shape(r, hostile);
            // Put the id on the first element of the fragment.
            let at = s.find(' ').unwrap_or(s.len());
            root.push_str(&format!(r#"{} id="d{ids}"{}"#, &s[..at], &s[at..]));
        }
        root.push_str("</defs>");
    }
    // One clip path, referenced by some groups and shapes below (a text cannot be a clip, so it becomes a rect).
    let clip = r.chance(35);
    if clip {
        let mut s = svg_shape(r, hostile);
        if s.starts_with("<text") {
            s = r#"<rect width="40" height="40"/>"#.to_string();
        }
        let rule = if r.chance(40) { format!(r#" clip-rule="{}""#, r.pick(&["nonzero", "evenodd"])) } else { String::new() };
        let tf = if r.chance(20) { format!(r#" transform="{}""#, svg_transform(r, hostile)) } else { String::new() };
        root.push_str(&format!(r#"<clipPath id="k"{rule}{tf}>{s}</clipPath>"#));
    }
    let clip_attr = |r: &mut Rng| -> &'static str {
        if clip && r.chance(40) {
            r##" clip-path="url(#k)""##
        } else if hostile && r.chance(3) {
            r##" clip-path="url(#missing)""##
        } else {
            ""
        }
    };
    for _ in 0..1 + r.below(12) {
        match r.below(10) {
            0 | 1 => {
                let st = svg_style(r, hostile);
                root.push_str(&format!("<g{st}{}>", clip_attr(r)));
                for _ in 0..1 + r.below(4) {
                    let s = svg_shape(r, hostile);
                    let at = s.find(|c| c == ' ' || c == '/' || c == '>').unwrap_or(s.len());
                    root.push_str(&format!("{}{}{}", &s[..at], clip_attr(r), &s[at..]));
                }
                root.push_str("</g>");
            }
            2 if ids > 0 => {
                let st = svg_style(r, hostile);
                root.push_str(&format!(r##"<use href="#d{}" x="{}" y="{}"{st}/>"##, 1 + r.below(ids), svg_num(r, -10.0, 60.0, hostile), svg_num(r, -10.0, 60.0, hostile)));
            }
            _ => {
                let s = svg_shape(r, hostile);
                let at = s.find(|c| c == ' ' || c == '/' || c == '>').unwrap_or(s.len());
                root.push_str(&format!("{}{}{}", &s[..at], clip_attr(r), &s[at..]));
            }
        }
    }
    root.push_str("</svg>");
    root
}

/// The documented errors of rendering a document that holds an SVG.
fn svg_render_error_ok(e: &Error) -> bool {
    matches!(e, Error::BadDimension(_) | Error::TooLarge(_) | Error::BadSvg(_))
}

/// Checks a rendered file: Arlington, content stream and, for every `QPDF_EVERY`-th, `qpdf --check`.
fn check_rendered(bytes: &[u8], i: u64, tag: &str) -> Vec<String> {
    let mut errs = common::arlington_errors(bytes);
    errs.extend(common::content::content_errors(bytes));
    if i % QPDF_EVERY == 0 {
        if let Err(e) = qpdf_check(bytes, &format!("{tag}-{i}")) {
            errs.push(format!("qpdf --check failed: {}", e.trim()));
        }
    }
    errs
}

/// A document around one SVG: sometimes text first, an anchor, a bookmark, a link, a second page.
fn svg_document(r: &mut Rng, svg: Svg) -> Document {
    let mut d = Document::new();
    if r.chance(30) {
        d.add_text("before", Font::Helvetica, 12.0);
    }
    if r.chance(20) {
        d.add_anchor("a");
    }
    if r.chance(20) {
        d.add_bookmark("b", 1);
    }
    let w = float(r, 1.0, 700.0);
    d.add_svg(svg.clone(), w);
    if r.chance(20) {
        let _ = d.link_last(Link::Uri("https://example.com".into()));
    }
    if r.chance(30) {
        d.add_svg(svg, float(r, 1.0, 700.0));
    }
    d
}

#[test]
fn random_svgs_render_to_valid_pdfs_or_documented_errors() {
    let seed = env_u64("PDFGEN_FUZZ_SEED", 1);
    let iters = env_u64("PDFGEN_FUZZ_ITERS", 300);
    let (mut ok, mut rejected, mut render_err) = (0u64, 0u64, 0u64);
    let mut failures: Vec<String> = Vec::new();
    for i in 0..iters {
        let mut r = Rng(seed.wrapping_add(i.wrapping_mul(0xD134_2543_DE82_EF95)) ^ 0x5356_4700);
        let src = svg_source(&mut r, i % 3 == 0);
        let ctx = format!("seed={seed} iter={i}: {src}");
        let started = std::time::Instant::now();
        let svg = match catch_unwind(AssertUnwindSafe(|| Svg::parse(src.as_bytes()))) {
            Err(_) => {
                failures.push(format!("{ctx}: Svg::parse panicked"));
                continue;
            }
            Ok(Err(Error::BadSvg(m))) => {
                rejected += 1;
                if !m.starts_with("line ") {
                    failures.push(format!("{ctx}: the message has no line number: {m}"));
                }
                continue;
            }
            Ok(Err(e)) => {
                failures.push(format!("{ctx}: undocumented error {e:?}"));
                continue;
            }
            Ok(Ok(s)) => s,
        };
        let doc = svg_document(&mut r, svg);
        match catch_unwind(AssertUnwindSafe(|| doc.render())) {
            Err(_) => failures.push(format!("{ctx}: render panicked")),
            Ok(Err(e)) if svg_render_error_ok(&e) => render_err += 1,
            Ok(Err(e)) => failures.push(format!("{ctx}: undocumented render error {e:?}")),
            Ok(Ok(bytes)) => {
                ok += 1;
                let errs = check_rendered(&bytes, i, &format!("svg{seed}"));
                if !errs.is_empty() {
                    let shown: Vec<_> = errs.iter().take(3).cloned().collect();
                    failures.push(format!("{ctx}: {} violation(s), first: {}", errs.len(), shown.join(" | ")));
                }
            }
        }
        if started.elapsed().as_secs() > 20 {
            failures.push(format!("{ctx}: took {:?}", started.elapsed()));
        }
    }
    eprintln!("fuzz svg: seed={seed} iters={iters} rendered={ok} rejected={rejected} render_errors={render_err} failed={}", failures.len());
    assert!(failures.is_empty(), "{} of {iters} svgs failed:\n{}", failures.len(), failures.join("\n"));
    assert!(ok > iters / 4, "generator is too hostile: only {ok} of {iters} svgs rendered");
    assert!(rejected > 0, "no hostile value was rejected; the generator is not exercising the rejections");
}

#[test]
fn mutated_svgs_never_panic_and_success_is_valid() {
    let seed = env_u64("PDFGEN_FUZZ_SEED", 1);
    let iters = env_u64("PDFGEN_FUZZ_ITERS", 300) * 5;
    let (mut accepted, mut rejected) = (0u64, 0u64);
    let mut failures: Vec<String> = Vec::new();
    const JUNK: &[u8] = b"<>&\"'/=;:#()-+. ,eE0123456789\n\0\xff";
    for i in 0..iters {
        let mut r = Rng(seed ^ 0x4D55_5400_0000_0000u64.wrapping_add(i.wrapping_mul(0x9E37_79B9)));
        let mut b = svg_source(&mut r, false).into_bytes();
        for _ in 0..1 + r.below(2) {
            if b.is_empty() {
                break;
            }
            let at = r.below(b.len() as u64) as usize;
            match r.below(10) {
                // Most mutations keep the document well-formed: change a digit, drop or double a byte.
                0..=3 => {
                    if let Some(p) = (0..b.len()).map(|k| (at + k) % b.len()).find(|&p| b[p].is_ascii_digit()) {
                        b[p] = b'0' + r.below(10) as u8;
                    }
                }
                4 => {
                    b.remove(at);
                }
                5 => b.insert(at, b[at]),
                6 => b[at] = *r.pick(JUNK),
                7 => {
                    let junk: Vec<u8> = (0..1 + r.below(8)).map(|_| *r.pick(JUNK)).collect();
                    b.splice(at..at, junk);
                }
                8 => b.truncate(at),
                _ => {
                    // Duplicate a slice somewhere else.
                    let end = (at + 1 + r.below(200) as usize).min(b.len());
                    let piece = b[at..end].to_vec();
                    let to = r.below(b.len() as u64 + 1) as usize;
                    b.splice(to..to, piece);
                }
            }
        }
        let ctx = format!("seed={seed} iter={i} bytes={:?}", String::from_utf8_lossy(&b));
        let svg = match catch_unwind(AssertUnwindSafe(|| Svg::parse(&b))) {
            Err(_) => {
                failures.push(format!("{ctx}: Svg::parse panicked"));
                continue;
            }
            Ok(Err(Error::BadSvg(m))) => {
                rejected += 1;
                if !m.starts_with("line ") {
                    failures.push(format!("{ctx}: the message has no line number: {m}"));
                }
                continue;
            }
            Ok(Err(e)) => {
                failures.push(format!("{ctx}: undocumented error {e:?}"));
                continue;
            }
            Ok(Ok(s)) => s,
        };
        accepted += 1;
        let doc = svg_document(&mut r, svg);
        match catch_unwind(AssertUnwindSafe(|| doc.render())) {
            Err(_) => failures.push(format!("{ctx}: render panicked")),
            Ok(Err(e)) if svg_render_error_ok(&e) => {}
            Ok(Err(e)) => failures.push(format!("{ctx}: undocumented render error {e:?}")),
            Ok(Ok(bytes)) => {
                // Every accepted mutation is rendered; the slow conformance walk covers every 4th.
                if accepted % 4 == 1 {
                    let errs = check_rendered(&bytes, accepted, &format!("svgmut{seed}"));
                    if !errs.is_empty() {
                        failures.push(format!("{ctx}: {} violation(s), first: {}", errs.len(), errs[0]));
                    }
                }
            }
        }
    }
    eprintln!("fuzz svg bytes: seed={seed} iters={iters} accepted={accepted} rejected={rejected} failed={}", failures.len());
    assert!(failures.is_empty(), "{} of {iters} inputs failed:\n{}", failures.len(), failures.join("\n"));
    assert!(accepted > iters / 10, "the mutations are too destructive: only {accepted} of {iters} were accepted");
    assert!(rejected > iters / 10, "the mutations are too gentle: only {rejected} of {iters} were rejected");
}
