//! PNG decoder for [`crate::Image::png`]: colour types 0, 2, 3, 4 and 6, bit depths 1 to 16, Adam7 interlacing,
//! `PLTE` and `tRNS`. Output is 8-bit gray or RGB plus an optional 8-bit alpha plane. Colour management chunks
//! (`gAMA`, `cHRM`, `sRGB`, `iCCP`) and animation chunks are ignored: an APNG decodes as its default image. Any
//! other chunk whose type starts with an upper-case letter is critical, and an unknown one is an error.

use crate::Error;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Largest frame a header may declare, as for JPEG.
const MAX_PIXELS: u64 = 100_000_000;

/// Largest inflated scanline data, the default content ceiling.
const MAX_RAW_BYTES: u64 = 256 << 20;

/// Largest decoded image, pixels and soft mask together: the default content ceiling again. The image counts toward
/// `max_content_bytes` once it is laid out, so a larger one can never render.
const MAX_DECODED_BYTES: u64 = 256 << 20;

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[n] = c;
        n += 1;
    }
    t
};

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8))
}

fn bad<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::BadPng(m.into()))
}

/// A chunk type for an error message: the four letters, or hex when a byte is not an ASCII letter, so a file cannot
/// put control characters into the message.
fn type_name(ty: &[u8]) -> String {
    if ty.iter().all(u8::is_ascii_alphabetic) {
        String::from_utf8_lossy(ty).into_owned()
    } else {
        ty.iter().fold(String::from("0x"), |s, b| s + &format!("{b:02x}"))
    }
}

pub(crate) struct Decoded {
    pub width: u32,
    pub height: u32,
    /// True for one byte per pixel, false for RGB.
    pub gray: bool,
    pub pixels: Vec<u8>,
    /// One byte per pixel; `None` when every pixel is opaque.
    pub alpha: Option<Vec<u8>>,
}

