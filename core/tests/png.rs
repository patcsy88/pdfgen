//! `Image::png`: decoded pixels and soft masks as they land in the PDF, and what the decoder refuses.
//! PNGs are built here with a small encoder (stored zlib via `miniz_oxide`, all five filters, Adam7).

use lopdf::{Dictionary, Object};
use pdfgen_core::{Document, Error, Image};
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
