//! `Image::png`: decoded pixels and soft masks as they land in the PDF, and what the decoder refuses.
//! PNGs are built here with a small encoder (stored zlib via `miniz_oxide`, all five filters, Adam7).

mod common;

use lopdf::{Dictionary, Object};
use pdfgen_core::{Document, Error, Image, Limits};
use std::path::PathBuf;
use std::process::Command;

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
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = ty.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

/// `png` with one more chunk spliced in at byte offset `at`: 8 is right after the signature, 33 right after IHDR.
fn with_chunk(png: &[u8], at: usize, ty: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut c = Vec::new();
    chunk(&mut c, ty, data);
    let mut v = png[..at].to_vec();
    v.extend_from_slice(&c);
    v.extend_from_slice(&png[at..]);
    v
}

struct Png {
    w: u32,
    h: u32,
    depth: u8,
    ctype: u8,
    interlace: u8,
    plte: Option<Vec<u8>>,
    trns: Option<Vec<u8>>,
    /// Unfiltered scanlines, passes concatenated for Adam7, no filter bytes.
    rows: Vec<Vec<u8>>,
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (a as i32, b as i32, c as i32);
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Filters row `i` with filter type `i % 5` (restarting per pass is not needed: the decoder resets `prev` per pass,
/// so `prev` is passed in).
fn filter(ft: u8, cur: &[u8], prev: &[u8], bpp: usize) -> Vec<u8> {
    (0..cur.len())
        .map(|i| {
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let b = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i].wrapping_sub(match ft {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((a as u16 + b as u16) / 2) as u8,
                _ => paeth(a, b, c),
            })
        })
        .collect()
}

impl Png {
    fn new(w: u32, h: u32, depth: u8, ctype: u8) -> Png {
        Png { w, h, depth, ctype, interlace: 0, plte: None, trns: None, rows: vec![] }
    }