/// (x start, y start, x step, y step) of each Adam7 pass.
const ADAM7: [(usize, usize, usize, usize); 7] =
    [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (a as i16, b as i16, c as i16);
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

/// Reverses filter `ft` in place on `cur`. `prev` is the row above, already unfiltered, or `None` for the first row
/// of a pass, which counts as all zeros.
fn unfilter(ft: u8, cur: &mut [u8], prev: Option<&[u8]>, bpp: usize) -> Result<(), Error> {
    let up = |i: usize| prev.map_or(0, |p| p[i]);
    match ft {
        0 => {}
        1 => {
            for i in bpp..cur.len() {
                cur[i] = cur[i].wrapping_add(cur[i - bpp]);
            }
        }
        2 => {
            for i in 0..cur.len() {
                cur[i] = cur[i].wrapping_add(up(i));
            }
        }
        3 => {
            for i in 0..cur.len() {
                let a = if i >= bpp { cur[i - bpp] as u16 } else { 0 };
                cur[i] = cur[i].wrapping_add(((a + up(i) as u16) / 2) as u8);
            }
        }
        4 => {
            for i in 0..cur.len() {
                let (a, c) = if i >= bpp { (cur[i - bpp], up(i - bpp)) } else { (0, 0) };
                cur[i] = cur[i].wrapping_add(paeth(a, up(i), c));
            }
        }
        n => return bad(format!("unknown filter type {n}")),
    }
    Ok(())
}

/// Sample number `idx` of an unfiltered row.
fn sample(row: &[u8], idx: usize, depth: usize) -> u16 {
    match depth {
        8 => row[idx] as u16,
        16 => u16::from_be_bytes([row[2 * idx], row[2 * idx + 1]]),
        _ => {
            let bit = idx * depth;
            let shift = 8 - depth - (bit % 8);
            ((row[bit / 8] >> shift) & ((1u8 << depth) - 1)) as u16
        }
    }
}

/// `budget` is the most bytes of decoded pixels and soft mask the caller will take. It is checked with the fixed cap
/// before the image data is inflated.
pub(crate) fn decode(b: &[u8], budget: u64) -> Result<Decoded, Error> {
    if b.len() < 8 || b[..8] != SIGNATURE {
        return bad("missing PNG signature");
    }
    let mut pos = 8;
    let mut ihdr: Option<&[u8]> = None;
    let mut plte: Option<&[u8]> = None;
    let mut trns: Option<&[u8]> = None;
    let mut idat: Vec<u8> = Vec::new();
    let mut ended = false;
    while pos < b.len() {
        if b.len() - pos < 12 {
            return bad("truncated chunk");
        }
        let len = u32::from_be_bytes([b[pos], b[pos + 1], b[pos + 2], b[pos + 3]]) as usize;
        if len > b.len() - pos - 12 {
            return bad("truncated chunk");
        }
        let ty = &b[pos + 4..pos + 8];
        let data = &b[pos + 8..pos + 8 + len];
        let c = &b[pos + 8 + len..pos + 12 + len];
        if crc32(&b[pos + 4..pos + 8 + len]) != u32::from_be_bytes([c[0], c[1], c[2], c[3]]) {
            return bad(format!("CRC mismatch in {} chunk", type_name(ty)));
        }
        pos += 12 + len;
        if ihdr.is_none() && ty != b"IHDR" {
            return bad("IHDR must be the first chunk");
        }
        match ty {
            b"IHDR" => {
                if ihdr.is_some() {
                    return bad("more than one IHDR");
                }
                ihdr = Some(data);
            }
            b"PLTE" => plte = Some(data),
            b"tRNS" => trns = Some(data),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => {
                ended = true;
                break;
            }
            _ if ty[0] & 0x20 == 0 => return bad(format!("unknown critical chunk {}", type_name(ty))),
            _ => {}
        }
    }
    if !ended {
        return bad("no IEND chunk");
    }
    let h = ihdr.expect("loop rejects a first chunk that is not IHDR, and the file has at least one chunk here");
    if h.len() != 13 {
        return bad("IHDR length is not 13");
    }
    let width = u32::from_be_bytes([h[0], h[1], h[2], h[3]]);
    let height = u32::from_be_bytes([h[4], h[5], h[6], h[7]]);
    let (depth, ctype, comp, filt, interlace) = (h[8] as usize, h[9], h[10], h[11], h[12]);
    if width == 0 || height == 0 {
        return bad("zero dimension");
    }
    if width > i32::MAX as u32 || height > i32::MAX as u32 || width as u64 * height as u64 > MAX_PIXELS {
        return bad(format!("{width}x{height} exceeds the {MAX_PIXELS} pixel limit"));
    }
    if comp != 0 || filt != 0 {
        return bad("unknown compression or filter method");
    }
    if interlace > 1 {
        return bad("unknown interlace method");
    }
    let channels = match (ctype, depth) {
        (0, 1 | 2 | 4 | 8 | 16) => 1,
        (2, 8 | 16) => 3,
        (3, 1 | 2 | 4 | 8) => 1,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return bad(format!("colour type {ctype} with {depth}-bit samples is not valid")),
    };
    let (w, h) = (width as usize, height as usize);
    let bits_pp = depth * channels;
    let bpp = bits_pp.div_ceil(8);

    // Palette and transparency.
    let pal: &[u8] = match (ctype, plte) {
        (3, Some(p)) if !p.is_empty() && p.len() % 3 == 0 && p.len() <= 768 => p,
        (3, _) => return bad("palette image without a valid PLTE chunk"),
        _ => &[],
    };
    // A colour key keeps only the low `depth` bits of each value; a decoder must mask the rest (PNG 3rd ed. 11.3.2.1).
    let mask: u16 = if depth == 16 { 0xFFFF } else { (1 << depth) - 1 };
    let key: Option<[u16; 3]> = match (ctype, trns) {
        (4 | 6, Some(_)) => return bad("tRNS chunk with a colour type that has an alpha channel"),
        (0, Some(t)) if t.len() == 2 => Some([u16::from_be_bytes([t[0], t[1]]) & mask, 0, 0]),
        (2, Some(t)) if t.len() == 6 => Some([
            u16::from_be_bytes([t[0], t[1]]) & mask,
            u16::from_be_bytes([t[2], t[3]]) & mask,
            u16::from_be_bytes([t[4], t[5]]) & mask,
        ]),
        (0 | 2, Some(_)) => return bad("tRNS chunk has the wrong length"),
        _ => None,
    };
    let pal_alpha: &[u8] = match (ctype, trns) {
        (3, Some(t)) if t.len() <= pal.len() / 3 => t,
        (3, Some(_)) => return bad("tRNS has more entries than the palette"),
        _ => &[],
    };
    let has_alpha = ctype == 4 || ctype == 6 || key.is_some() || !pal_alpha.is_empty();

    // Sizes, checked before inflating. The scanline data comes first. The decoded pixels and soft mask can be far
    // larger (a 1-bit palette image grows 24 times, 32 with a mask) and are what the image costs once it is laid out.
    let gray = ctype == 0 || ctype == 4;
    let oc = if gray { 1 } else { 3 };
    let passes: &[(usize, usize, usize, usize)] = if interlace == 1 { &ADAM7 } else { &[(0, 0, 1, 1)] };
    let dims = |&(xs, ys, dx, dy): &(usize, usize, usize, usize)| {
        (if w > xs { (w - xs).div_ceil(dx) } else { 0 }, if h > ys { (h - ys).div_ceil(dy) } else { 0 })
    };
    let mut expected: u64 = 0;
    for p in passes {
        let (pw, ph) = dims(p);
        if pw > 0 && ph > 0 {
            expected += ph as u64 * (1 + (pw as u64 * bits_pp as u64).div_ceil(8));
        }
    }
    if expected > MAX_RAW_BYTES {
        return bad(format!("{expected} bytes of image data exceed the {MAX_RAW_BYTES} byte limit"));
    }
    let decoded = w as u64 * h as u64 * (oc + has_alpha as usize) as u64;
    let cap = MAX_DECODED_BYTES.min(budget);
    if decoded > cap {
        return bad(format!("the decoded image would take {decoded} bytes, over the {cap} byte limit"));
    }
    let mut raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&idat, expected as usize)
        .map_err(|e| Error::BadPng(format!("bad IDAT stream: {:?}", e.status)))?;
    drop(idat);
    if raw.len() as u64 != expected {
        return bad(format!("image data is {} bytes, expected {expected}", raw.len()));
    }

    let mut pixels = vec![0u8; w * h * oc];
    let mut alpha = if has_alpha { Some(vec![255u8; w * h]) } else { None };
    let scale = |v: u16| -> u8 {
        match depth {
            8 => v as u8,
            16 => (v >> 8) as u8,
            d => (v as u32 * 255 / ((1u32 << d) - 1)) as u8,
        }
    };

    let mut off = 0usize;
    for p in passes {
        let (pw, ph) = dims(p);
        if pw == 0 || ph == 0 {
            continue;
        }
        let stride = (pw * bits_pp).div_ceil(8);
        let mut prev_off: Option<usize> = None;
        for row in 0..ph {
            // Unfiltered in place: the row above is already final, so no row buffers are allocated.
            let (done, rest) = raw.split_at_mut(off);
            let prev = prev_off.map(|o| &done[o + 1..o + 1 + stride]);
            unfilter(rest[0], &mut rest[1..1 + stride], prev, bpp)?;
            let cur = &rest[1..1 + stride];
            prev_off = Some(off);
            off += 1 + stride;
            let y = p.1 + row * p.3;
            for i in 0..pw {
                let di = y * w + p.0 + i * p.2;
                let s = |k: usize| sample(&cur, i * channels + k, depth);
                match ctype {
                    0 => {
                        let v = s(0);
                        pixels[di] = scale(v);
                        if let (Some(a), Some(k)) = (alpha.as_mut(), key) {
                            if v == k[0] {
                                a[di] = 0;
                            }
                        }
                    }
                    2 => {
                        let (r, g, b) = (s(0), s(1), s(2));
                        pixels[3 * di..3 * di + 3].copy_from_slice(&[scale(r), scale(g), scale(b)]);
                        if let (Some(a), Some(k)) = (alpha.as_mut(), key) {
                            if [r, g, b] == k {
                                a[di] = 0;
                            }
                        }
                    }
                    3 => {
                        let idx = s(0) as usize;
                        if idx >= pal.len() / 3 {
                            return bad("palette index out of range");
                        }
                        pixels[3 * di..3 * di + 3].copy_from_slice(&pal[3 * idx..3 * idx + 3]);
                        if let Some(a) = alpha.as_mut() {
                            a[di] = pal_alpha.get(idx).copied().unwrap_or(255);
                        }
                    }
                    4 => {
                        pixels[di] = scale(s(0));
                        if let Some(a) = alpha.as_mut() {
                            a[di] = scale(s(1));
                        }
                    }
                    _ => {
                        pixels[3 * di..3 * di + 3].copy_from_slice(&[scale(s(0)), scale(s(1)), scale(s(2))]);
                        if let Some(a) = alpha.as_mut() {
                            a[di] = scale(s(3));
                        }
                    }
                }
            }
        }
    }
    if alpha.as_ref().is_some_and(|a| a.iter().all(|&v| v == 255)) {
        alpha = None;
    }
    Ok(Decoded { width, height, gray, pixels, alpha })
}