    fn channels(&self) -> usize {
        match self.ctype {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }

    /// `pass_starts` marks the first row of each Adam7 pass so filtering restarts there.
    fn encode(&self, pass_starts: &[usize]) -> Vec<u8> {
        let bpp = (self.depth as usize * self.channels()).div_ceil(8);
        let mut raw = Vec::new();
        let mut prev: Vec<u8> = vec![];
        for (i, row) in self.rows.iter().enumerate() {
            if i == 0 || pass_starts.contains(&i) {
                prev = vec![0; row.len()];
            }
            let ft = (i % 5) as u8;
            raw.push(ft);
            raw.extend(filter(ft, row, &prev, bpp));
            prev = row.clone();
        }
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&self.w.to_be_bytes());
        ihdr.extend_from_slice(&self.h.to_be_bytes());
        ihdr.extend_from_slice(&[self.depth, self.ctype, 0, 0, self.interlace]);
        chunk(&mut out, b"IHDR", &ihdr);
        if let Some(p) = &self.plte {
            chunk(&mut out, b"PLTE", p);
        }
        if let Some(t) = &self.trns {
            chunk(&mut out, b"tRNS", t);
        }
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        // Two IDAT chunks: the decoder must join them.
        let (a, b) = z.split_at(z.len() / 2);
        chunk(&mut out, b"IDAT", a);
        chunk(&mut out, b"IDAT", b);
        chunk(&mut out, b"IEND", &[]);
        out
    }
}

/// 8-bit samples, row-major, `channels` per pixel, as scanline rows.
fn rows8(w: usize, h: usize, ch: usize, f: impl Fn(usize, usize, usize) -> u8) -> Vec<Vec<u8>> {
    (0..h).map(|y| (0..w * ch).map(|i| f(i / ch, y, i % ch)).collect()).collect()
}

const ADAM7: [(usize, usize, usize, usize); 7] =
    [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

/// Splits full 8-bit rows into Adam7 passes; returns rows and the index where each non-empty pass starts.
fn adam7(w: usize, h: usize, ch: usize, full: &[Vec<u8>]) -> (Vec<Vec<u8>>, Vec<usize>) {
    let mut rows = vec![];
    let mut starts = vec![];
    for &(xs, ys, dx, dy) in &ADAM7 {
        if xs >= w || ys >= h {
            continue;
        }
        starts.push(rows.len());
        for y in (ys..h).step_by(dy) {
            let mut r = vec![];
            for x in (xs..w).step_by(dx) {
                r.extend_from_slice(&full[y][x * ch..(x + 1) * ch]);
            }
            rows.push(r);
        }
    }
    (rows, starts)
}

fn pix(x: usize, y: usize, c: usize) -> u8 {
    (x * 37 + y * 91 + c * 53 + 7) as u8
}

/// (width, height, colour space, pixel bytes, soft mask bytes) of every image XObject, in object order.
type Found = (i64, i64, String, Vec<u8>, Option<Vec<u8>>);

fn images(pdf: &[u8]) -> Vec<Found> {
    let doc = lopdf::Document::load_mem(pdf).unwrap();
    let mut ids: Vec<_> = doc.objects.keys().copied().collect();
    ids.sort();
    let mut v = vec![];
    for id in ids {
        let Object::Stream(s) = &doc.objects[&id] else { continue };
        if s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) != Some(b"Image") {
            continue;
        }
        let d: &Dictionary = &s.dict;
        let num = |k: &[u8]| d.get(k).unwrap().as_i64().unwrap();
        let cs = String::from_utf8(d.get(b"ColorSpace").unwrap().as_name().unwrap().to_vec()).unwrap();
        let mask = d.get(b"SMask").ok().map(|m| {
            let r = m.as_reference().unwrap();
            let Object::Stream(ms) = doc.get_object(r).unwrap() else { panic!("SMask is not a stream") };
            assert_eq!(ms.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), b"DeviceGray");
            assert_eq!((ms.dict.get(b"Width").unwrap().as_i64().unwrap(), ms.dict.get(b"Height").unwrap().as_i64().unwrap()), (num(b"Width"), num(b"Height")));
            ms.decompressed_content().unwrap()
        });
        v.push((num(b"Width"), num(b"Height"), cs, s.decompressed_content().unwrap(), mask));
    }
    // Soft masks are images too; drop the ones some other image points at.
    let masks: Vec<Vec<u8>> = v.iter().filter_map(|i| i.4.clone()).collect();
    v.retain(|i| !(i.2 == "DeviceGray" && i.4.is_none() && masks.contains(&i.3)));
    v
}

fn render(imgs: Vec<Image>) -> Vec<u8> {
    let mut d = Document::new();
    for i in imgs {
        d.add_image(i, 60.0);
    }
    let pdf = d.render().unwrap();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/test-pdfs");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("png_{:08x}.pdf", crc32(&pdf)));
    std::fs::write(&path, &pdf).unwrap();
    let r = Command::new("qpdf").args(["--check", path.to_str().unwrap()]).output().expect("qpdf must be installed");
    assert!(r.status.success(), "qpdf --check: {}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
    pdf
}

fn only(imgs: Vec<Image>) -> Found {
    let mut f = images(&render(imgs));
    assert_eq!(f.len(), 1);
    f.remove(0)
}

#[test]
fn rgba8_becomes_rgb_plus_soft_mask() {
    let (w, h) = (5usize, 3usize);
    let mut p = Png::new(w as u32, h as u32, 8, 6);
    p.rows = rows8(w, h, 4, |x, y, c| if c == 3 { (x * 60 + y) as u8 } else { pix(x, y, c) });
    let img = Image::png(&p.encode(&[])).unwrap();
    assert_eq!((img.width(), img.height()), (5, 3));
    let (fw, fh, cs, data, mask) = only(vec![img]);
    assert_eq!((fw, fh, cs.as_str()), (5, 3, "DeviceRGB"));
    let want: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| (0..3).map(move |c| pix(x, y, c)))).collect();
    assert_eq!(data, want);
    let wa: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| (x * 60 + y) as u8)).collect();
    assert_eq!(mask.unwrap(), wa);
}

#[test]
fn fully_opaque_alpha_has_no_soft_mask() {
    let mut p = Png::new(4, 4, 8, 6);
    p.rows = rows8(4, 4, 4, |x, y, c| if c == 3 { 255 } else { pix(x, y, c) });
    assert!(only(vec![Image::png(&p.encode(&[])).unwrap()]).4.is_none());
}

#[test]
fn every_filter_type_round_trips() {
    // 7 rows cycle through filters 0-4 and wrap; bpp 3 exercises the left/upper-left neighbours.
    let mut p = Png::new(6, 7, 8, 2);
    p.rows = rows8(6, 7, 3, pix);
    let (_, _, cs, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!(cs, "DeviceRGB");
    assert!(mask.is_none());
    assert_eq!(data, p.rows.concat());
}

#[test]
fn adam7_matches_non_interlaced() {
    // 11x9 leaves several passes with partial or zero width; 1x1 and 3x2 leave passes empty.
    for (w, h) in [(11usize, 9usize), (1, 1), (3, 2), (8, 8)] {
        let full = rows8(w, h, 4, |x, y, c| if c == 3 { (x * 20 + y * 9 + 1) as u8 } else { pix(x, y, c) });
        let mut flat = Png::new(w as u32, h as u32, 8, 6);
        flat.rows = full.clone();
        let mut inter = Png::new(w as u32, h as u32, 8, 6);
        inter.interlace = 1;
        let (rows, starts) = adam7(w, h, 4, &full);
        inter.rows = rows;
        let a = only(vec![Image::png(&flat.encode(&[])).unwrap()]);
        let b = only(vec![Image::png(&inter.encode(&starts)).unwrap()]);
        assert_eq!(a, b, "{w}x{h}");
    }
}

#[test]
fn palette_with_partial_trns_at_every_bit_depth() {
    let pal = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 10, 20, 30];
    for depth in [1u8, 2, 4, 8] {
        let n = (1usize << depth.min(2)).min(4); // indices 0..n
        let w = 7usize;
        let idx: Vec<usize> = (0..w).map(|x| x % n).collect();
        let mut row = vec![0u8; (w * depth as usize).div_ceil(8)];
        for (x, &i) in idx.iter().enumerate() {
            let bit = x * depth as usize;
            row[bit / 8] |= (i as u8) << (8 - depth as usize - bit % 8);
        }
        let mut p = Png::new(w as u32, 1, depth, 3);
        p.plte = Some(pal.clone());
        p.trns = Some(vec![0, 128]); // entries beyond the table are opaque
        p.rows = vec![row];
        let (_, _, cs, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
        assert_eq!(cs, "DeviceRGB");
        let want: Vec<u8> = idx.iter().flat_map(|&i| pal[3 * i..3 * i + 3].to_vec()).collect();
        assert_eq!(data, want, "depth {depth}");
        let wa: Vec<u8> = idx.iter().map(|&i| [0u8, 128].get(i).copied().unwrap_or(255)).collect();
        assert_eq!(mask.unwrap(), wa, "depth {depth}");
    }
}

#[test]
fn gray_scaling_16_bit_and_color_key() {
    // 2-bit gray: 0,1,2,3 -> 0,85,170,255. Key 1 makes the second pixel transparent.
    let mut p = Png::new(4, 1, 2, 0);
    p.rows = vec![vec![0b00_01_10_11]];
    p.trns = Some(vec![0, 1]);
    let (_, _, cs, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!(cs, "DeviceGray");
    assert_eq!(data, [0, 85, 170, 255]);
    assert_eq!(mask.unwrap(), [255, 0, 255, 255]);

    // 16-bit RGB keeps the high byte; key compares the full 16-bit triple.
    let mut p = Png::new(2, 1, 16, 2);
    p.rows = vec![vec![0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0x12, 0x34, 0x56, 0x78, 0x9A, 0xBD]];
    p.trns = Some(vec![0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC]);
    let (_, _, cs, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!(cs, "DeviceRGB");
    assert_eq!(data, [0x12, 0x56, 0x9A, 0x12, 0x56, 0x9A]);
    assert_eq!(mask.unwrap(), [0, 255], "only the exact key is transparent");
}

#[test]
fn gray_alpha_16_bit() {
    let mut p = Png::new(2, 1, 16, 4);
    p.rows = vec![vec![0xAA, 0x01, 0x40, 0x02, 0xBB, 0x01, 0xFF, 0x03]];
    let (_, _, cs, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!(cs, "DeviceGray");
    assert_eq!(data, [0xAA, 0xBB]);
    assert_eq!(mask.unwrap(), [0x40, 0xFF]);
}

#[test]
fn object_numbers_stay_right_when_masked_and_plain_images_mix() {
    // The masked image takes two objects; every image after it must still resolve to its own pixels.
    let mut a = Png::new(3, 2, 8, 6);
    a.rows = rows8(3, 2, 4, |x, y, c| if c == 3 { (x * 50) as u8 } else { pix(x, y, c) });
    let b = Image::rgb(2, 2, (0..12).map(|i| 200 + i as u8).collect()).unwrap();
    let mut c = Png::new(4, 1, 8, 6);
    c.rows = rows8(4, 1, 4, |x, _, ch| if ch == 3 { 10 + x as u8 } else { 99 });
    let f = images(&render(vec![Image::png(&a.encode(&[])).unwrap(), b, Image::png(&c.encode(&[])).unwrap()]));
    assert_eq!(f.len(), 3);
    assert_eq!((f[0].0, f[0].4.clone().unwrap()), (3, vec![0, 50, 100, 0, 50, 100]));
    assert_eq!((f[1].0, f[1].3.clone(), f[1].4.clone()), (2, (0..12).map(|i| 200 + i as u8).collect(), None));
    assert_eq!((f[2].0, f[2].4.clone().unwrap()), (4, vec![10, 11, 12, 13]));
}

#[test]
fn malformed_pngs_are_refused_not_panicked() {
    let mut ok = Png::new(4, 4, 8, 2);
    ok.rows = rows8(4, 4, 3, pix);
    let good = ok.encode(&[]);
    assert!(Image::png(&good).is_ok());
    let bad = |b: &[u8], what: &str| match Image::png(b) {
        Err(Error::BadPng(_)) => {}
        other => panic!("{what}: expected BadPng, got {other:?}"),
    };

    bad(b"", "empty");
    bad(&good[..7], "short signature");
    let mut v = good.clone();
    v[1] = b'X';
    bad(&v, "signature");
    for cut in [20, 33, good.len() - 13, good.len() - 1] {
        bad(&good[..cut], &format!("truncated at {cut}"));
    }
    let mut v = good.clone();
    v[20] ^= 1; // inside IHDR: CRC no longer matches
    bad(&v, "IHDR CRC");

    let with = |f: &dyn Fn(&mut Png)| {
        let mut p = Png::new(4, 4, 8, 2);
        p.rows = rows8(4, 4, 3, pix);
        f(&mut p);
        p.encode(&[])
    };
    bad(&with(&|p| p.w = 0), "zero width");
    bad(&with(&|p| p.h = 0), "zero height");
    bad(&with(&|p| p.depth = 4), "RGB at 4 bits");
    bad(&with(&|p| p.ctype = 5), "colour type 5");
    bad(&with(&|p| p.interlace = 2), "interlace method 2");
    bad(&with(&|p| p.w = 5), "data shorter than the header says");
    bad(&with(&|p| p.rows.pop().map(drop).unwrap()), "a row missing");
    bad(&with(&|p| p.trns = Some(vec![0; 3])), "tRNS of the wrong length on RGB");
    bad(&with(&|p| {
        p.ctype = 6;
        p.rows = rows8(4, 4, 4, pix);
        p.trns = Some(vec![0; 6]);
    }), "tRNS on RGBA");
    bad(&with(&|p| {
        p.ctype = 3;
        p.rows = rows8(4, 4, 1, |_, _, _| 0);
    }), "palette image without PLTE");
    bad(&with(&|p| {
        p.ctype = 3;
        p.plte = Some(vec![1, 2, 3]);
        p.rows = rows8(4, 4, 1, |x, _, _| x as u8);
    }), "palette index out of range");
    bad(&with(&|p| {
        p.ctype = 3;
        p.plte = Some(vec![1, 2, 3, 4]);
        p.rows = rows8(4, 4, 1, |_, _, _| 0);
    }), "PLTE not a multiple of 3");
    bad(&with(&|p| {
        p.ctype = 3;
        p.plte = Some(vec![1, 2, 3, 4, 5, 6]);
        p.trns = Some(vec![0; 3]);
        p.rows = rows8(4, 4, 1, |x, _, _| (x % 2) as u8);
    }), "tRNS with more entries than the palette");
    bad(&with_chunk(&good, 8, b"gAMA", &[0; 4]), "a chunk ahead of IHDR");
    let mut v = good.clone();
    let idat = good.windows(4).position(|w| w == b"IDAT").unwrap();
    v[idat + 4] ^= 1; // first byte of the IDAT data: its CRC no longer matches
    bad(&v, "IDAT CRC");
}

#[test]
fn pixel_limit_is_checked_before_inflating() {
    // A 60000x60000 header with no usable data must be refused on size, not by trying to allocate it.
    let mut p = Png::new(60000, 60000, 8, 6);
    p.rows = vec![vec![0; 4]];
    match Image::png(&p.encode(&[])) {
        Err(Error::BadPng(m)) => assert!(m.contains("limit"), "{m}"),
        other => panic!("expected BadPng over the limit, got {other:?}"),
    }
}

#[test]
fn decoded_size_is_checked_before_inflating() {
    // The scanline data passes its cap in both cases; what would be allocated afterwards does not. The IDAT holds
    // one tiny row, so a decoder that got as far as inflating would fail with a different message.
    let refused = |p: &Png, what: &str| match Image::png(&p.encode(&[])) {
        Err(Error::BadPng(m)) => assert!(m.contains("decoded"), "{what}: {m}"),
        other => panic!("{what}: expected BadPng over the decoded limit, got {other:?}"),
    };
    // 10000 x 10000 at 1 bit: 12.5 MB of scanlines, 300 MB of RGB and 100 MB of mask once decoded.
    let mut p = Png::new(10000, 10000, 1, 3);
    p.plte = Some(vec![0, 0, 0, 255, 255, 255]);
    p.trns = Some(vec![0]);
    p.rows = vec![vec![0; 3]];
    refused(&p, "1-bit palette with tRNS");
    // One row of 89478485 RGB pixels: the scanlines are exactly 256 MiB and the pixels 256 MiB - 1, so a colour key's
    // mask is what takes the decoded image over the cap.
    let mut p = Png::new(89_478_485, 1, 8, 2);
    p.trns = Some(vec![0; 6]);
    p.rows = vec![vec![0; 3]];
    refused(&p, "RGB with a colour key");
    p.trns = None;
    match Image::png(&p.encode(&[])) {
        Err(Error::BadPng(m)) => assert!(m.starts_with("image data is"), "without the mask both caps hold: {m}"),
        other => panic!("expected BadPng for the short scanline data, got {other:?}"),
    }
}

#[test]
fn add_png_is_held_to_the_content_limit_before_inflating() {
    // 40 x 25 gray is 1000 bytes decoded, from a few dozen bytes of PNG.
    let mut p = Png::new(40, 25, 8, 0);
    p.rows = rows8(40, 25, 1, pix);
    let png = p.encode(&[]);
    let mut limits = Limits::default();
    limits.max_content_bytes = 1500;
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    d.add_png(&png, 60.0).unwrap();
    // 500 bytes are left: the second one is refused and the document keeps the one it has.
    match d.add_png(&png, 60.0) {
        Err(Error::BadPng(m)) => assert!(m.contains("would take 1000 bytes") && m.contains("over the 500 byte limit"), "{m}"),
        other => panic!("expected BadPng over the limit, got {other:?}"),
    }
    assert_eq!(images(&d.render().unwrap()).len(), 1);

    // An image added by hand counts, and a PNG of exactly what is left is accepted: 1000 + 1000 fits in 2000.
    limits.max_content_bytes = 2000;
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    d.add_image(Image::gray(40, 25, vec![0; 1000]).unwrap(), 60.0);
    d.add_png(&png, 60.0).unwrap();
    assert!(matches!(d.add_png(&png, 60.0), Err(Error::BadPng(_))));

    // Refused from the header: this one declares 100 MB of pixels and carries one row, so a decoder that got as far
    // as inflating it would fail with another message. At the default limit it does get that far.
    let mut p = Png::new(10000, 10000, 8, 0);
    p.rows = vec![vec![0; 10000]];
    let hostile = p.encode(&[]);
    limits.max_content_bytes = 1 << 20;
    let mut d = Document::new();
    d.set_limits(limits).unwrap();
    match d.add_png(&hostile, 60.0) {
        Err(Error::BadPng(m)) => assert!(m.contains("would take 100000000 bytes"), "{m}"),
        other => panic!("expected BadPng over the limit, got {other:?}"),
    }
    match Document::new().add_png(&hostile, 60.0) {
        Err(Error::BadPng(m)) => assert!(m.starts_with("image data is"), "{m}"),
        other => panic!("expected BadPng for the short scanline data, got {other:?}"),
    }
}

#[test]
fn colour_key_is_masked_to_the_bit_depth() {
    // A key is two bytes per sample in the file; below 16 bits only the low `depth` bits count.
    let mut p = Png::new(2, 1, 8, 0);
    p.rows = vec![vec![0, 7]];
    p.trns = Some(vec![0x01, 0x00]);
    let (_, _, cs, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!((cs.as_str(), data, mask.unwrap()), ("DeviceGray", vec![0, 7], vec![0, 255]), "8-bit gray, key 0x0100 is 0");

    let mut p = Png::new(2, 1, 1, 0);
    p.rows = vec![vec![0b01_000000]];
    p.trns = Some(vec![0xFF, 0xFF]);
    let (_, _, _, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!((data, mask.unwrap()), (vec![0, 255], vec![255, 0]), "1-bit gray, key 0xFFFF is 1");

    let mut p = Png::new(2, 1, 8, 2);
    p.rows = vec![vec![0x12, 0x34, 0x56, 0x12, 0x34, 0x57]];
    p.trns = Some(vec![0xAB, 0x12, 0xCD, 0x34, 0xEF, 0x56]);
    let (_, _, _, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!((data.len(), mask.unwrap()), (6, vec![0, 255]), "8-bit RGB, key (0x12, 0x34, 0x56)");

    // At 16 bits nothing is masked: the whole value must match.
    let mut p = Png::new(2, 1, 16, 0);
    p.rows = vec![vec![0x12, 0x34, 0x02, 0x34]];
    p.trns = Some(vec![0x12, 0x34]);
    let (_, _, _, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!((data, mask.unwrap()), (vec![0x12, 0x02], vec![0, 255]), "16-bit gray");
}

#[test]
fn ancillary_chunks_are_skipped_and_unknown_critical_ones_refused() {
    let mut p = Png::new(3, 2, 8, 2);
    p.rows = rows8(3, 2, 3, pix);
    let good = p.encode(&[]);
    let want = only(vec![Image::png(&good).unwrap()]);
    // Colour management, text, physical size and APNG chunks after IHDR, and a private ancillary one.
    for ty in [b"gAMA", b"iCCP", b"pHYs", b"tEXt", b"acTL", b"fcTL", b"zzzz"] {
        let png = with_chunk(&good, 33, ty, &[1, 2, 3, 4, 5]);
        let name = String::from_utf8_lossy(ty);
        assert_eq!(only(vec![Image::png(&png).unwrap_or_else(|e| panic!("{name}: {e}"))]), want, "{name}");
    }
    // APNG frame data after the default image's IDAT.
    let png = with_chunk(&good, good.len() - 12, b"fdAT", &[0, 0, 0, 1, 9, 9]);
    assert_eq!(only(vec![Image::png(&png).unwrap()]), want, "fdAT");

    // An upper-case first letter makes a chunk critical: one the decoder does not know cannot be skipped.
    for ty in [b"XTRA", b"Abcd"] {
        match Image::png(&with_chunk(&good, 33, ty, &[0])) {
            Err(Error::BadPng(m)) => assert!(m.contains("critical") && m.contains(&*String::from_utf8_lossy(ty)), "{m}"),
            other => panic!("{}: expected BadPng, got {other:?}", String::from_utf8_lossy(ty)),
        }
    }
}

#[test]
fn chunk_type_in_an_error_is_printable() {
    let mut p = Png::new(1, 1, 8, 0);
    p.rows = vec![vec![0]];
    let good = p.encode(&[]);
    // A chunk of four bytes that are not letters and a wrong CRC, right after IHDR: the message must not carry them.
    let mut v = good[..33].to_vec();
    v.extend_from_slice(&[0, 0, 0, 0, 0x0A, 0x1B, b'[', b'2', 0, 0, 0, 0]);
    v.extend_from_slice(&good[33..]);
    match Image::png(&v) {
        Err(Error::BadPng(m)) => {
            assert!(m.contains("CRC"), "{m}");
            assert!(!m.chars().any(char::is_control), "{m:?}");
        }
        other => panic!("expected BadPng, got {other:?}"),
    }
    // An ordinary type is still named.
    let mut v = good.clone();
    v[20] ^= 1;
    match Image::png(&v) {
        Err(Error::BadPng(m)) => assert!(m.contains("IHDR"), "{m}"),
        other => panic!("expected BadPng, got {other:?}"),
    }
}

/// Packs samples of `depth` bits (1, 2, 4, 8 or 16) into one scanline, most significant bit first.
fn pack(depth: usize, samples: &[u16]) -> Vec<u8> {
    let mut row = vec![0u8; (samples.len() * depth).div_ceil(8)];
    for (i, &s) in samples.iter().enumerate() {
        match depth {
            16 => row[2 * i..2 * i + 2].copy_from_slice(&s.to_be_bytes()),
            8 => row[i] = s as u8,
            _ => row[i * depth / 8] |= (s as u8) << (8 - depth - i * depth % 8),
        }
    }
    row
}

#[test]
fn adam7_matches_non_interlaced_below_8_bits_and_at_16() {
    for (ctype, depth) in [(0u8, 1usize), (0, 2), (0, 4), (0, 16), (3, 1), (3, 2), (3, 4), (3, 8)] {
        let max: u32 = if depth == 16 { 0xFFFF } else { (1 << depth) - 1 };
        let pal: Vec<u8> = (0..=max.min(255) as usize).flat_map(|i| [(i * 3) as u8, (255 - i) as u8, (i ^ 0x55) as u8]).collect();
        for (w, h) in [(11usize, 9usize), (1, 1), (3, 2), (8, 8), (9, 3)] {
            let val = |x: usize, y: usize| (((x * 7 + y * 5 + 1) * 4001) as u32 % (max + 1)) as u16;
            let full: Vec<Vec<u16>> = (0..h).map(|y| (0..w).map(|x| val(x, y)).collect()).collect();
            let mut flat = Png::new(w as u32, h as u32, depth as u8, ctype);
            flat.rows = full.iter().map(|r| pack(depth, r)).collect();
            let mut inter = Png::new(w as u32, h as u32, depth as u8, ctype);
            inter.interlace = 1;
            let (mut rows, mut starts) = (vec![], vec![]);
            for &(xs, ys, dx, dy) in &ADAM7 {
                if xs >= w || ys >= h {
                    continue;
                }
                starts.push(rows.len());
                for y in (ys..h).step_by(dy) {
                    let samples: Vec<u16> = (xs..w).step_by(dx).map(|x| full[y][x]).collect();
                    rows.push(pack(depth, &samples));
                }
            }
            inter.rows = rows;
            if ctype == 3 {
                flat.plte = Some(pal.clone());
                inter.plte = Some(pal.clone());
            }
            let ctx = format!("colour type {ctype}, {depth} bits, {w}x{h}");
            let f = images(&render(vec![Image::png(&flat.encode(&[])).unwrap(), Image::png(&inter.encode(&starts)).unwrap()]));
            assert_eq!(f.len(), 2, "{ctx}");
            assert_eq!(f[0], f[1], "{ctx}: interlaced and plain differ");
            if ctype == 0 {
                let want: Vec<u8> = full.iter().flatten().map(|&v| if depth == 16 { (v >> 8) as u8 } else { (v as u32 * 255 / max) as u8 }).collect();
                assert_eq!(f[0].3, want, "{ctx}: gray scaling");
            }
        }
    }
}

#[test]
fn rgba_16_bit_and_gray_alpha_8_bit() {
    let mut p = Png::new(2, 1, 16, 6);
    p.rows = vec![vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0x01, 0x02]];
    let (_, _, cs, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!(cs, "DeviceRGB");
    assert_eq!(data, [0x11, 0x33, 0x55, 0x99, 0xBB, 0xDD]);
    assert_eq!(mask.unwrap(), [0x77, 0x01]);

    let mut p = Png::new(2, 1, 8, 4);
    p.rows = vec![vec![10, 200, 20, 0]];
    let (_, _, cs, data, mask) = only(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert_eq!((cs.as_str(), data, mask.unwrap()), ("DeviceGray", vec![10, 20], vec![200, 0]));
}

/// Replaces `from` with `to` (the same length, so the xref stays valid) in the first place it occurs.
fn patch(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let at = bytes.windows(from.len()).position(|w| w == from.as_bytes()).unwrap_or_else(|| panic!("{from} not in the file"));
    let mut out = bytes.to_vec();
    out[at..at + from.len()].copy_from_slice(to.as_bytes());
    out
}

#[test]
fn a_soft_mask_is_walked_against_its_arlington_model() {
    let mut p = Png::new(2, 2, 8, 6);
    p.rows = rows8(2, 2, 4, |x, y, c| if c == 3 { (x * 100 + y * 50) as u8 } else { pix(x, y, c) });
    let pdf = render(vec![Image::png(&p.encode(&[])).unwrap()]);
    assert!(pdf.windows(6).any(|w| w == b"/SMask"), "the PNG has a soft mask");
    assert_eq!(common::arlington_errors(&pdf), Vec::<String>::new());

    // The mask is an image of its own with a model (`XObjectImageSoftMask`): a wrong value in it is reported.
    for (from, to, expect) in [
        ("/ColorSpace /DeviceGray", "/ColorSpace /DeviceGrax", "ColorSpace"),
        ("/ColorSpace /DeviceGray /BitsPerComponent 8", "/ColorSpace /DeviceGray /BitsPerComponent 7", "BitsPerComponent"),
    ] {
        let errs = common::arlington_errors(&patch(&pdf, from, to));
        assert!(errs.iter().any(|e| e.contains("/SMask") && e.contains(expect)), "patching `{from}` should be reported in the soft mask ({expect}); got {errs:?}");
    }

    // `SMaskInData` above 0 says the mask comes from the image's own data, so an `SMask` beside it is a violation;
    // 0 is allowed, and so is no `SMaskInData` at all (the check above).
    for (value, ok) in [(0, true), (1, false)] {
        let mut doc = lopdf::Document::load_mem(&pdf).unwrap();
        let id = doc
            .objects
            .iter()
            .find(|(_, o)| matches!(o, Object::Stream(s) if s.dict.has(b"SMask")))
            .map(|(id, _)| *id)
            .expect("an image with an SMask");
        let Some(Object::Stream(s)) = doc.objects.get_mut(&id) else { unreachable!() };
        s.dict.set("SMaskInData", Object::Integer(value));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        let errs = common::arlington_errors(&out);
        assert_eq!(errs.is_empty(), ok, "SMaskInData {value} beside an SMask: {errs:?}");
        if !ok {
            assert!(errs.iter().any(|e| e.contains("SMask")), "{errs:?}");
        }
    }
}
